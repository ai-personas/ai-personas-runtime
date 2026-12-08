#!/usr/bin/env python3
"""Authenticated loopback HTTP-to-Colab-Kernel streaming proxy.

Listens strictly on loopback (127.0.0.1) and forwards OpenAI-compatible HTTP
requests (including live token-by-token text/event-stream SSE responses and
binary-safe JSON payloads) to an inference server bound to 127.0.0.1:<remote_port>
inside a Google Colab VM via Jupyter kernel WebSocket execution.

Maintains a thread-safe pool of 1..max_kernels Jupyter kernels on the remote
Colab runtime (creating secondary kernels via POST /api/kernels when allowed,
falling back gracefully to 1 kernel if rejected), automatically refreshes
expiring Colab runtime proxy tokens, and falls back to `colab exec` subprocess
streaming if internal `colab_cli` APIs change across package versions.
"""

from __future__ import annotations

import argparse
import base64
import datetime
import hmac
import json
import os
import queue
import re
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any, Callable, Dict, List, Optional, Tuple

META_PREFIX = "__AP_HTTP_META__:"
CHUNK_PREFIX = "__AP_HTTP_CHUNK__:"
END_MARKER = "__AP_HTTP_END__"
ERR_PREFIX = "__AP_HTTP_ERR__:"

DEFAULT_REMOTE_KEY_FILE = "/tmp/ai-personas-colab/server.key"
MAX_REQUEST_BODY_BYTES = 64 * 1024 * 1024  # 64 MiB safety cap
SUBPROCESS_STDERR_CAP_BYTES = 64 * 1024
TOKEN_REFRESH_MARGIN_SECS = 300.0
HEALTH_BUSY_WAIT_SECS = 1.5

HOP_BY_HOP_HEADERS = frozenset(
    {
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailers",
        "transfer-encoding",
        "upgrade",
    }
)

LOOPBACK_HOSTS = frozenset({"127.0.0.1", "localhost", "::1"})

# Optional google-colab-cli SDK imports (with version-tolerant fallback).
_HAS_COLAB_SDK = False
_ColabStateCls: Any = None
_AuthProviderCls: Any = None
_ColabRuntimeCls: Any = None

try:
    try:
        from colab_cli.common import State as _ImportedState
    except ImportError:
        from colab_cli.state import State as _ImportedState  # type: ignore[attr-defined]
    from colab_cli.auth import AuthProvider as _ImportedAuthProvider
    from colab_cli.runtime import ColabRuntime as _ImportedColabRuntime

    _ColabStateCls = _ImportedState
    _AuthProviderCls = _ImportedAuthProvider
    _ColabRuntimeCls = _ImportedColabRuntime
    _HAS_COLAB_SDK = True
except Exception:
    _HAS_COLAB_SDK = False


def _log(msg: str) -> None:
    try:
        sys.stderr.write(f"[kernel-proxy] {msg}\n")
        sys.stderr.flush()
    except Exception:
        pass


class _ClientDisconnected(Exception):
    """Raised when writing to the local HTTP client socket fails mid-stream."""


_HTTP_403_RE = re.compile(
    r"\bhttp\s*403\b|\bstatus(?:\s+code)?\s*[:=]?\s*403\b|\b403\s+forbidden\b"
)
_HTTP_401_RE = re.compile(
    r"\bhttp\s*401\b|\bstatus(?:\s+code)?\s*[:=]?\s*401\b|\b401\s+unauthorized\b"
)

_FORBIDDEN_MARKERS = (
    "access_token_scope_insufficient",
    "insufficient authentication scopes",
    "insufficient_scope",
    "missing required scopes",
    "colaboratory scope",
    "scope incomplete",
    "public api access denied",
    "tunnel api access denied",
    "access denied",
    "permission denied",
    "permission_denied",
    "not entitled",
    "entitlement",
    "forbidden",
    "not authorized",
    "ineligible",
)

_UNAUTHORIZED_MARKERS = (
    "unauthenticated",
    "unauthorized",
    "invalid_grant",
    "no valid default credentials",
    "defaultcredentialserror",
    "application-default login",
    "adc credentials",
    "adc authentication",
    "adc/cli",
    "failed to obtain default credentials",
    "failed to refresh token",
    "token has been expired or revoked",
    "token expired",
    "keyring",
    "oauth token",
    "oauth2",
    "not signed in",
    "re-authenticate",
    "authentication failed",
    "invalid credentials",
    "could not automatically determine credentials",
    "login required",
)


def _classify_colab_error(
    err: Optional[str], exc: Optional[BaseException] = None
) -> Tuple[int, str]:
    """Classify Colab CLI / SDK errors into HTTP status and OpenAI error type."""
    cur: Optional[BaseException] = exc
    seen: set[int] = set()
    while cur is not None and id(cur) not in seen:
        seen.add(id(cur))
        resp = getattr(cur, "response", None)
        code = getattr(resp, "status_code", None)
        if code == 403:
            return 403, "permission_error"
        if code == 401:
            return 401, "authentication_error"
        cls_name = type(cur).__name__
        cls_mod = getattr(type(cur), "__module__", "") or ""
        if cls_name in (
            "DefaultCredentialsError",
            "RefreshError",
            "GoogleAuthError",
            "KeyringError",
            "InitError",
            "PasswordDeleteError",
            "KeyringLocked",
        ) or cls_mod.startswith(("google.auth", "keyring")):
            return 401, "authentication_error"
        cur = getattr(cur, "__cause__", None) or getattr(cur, "__context__", None)

    low = (err or "").lower()
    if low:
        if _HTTP_403_RE.search(low) or any(m in low for m in _FORBIDDEN_MARKERS):
            return 403, "permission_error"
        if _HTTP_401_RE.search(low) or any(m in low for m in _UNAUTHORIZED_MARKERS):
            return 401, "authentication_error"
    return 502, "proxy_error"


def _format_exc_with_status(exc: BaseException) -> str:
    resp = getattr(exc, "response", None)
    code = getattr(resp, "status_code", None)
    text = str(exc)
    if code in (401, 403) and f"{code}" not in text:
        return f"HTTP {code}: {text}"
    return text


def _load_key_file(path: str) -> str:
    with open(path, "r", encoding="utf-8") as fh:
        raw = fh.read(4096)
    for line in raw.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        return stripped
    raise ValueError(f"API key file {path!r} is empty")


def _build_remote_forwarder_code(
    remote_port: int,
    method: str,
    path: str,
    headers: List[Tuple[str, str]],
    body: bytes,
    remote_key_file: str,
    send_auth: bool,
) -> str:
    """Build a self-contained remote Python snippet that forwards one HTTP
    request to 127.0.0.1:<remote_port> and streams framed base64 chunks back
    over stdout. Never embeds secret Bearer keys in the executed snippet."""
    envelope = {
        "port": int(remote_port),
        "method": method,
        "path": path,
        "headers": headers,
        "body_b64": base64.b64encode(body).decode("ascii") if body else "",
        "remote_key_file": remote_key_file or DEFAULT_REMOTE_KEY_FILE,
        "send_auth": bool(send_auth),
    }
    payload_b64 = base64.b64encode(
        json.dumps(envelope, separators=(",", ":")).encode("utf-8")
    ).decode("ascii")

    return (
        "def _ap_proxy_forward():\n"
        "    import base64, http.client, json, os, sys\n"
        f"    req = json.loads(base64.b64decode({payload_b64!r}).decode('utf-8'))\n"
        "    hdrs = {}\n"
        "    for k, v in req.get('headers') or []:\n"
        "        hdrs[str(k)] = str(v)\n"
        "    if req.get('send_auth'):\n"
        "        rkey = None\n"
        "        for cand in (req.get('remote_key_file'), '/tmp/ai-personas-colab/server.key'):\n"
        "            if cand and os.path.isfile(cand):\n"
        "                try:\n"
        "                    with open(cand, 'r', encoding='utf-8') as _kf:\n"
        "                        for _ln in _kf.read(4096).splitlines():\n"
        "                            _s = _ln.strip()\n"
        "                            if _s and not _s.startswith('#'):\n"
        "                                rkey = _s\n"
        "                                break\n"
        "                except Exception:\n"
        "                    pass\n"
        "            if rkey:\n"
        "                break\n"
        "        if rkey:\n"
        "            hdrs['Authorization'] = 'Bearer ' + rkey\n"
        "    body = base64.b64decode(req['body_b64']) if req.get('body_b64') else b''\n"
        "    if body and 'Content-Length' not in hdrs and 'content-length' not in hdrs:\n"
        "        hdrs['Content-Length'] = str(len(body))\n"
        "    conn = http.client.HTTPConnection('127.0.0.1', int(req['port']), timeout=600)\n"
        "    meta_sent = False\n"
        "    stream_ok = False\n"
        "    try:\n"
        "        conn.request(req['method'], req['path'], body=body if body else None, headers=hdrs)\n"
        "        resp = conn.getresponse()\n"
        "        ctype = resp.getheader('Content-Type') or ''\n"
        "        meta = {\n"
        "            'status': int(resp.status),\n"
        "            'reason': str(resp.reason or ''),\n"
        "            'content_type': ctype,\n"
        "            'headers': [[str(k), str(v)] for k, v in resp.getheaders()],\n"
        "        }\n"
        f"        sys.stdout.write({META_PREFIX!r} + json.dumps(meta, separators=(',', ':')) + '\\n')\n"
        "        sys.stdout.flush()\n"
        "        meta_sent = True\n"
        "        if req['method'].upper() != 'HEAD' and resp.status not in (204, 304):\n"
        "            read_fn = getattr(resp, 'read1', resp.read)\n"
        "            while True:\n"
        "                chunk = read_fn(8192)\n"
        "                if not chunk:\n"
        "                    break\n"
        f"                sys.stdout.write({CHUNK_PREFIX!r} + base64.b64encode(chunk).decode('ascii') + '\\n')\n"
        "                sys.stdout.flush()\n"
        "        stream_ok = True\n"
        "    except Exception as exc:\n"
        "        if not meta_sent:\n"
        "            err_body = json.dumps({'error': {'message': f'Remote inference server unreachable: {exc}', 'type': 'proxy_error'}}).encode('utf-8')\n"
        "            meta = {\n"
        "                'status': 502,\n"
        "                'reason': 'Bad Gateway',\n"
        "                'content_type': 'application/json',\n"
        "                'headers': [['Content-Type', 'application/json']],\n"
        "            }\n"
        f"            sys.stdout.write({META_PREFIX!r} + json.dumps(meta, separators=(',', ':')) + '\\n')\n"
        f"            sys.stdout.write({CHUNK_PREFIX!r} + base64.b64encode(err_body).decode('ascii') + '\\n')\n"
        "            sys.stdout.flush()\n"
        "            stream_ok = True\n"
        "        else:\n"
        f"            sys.stdout.write({ERR_PREFIX!r} + json.dumps({{'error': str(exc)}}, separators=(',', ':')) + '\\n')\n"
        "            sys.stdout.flush()\n"
        "    finally:\n"
        "        try:\n"
        "            conn.close()\n"
        "        except Exception:\n"
        "            pass\n"
        "        if stream_ok:\n"
        f"            sys.stdout.write({END_MARKER!r} + '\\n')\n"
        "            sys.stdout.flush()\n"
        "try:\n"
        "    _ap_proxy_forward()\n"
        "finally:\n"
        "    try:\n"
        "        del _ap_proxy_forward\n"
        "    except Exception:\n"
        "        pass\n"
    )


class _StreamLineDecoder:
    """Incrementally parses framed stdout lines from a remote kernel execution
    without splitting or corrupting base64 chunks across IOPub stream messages."""

    def __init__(
        self,
        on_meta: Callable[[Dict[str, Any]], None],
        on_chunk: Callable[[bytes], None],
        on_error: Callable[[str], None],
    ) -> None:
        self._on_meta = on_meta
        self._on_chunk = on_chunk
        self._on_error = on_error
        self._buf = ""
        self.meta_received = False
        self.ended = False
        self.stream_error: Optional[str] = None

    def feed(self, text: str) -> None:
        if not text:
            return
        self._buf += text
        while "\n" in self._buf:
            line, self._buf = self._buf.split("\n", 1)
            self._handle_line(line.rstrip("\r"))

    def finish(self) -> None:
        if self._buf:
            rem = self._buf.rstrip("\r")
            self._buf = ""
            if rem:
                self._handle_line(rem)

    def _handle_line(self, line: str) -> None:
        if line.startswith(META_PREFIX):
            raw = line[len(META_PREFIX) :]
            try:
                meta = json.loads(raw)
            except Exception as exc:
                self.stream_error = f"Malformed response metadata: {exc}"
                self._on_error(self.stream_error)
                return
            if isinstance(meta, dict):
                self.meta_received = True
                self._on_meta(meta)
        elif line.startswith(CHUNK_PREFIX):
            raw_b64 = line[len(CHUNK_PREFIX) :]
            try:
                data = base64.b64decode(raw_b64)
            except Exception as exc:
                self.stream_error = f"Malformed response chunk: {exc}"
                self._on_error(self.stream_error)
                return
            if data:
                self._on_chunk(data)
        elif line.startswith(ERR_PREFIX):
            raw = line[len(ERR_PREFIX) :]
            try:
                err_obj = json.loads(raw)
                msg = str(err_obj.get("error") or raw)
            except Exception:
                msg = raw
            self.stream_error = msg
            self._on_error(msg)
        elif line == END_MARKER:
            self.ended = True


class _KernelSlot:
    """Single Jupyter kernel worker backed by a ColabRuntime instance."""

    def __init__(
        self,
        slot_index: int,
        url: str,
        token: str,
        kernel_id: Optional[str],
        session_id: Optional[str],
        owned: bool,
        session_name: str,
    ) -> None:
        self.slot_index = slot_index
        self.url = url
        self.token = token
        self.kernel_id = kernel_id
        self.session_id = session_id
        self.owned = owned
        self.session_name = session_name
        self.runtime: Any = None
        self.active_healthy_stream = False

    def ensure_runtime(self, url: str, token: str) -> Any:
        if self.runtime is not None and self.url == url and self.token == token:
            return self.runtime
        self.close_connection()
        self.url = url
        self.token = token
        self.runtime = _ColabRuntimeCls(
            url,
            token,
            session_name=self.session_name,
            kernel_id=self.kernel_id,
            session_id=self.session_id,
            on_kernel_started=self._on_kernel_started,
            on_session_started=self._on_session_started,
        )
        return self.runtime

    def _on_kernel_started(self, kid: str) -> None:
        if kid:
            self.kernel_id = kid

    def _on_session_started(self, sid: str) -> None:
        if sid:
            self.session_id = sid

    def close_connection(self) -> None:
        rt = self.runtime
        self.runtime = None
        self.active_healthy_stream = False
        if rt is not None:
            try:
                rt.stop(shutdown_kernel=False)
            except Exception:
                pass


class _ColabKernelPool:
    """Thread-safe pool of 1..max_kernels Colab Jupyter kernels with automatic
    token refresh and seamless fallback to `colab exec` subprocess streaming."""

    def __init__(
        self,
        session_name: str,
        config_path: Optional[str],
        auth_mode: str,
        max_kernels: int,
        idle_timeout: float,
        colab_bin: Optional[str],
    ) -> None:
        self.session_name = session_name
        self.config_path = config_path
        self.auth_mode = auth_mode
        self.max_kernels = max(1, min(int(max_kernels), 4))
        self.idle_timeout = max(30.0, float(idle_timeout))
        self.colab_bin = self._resolve_colab_bin(colab_bin)

        self._lock = threading.Lock()
        self._state: Any = None
        self._session: Any = None
        self._available: queue.Queue[_KernelSlot] = queue.Queue()
        self._all_slots: List[_KernelSlot] = []
        self._pending_spawns = 0
        self._secondary_rejected = False
        self._use_subprocess_fallback = not _HAS_COLAB_SDK
        self._subprocess_lock = threading.Lock()
        self._active_subproc: Optional[subprocess.Popen[bytes]] = None
        self._closed = False
        self._active_streams_lock = threading.Lock()
        self._active_healthy_streams = 0

        if not self._use_subprocess_fallback:
            try:
                self._init_sdk_state()
                self._init_primary_slot()
            except (Exception, SystemExit) as exc:
                _log(
                    f"Colab SDK initialization unavailable ({exc}); "
                    "falling back to 'colab exec' subprocess mode."
                )
                self._use_subprocess_fallback = True

    @staticmethod
    def _resolve_colab_bin(explicit: Optional[str]) -> Optional[str]:
        if explicit and os.path.isfile(explicit):
            return explicit
        bin_dir = os.path.dirname(sys.executable)
        names = (
            ("colab.exe", "colab.cmd", "colab.bat", "colab")
            if os.name == "nt"
            else ("colab",)
        )
        for name in names:
            sibling = os.path.join(bin_dir, name)
            if os.path.isfile(sibling):
                return sibling
        for name in names:
            found = shutil.which(name)
            if found:
                return found
        return None

    def _init_sdk_state(self) -> None:
        if _ColabStateCls is None or _ColabRuntimeCls is None:
            raise RuntimeError("Colab SDK classes unavailable")
        if not callable(getattr(_ColabRuntimeCls, "execute_code", None)) or not callable(
            getattr(_ColabRuntimeCls, "stop", None)
        ):
            raise RuntimeError("Incompatible colab_cli.runtime.ColabRuntime interface")

        st = _ColabStateCls()
        if not callable(getattr(st, "get_session", None)):
            raise RuntimeError("Incompatible colab_cli State.get_session interface")
        if not (hasattr(type(st), "client") or hasattr(st, "client")):
            raise RuntimeError("Incompatible colab_cli State.client interface")
        if not (hasattr(type(st), "store") or hasattr(st, "store")):
            raise RuntimeError("Incompatible colab_cli State.store interface")

        if self.config_path:
            st.config_path = self.config_path
        if _AuthProviderCls is not None:
            try:
                st.auth_provider = _AuthProviderCls(self.auth_mode)
            except Exception:
                pass
        raw_pub = os.environ.get("COLAB_CLI_PUBLIC_API")
        if raw_pub is not None:
            low_pub = raw_pub.strip().lower()
            if low_pub in ("1", "true", "yes", "on"):
                st.use_public_api = True
            elif low_pub in ("0", "false", "no", "off"):
                st.use_public_api = False

        # Validate State.store interface without touching auth/network.
        if not callable(getattr(st.store, "add", None)):
            raise RuntimeError("Incompatible colab_cli StateStore.add interface")

        self._state = st
        sess = self._refresh_session_locked(force=False)
        if not getattr(sess, "url", None) or not getattr(sess, "token", None):
            raise RuntimeError("Colab session missing proxy url/token attributes")

    def _token_near_expiry(self, session: Any) -> bool:
        exp = getattr(session, "token_expires_at", None)
        if exp is None:
            return True
        try:
            now = datetime.datetime.now(datetime.timezone.utc)
            if exp.tzinfo is None:
                exp = exp.replace(tzinfo=datetime.timezone.utc)
            return (exp - now).total_seconds() <= TOKEN_REFRESH_MARGIN_SECS
        except Exception:
            return True

    def _refresh_session_locked(self, force: bool = False) -> Any:
        if self._state is None:
            raise RuntimeError("Colab SDK state is not initialized")

        if force and self._session is not None:
            # Force backend assignment lookup to re-fetch runtime proxy token.
            ep = getattr(self._session, "endpoint", None)
            assignments: Optional[List[Any]] = None
            try:
                assignments = list(self._state.client.list_assignments())
            except SystemExit as exc:
                raise RuntimeError(
                    f"Colab authentication (ADC/CLI) failed during token refresh (exit {exc.code})"
                ) from exc
            except Exception as exc:
                status_code, _ = _classify_colab_error(str(exc), exc)
                if status_code in (401, 403):
                    raise RuntimeError(
                        f"Colab authentication failed during token refresh: {_format_exc_with_status(exc)}"
                    ) from exc
                _log(f"Direct proxy token refresh failed ({exc}); retrying via get_session")

            if assignments is not None:
                by_ep = {a.endpoint: a for a in assignments}
                if ep and ep in by_ep:
                    info = by_ep[ep].runtime_proxy_info
                    self._session.token = info.token
                    self._session.url = info.url
                    self._session.token_expires_at = info.expires_at()
                    self._state.store.add(self._session)
                    return self._session
                if ep and ep not in by_ep:
                    self._session = None
                    prune_fn = getattr(self._state, "prune_session", None)
                    if callable(prune_fn):
                        try:
                            prune_fn(self.session_name)
                        except Exception:
                            pass
                    raise RuntimeError(
                        f"Colab session {self.session_name!r} terminated remotely"
                    )

        if self._session is None or force or self._token_near_expiry(self._session):
            try:
                try:
                    sess = self._state.get_session(
                        self.session_name, ignore_missing_session=True
                    )
                except TypeError:
                    sess = self._state.get_session(self.session_name)
            except SystemExit as exc:
                raise RuntimeError(
                    f"Colab authentication (ADC/CLI) failed during session {self.session_name!r} lookup (exit {exc.code})"
                ) from exc
            if sess is None:
                raise RuntimeError(
                    f"Colab session {self.session_name!r} not found or terminated"
                )
            self._session = sess
        return self._session

    def _get_fresh_credentials(self, force: bool = False) -> Tuple[str, str]:
        with self._lock:
            sess = self._refresh_session_locked(force=force)
            return str(sess.url), str(sess.token)

    def _init_primary_slot(self) -> None:
        with self._lock:
            sess = self._session
            if sess is None:
                raise RuntimeError("Primary session unavailable")
            primary = _KernelSlot(
                slot_index=0,
                url=str(sess.url),
                token=str(sess.token),
                kernel_id=getattr(sess, "kernel_id", None),
                session_id=getattr(sess, "session_id", None),
                owned=False,
                session_name=self.session_name,
            )
            self._all_slots.append(primary)
            self._available.put(primary)

    def _create_secondary_kernel(self, url: str, token: str) -> Optional[str]:
        endpoint = f"{url.rstrip('/')}/api/kernels"
        body = json.dumps({"name": "python3"}).encode("utf-8")
        headers = {
            "X-Colab-Client-Agent": "colab-cli",
            "X-Colab-Runtime-Proxy-Token": token,
            "Content-Type": "application/json",
            "Accept": "application/json",
        }
        req = urllib.request.Request(endpoint, data=body, headers=headers, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=12) as resp:
                if resp.status not in (200, 201):
                    return None
                data = json.loads(resp.read().decode("utf-8", errors="replace"))
                kid = data.get("id") if isinstance(data, dict) else None
                return str(kid) if kid else None
        except Exception as exc:
            _log(
                f"Secondary kernel creation unavailable ({exc}); "
                "continuing gracefully with 1 kernel."
            )
            return None

    def _delete_secondary_kernel(self, url: str, token: str, kernel_id: str) -> None:
        endpoint = f"{url.rstrip('/')}/api/kernels/{kernel_id}"
        headers = {
            "X-Colab-Client-Agent": "colab-cli",
            "X-Colab-Runtime-Proxy-Token": token,
        }
        req = urllib.request.Request(endpoint, headers=headers, method="DELETE")
        try:
            with urllib.request.urlopen(req, timeout=5):
                pass
        except Exception:
            pass

    def _try_spawn_secondary_slot(self) -> Optional[_KernelSlot]:
        with self._lock:
            if (
                self._closed
                or self._secondary_rejected
                or len(self._all_slots) + self._pending_spawns >= self.max_kernels
            ):
                return None
            try:
                sess = self._refresh_session_locked(force=False)
                url, token = str(sess.url), str(sess.token)
            except (Exception, SystemExit):
                return None
            self._pending_spawns += 1

        kid: Optional[str] = None
        delete_orphan = False
        try:
            kid = self._create_secondary_kernel(url, token)
            with self._lock:
                if not kid:
                    self._secondary_rejected = True
                    return None
                if self._closed or len(self._all_slots) >= self.max_kernels:
                    delete_orphan = True
                    return None
                slot_idx = len(self._all_slots)
                slot = _KernelSlot(
                    slot_index=slot_idx,
                    url=url,
                    token=token,
                    kernel_id=kid,
                    session_id=None,
                    owned=True,
                    session_name=self.session_name,
                )
                self._all_slots.append(slot)
                _log(f"Started secondary Colab kernel slot #{slot_idx} ({kid[:8]}...)")
                return slot
        finally:
            with self._lock:
                self._pending_spawns = max(0, self._pending_spawns - 1)
            if delete_orphan and kid:
                self._delete_secondary_kernel(url, token, kid)

    def _sync_slot_ids(self, slot: _KernelSlot, rt: Any) -> None:
        if rt is None:
            return
        kc = getattr(rt, "_kernel_client", None)
        live_kid = getattr(kc, "id", None) if kc is not None else None
        live_sid = None
        if kc is not None:
            mgr = getattr(kc, "_manager", None)
            ws_client = getattr(mgr, "client", None) if mgr is not None else None
            ws_sess = getattr(ws_client, "session", None) if ws_client is not None else None
            live_sid = getattr(ws_sess, "session", None) if ws_sess is not None else None

        if live_kid and str(live_kid) != slot.kernel_id:
            slot.kernel_id = str(live_kid)
        if live_sid and str(live_sid) != slot.session_id:
            slot.session_id = str(live_sid)

        if slot.slot_index == 0 and (slot.kernel_id or slot.session_id):
            with self._lock:
                if self._session is not None and self._state is not None:
                    needs_save = False
                    if slot.kernel_id and getattr(self._session, "kernel_id", None) != slot.kernel_id:
                        self._session.kernel_id = slot.kernel_id
                        needs_save = True
                    if slot.session_id and getattr(self._session, "session_id", None) != slot.session_id:
                        self._session.session_id = slot.session_id
                        needs_save = True
                    if needs_save:
                        try:
                            self._state.store.add(self._session)
                        except Exception:
                            pass

    def _best_effort_interrupt(self, slot: _KernelSlot) -> None:
        rt = slot.runtime
        kc = getattr(rt, "_kernel_client", None) if rt is not None else None
        if kc is not None:
            interrupt_fn = getattr(kc, "interrupt", None)
            if callable(interrupt_fn):
                try:
                    interrupt_fn(timeout=5)
                    return
                except TypeError:
                    try:
                        interrupt_fn()
                        return
                    except Exception:
                        pass
                except Exception:
                    pass
        kid = (getattr(kc, "id", None) if kc is not None else None) or slot.kernel_id
        if kid and slot.url and slot.token:
            endpoint = f"{slot.url.rstrip('/')}/api/kernels/{kid}/interrupt"
            headers = {
                "X-Colab-Client-Agent": "colab-cli",
                "X-Colab-Runtime-Proxy-Token": slot.token,
            }
            req = urllib.request.Request(endpoint, data=b"", headers=headers, method="POST")
            try:
                with urllib.request.urlopen(req, timeout=5):
                    pass
            except Exception:
                pass

    def has_active_healthy_stream(self) -> bool:
        with self._active_streams_lock:
            return self._active_healthy_streams > 0

    def _mark_stream_healthy(self, slot: Optional[_KernelSlot], active: bool) -> None:
        with self._active_streams_lock:
            if slot is not None:
                if slot.active_healthy_stream == active:
                    return
                slot.active_healthy_stream = active
            if active:
                self._active_healthy_streams += 1
            else:
                self._active_healthy_streams = max(0, self._active_healthy_streams - 1)

    def _acquire_slot(self, is_health_probe: bool) -> Optional[_KernelSlot]:
        try:
            return self._available.get_nowait()
        except queue.Empty:
            pass

        # All current slots busy: lazily open a secondary kernel if allowed.
        spawned = self._try_spawn_secondary_slot()
        if spawned is not None:
            return spawned

        wait_timeout = HEALTH_BUSY_WAIT_SECS if is_health_probe else self.idle_timeout
        try:
            return self._available.get(timeout=wait_timeout)
        except queue.Empty:
            return None

    def _emit_fast_health_ok(
        self,
        on_meta: Callable[[Dict[str, Any]], None],
        on_chunk: Callable[[bytes], None],
    ) -> Tuple[bool, Optional[str]]:
        body = b'{"status":"ok"}'
        try:
            on_meta(
                {
                    "status": 200,
                    "reason": "OK",
                    "content_type": "application/json",
                    "headers": [
                        ["Content-Type", "application/json"],
                        ["Content-Length", str(len(body))],
                    ],
                }
            )
            on_chunk(body)
        except _ClientDisconnected:
            return True, "Client disconnected"
        return True, None

    def execute_forward(
        self,
        code: str,
        on_meta: Callable[[Dict[str, Any]], None],
        on_chunk: Callable[[bytes], None],
        on_error: Callable[[str], None],
        is_health_probe: bool = False,
    ) -> Tuple[bool, Optional[str]]:
        """Execute forwarder snippet in a pooled Colab kernel (or `colab exec`
        fallback). Returns (meta_was_sent, error_message_if_any)."""
        if self._use_subprocess_fallback:
            return self._execute_via_subprocess(
                code,
                on_meta,
                on_chunk,
                on_error,
                is_health_probe=is_health_probe,
            )

        slot = self._acquire_slot(is_health_probe=is_health_probe)
        if slot is None:
            if is_health_probe and self.has_active_healthy_stream():
                # Remote server is actively streaming tokens right now on the busy kernel.
                return self._emit_fast_health_ok(on_meta, on_chunk)
            return False, "Timed out waiting for an available Colab kernel slot"

        meta_sent_flag = [False]
        marked_healthy = [False]

        def wrapped_on_meta(meta: Dict[str, Any]) -> None:
            meta_sent_flag[0] = True
            status = int(meta.get("status", 0) or 0)
            if 200 <= status < 300 and not is_health_probe and not marked_healthy[0]:
                marked_healthy[0] = True
                self._mark_stream_healthy(slot, True)
            on_meta(meta)

        try:
            for attempt in range(2):
                force_refresh = attempt > 0
                rt: Any = None
                try:
                    url, token = self._get_fresh_credentials(force=force_refresh)
                    rt = slot.ensure_runtime(url, token)
                    decoder = _StreamLineDecoder(wrapped_on_meta, on_chunk, on_error)

                    def output_hook(out: Dict[str, Any]) -> None:
                        if not isinstance(out, dict):
                            return
                        otype = out.get("output_type")
                        if otype == "stream" and out.get("name", "stdout") == "stdout":
                            decoder.feed(str(out.get("text", "")))
                        elif otype == "error":
                            ename = out.get("ename", "Error")
                            evalue = out.get("evalue", "")
                            if ename != "SystemExit":
                                decoder.stream_error = f"Kernel error: {ename}: {evalue}"

                    outputs = rt.execute_code(
                        code,
                        output_hook=output_hook,
                        timeout=self.idle_timeout,
                    )
                    decoder.finish()
                    self._sync_slot_ids(slot, rt)

                    # Inspect outputs for reply-only synthesized errors not delivered to output_hook.
                    if not decoder.stream_error:
                        for out in outputs or []:
                            if isinstance(out, dict) and out.get("output_type") == "error":
                                ename = out.get("ename", "Error")
                                evalue = out.get("evalue", "")
                                if ename != "SystemExit":
                                    decoder.stream_error = f"Kernel error: {ename}: {evalue}"
                                    break

                    if decoder.stream_error:
                        return meta_sent_flag[0], decoder.stream_error

                    if not decoder.meta_received:
                        if attempt == 0 and not meta_sent_flag[0]:
                            slot.close_connection()
                            continue
                        return False, "Colab kernel returned no HTTP response metadata"

                    if not decoder.ended:
                        return (
                            meta_sent_flag[0],
                            "Remote response stream ended prematurely without end marker",
                        )

                    return True, None
                except _ClientDisconnected:
                    self._sync_slot_ids(slot, rt)
                    self._best_effort_interrupt(slot)
                    slot.close_connection()
                    return meta_sent_flag[0], "Client disconnected"
                except TimeoutError as exc:
                    self._sync_slot_ids(slot, rt)
                    self._best_effort_interrupt(slot)
                    slot.close_connection()
                    return meta_sent_flag[0], f"Colab kernel execution timed out: {exc}"
                except SystemExit as exc:
                    self._sync_slot_ids(slot, rt)
                    slot.close_connection()
                    return (
                        meta_sent_flag[0],
                        f"Colab authentication (ADC/CLI) exited unexpectedly (code {exc.code})",
                    )
                except Exception as exc:
                    self._sync_slot_ids(slot, rt)
                    slot.close_connection()
                    formatted = _format_exc_with_status(exc)
                    err_status, _ = _classify_colab_error(formatted, exc)
                    if (
                        attempt == 0
                        and not meta_sent_flag[0]
                        and not self._closed
                        and not (rt is None and err_status in (401, 403))
                    ):
                        _log(
                            f"Kernel slot #{slot.slot_index} error ({formatted}); "
                            "refreshing token and retrying once."
                        )
                        continue
                    return meta_sent_flag[0], f"Colab kernel execution failed: {formatted}"
            return meta_sent_flag[0], "Colab kernel execution failed after retry"
        finally:
            if marked_healthy[0]:
                self._mark_stream_healthy(slot, False)
            self._available.put(slot)

    def _execute_via_subprocess(
        self,
        code: str,
        on_meta: Callable[[Dict[str, Any]], None],
        on_chunk: Callable[[bytes], None],
        on_error: Callable[[str], None],
        is_health_probe: bool = False,
    ) -> Tuple[bool, Optional[str]]:
        if not self.colab_bin:
            return False, "Neither colab_cli Python SDK nor 'colab' binary is available"

        acquired = self._subprocess_lock.acquire(blocking=False)
        if not acquired:
            if is_health_probe:
                if self.has_active_healthy_stream():
                    return self._emit_fast_health_ok(on_meta, on_chunk)
                acquired = self._subprocess_lock.acquire(timeout=HEALTH_BUSY_WAIT_SECS)
                if not acquired:
                    if self.has_active_healthy_stream():
                        return self._emit_fast_health_ok(on_meta, on_chunk)
                    return False, "Timed out waiting for Colab subprocess slot"
            else:
                acquired = self._subprocess_lock.acquire(timeout=self.idle_timeout)
                if not acquired:
                    return False, "Timed out waiting for Colab subprocess slot"

        cmd: List[str] = [self.colab_bin]
        if self.config_path:
            cmd.extend(["--config", self.config_path])
        cmd.extend(["--auth", self.auth_mode])
        cmd.extend(
            [
                "exec",
                "-s",
                self.session_name,
                "--timeout",
                str(int(self.idle_timeout)),
            ]
        )

        meta_sent = [False]
        marked_healthy = [False]
        proc: Optional[subprocess.Popen[bytes]] = None
        stdin_thread: Optional[threading.Thread] = None
        stderr_thread: Optional[threading.Thread] = None
        stderr_chunks: List[bytes] = []
        stderr_total = [0]
        stdout_fallback: List[str] = []
        stdout_fallback_len = [0]

        def wrapped_on_meta(meta: Dict[str, Any]) -> None:
            meta_sent[0] = True
            status = int(meta.get("status", 0) or 0)
            if 200 <= status < 300 and not is_health_probe and not marked_healthy[0]:
                marked_healthy[0] = True
                self._mark_stream_healthy(None, True)
            on_meta(meta)

        try:
            with self._lock:
                if self._closed:
                    return False, "Colab kernel proxy is shutting down"

            decoder = _StreamLineDecoder(wrapped_on_meta, on_chunk, on_error)
            proc = subprocess.Popen(
                cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
            )
            with self._lock:
                if self._closed:
                    # Proxy closed concurrently with Popen creation.
                    try:
                        proc.terminate()
                    except Exception:
                        pass
                    return False, "Colab kernel proxy is shutting down"
                self._active_subproc = proc

            assert proc.stdin is not None and proc.stdout is not None and proc.stderr is not None

            stdin_bytes = code.encode("utf-8")

            def _write_stdin(pipe: Any) -> None:
                try:
                    pipe.write(stdin_bytes)
                    pipe.flush()
                except Exception:
                    pass
                finally:
                    try:
                        pipe.close()
                    except Exception:
                        pass

            def _drain_stderr(pipe: Any) -> None:
                try:
                    while True:
                        chunk = pipe.read(4096)
                        if not chunk:
                            break
                        rem = SUBPROCESS_STDERR_CAP_BYTES - stderr_total[0]
                        if rem > 0:
                            take = chunk[:rem]
                            stderr_chunks.append(take)
                            stderr_total[0] += len(take)
                except Exception:
                    pass
                finally:
                    try:
                        pipe.close()
                    except Exception:
                        pass

            stdin_thread = threading.Thread(
                target=_write_stdin, args=(proc.stdin,), daemon=True
            )
            stderr_thread = threading.Thread(
                target=_drain_stderr, args=(proc.stderr,), daemon=True
            )
            stdin_thread.start()
            stderr_thread.start()

            while True:
                raw_line = proc.stdout.readline()
                if not raw_line:
                    break
                line_txt = raw_line.decode("utf-8", errors="replace")
                if (
                    not decoder.meta_received
                    and stdout_fallback_len[0] < 4096
                    and not line_txt.startswith(
                        (META_PREFIX, CHUNK_PREFIX, ERR_PREFIX, END_MARKER)
                    )
                ):
                    take_txt = line_txt[: 4096 - stdout_fallback_len[0]]
                    stdout_fallback.append(take_txt)
                    stdout_fallback_len[0] += len(take_txt)
                decoder.feed(line_txt)
            decoder.finish()

            rc = proc.wait(timeout=15)
            stderr_thread.join(timeout=5.0)
            stdin_thread.join(timeout=2.0)

            stderr_txt = b"".join(stderr_chunks).decode("utf-8", errors="replace").strip()
            if decoder.stream_error:
                return meta_sent[0], decoder.stream_error
            if not decoder.meta_received:
                stdout_txt = "".join(stdout_fallback).strip()
                combined = "\n".join(p for p in (stderr_txt, stdout_txt) if p)
                detail = combined or f"colab exec exited with code {rc}"
                return False, detail
            if not decoder.ended:
                detail = (
                    f"Remote response stream ended prematurely without end marker ({stderr_txt})"
                    if stderr_txt
                    else "Remote response stream ended prematurely without end marker"
                )
                return meta_sent[0], detail
            return True, None
        except _ClientDisconnected:
            if proc is not None and proc.poll() is None:
                try:
                    proc.terminate()
                except Exception:
                    pass
            return meta_sent[0], "Client disconnected"
        except Exception as exc:
            return meta_sent[0], f"colab exec fallback failed: {exc}"
        finally:
            if marked_healthy[0]:
                self._mark_stream_healthy(None, False)
            if proc is not None:
                with self._lock:
                    if self._active_subproc is proc:
                        self._active_subproc = None
                if proc.poll() is None:
                    try:
                        proc.kill()
                    except Exception:
                        pass
                try:
                    proc.wait(timeout=5)
                except Exception:
                    pass
            if stdin_thread is not None and stdin_thread.is_alive():
                stdin_thread.join(timeout=1.0)
            if stderr_thread is not None and stderr_thread.is_alive():
                stderr_thread.join(timeout=1.0)
            if proc is not None:
                for pipe in (proc.stdin, proc.stdout, proc.stderr):
                    if pipe is not None:
                        try:
                            pipe.close()
                        except Exception:
                            pass
            self._subprocess_lock.release()

    def close(self) -> None:
        with self._lock:
            self._closed = True
            slots = list(self._all_slots)
            sess = self._session
            subproc = self._active_subproc
            self._active_subproc = None

        if subproc is not None:
            try:
                if subproc.poll() is None:
                    subproc.terminate()
                    try:
                        subproc.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        subproc.kill()
                        subproc.wait(timeout=5)
                else:
                    subproc.wait(timeout=1)
            except Exception:
                pass

        for slot in slots:
            slot.close_connection()
            if slot.owned and slot.kernel_id and sess is not None:
                self._delete_secondary_kernel(
                    str(sess.url), str(sess.token), slot.kernel_id
                )


class _ProxyHTTPServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(
        self,
        server_address: Tuple[str, int],
        handler_cls: type[BaseHTTPRequestHandler],
        pool: _ColabKernelPool,
        local_key: str,
        remote_port: int,
        remote_key_file: str,
    ) -> None:
        if server_address[0] == "::1":
            self.address_family = socket.AF_INET6
        super().__init__(server_address, handler_cls)
        self.pool = pool
        self.local_key = local_key
        self.remote_port = remote_port
        self.remote_key_file = remote_key_file


class _ProxyRequestHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server: _ProxyHTTPServer  # type: ignore[assignment]

    def log_message(self, format: str, *args: Any) -> None:
        # Suppress default per-request stderr spam and never risk logging auth tokens.
        return

    def _send_json_error(self, status: int, message: str, err_type: str) -> None:
        payload = json.dumps(
            {"error": {"message": message, "type": err_type}},
            separators=(",", ":"),
        ).encode("utf-8")
        try:
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.send_header("Connection", "close")
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(payload)
                self.wfile.flush()
        except Exception:
            pass
        self.close_connection = True

    def _is_health_path(self) -> bool:
        path_only = self.path.split("?", 1)[0]
        return path_only == "/health"

    def _check_local_auth(self) -> bool:
        # Allow unauthenticated GET/HEAD /health matching llama-server semantics.
        if self._is_health_path() and self.command in ("GET", "HEAD"):
            return True
        auth_header = self.headers.get("Authorization", "")
        if not auth_header:
            return False
        parts = auth_header.split(None, 1)
        if len(parts) != 2 or parts[0].lower() != "bearer":
            return False
        provided = parts[1].strip()
        if not provided:
            return False
        return hmac.compare_digest(
            provided.encode("utf-8"),
            self.server.local_key.encode("utf-8"),
        )

    def _read_request_body(self) -> Optional[bytes]:
        transfer_encoding = (self.headers.get("Transfer-Encoding") or "").lower()
        if "chunked" in transfer_encoding:
            chunks: List[bytes] = []
            total = 0
            saw_terminator = False
            while True:
                size_line = self.rfile.readline(65536)
                if not size_line or not size_line.endswith(b"\n"):
                    self._send_json_error(
                        400, "Truncated chunked request body", "invalid_request_error"
                    )
                    return None
                size_str = size_line.split(b";", 1)[0].strip()
                if not size_str or not all(
                    c in b"0123456789abcdefABCDEF" for c in size_str
                ):
                    self._send_json_error(
                        400, "Invalid chunked request encoding", "invalid_request_error"
                    )
                    return None
                try:
                    chunk_len = int(size_str, 16)
                except ValueError:
                    self._send_json_error(
                        400, "Invalid chunked request encoding", "invalid_request_error"
                    )
                    return None
                if chunk_len < 0:
                    self._send_json_error(
                        400, "Invalid chunked request encoding", "invalid_request_error"
                    )
                    return None
                if chunk_len == 0:
                    # Consume trailing CRLF / trailer headers.
                    while True:
                        trailer = self.rfile.readline(65536)
                        if not trailer:
                            self._send_json_error(
                                400,
                                "Truncated chunked request terminator",
                                "invalid_request_error",
                            )
                            return None
                        if trailer in (b"\r\n", b"\n"):
                            break
                        if not trailer.endswith(b"\n"):
                            self._send_json_error(
                                400,
                                "Invalid chunked request trailer",
                                "invalid_request_error",
                            )
                            return None
                    saw_terminator = True
                    break
                total += chunk_len
                if total > MAX_REQUEST_BODY_BYTES:
                    self._send_json_error(
                        413, "Request body exceeds proxy limit", "invalid_request_error"
                    )
                    return None
                data = self.rfile.read(chunk_len)
                if len(data) != chunk_len:
                    self._send_json_error(
                        400, "Truncated chunked request body", "invalid_request_error"
                    )
                    return None
                crlf = self.rfile.read(2)
                if crlf != b"\r\n":
                    self._send_json_error(
                        400,
                        "Invalid chunked request terminator",
                        "invalid_request_error",
                    )
                    return None
                chunks.append(data)
            if not saw_terminator:
                self._send_json_error(
                    400,
                    "Missing terminating zero-length chunk",
                    "invalid_request_error",
                )
                return None
            return b"".join(chunks)

        cl_raw = self.headers.get("Content-Length")
        if not cl_raw:
            return b""
        cl_stripped = cl_raw.strip()
        if cl_stripped.startswith("-"):
            self._send_json_error(
                400, "Invalid negative Content-Length header", "invalid_request_error"
            )
            return None
        if not (cl_stripped.isascii() and cl_stripped.isdigit()):
            self._send_json_error(
                400, "Invalid Content-Length header", "invalid_request_error"
            )
            return None
        cl = int(cl_stripped)
        if cl < 0:
            self._send_json_error(
                400, "Invalid negative Content-Length header", "invalid_request_error"
            )
            return None
        if cl > MAX_REQUEST_BODY_BYTES:
            self._send_json_error(
                413, "Request body exceeds proxy limit", "invalid_request_error"
            )
            return None
        if cl == 0:
            return b""
        data = self.rfile.read(cl)
        if len(data) != cl:
            self._send_json_error(
                400, "Truncated request body", "invalid_request_error"
            )
            return None
        return data

    def _handle_proxy_request(self) -> None:
        self.close_connection = True
        if not self._check_local_auth():
            self._send_json_error(
                401,
                "Missing or invalid Bearer API key",
                "authentication_error",
            )
            return

        body = self._read_request_body()
        if body is None:
            return

        forward_headers: List[Tuple[str, str]] = []
        for k, v in self.headers.items():
            kl = k.lower()
            if kl in HOP_BY_HOP_HEADERS or kl in (
                "host",
                "authorization",
                "content-length",
                "expect",
            ):
                continue
            forward_headers.append((k, v))

        is_health = self._is_health_path()
        code = _build_remote_forwarder_code(
            remote_port=self.server.remote_port,
            method=self.command,
            path=self.path,
            headers=forward_headers,
            body=body,
            remote_key_file=self.server.remote_key_file,
            send_auth=not is_health,
        )

        response_started = [False]
        use_chunked = [False]
        client_broken = [False]

        def on_meta(meta: Dict[str, Any]) -> None:
            if response_started[0] or client_broken[0]:
                return
            status = int(meta.get("status", 502) or 502)
            reason = str(meta.get("reason") or "")
            raw_headers = meta.get("headers") or []
            no_body_status = status in (204, 304) or (100 <= status < 200)
            is_head = self.command == "HEAD"
            has_body = (not is_head) and (not no_body_status)
            use_chunked[0] = has_body
            try:
                self.send_response(status, reason if reason else None)
                saw_content_type = False
                for item in raw_headers:
                    if not isinstance(item, (list, tuple)) or len(item) != 2:
                        continue
                    hk, hv = str(item[0]), str(item[1])
                    hkl = hk.lower()
                    if hkl in HOP_BY_HOP_HEADERS or hkl in ("server", "date"):
                        continue
                    if hkl == "content-length":
                        if is_head and not no_body_status:
                            self.send_header(hk, hv)
                        continue
                    if hkl == "content-type":
                        saw_content_type = True
                    self.send_header(hk, hv)
                if not saw_content_type and not no_body_status:
                    ctype = str(meta.get("content_type") or "")
                    if ctype:
                        self.send_header("Content-Type", ctype)
                    elif has_body:
                        self.send_header("Content-Type", "application/octet-stream")
                if has_body:
                    self.send_header("Transfer-Encoding", "chunked")
                    self.send_header("X-Accel-Buffering", "no")
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.flush()
                response_started[0] = True
            except Exception as exc:
                client_broken[0] = True
                raise _ClientDisconnected(
                    "Client disconnected while writing response headers"
                ) from exc

        def on_chunk(data: bytes) -> None:
            if not data or not response_started[0] or not use_chunked[0] or client_broken[0]:
                return
            try:
                header = f"{len(data):x}\r\n".encode("ascii")
                self.wfile.write(header)
                self.wfile.write(data)
                self.wfile.write(b"\r\n")
                self.wfile.flush()
            except Exception as exc:
                client_broken[0] = True
                raise _ClientDisconnected(
                    "Client disconnected while streaming response body"
                ) from exc

        def on_error(msg: str) -> None:
            _log(f"Remote stream error on {self.command} {self.path}: {msg}")

        meta_sent, err = self.server.pool.execute_forward(
            code=code,
            on_meta=on_meta,
            on_chunk=on_chunk,
            on_error=on_error,
            is_health_probe=is_health and self.command in ("GET", "HEAD"),
        )

        if not response_started[0] and not meta_sent:
            err_msg = err or "Colab kernel proxy failed to reach remote inference server"
            err_status, err_type = _classify_colab_error(err_msg)
            self._send_json_error(
                err_status,
                err_msg,
                err_type,
            )
            return

        if response_started[0] and use_chunked[0] and not client_broken[0] and err is None:
            try:
                self.wfile.write(b"0\r\n\r\n")
                self.wfile.flush()
            except Exception:
                pass

    def do_GET(self) -> None:
        self._handle_proxy_request()

    def do_POST(self) -> None:
        self._handle_proxy_request()

    def do_HEAD(self) -> None:
        self._handle_proxy_request()

    def do_OPTIONS(self) -> None:
        self._handle_proxy_request()

    def do_DELETE(self) -> None:
        self._handle_proxy_request()

    def do_PUT(self) -> None:
        self._handle_proxy_request()


def _parse_args(argv: Optional[List[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Authenticated loopback HTTP-to-Colab-Kernel streaming proxy."
    )
    parser.add_argument("--listen-host", default="127.0.0.1")
    parser.add_argument("--listen-port", type=int, required=True)
    parser.add_argument("--remote-port", type=int, required=True)
    parser.add_argument("--session", required=True)
    parser.add_argument("--config", default=None)
    parser.add_argument("--auth", choices=["oauth2", "adc"], default="oauth2")
    parser.add_argument("--local-key-file", required=True)
    parser.add_argument("--remote-key-file", default=DEFAULT_REMOTE_KEY_FILE)
    parser.add_argument("--max-kernels", type=int, default=2)
    parser.add_argument("--colab-bin", default=None)
    parser.add_argument("--idle-timeout", type=float, default=300.0)
    return parser.parse_args(argv)


def main(argv: Optional[List[str]] = None) -> int:
    args = _parse_args(argv)

    listen_host = args.listen_host.strip()
    if listen_host not in LOOPBACK_HOSTS:
        _log(
            f"Refusing to bind non-loopback address {listen_host!r}; "
            "only 127.0.0.1 / localhost / ::1 is allowed."
        )
        return 2
    if not (1 <= args.listen_port <= 65535) or not (1 <= args.remote_port <= 65535):
        _log("Invalid port number supplied.")
        return 2

    try:
        local_key = _load_key_file(args.local_key_file)
    except Exception as exc:
        _log(f"Failed loading local API key file: {exc}")
        return 1

    pool = _ColabKernelPool(
        session_name=args.session,
        config_path=args.config,
        auth_mode=args.auth,
        max_kernels=args.max_kernels,
        idle_timeout=args.idle_timeout,
        colab_bin=args.colab_bin,
    )

    try:
        httpd = _ProxyHTTPServer(
            (listen_host, args.listen_port),
            _ProxyRequestHandler,
            pool=pool,
            local_key=local_key,
            remote_port=args.remote_port,
            remote_key_file=args.remote_key_file,
        )
    except OSError as exc:
        _log(f"Failed binding http://{listen_host}:{args.listen_port}: {exc}")
        pool.close()
        return 1

    shutdown_once = threading.Event()

    def _request_shutdown(signum: int, _frame: Any) -> None:
        if shutdown_once.is_set():
            return
        shutdown_once.set()
        threading.Thread(target=httpd.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _request_shutdown)
    signal.signal(signal.SIGINT, _request_shutdown)

    _log(
        f"Listening on http://{listen_host}:{args.listen_port} -> "
        f"session {args.session!r} remote 127.0.0.1:{args.remote_port} "
        f"(max_kernels={pool.max_kernels}, mode={'sdk' if not pool._use_subprocess_fallback else 'subprocess'})"
    )

    try:
        httpd.serve_forever(poll_interval=0.25)
    except KeyboardInterrupt:
        pass
    finally:
        try:
            httpd.server_close()
        except Exception:
            pass
        pool.close()
        _log("Shutdown complete.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
