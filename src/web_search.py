"""General-purpose web search worker for AI Personas (stdin JSON -> stdout JSON)."""

import html as html_mod
import json
import re
import sys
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


def normalize_result(item):
    title = str(item.get("title") or "").strip()
    url = str(item.get("href") or item.get("url") or item.get("link") or "").strip()
    snippet = str(item.get("body") or item.get("snippet") or item.get("description") or "").strip()
    if not url or not (url.startswith("http://") or url.startswith("https://")):
        return None
    return {
        "title": title[:300],
        "url": url,
        "snippet": snippet[:600],
    }


def search_ddgs(query, max_results, region, timelimit):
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

    backends = (
        ["auto", "google", "bing", "brave", "duckduckgo", "yahoo", "yandex"]
        if pkg_name == "ddgs"
        else ["auto"]
    )
    backend_errors = []
    for backend in backends:
        kwargs = {"max_results": max_results}
        if region:
            kwargs["region"] = region
        if timelimit:
            kwargs["timelimit"] = timelimit
        if pkg_name == "ddgs":
            kwargs["backend"] = backend
        try:
            with ddgs_cls() as client:
                raw = list(client.text(query, **kwargs) or [])
        except TypeError:
            try:
                with ddgs_cls() as client:
                    raw = list(client.text(query, max_results=max_results) or [])
            except Exception as exc:
                backend_errors.append(f"{backend}: {exc}")
                continue
        except Exception as exc:
            backend_errors.append(f"{backend}: {exc}")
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
        "bot_challenge_detected": False,
        "error": "; ".join(backend_errors[:4]) or "No search results returned",
    }


def strip_tags(raw):
    text = re.sub(r"<[^>]+>", " ", raw)
    return re.sub(r"\s+", " ", html_mod.unescape(text)).strip()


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


def search_ddg_lite(query, max_results, region, timelimit):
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
    with urllib.request.urlopen(req, timeout=20) as resp:
        status = getattr(resp, "status", 200)
        body = resp.read().decode("utf-8", errors="replace")

    lower = body.lower()
    if status in (202, 403, 429) or any(m in lower for m in BOT_MARKERS):
        return {
            "success": False,
            "engine": "duckduckgo_lite",
            "results": [],
            "bot_challenge_detected": True,
            "error": f"Search engine returned HTTP {status} or anti-bot challenge",
        }

    links = re.findall(
        r'<a[^>]*class=["\']result-link["\'][^>]*href=["\']([^"\']+)["\'][^>]*>(.*?)</a>',
        body,
        re.S | re.I,
    )
    snippets = re.findall(
        r'<td[^>]*class=["\']result-snippet["\'][^>]*>(.*?)</td>',
        body,
        re.S | re.I,
    )
    results = []
    seen = set()
    for idx, (href, raw_title) in enumerate(links):
        url = decode_ddg_href(href)
        title = strip_tags(raw_title)
        snippet = strip_tags(snippets[idx]) if idx < len(snippets) else ""
        norm = normalize_result({"title": title, "url": url, "snippet": snippet})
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
        req = json.loads(sys.stdin.read() or "{}")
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

    errors = []
    try:
        res = search_ddgs(query, max_results, region, timelimit)
        if res is not None:
            if res.get("success") and res.get("results"):
                print(json.dumps(res, ensure_ascii=False))
                return 0
            if res.get("error"):
                errors.append(res["error"])
    except Exception as exc:
        errors.append(f"ddgs: {type(exc).__name__}: {exc}")

    try:
        res = search_ddg_lite(query, max_results, region, timelimit)
        if res.get("success") and res.get("results"):
            print(json.dumps(res, ensure_ascii=False))
            return 0
        if res.get("error"):
            errors.append(res["error"])
        if res.get("bot_challenge_detected"):
            print(json.dumps({
                "success": False,
                "engine": res.get("engine"),
                "results": [],
                "bot_challenge_detected": True,
                "error": "; ".join(errors),
            }, ensure_ascii=False))
            return 0
    except Exception as exc:
        errors.append(f"duckduckgo_lite: {type(exc).__name__}: {exc}")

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
