"""General-purpose headless browser worker for AI Personas (stdin JSON -> stdout JSON)."""

import base64
from html.parser import HTMLParser
import ipaddress
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.parse


USER_AGENT = (
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)

BOT_CHALLENGE_PATTERNS = (
    "verify you are human",
    "just a moment...",
    "attention required! | cloudflare",
    "checking your browser before accessing",
    "cf-turnstile",
    "g-recaptcha",
    "h-captcha",
    "please complete the security check",
    "are you a robot",
    "access denied | cloudflare",
)

MAX_TEXT_CHARS = 512_000
MAX_LINKS = 400
MAX_LINK_TEXT_CHARS = 140
MAX_LINK_HREF_CHARS = 300

LINK_EXTRACTOR_JS = """(root) => {
    if (!root) return [];
    const seen = new Set();
    const out = [];
    const candidates = root.matches && root.matches('a[href]')
        ? [root, ...root.querySelectorAll('a[href]')]
        : root.querySelectorAll('a[href]');
    for (const el of candidates) {
        const rawHref = (el.getAttribute('href') || '').trim();
        if (!rawHref || rawHref.startsWith('#') || rawHref.toLowerCase().startsWith('javascript:')) continue;
        const href = (el.href || '').trim();
        if (!href.startsWith('http://') && !href.startsWith('https://')) continue;
        if (el.offsetParent === null) continue;
        const label = (el.innerText || el.getAttribute('aria-label') || el.title || '').replace(/\\s+/g, ' ').trim();
        if (!label) continue;
        const cappedHref = href.slice(0, 300).replace(/%[0-9a-fA-F]?$/, '');
        if (!cappedHref || seen.has(cappedHref)) continue;
        seen.add(cappedHref);
        out.push({text: label.slice(0, 140), href: cappedHref});
        if (out.length >= 400) break;
    }
    return out;
}"""


class SelectorFailure(RuntimeError):
    """Raised when an explicit selector or wait_selector check fails."""


class BlockedUrlError(RuntimeError):
    """Raised when a URL or redirect is blocked by the SSRF/scheme guard."""


_CGNAT_NET = ipaddress.ip_network("100.64.0.0/10")
_BLOCKED_V4_NETS = (
    ipaddress.ip_network("0.0.0.0/8"),
    ipaddress.ip_network("192.0.0.0/24"),
    ipaddress.ip_network("192.0.2.0/24"),
    ipaddress.ip_network("198.18.0.0/15"),
    ipaddress.ip_network("198.51.100.0/24"),
    ipaddress.ip_network("203.0.113.0/24"),
    ipaddress.ip_network("240.0.0.0/4"),
)
_BLOCKED_V6_NETS = (
    ipaddress.ip_network("fc00::/7"),
    ipaddress.ip_network("fe80::/10"),
    ipaddress.ip_network("fec0::/10"),
    ipaddress.ip_network("ff00::/8"),
    ipaddress.ip_network("2001:db8::/32"),
    ipaddress.ip_network("100::/64"),
    ipaddress.ip_network("64:ff9b:1::/48"),
)


def is_blocked_ip(ip_obj):
    if isinstance(ip_obj, ipaddress.IPv6Address):
        if ip_obj.ipv4_mapped is not None:
            return True
        if ip_obj.sixtofour is not None and is_blocked_ip(ip_obj.sixtofour):
            return True
        if ip_obj.teredo is not None:
            return True
    if (
        ip_obj.is_private
        or ip_obj.is_loopback
        or ip_obj.is_link_local
        or ip_obj.is_multicast
        or ip_obj.is_reserved
        or ip_obj.is_unspecified
    ):
        return True
    if isinstance(ip_obj, ipaddress.IPv4Address):
        if ip_obj in _CGNAT_NET or ip_obj == ipaddress.IPv4Address("255.255.255.255"):
            return True
        return any(ip_obj in net for net in _BLOCKED_V4_NETS)
    return any(ip_obj in net for net in _BLOCKED_V6_NETS)


def check_url_allowed(raw_url):
    """Return (True, None) only for public http(s) URLs without userinfo."""
    try:
        parsed = urllib.parse.urlsplit(str(raw_url or "").strip())
    except Exception as exc:
        return False, f"Invalid URL: {exc}"
    scheme = (parsed.scheme or "").lower()
    if scheme not in ("http", "https"):
        return False, f"Blocked non-http(s) URL scheme: {scheme!r}"
    if parsed.username is not None or parsed.password is not None:
        return False, "Blocked URL containing userinfo credentials"
    host = (parsed.hostname or "").strip().rstrip(".")
    if not host:
        return False, "URL missing hostname"
    low_host = host.lower()
    if low_host in ("localhost", "metadata.google.internal", "metadata") or low_host.endswith(".localhost"):
        return False, f"Blocked private/local hostname: {host}"
    host_for_ip = host.split("%", 1)[0]
    try:
        ip_obj = ipaddress.ip_address(host_for_ip)
    except ValueError:
        ip_obj = None
    if ip_obj is not None:
        if is_blocked_ip(ip_obj):
            return False, f"Blocked non-public IP address: {host}"
        return True, None
    port = parsed.port or (443 if scheme == "https" else 80)
    try:
        infos = socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)
    except OSError as exc:
        return False, f"DNS resolution failed for {host}: {exc}"
    if not infos:
        return False, f"DNS returned no addresses for {host}"
    for info in infos:
        addr = info[4][0].split("%", 1)[0]
        try:
            resolved_ip = ipaddress.ip_address(addr)
        except ValueError:
            return False, f"Unparseable resolved address for {host}: {addr}"
        if is_blocked_ip(resolved_ip):
            return False, f"Blocked host {host} resolving to non-public IP {resolved_ip}"
    return True, None


CHROME_SANDBOX_ERROR_MARKERS = (
    "failed to move to new namespace",
    "operation not permitted",
    "zygote process exited prematurely",
    "no usable sandbox",
    "suid sandbox helper binary was found",
    "running as root without --no-sandbox",
)


def is_chrome_sandbox_error(text):
    sample = (text or "").lower()
    if not sample:
        return False
    if any(marker in sample for marker in CHROME_SANDBOX_ERROR_MARKERS):
        return True
    return "sandbox" in sample and (
        "eperm" in sample or "namespace" in sample or "unshare" in sample
    )


def with_sandbox_fallback_args(args):
    out = list(args)
    if "--no-sandbox" not in out:
        out.append("--no-sandbox")
    if "--disable-dev-shm-usage" not in out:
        out.append("--disable-dev-shm-usage")
    return out


def chrome_sandbox_args():
    if os.environ.get("PERSONAS_CHROME_NO_SANDBOX") == "1":
        return ["--no-sandbox"]
    return []


def find_system_browser():
    candidates = [
        os.environ.get("PERSONAS_BROWSER_PATH"),
        shutil.which("google-chrome"),
        shutil.which("google-chrome-stable"),
        shutil.which("chromium"),
        shutil.which("chromium-browser"),
        shutil.which("chrome"),
        shutil.which("msedge"),
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ]
    if os.name == "nt" or sys.platform.startswith("win"):
        pf = os.environ.get("PROGRAMFILES") or r"C:\Program Files"
        pf86 = os.environ.get("PROGRAMFILES(X86)") or r"C:\Program Files (x86)"
        local_app = os.environ.get("LOCALAPPDATA")
        win_rel_paths = (
            r"Google\Chrome\Application\chrome.exe",
            r"Chromium\Application\chrome.exe",
            r"Microsoft\Edge\Application\msedge.exe",
        )
        for base in (pf, pf86, local_app):
            if base:
                for rel in win_rel_paths:
                    candidates.append(os.path.join(base, rel))
    for path in candidates:
        if path and os.path.isfile(path) and (os.name == "nt" or os.access(path, os.X_OK)):
            return path
    return None


def clean_text(raw):
    if not raw:
        return ""
    lines = [re.sub(r"[ \t]+", " ", line).strip() for line in raw.splitlines()]
    out = []
    blank = False
    for line in lines:
        if not line:
            if not blank and out:
                out.append("")
            blank = True
        else:
            out.append(line)
            blank = False
    text = "\n".join(out).strip()
    if len(text) > MAX_TEXT_CHARS:
        text = text[:MAX_TEXT_CHARS]
    return text


def detect_bot_challenge(title, text, status):
    sample = f"{title or ''}\n{(text or '')[:4000]}".lower()
    if any(marker in sample for marker in BOT_CHALLENGE_PATTERNS):
        return True
    if status in (403, 429) and len((text or "").strip()) < 1500 and (
        "cloudflare" in sample or "captcha" in sample or "robot" in sample or "blocked" in sample
    ):
        return True
    return False


def browse_with_playwright(req, deadline=None):
    from playwright.sync_api import sync_playwright

    url = req["url"]
    wait_selector = req.get("wait_selector")
    wait_ms = max(0, min(30_000, int(req.get("wait_ms") if req.get("wait_ms") is not None else 1500)))
    actions = req.get("actions") or []
    extract_links = bool(req.get("extract_links", True))
    selector = req.get("selector")
    want_screenshot = bool(req.get("screenshot", False))
    full_page = bool(req.get("full_page", False))
    timeout_secs = max(5, min(180, int(req.get("timeout_seconds") or 45)))
    if deadline is None:
        deadline = time.monotonic() + timeout_secs

    def rem_ms(cap=None):
        rem = int((deadline - time.monotonic()) * 1000)
        if cap is not None:
            rem = min(rem, cap)
        return rem

    launch_args = ["--disable-dev-shm-usage", "--disable-gpu"] + chrome_sandbox_args()
    sandbox_fallback = False
    system_chrome = find_system_browser()

    with sync_playwright() as p:
        browser = None
        engine = "playwright-chromium"
        launch_errors = []

        def _launch_chromium(executable_path=None):
            nonlocal sandbox_fallback
            kwargs = {"headless": True, "args": list(launch_args)}
            if executable_path:
                kwargs["executable_path"] = executable_path
            try:
                return p.chromium.launch(**kwargs)
            except Exception as exc:
                if (
                    "--no-sandbox" not in launch_args
                    and is_chrome_sandbox_error(str(exc))
                    and rem_ms() >= 3000
                ):
                    fallback_kwargs = dict(kwargs)
                    fallback_kwargs["args"] = with_sandbox_fallback_args(launch_args)
                    launched = p.chromium.launch(**fallback_kwargs)
                    sandbox_fallback = True
                    return launched
                raise

        # Check whether the bundled Playwright Chromium executable exists before attempting
        # to launch it, avoiding guaranteed exception overhead when using system Chrome.
        bundled_exec = None
        try:
            bundled_exec = p.chromium.executable_path
        except Exception:
            bundled_exec = None

        if bundled_exec and os.path.exists(bundled_exec):
            try:
                browser = _launch_chromium()
            except Exception as exc:
                launch_errors.append(f"bundled: {exc}")

        if browser is None:
            if system_chrome:
                engine = f"playwright:{os.path.basename(system_chrome)}"
                try:
                    browser = _launch_chromium(executable_path=system_chrome)
                except Exception as exc:
                    launch_errors.append(f"system: {exc}")
            elif not launch_errors:
                launch_errors.append(
                    "Bundled Playwright Chromium is not installed and no system Chrome/Chromium was found"
                )

        if browser is None:
            raise RuntimeError("; ".join(launch_errors))

        try:
            context = browser.new_context(
                viewport={"width": 1440, "height": 900},
                user_agent=USER_AGENT,
                locale="en-US",
            )
            blocked_reason = []

            def _guard_route(route):
                ok, reason = check_url_allowed(route.request.url)
                if not ok:
                    if route.request.is_navigation_request() and not blocked_reason:
                        blocked_reason.append(reason)
                    route.abort("blockedbyclient")
                    return
                route.continue_()

            context.route("**/*", _guard_route)
            page = context.new_page()
            page.set_default_timeout(max(1000, rem_ms()))

            ok_url, reason = check_url_allowed(url)
            if not ok_url:
                raise BlockedUrlError(reason)

            goto_timeout = rem_ms()
            if goto_timeout <= 0:
                raise TimeoutError(f"Overall browse timeout ({timeout_secs}s) exceeded before navigation")
            try:
                response = page.goto(url, wait_until="domcontentloaded", timeout=max(1000, goto_timeout))
            except Exception as exc:
                if blocked_reason:
                    raise BlockedUrlError(blocked_reason[0]) from exc
                raise
            if blocked_reason:
                raise BlockedUrlError(blocked_reason[0])
            ok_final, final_reason = check_url_allowed(page.url)
            if not ok_final:
                raise BlockedUrlError(final_reason)
            http_status = response.status if response is not None else None
            content_type = response.headers.get("content-type") if response is not None else None

            if wait_selector:
                ws_timeout = rem_ms()
                try:
                    if ws_timeout <= 0:
                        raise TimeoutError(f"overall timeout ({timeout_secs}s) exceeded")
                    page.wait_for_selector(wait_selector, timeout=max(500, ws_timeout))
                except Exception as exc:
                    final_url = page.url
                    title = ""
                    try:
                        title = page.title() or ""
                    except Exception:
                        pass
                    sample_text = ""
                    try:
                        sample_text = page.evaluate(
                            "() => document.body ? document.body.innerText.slice(0, 4000) : ''"
                        ) or ""
                    except Exception:
                        pass
                    bot_challenge = detect_bot_challenge(title, sample_text, http_status)
                    res = {
                        "success": False,
                        "engine": engine,
                        "final_url": final_url,
                        "http_status": http_status,
                        "content_type": content_type,
                        "title": title,
                        "text": "",
                        "links": [],
                        "actions_executed": 0,
                        "action_error": None,
                        "bot_challenge_detected": bot_challenge,
                        "screenshot_base64": None,
                        "error": (
                            "Page presented an anti-bot or CAPTCHA challenge; automated browsing stopped honestly."
                            if bot_challenge
                            else f"wait_selector {wait_selector!r} failed: {exc}"
                        ),
                    }
                    if sandbox_fallback:
                        res["sandbox_fallback"] = True
                    return res

            if wait_ms > 0:
                avail = rem_ms() - 1000
                if avail > 0:
                    page.wait_for_timeout(min(wait_ms, avail))

            actions_executed = 0
            action_error = None
            for idx, act in enumerate(actions):
                step_timeout = rem_ms()
                if step_timeout <= 500:
                    action_error = (
                        f"Action #{idx + 1} ({act.get('kind')}): "
                        f"overall timeout ({timeout_secs}s) exceeded"
                    )
                    break
                try:
                    kind = act.get("kind")
                    if kind == "click":
                        page.locator(act["selector"]).first.click(timeout=step_timeout)
                    elif kind == "fill":
                        page.locator(act["selector"]).first.fill(act["text"], timeout=step_timeout)
                    elif kind == "press":
                        if act.get("selector"):
                            page.locator(act["selector"]).first.press(act["key"], timeout=step_timeout)
                        else:
                            page.keyboard.press(act["key"])
                    elif kind == "scroll":
                        page.mouse.wheel(0, int(act.get("delta_y", 800)))
                    elif kind == "wait":
                        ms = max(0, min(30_000, int(act.get("ms", 1000))))
                        actual_ms = min(ms, max(0, rem_ms() - 500))
                        if actual_ms > 0:
                            page.wait_for_timeout(actual_ms)
                    elif kind == "select_option":
                        page.locator(act["selector"]).first.select_option(act["value"], timeout=step_timeout)
                    elif kind == "goto":
                        ok_goto, goto_reason = check_url_allowed(act["url"])
                        if not ok_goto:
                            raise BlockedUrlError(goto_reason)
                        resp2 = page.goto(act["url"], wait_until="domcontentloaded", timeout=step_timeout)
                        if blocked_reason:
                            raise BlockedUrlError(blocked_reason[0])
                        ok_after, after_reason = check_url_allowed(page.url)
                        if not ok_after:
                            raise BlockedUrlError(after_reason)
                        if resp2 is not None:
                            http_status = resp2.status
                            content_type = resp2.headers.get("content-type")
                    else:
                        raise ValueError(f"Unknown browser action kind: {kind!r}")
                    actions_executed += 1
                    settle_ms = min(400, max(0, rem_ms() - 500))
                    if settle_ms > 0:
                        page.wait_for_timeout(settle_ms)
                except Exception as exc:
                    action_error = f"Action #{idx + 1} ({act.get('kind')}): {exc}"
                    break

            final_url = page.url
            title = ""
            try:
                title = page.title() or ""
            except Exception:
                pass

            extraction_error = None
            if selector:
                sel_timeout = rem_ms(cap=15_000)
                if sel_timeout <= 0:
                    extraction_error = (
                        f"selector {selector!r} timed out: overall timeout ({timeout_secs}s) exceeded"
                    )
                    raw_text = ""
                else:
                    try:
                        loc = page.locator(selector).first
                        raw_text = loc.inner_text(timeout=max(500, sel_timeout))
                    except Exception as exc:
                        extraction_error = f"selector {selector!r} failed: {exc}"
                        raw_text = ""
            else:
                try:
                    raw_text = page.evaluate("() => document.body ? document.body.innerText : ''")
                except Exception as exc:
                    extraction_error = f"Text extraction failed: {exc}"
                    raw_text = ""
            text = clean_text(raw_text)

            links = []
            if extract_links and not (selector and extraction_error):
                if selector:
                    link_timeout = max(500, rem_ms(cap=10_000))
                    try:
                        raw_links = page.locator(selector).first.evaluate(
                            LINK_EXTRACTOR_JS,
                            timeout=link_timeout,
                        )
                    except Exception:
                        try:
                            raw_links = page.evaluate(
                                f"() => ({LINK_EXTRACTOR_JS})(document.body)"
                            )
                        except Exception:
                            raw_links = []
                else:
                    try:
                        raw_links = page.evaluate(
                            f"() => ({LINK_EXTRACTOR_JS})(document.body)"
                        )
                    except Exception:
                        raw_links = []
                links = raw_links or []

            screenshot_b64 = None
            if want_screenshot:
                shot_timeout = max(2000, rem_ms(cap=15_000))
                try:
                    png = page.screenshot(full_page=full_page, type="png", timeout=shot_timeout)
                    screenshot_b64 = base64.b64encode(png).decode("ascii")
                except Exception as exc:
                    if extraction_error is None:
                        extraction_error = f"Screenshot failed: {exc}"

            challenge_text = text
            if not challenge_text:
                try:
                    challenge_text = page.evaluate(
                        "() => document.body ? document.body.innerText.slice(0, 4000) : ''"
                    ) or ""
                except Exception:
                    challenge_text = ""
            bot_challenge = detect_bot_challenge(title, challenge_text, http_status)
            error = (
                "Page presented an anti-bot or CAPTCHA challenge; automated browsing stopped honestly."
                if bot_challenge
                else (action_error or extraction_error)
            )
            if http_status is not None and http_status >= 400 and error is None:
                error = f"HTTP {http_status}"
            ok = (
                (http_status is None or http_status < 400)
                and action_error is None
                and extraction_error is None
                and not bot_challenge
            )
            res = {
                "success": ok,
                "engine": engine,
                "final_url": final_url,
                "http_status": http_status,
                "content_type": content_type,
                "title": title,
                "text": text,
                "links": links,
                "actions_executed": actions_executed,
                "action_error": action_error,
                "bot_challenge_detected": bot_challenge,
                "screenshot_base64": screenshot_b64,
                "error": error,
            }
            if sandbox_fallback:
                res["sandbox_fallback"] = True
            return res
        finally:
            browser.close()


class SimpleHtmlExtractor(HTMLParser):
    def __init__(self, base_url):
        super().__init__()
        self.base_url = base_url
        self.skip_depth = 0
        self.in_title = False
        self.title_parts = []
        self.text_parts = []
        self.in_a = False
        self.a_href = None
        self.a_parts = []
        self.links = []
        self.seen_links = set()

    def handle_starttag(self, tag, attrs):
        t = tag.lower()
        if t in ("script", "style", "noscript", "svg"):
            self.skip_depth += 1
            return
        if self.skip_depth:
            return
        if t == "title":
            self.in_title = True
        elif t in ("p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article"):
            self.text_parts.append("\n")
        elif t == "a":
            raw_href = (dict(attrs).get("href") or "").strip()
            if (
                raw_href
                and not raw_href.startswith("#")
                and not raw_href.lower().startswith("javascript:")
            ):
                self.in_a = True
                self.a_href = urllib.parse.urljoin(self.base_url, raw_href)
                self.a_parts = []

    def handle_endtag(self, tag):
        t = tag.lower()
        if t in ("script", "style", "noscript", "svg") and self.skip_depth:
            self.skip_depth -= 1
            return
        if t == "title":
            self.in_title = False
        elif t == "a" and self.in_a:
            href = (self.a_href or "").strip()
            label = re.sub(r"\s+", " ", "".join(self.a_parts)).strip()[:MAX_LINK_TEXT_CHARS]
            if label and (href.startswith("http://") or href.startswith("https://")):
                capped_href = re.sub(r"%[0-9a-fA-F]?$", "", href[:MAX_LINK_HREF_CHARS])
                if capped_href and capped_href not in self.seen_links and len(self.links) < MAX_LINKS:
                    self.seen_links.add(capped_href)
                    self.links.append({"text": label, "href": capped_href})
            self.in_a = False
            self.a_href = None
            self.a_parts = []

    def handle_data(self, data):
        if self.skip_depth:
            return
        if self.in_title:
            self.title_parts.append(data)
        else:
            self.text_parts.append(data)
            if self.in_a:
                self.a_parts.append(data)


def browse_with_chrome_cli(req, chrome_path, deadline=None):
    url = req["url"]
    ok_url, reason = check_url_allowed(url)
    if not ok_url:
        return {
            "success": False,
            "engine": os.path.basename(chrome_path),
            "error": reason,
            "text": "",
            "links": [],
            "bot_challenge_detected": False,
        }
    if req.get("actions"):
        return {
            "success": False,
            "engine": os.path.basename(chrome_path),
            "error": "Interactive browser actions require the Python `playwright` package (installable via command.local).",
            "text": "",
            "links": [],
        }
    timeout_s = max(5, min(180, int(req.get("timeout_seconds") or 45)))
    if deadline is None:
        deadline = time.monotonic() + timeout_s
    wait_ms = max(1000, min(30_000, int(req.get("wait_ms") if req.get("wait_ms") is not None else 2500)))

    sandbox_args = chrome_sandbox_args()
    sandbox_fallback = False

    def _build_chrome_cmd(extra_args, use_sandbox_fallback=False):
        args = [
            chrome_path,
            "--headless=new",
            "--disable-gpu",
            "--disable-dev-shm-usage",
            *sandbox_args,
        ]
        if use_sandbox_fallback:
            args = with_sandbox_fallback_args(args)
        args.extend(extra_args)
        return args

    dom_extra = [
        f"--virtual-time-budget={wait_ms}",
        "--window-size=1440,900",
        "--dump-dom",
        url,
    ]
    dom_timeout = max(3.0, deadline - time.monotonic())
    cmd = _build_chrome_cmd(dom_extra, use_sandbox_fallback=False)
    proc = subprocess.run(cmd, capture_output=True, text=True, errors="replace", timeout=dom_timeout)
    if (
        proc.returncode != 0
        and not (proc.stdout or "").strip()
        and "--no-sandbox" not in cmd
        and is_chrome_sandbox_error(proc.stderr)
    ):
        retry_timeout = deadline - time.monotonic()
        if retry_timeout >= 3.0:
            sandbox_fallback = True
            cmd = _build_chrome_cmd(dom_extra, use_sandbox_fallback=True)
            proc = subprocess.run(
                cmd,
                capture_output=True,
                text=True,
                errors="replace",
                timeout=retry_timeout,
            )
    dom = proc.stdout or ""
    parser = SimpleHtmlExtractor(url)
    parser.feed(dom)
    title = re.sub(r"\s+", " ", "".join(parser.title_parts)).strip()
    text = clean_text("".join(parser.text_parts))
    links = parser.links if req.get("extract_links", True) else []

    screenshot_b64 = None
    if req.get("screenshot"):
        shot_timeout = deadline - time.monotonic()
        if shot_timeout >= 2.0:
            with tempfile.NamedTemporaryFile(suffix=".png", delete=False) as tf:
                shot_path = tf.name
            try:
                shot_extra = [
                    "--window-size=1440,900",
                    f"--screenshot={shot_path}",
                    url,
                ]
                shot_cmd = _build_chrome_cmd(shot_extra, use_sandbox_fallback=sandbox_fallback)
                shot_proc = subprocess.run(
                    shot_cmd,
                    capture_output=True,
                    text=True,
                    errors="replace",
                    timeout=shot_timeout,
                )
                if (
                    shot_proc.returncode != 0
                    and not (os.path.isfile(shot_path) and os.path.getsize(shot_path) > 0)
                    and "--no-sandbox" not in shot_cmd
                    and is_chrome_sandbox_error(shot_proc.stderr)
                ):
                    retry_shot_timeout = deadline - time.monotonic()
                    if retry_shot_timeout >= 2.0:
                        sandbox_fallback = True
                        shot_cmd = _build_chrome_cmd(shot_extra, use_sandbox_fallback=True)
                        subprocess.run(
                            shot_cmd,
                            capture_output=True,
                            text=True,
                            errors="replace",
                            timeout=retry_shot_timeout,
                        )
                if os.path.isfile(shot_path) and os.path.getsize(shot_path) > 0:
                    with open(shot_path, "rb") as f:
                        screenshot_b64 = base64.b64encode(f.read()).decode("ascii")
            finally:
                try:
                    os.unlink(shot_path)
                except OSError:
                    pass

    bot_challenge = detect_bot_challenge(title, text, None)
    res = {
        "success": proc.returncode == 0 and bool(text) and not bot_challenge,
        "engine": f"chrome-cli:{os.path.basename(chrome_path)}",
        "final_url": url,
        "http_status": None,
        "content_type": "text/html",
        "title": title,
        "text": text,
        "links": links,
        "actions_executed": 0,
        "action_error": None,
        "bot_challenge_detected": bot_challenge,
        "screenshot_base64": screenshot_b64,
        "error": (
            "Page presented an anti-bot or CAPTCHA challenge; automated browsing stopped honestly."
            if bot_challenge
            else (None if proc.returncode == 0 else (proc.stderr.strip()[:400] or f"Chrome exited with code {proc.returncode}"))
        ),
    }
    if sandbox_fallback:
        res["sandbox_fallback"] = True
    return res


def main():
    try:
        req = json.loads(sys.stdin.read(2 * 1024 * 1024) or "{}")
    except Exception as exc:
        print(json.dumps({"success": False, "error": f"Invalid browse input: {exc}"}))
        return 1

    url = str(req.get("url") or "").strip()
    ok_url, url_reason = check_url_allowed(url)
    if not ok_url:
        print(json.dumps({
            "success": False,
            "engine": "guard",
            "error": url_reason,
            "text": "",
            "links": [],
            "bot_challenge_detected": False,
        }, ensure_ascii=False))
        return 0
    for act in req.get("actions") or []:
        if isinstance(act, dict) and act.get("kind") == "goto":
            ok_goto, goto_reason = check_url_allowed(act.get("url"))
            if not ok_goto:
                print(json.dumps({
                    "success": False,
                    "engine": "guard",
                    "error": goto_reason,
                    "text": "",
                    "links": [],
                    "bot_challenge_detected": False,
                }, ensure_ascii=False))
                return 0

    timeout_secs = max(5, min(180, int(req.get("timeout_seconds") or 45)))
    deadline = time.monotonic() + timeout_secs

    try:
        import playwright  # noqa: F401
        has_playwright = True
    except ImportError:
        has_playwright = False

    if has_playwright:
        try:
            res = browse_with_playwright(req, deadline=deadline)
            print(json.dumps(res, ensure_ascii=False))
            return 0
        except Exception as exc:
            chrome_path = find_system_browser()
            can_fallback = (
                chrome_path
                and not req.get("actions")
                and not isinstance(exc, (SelectorFailure, BlockedUrlError))
                and (deadline - time.monotonic()) >= 5.0
            )
            if can_fallback:
                try:
                    res = browse_with_chrome_cli(req, chrome_path, deadline=deadline)
                    res["playwright_note"] = str(exc)[:240]
                    print(json.dumps(res, ensure_ascii=False))
                    return 0
                except Exception:
                    pass
            print(json.dumps({
                "success": False,
                "engine": "playwright",
                "error": f"Browser navigation failed: {exc}",
                "text": "",
                "links": [],
                "bot_challenge_detected": False,
            }, ensure_ascii=False))
            return 0

    chrome_path = find_system_browser()
    if chrome_path:
        try:
            res = browse_with_chrome_cli(req, chrome_path, deadline=deadline)
            print(json.dumps(res, ensure_ascii=False))
            return 0
        except Exception as exc:
            print(json.dumps({
                "success": False,
                "engine": os.path.basename(chrome_path),
                "error": f"Headless Chrome failed: {exc}",
                "text": "",
                "links": [],
                "bot_challenge_detected": False,
            }, ensure_ascii=False))
            return 0

    print(json.dumps({
        "success": False,
        "engine": "none",
        "error": (
            "No headless browser (Playwright or Chrome/Chromium) is currently available on the host. "
            "You can install Playwright/Chromium or any browser tool autonomously via command.local."
        ),
        "text": "",
        "links": [],
        "bot_challenge_detected": False,
    }, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
