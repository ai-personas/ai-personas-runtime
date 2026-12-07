"""General-purpose web search worker for AI Personas (stdin JSON -> stdout JSON)."""

import html as html_mod
from html.parser import HTMLParser
import json
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request


USER_AGENT = (
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)

BOT_MARKERS = (
    "verify you are human",
    "unusual traffic",
    "captcha",
    "cf-turnstile",
    "attention required! | cloudflare",
    "are you a robot",
)

TOTAL_TIME_BUDGET_SECS = 32.0
DDGS_TIME_BUDGET_SECS = 22.0
PREFERRED_DDGS_BACKENDS = ["auto", "duckduckgo", "brave", "startpage", "yahoo", "mojeek"]
MAX_TITLE_CHARS = 200
MAX_SNIPPET_CHARS = 300
MAX_URL_CHARS = 360
MAX_RESPONSE_BYTES = 4 * 1024 * 1024


def is_bot_challenge_error(msg):
    low = str(msg or "").lower()
    if any(m in low for m in BOT_MARKERS):
        return True
    if any(
        m in low
        for m in (
            "ratelimit",
            "rate limit",
            "too many requests",
            "bot challenge",
            "bot-challenge",
            "anti-bot",
            "human verification",
            "cloudflare",
        )
    ):
        return True
    if re.search(r"\b429\b", low):
        return True
    if re.search(
        r"\b(?:http(?:\s+error)?|status(?:\s+code)?)\s*[:=]?\s*403\b|\b403\s+forbidden\b",
        low,
    ):
        return True
    return False


def cap_url(url, limit=MAX_URL_CHARS):
    if len(url) <= limit:
        return url
    parsed = urllib.parse.urlsplit(url)
    if not parsed.scheme or not parsed.netloc:
        return url[:limit]
    no_frag = urllib.parse.urlunsplit(
        (parsed.scheme, parsed.netloc, parsed.path, parsed.query, "")
    )
    if len(no_frag) <= limit:
        return no_frag
    base = urllib.parse.urlunsplit((parsed.scheme, parsed.netloc, parsed.path, "", ""))
    if parsed.query and len(base) <= limit:
        kept = []
        for part in parsed.query.split("&"):
            candidate = f"{base}?{'&'.join(kept + [part])}"
            if len(candidate) <= limit:
                kept.append(part)
            else:
                break
        if kept:
            return f"{base}?{'&'.join(kept)}"
        return base
    trimmed = base[:limit]
    if trimmed.endswith("%"):
        trimmed = trimmed[:-1]
    elif len(trimmed) >= 2 and trimmed[-2] == "%":
        trimmed = trimmed[:-2]
    return trimmed


def normalize_result(item):
    title = re.sub(r"\s+", " ", str(item.get("title") or "")).strip()
    url = str(item.get("href") or item.get("url") or item.get("link") or "").strip()
    snippet = re.sub(
        r"\s+",
        " ",
        str(item.get("body") or item.get("snippet") or item.get("description") or ""),
    ).strip()
    if not url or not (url.startswith("http://") or url.startswith("https://")):
        return None
    url = cap_url(url, MAX_URL_CHARS)
    if not url or not (url.startswith("http://") or url.startswith("https://")):
        return None
    return {
        "title": title[:MAX_TITLE_CHARS],
        "url": url,
        "snippet": snippet[:MAX_SNIPPET_CHARS],
    }


def resolve_ddgs_backends(pkg_name):
    if pkg_name != "ddgs":
        return ["auto"]
    available = None
    try:
        from ddgs.engines import ENGINES
        text_engines = ENGINES.get("text") if isinstance(ENGINES, dict) else None
        if isinstance(text_engines, dict) and text_engines:
            available = set(text_engines.keys())
    except Exception:
        available = None
    if available:
        filtered = [b for b in PREFERRED_DDGS_BACKENDS if b == "auto" or b in available]
        if filtered:
            return filtered
    return list(PREFERRED_DDGS_BACKENDS)


def search_ddgs(query, max_results, region, timelimit, deadline=None):
    ddgs_cls = None
    pkg_name = "ddgs"
    try:
        from ddgs import DDGS
        ddgs_cls = DDGS
    except ImportError:
        try:
            from duckduckgo_search import DDGS
            ddgs_cls = DDGS
            pkg_name = "duckduckgo_search"
        except ImportError:
            return None

    if deadline is None:
        deadline = time.monotonic() + DDGS_TIME_BUDGET_SECS

    backends = resolve_ddgs_backends(pkg_name)
    backend_errors = []
    bot_challenge_detected = False
    for backend in backends:
        remaining = deadline - time.monotonic()
        if remaining <= 1.0:
            backend_errors.append("time budget exhausted")
            break
        per_backend_timeout = max(2, min(8, int(remaining)))
        kwargs = {"max_results": max_results}
        if region:
            kwargs["region"] = region
        if timelimit:
            kwargs["timelimit"] = timelimit
        if pkg_name == "ddgs":
            kwargs["backend"] = backend
        try:
            try:
                client_cm = ddgs_cls(timeout=per_backend_timeout)
            except TypeError:
                client_cm = ddgs_cls()
            with client_cm as client:
                raw = list(client.text(query, **kwargs) or [])
        except TypeError:
            try:
                with ddgs_cls() as client:
                    raw = list(client.text(query, max_results=max_results) or [])
            except Exception as exc:
                backend_errors.append(f"{backend}: {exc}")
                if is_bot_challenge_error(exc):
                    bot_challenge_detected = True
                continue
        except Exception as exc:
            backend_errors.append(f"{backend}: {exc}")
            if is_bot_challenge_error(exc):
                bot_challenge_detected = True
            continue

        results = []
        seen = set()
        for item in raw:
            if not isinstance(item, dict):
                continue
            norm = normalize_result(item)
            if norm and norm["url"] not in seen:
                seen.add(norm["url"])
                results.append(norm)
                if len(results) >= max_results:
                    break
        if results:
            return {
                "success": True,
                "engine": f"{pkg_name}:{backend}",
                "results": results,
                "bot_challenge_detected": False,
            }
    return {
        "success": False,
        "engine": pkg_name,
        "results": [],
        "bot_challenge_detected": bot_challenge_detected,
        "error": "; ".join(backend_errors[:4]) or "No search results returned",
    }


def decode_ddg_href(href):
    href = html_mod.unescape(href)
    if href.startswith("//"):
        href = "https:" + href
    parsed = urllib.parse.urlsplit(href)
    if "duckduckgo.com" in parsed.netloc and parsed.path.startswith("/l/"):
        qs = urllib.parse.parse_qs(parsed.query)
        if "uddg" in qs and qs["uddg"]:
            return qs["uddg"][0]
    return href


class DdgLiteParser(HTMLParser):
    """Parse DuckDuckGo Lite HTML regardless of attribute order and align snippets cleanly."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.entries = []
        self._in_link = False
        self._link_href = None
        self._title_parts = []
        self._in_snippet = False
        self._snippet_tag = None
        self._snippet_depth = 0
        self._snippet_parts = []

    def _finish_link(self):
        if self._in_link and self._link_href:
            title = re.sub(r"\s+", " ", "".join(self._title_parts)).strip()
            self.entries.append({
                "href": self._link_href,
                "title": title,
                "snippet": "",
            })
        self._in_link = False
        self._link_href = None
        self._title_parts = []

    def handle_starttag(self, tag, attrs):
        t = tag.lower()
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        classes = attr_map.get("class", "").split()

        if t == "a" and "result-link" in classes:
            if self._in_link:
                self._finish_link()
            href = attr_map.get("href", "").strip()
            if href:
                self._in_link = True
                self._link_href = href
                self._title_parts = []
            return

        if self._in_link:
            if t in ("br", "p", "div"):
                self._title_parts.append(" ")
            return

        if self._in_snippet:
            if t == self._snippet_tag:
                self._snippet_depth += 1
            elif t in ("br", "p", "div"):
                self._snippet_parts.append(" ")
            return

        if "result-snippet" in classes:
            self._in_snippet = True
            self._snippet_tag = t
            self._snippet_depth = 1
            self._snippet_parts = []

    def handle_endtag(self, tag):
        t = tag.lower()
        if self._in_link and t == "a":
            self._finish_link()
            return

        if self._in_snippet and t == self._snippet_tag:
            self._snippet_depth -= 1
            if self._snippet_depth <= 0:
                snippet = re.sub(r"\s+", " ", "".join(self._snippet_parts)).strip()
                if self.entries and not self.entries[-1]["snippet"]:
                    self.entries[-1]["snippet"] = snippet
                self._in_snippet = False
                self._snippet_tag = None
                self._snippet_depth = 0
                self._snippet_parts = []

    def handle_data(self, data):
        if self._in_link:
            self._title_parts.append(data)
        elif self._in_snippet:
            self._snippet_parts.append(data)


def search_ddg_lite(query, max_results, region, timelimit, deadline=None):
    params = {"q": query}
    if region:
        params["kl"] = region
    if timelimit:
        params["df"] = timelimit
    data = urllib.parse.urlencode(params).encode("utf-8")
    req = urllib.request.Request(
        "https://lite.duckduckgo.com/lite/",
        data=data,
        headers={
            "User-Agent": USER_AGENT,
            "Accept": "text/html,application/xhtml+xml",
            "Accept-Language": "en-US,en;q=0.9",
            "Content-Type": "application/x-www-form-urlencoded",
        },
        method="POST",
    )
    timeout = 15.0
    if deadline is not None:
        rem = deadline - time.monotonic()
        if rem <= 1.0:
            return {
                "success": False,
                "engine": "duckduckgo_lite",
                "results": [],
                "bot_challenge_detected": False,
                "error": "DuckDuckGo Lite skipped: search time budget exhausted",
            }
        timeout = max(3.0, min(15.0, rem))

    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            status = getattr(resp, "status", 200)
            body = resp.read(MAX_RESPONSE_BYTES).decode("utf-8", errors="replace")
    except urllib.error.HTTPError as exc:
        status = getattr(exc, "code", None)
        try:
            err_body = exc.read(MAX_RESPONSE_BYTES).decode("utf-8", errors="replace")
        except Exception:
            err_body = ""
        err_lower = err_body.lower()
        bot_hit = status in (202, 403, 429) or any(m in err_lower for m in BOT_MARKERS)
        return {
            "success": False,
            "engine": "duckduckgo_lite",
            "results": [],
            "bot_challenge_detected": bot_hit,
            "error": (
                f"Search engine returned HTTP {status} or anti-bot challenge"
                if bot_hit
                else f"Search engine returned HTTP {status}"
            ),
        }

    lower = body.lower()
    if status in (202, 403, 429) or any(m in lower for m in BOT_MARKERS):
        return {
            "success": False,
            "engine": "duckduckgo_lite",
            "results": [],
            "bot_challenge_detected": True,
            "error": f"Search engine returned HTTP {status} or anti-bot challenge",
        }

    parser = DdgLiteParser()
    parser.feed(body)
    parser.close()

    results = []
    seen = set()
    for entry in parser.entries:
        url = decode_ddg_href(entry["href"])
        norm = normalize_result({
            "title": entry["title"],
            "url": url,
            "snippet": entry["snippet"],
        })
        if norm and norm["url"] not in seen:
            seen.add(norm["url"])
            results.append(norm)
            if len(results) >= max_results:
                break
    return {
        "success": len(results) > 0,
        "engine": "duckduckgo_lite",
        "results": results,
        "bot_challenge_detected": False,
        "error": None if results else "No search results parsed from DuckDuckGo Lite",
    }


def main():
    try:
        req = json.loads(sys.stdin.read(1024 * 1024) or "{}")
    except Exception as exc:
        print(json.dumps({"success": False, "error": f"Invalid search input: {exc}", "results": []}))
        return 1

    query = str(req.get("query") or "").strip()
    if not query:
        print(json.dumps({"success": False, "error": "Query must be non-empty", "results": []}))
        return 1

    max_results = max(1, min(30, int(req.get("max_results") or 10)))
    region = req.get("region")
    timelimit = req.get("timelimit")

    started = time.monotonic()
    total_deadline = started + TOTAL_TIME_BUDGET_SECS
    ddgs_deadline = started + DDGS_TIME_BUDGET_SECS

    errors = []
    bot_challenge = False
    last_engine = "none"
    try:
        res = search_ddgs(query, max_results, region, timelimit, deadline=ddgs_deadline)
        if res is not None:
            last_engine = res.get("engine") or last_engine
            if res.get("success") and res.get("results"):
                print(json.dumps(res, ensure_ascii=False))
                return 0
            if res.get("bot_challenge_detected"):
                bot_challenge = True
            if res.get("error"):
                errors.append(res["error"])
    except Exception as exc:
        if is_bot_challenge_error(exc):
            bot_challenge = True
        errors.append(f"ddgs: {type(exc).__name__}: {exc}")

    try:
        res = search_ddg_lite(query, max_results, region, timelimit, deadline=total_deadline)
        last_engine = res.get("engine") or last_engine
        if res.get("success") and res.get("results"):
            print(json.dumps(res, ensure_ascii=False))
            return 0
        if res.get("error"):
            errors.append(res["error"])
        if res.get("bot_challenge_detected"):
            bot_challenge = True
    except Exception as exc:
        if is_bot_challenge_error(exc):
            bot_challenge = True
        errors.append(f"duckduckgo_lite: {type(exc).__name__}: {exc}")

    if bot_challenge:
        print(json.dumps({
            "success": False,
            "engine": last_engine,
            "results": [],
            "bot_challenge_detected": True,
            "error": "; ".join(errors) or "Search engine returned an anti-bot or rate-limit challenge",
        }, ensure_ascii=False))
        return 0

    print(json.dumps({
        "success": False,
        "engine": "none",
        "results": [],
        "bot_challenge_detected": False,
        "error": (
            "; ".join(errors)
            + " (You can also install `ddgs` or another search CLI in the workspace via command.local.)"
        ),
    }, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
