"""General-purpose headless browser worker for AI Personas (stdin JSON -> stdout JSON)."""

import base64
import html as html_mod
from html.parser import HTMLParser
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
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


def find_system_browser():
    candidates = [
        os.environ.get("PERSONAS_BROWSER_PATH"),
        shutil.which("google-chrome"),
        shutil.which("google-chrome-stable"),
        shutil.which("chromium"),
        shutil.which("chromium-browser"),
        shutil.which("chrome"),
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ]
    for path in candidates:
        if path and os.path.isfile(path) and os.access(path, os.X_OK):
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


def browse_with_playwright(req):
    from playwright.sync_api import sync_playwright

    url = req["url"]
    wait_selector = req.get("wait_selector")
    wait_ms = max(0, min(30_000, int(req.get("wait_ms") if req.get("wait_ms") is not None else 1500)))
    actions = req.get("actions") or []
    extract_links = bool(req.get("extract_links", True))
    selector = req.get("selector")
    want_screenshot = bool(req.get("screenshot", False))
    full_page = bool(req.get("full_page", False))
    timeout_ms = max(5_000, min(180_000, int((req.get("timeout_seconds") or 45) * 1000)))

    launch_args = ["--no-sandbox", "--disable-dev-shm-usage", "--disable-gpu"]
    system_chrome = find_system_browser()

    with sync_playwright() as p:
        browser = None
        engine = "playwright-chromium"
        launch_errors = []
        # Prefer Playwright bundled browser if installed, otherwise use system Chrome/Chromium.
        try:
            browser = p.chromium.launch(headless=True, args=launch_args)
        except Exception as exc:
            launch_errors.append(f"bundled: {exc}")
            if system_chrome:
                engine = f"playwright:{os.path.basename(system_chrome)}"
                browser = p.chromium.launch(
                    executable_path=system_chrome,
                    headless=True,
                    args=launch_args,
                )
            else:
                raise RuntimeError("; ".join(launch_errors))

        try:
            context = browser.new_context(
                viewport={"width": 1440, "height": 900},
                user_agent=USER_AGENT,
                locale="en-US",
            )
            page = context.new_page()
            page.set_default_timeout(timeout_ms)

            response = page.goto(url, wait_until="domcontentloaded", timeout=timeout_ms)
            http_status = response.status if response is not None else None
            content_type = response.headers.get("content-type") if response is not None else None

            if wait_selector:
                page.wait_for_selector(wait_selector, timeout=timeout_ms)
            if wait_ms > 0:
                page.wait_for_timeout(wait_ms)

            actions_executed = 0
            action_error = None
            for idx, act in enumerate(actions):
                try:
                    kind = act.get("kind")
                    if kind == "click":
                        page.locator(act["selector"]).first.click(timeout=timeout_ms)
                    elif kind == "fill":
                        page.locator(act["selector"]).first.fill(act["text"], timeout=timeout_ms)
                    elif kind == "press":
                        if act.get("selector"):
                            page.locator(act["selector"]).first.press(act["key"], timeout=timeout_ms)
                        else:
                            page.keyboard.press(act["key"])
                    elif kind == "scroll":
                        page.mouse.wheel(0, int(act.get("delta_y", 800)))
                    elif kind == "wait":
                        ms = max(0, min(30_000, int(act.get("ms", 1000))))
                        page.wait_for_timeout(ms)
                    elif kind == "select_option":
                        page.locator(act["selector"]).first.select_option(act["value"], timeout=timeout_ms)
                    elif kind == "goto":
                        resp2 = page.goto(act["url"], wait_until="domcontentloaded", timeout=timeout_ms)
                        if resp2 is not None:
                            http_status = resp2.status
                            content_type = resp2.headers.get("content-type")
                    else:
                        raise ValueError(f"Unknown browser action kind: {kind!r}")
                    actions_executed += 1
                    page.wait_for_timeout(400)
                except Exception as exc:
                    action_error = f"Action #{idx + 1} ({act.get('kind')}): {exc}"
                    break

            final_url = page.url
            title = ""
            try:
                title = page.title() or ""
            except Exception:
                pass

            if selector:
                loc = page.locator(selector).first
                raw_text = loc.inner_text(timeout=min(timeout_ms, 15_000))
            else:
                raw_text = page.evaluate("() => document.body ? document.body.innerText : ''")
            text = clean_text(raw_text)

            links = []
            if extract_links:
                root_sel = selector or "body"
                raw_links = page.evaluate(
                    """(rootSel) => {
                        const root = document.querySelector(rootSel) || document.body;
                        if (!root) return [];
                        const seen = new Set();
                        const out = [];
                        for (const a of root.querySelectorAll('a[href]')) {
                            const href = a.href || '';
                            if (!href.startsWith('http://') && !href.startsWith('https://')) continue;
                            if (seen.has(href)) continue;
                            seen.add(href);
                            const label = (a.innerText || a.getAttribute('aria-label') || a.title || '').replace(/\\s+/g, ' ').trim();
                            out.push({text: label.slice(0, 220), href});
                            if (out.length >= 400) break;
                        }
                        return out;
                    }""",
                    root_sel,
                )
                links = raw_links or []

            screenshot_b64 = None
            if want_screenshot:
                png = page.screenshot(full_page=full_page, type="png")
                screenshot_b64 = base64.b64encode(png).decode("ascii")

            bot_challenge = detect_bot_challenge(title, text, http_status)
            ok = (http_status is None or http_status < 400) and action_error is None and not bot_challenge
            return {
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
                "error": (
                    "Page presented an anti-bot or CAPTCHA challenge; automated browsing stopped honestly."
                    if bot_challenge
                    else action_error
                ),
            }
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
            href = dict(attrs).get("href")
            if href:
                self.in_a = True
                self.a_href = urllib.parse.urljoin(self.base_url, href)
                self.a_parts = []

    def handle_endtag(self, tag):
        t = tag.lower()
        if t in ("script", "style", "noscript", "svg") and self.skip_depth:
            self.skip_depth -= 1
            return
        if t == "title":
            self.in_title = False
        elif t == "a" and self.in_a:
            href = self.a_href or ""
            label = re.sub(r"\s+", " ", "".join(self.a_parts)).strip()[:220]
            if (href.startswith("http://") or href.startswith("https://")) and href not in self.seen_links:
                if len(self.links) < MAX_LINKS:
                    self.seen_links.add(href)
                    self.links.append({"text": label, "href": href})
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


def browse_with_chrome_cli(req, chrome_path):
    url = req["url"]
    if req.get("actions"):
        return {
            "success": False,
            "engine": os.path.basename(chrome_path),
            "error": "Interactive browser actions require the Python `playwright` package (installable via command.local).",
            "text": "",
            "links": [],
        }
    timeout_s = max(5, min(180, int(req.get("timeout_seconds") or 45)))
    wait_ms = max(1000, min(30_000, int(req.get("wait_ms") if req.get("wait_ms") is not None else 2500)))

    cmd = [
        chrome_path,
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--disable-dev-shm-usage",
        f"--virtual-time-budget={wait_ms}",
        "--window-size=1440,900",
        "--dump-dom",
        url,
    ]
    proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout_s)
    dom = proc.stdout or ""
    parser = SimpleHtmlExtractor(url)
    parser.feed(dom)
    title = re.sub(r"\s+", " ", "".join(parser.title_parts)).strip()
    text = clean_text("".join(parser.text_parts))
    links = parser.links if req.get("extract_links", True) else []

    screenshot_b64 = None
    if req.get("screenshot"):
        with tempfile.NamedTemporaryFile(suffix=".png", delete=False) as tf:
            shot_path = tf.name
        try:
            subprocess.run(
                [
                    chrome_path,
                    "--headless=new",
                    "--disable-gpu",
                    "--no-sandbox",
                    "--disable-dev-shm-usage",
                    "--window-size=1440,900",
                    f"--screenshot={shot_path}",
                    url,
                ],
                capture_output=True,
                timeout=timeout_s,
            )
            if os.path.isfile(shot_path) and os.path.getsize(shot_path) > 0:
                with open(shot_path, "rb") as f:
                    screenshot_b64 = base64.b64encode(f.read()).decode("ascii")
        finally:
            try:
                os.unlink(shot_path)
            except OSError:
                pass

    bot_challenge = detect_bot_challenge(title, text, 200 if proc.returncode == 0 else None)
    return {
        "success": proc.returncode == 0 and bool(text) and not bot_challenge,
        "engine": f"chrome-cli:{os.path.basename(chrome_path)}",
        "final_url": url,
        "http_status": 200 if proc.returncode == 0 and dom else None,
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


def main():
    try:
        req = json.loads(sys.stdin.read() or "{}")
    except Exception as exc:
        print(json.dumps({"success": False, "error": f"Invalid browse input: {exc}"}))
        return 1

    url = str(req.get("url") or "").strip()
    if not (url.startswith("http://") or url.startswith("https://")):
        print(json.dumps({"success": False, "error": "An http:// or https:// URL is required"}))
        return 1

    try:
        import playwright  # noqa: F401
        has_playwright = True
    except ImportError:
        has_playwright = False

    if has_playwright:
        try:
            res = browse_with_playwright(req)
            print(json.dumps(res, ensure_ascii=False))
            return 0
        except Exception as exc:
            chrome_path = find_system_browser()
            if chrome_path and not req.get("actions"):
                try:
                    res = browse_with_chrome_cli(req, chrome_path)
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
            res = browse_with_chrome_cli(req, chrome_path)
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
