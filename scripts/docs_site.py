#!/usr/bin/env python3
"""Build and check the knacksack documentation site.

Usage:
    python3 -I scripts/docs_site.py build     stage the pages, run mdBook, check the result
    python3 -I scripts/docs_site.py stage     stage the pages and check the sources only
    python3 -I scripts/docs_site.py check     check an existing build

The check also loads every page in a headless Chrome or Chromium at phone, tablet and desktop
widths to check header position and sideways scrolling. Set CHROME to a browser
binary to choose one. Set DOCS_REQUIRE_BROWSER=1 (CI does) to fail when none is found;
otherwise the browser step is skipped with a note.

Only the Python standard library is used. The site is built with a pinned mdBook
that is downloaded and checksum-verified on first use (or taken from PATH when
its version matches). Nothing here touches the ks binary or Cargo.lock.
"""

import base64
import hashlib
import html
import html.parser
import http.server
import io
import json
import math
import os
import platform
import re
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import tomllib
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import quote, unquote, urljoin, urlsplit

REPO = Path(__file__).resolve().parent.parent
DOCS = REPO / "docs"
SITE = REPO / "site"
TARGET = REPO / "target"
STAGE = TARGET / "docs-stage"
BUILD = TARGET / "docs-site"
TOOLS = TARGET / "docs-tools"
SITE_ORIGIN = "https://knacksack.doyled-it.com"
BOOK_URL = SITE_ORIGIN + "/docs/"
DOCS_INDEX = SITE_ORIGIN + "/llms.txt"

MDBOOK_VERSION = "0.5.4"
MDBOOK_SHA256 = {
    "aarch64-apple-darwin": "03e8a6d8b13a2971e0b3280affd03b388373c1485e26f73407c3a76b0b1838df",
    "x86_64-unknown-linux-gnu": "3f28de05dafca9d0f2eab99c662116b0e37b89b1d96a08f8f430b9eeae958cd7",
}

DIATAXIS_TYPES = ("tutorial", "how-to", "reference", "explanation", "landing")
FINGERPRINT = re.compile(r"-[0-9a-f]{8}(?:\.min)?\.[^.]+$")
FINGERPRINT_SUFFIXES = {
    ".css", ".js", ".avif", ".bmp", ".gif", ".ico", ".jpeg", ".jpg", ".png", ".svg",
    ".webp", ".eot", ".otf", ".ttf", ".woff", ".woff2",
}
ROOT_ICON_ALIASES = ("/favicon.ico", "/apple-touch-icon.png")
SITE_ORIGIN = "https://knacksack.doyled-it.com"
HTML_ASSET_URL = re.compile(r"""(?P<prefix>\b(?:href|src)\s*=\s*)(?P<quote>["'])(?P<url>[^"']+)(?P=quote)""")
SOCIAL_ASSET_URL = re.compile(
    r"""(?P<prefix><meta\s+property=["']og:image["']\s+content=)(?P<quote>["'])(?P<url>[^"']+)(?P=quote)"""
)
CSS_ASSET_URL = re.compile(
    r"""(?P<prefix>\burl\(\s*|@import\s+)(?P<quote>["'])?"""
    r"""(?P<url>(?(quote)(?:\\.|(?!(?P=quote))[^\\])+|[^"')\s]+))(?(quote)(?P=quote))""",
    re.IGNORECASE,
)
TABLE_HTML = re.compile(r"(<table\b[^>]*>)(.*?)(</table>)", re.DOTALL)
TABLE_CODE_HTML = re.compile(r"<pre\b[^>]*>.*?</pre>|(<code\b[^>]*>)([^<]*)(</code>)", re.DOTALL)
TABLE_CODE_TOKEN_LIMIT = 40
NARROW_TABLE_CODE_TOKEN_LIMIT = 28

# Colour pairs (foreground token, background token, minimum ratio) checked in every theme.
CONTRAST_PAIRS = [
    ("--fg", "--bg", 4.5),
    ("--fg-muted", "--bg", 4.5),
    ("--links", "--bg", 4.5),
    ("--fg", "--quote-bg", 4.5),
    ("--links", "--quote-bg", 4.5),
    ("--sidebar-fg", "--sidebar-bg", 4.5),
    ("--sidebar-active", "--sidebar-bg", 4.5),
    ("--sidebar-active", "--selection-bg", 4.5),
    ("--inline-code-color", "--inline-code-bg", 4.5),
    ("--header-fg", "--header-bg", 4.5),
    ("--button-fg", "--action", 4.5),
    ("--selection-fg", "--selection-bg", 4.5),
    ("--fg", "--search-mark-bg", 4.5),
    ("--links", "--search-mark-bg", 4.5),
    ("--links", "--searchresults-li-bg", 4.5),
    ("--searchbar-fg", "--searchbar-bg", 4.5),
    ("--action", "--searchbar-bg", 3.0),
    ("--searchbar-border-color", "--searchbar-bg", 3.0),
    ("--searchbar-border-color", "--header-bg", 3.0),
    ("--searchresults-header-fg", "--bg", 4.5),
    ("--fg", "--theme-popup-bg", 4.5),
    ("--icons", "--theme-popup-bg", 4.5),
    ("--fg", "--theme-hover", 4.5),
    ("--focus", "--theme-hover", 3.0),
    ("--focus", "--theme-popup-bg", 3.0),
    ("--theme-popup-border", "--theme-popup-bg", 3.0),
    ("--focus", "--sidebar-bg", 3.0),
    ("--focus", "--header-bg", 3.0),
    ("--focus", "--selection-bg", 3.0),
    ("--code-fg", "--code-bg", 4.5),
    ("--code-muted", "--code-bg", 4.5),
    ("--code-keyword", "--code-bg", 4.5),
    ("--code-string", "--code-bg", 4.5),
    ("--code-number", "--code-bg", 4.5),
    ("--code-focus", "--code-bg", 3.0),
    ("--blockquote-warning-color", "--bg", 4.5),
    ("--blockquote-caution-color", "--bg", 4.5),
    ("--blockquote-note-color", "--bg", 4.5),
    ("--blockquote-tip-color", "--bg", 4.5),
    ("--blockquote-important-color", "--bg", 4.5),
    ("--sidebar-non-existant", "--sidebar-bg", 4.5),
    ("--fg", "--table-header-bg", 4.5),
    ("--links", "--table-header-bg", 4.5),
    ("--fg-muted", "--table-header-bg", 4.5),
    ("--fg", "--table-alternate-bg", 4.5),
    ("--links", "--table-alternate-bg", 4.5),
    ("--fg-muted", "--table-alternate-bg", 4.5),
    ("--focus", "--bg", 3.0),
    ("--border", "--bg", 3.0),
    ("--border", "--quote-bg", 3.0),
]
THEMES = ["light", "coal"]


class DocsError(Exception):
    """A problem that stops the build."""


# ---------------------------------------------------------------- layout

LAYOUT_WIDTHS = (320, 390, 820, 1080, 1440, 1920)
NOT_BOOK_PAGES = {"print.html", "toc.html", "404.html"}
BROWSER_NAMES = ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "chrome")
MAC_CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"

LAYOUT_HARNESS = r"""<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>layout</title></head><body><script>
const widths = %(widths)s, pages = %(pages)s, out = [];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function checkCodeBreaks(d, w, page) {
  const measure = d.createElement('canvas').getContext('2d');
  const range = d.createRange();
  for (const code of d.querySelectorAll('#main code:not(pre code)')) {
    const walker = d.createTreeWalker(code, d.defaultView.NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      range.selectNodeContents(node);
      if (range.getClientRects().length < 2) continue;
      for (const boundary of node.data.matchAll(/(?:-|[\p{L}\p{N}])(?=([\p{L}\p{N}-]))/gu)) {
        range.setStart(node, boundary.index);
        range.setEnd(node, boundary.index + boundary[0].length + boundary[1].length);
        const rects = [...range.getClientRects()];
        if (rects.some(rect => rect.top !== rects[0].top)) {
          const cell = code.closest('td, th');
          // Test short table tokens at any cell size. An emergency break is
          // valid only when an eligible token cannot fit on a line by itself.
          const emergency = node.parentElement.matches('.table-code-break, .table-code-narrow-break')
            && d.defaultView.getComputedStyle(node.parentElement).overflowWrap === 'anywhere';
          if (!cell || emergency) {
            const container = cell || code.closest('p, li, dt, dd, h1, h2, h3, h4, h5, h6') || d.getElementById('main');
            const box = d.defaultView.getComputedStyle(container);
            const style = d.defaultView.getComputedStyle(code);
            const available = container.clientWidth - parseFloat(box.paddingLeft)
              - parseFloat(box.paddingRight) - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
            measure.font = style.fontWeight + ' ' + style.fontSize + ' ' + style.fontFamily;
            if (measure.measureText(node.data.trim()).width > available) continue;
          }
          out.push({w, page, what: 'inline code breaks inside a word in ' + JSON.stringify(code.textContent)});
          return;
        }
      }
    }
  }
}

function checkTableWidths(d, w, page) {
  d.querySelectorAll('#main .table-wrapper').forEach((el, i) => {
    if (el.scrollWidth > el.clientWidth + 1) out.push({w, page, what: 'table ' + (i + 1), scroll: el.scrollWidth, client: el.clientWidth});
  });
}

async function run() {
  for (const w of widths) {
    for (const page of pages) {
      const f = document.createElement('iframe');
      f.style.cssText = 'position:fixed;left:0;top:0;border:0;visibility:hidden;height:800px;width:' + w + 'px';
      const testTheme = w === 320 && page === 'docs/index.html';
      f.src = '/' + page;
      const loaded = new Promise((r) => { f.onload = r; });
      document.body.appendChild(f);
      await loaded;
      if (testTheme) {
        // Seed storage in the frame that will read it on the next navigation.
        f.contentWindow.localStorage.setItem('mdbook-theme', 'navy');
        await new Promise((r) => {
          f.onload = r;
          f.contentWindow.location.reload();
        });
      }
      await sleep(300);
      const d = f.contentDocument;
      checkTableWidths(d, w, page);
      const root = d.documentElement;
      if (testTheme) {
        const autoTheme = f.contentWindow.matchMedia('(prefers-color-scheme: dark)').matches ? 'coal' : 'light';
        const themeStorage = f.contentWindow.localStorage;
        if (themeStorage.getItem('mdbook-theme') !== null || !root.classList.contains(autoTheme) || root.classList.contains('navy')) {
          out.push({w, page, what: 'saved navy theme did not fall back to Auto'});
        }
        themeStorage.removeItem('mdbook-theme');
      }
      if ([390, 820, 1080, 1440].includes(w)) checkCodeBreaks(d, w, page);
      if (root.scrollWidth > root.clientWidth + 1) out.push({w, page, what: 'page', scroll: root.scrollWidth, client: root.clientWidth});
      const header = d.querySelector('.site-header');
      const sidebar = d.getElementById('mdbook-sidebar-toggle-anchor');
      if (page === 'docs/commands.html' && [1080, 1440, 1920].includes(w)) {
        const showSidebar = w !== 1080;
        if (sidebar.checked !== showSidebar) sidebar.click();
        await sleep(350);
        const prose = d.querySelector('.article-body > p')?.getBoundingClientRect();
        const code = d.querySelector('.article-body .code-frame pre')?.getBoundingClientRect();
        const rail = d.querySelector('.page-contents')?.getBoundingClientRect();
        if (!prose || !code || Math.abs(prose.right - code.right) > 2) {
          out.push({w, page, what: 'prose and code right edges differ by more than 2px'});
        }
        if (!code || !rail || rail.left < code.right || rail.left - code.right > 28) {
          out.push({w, page, what: 'desktop contents rail is not beside the reading column'});
        }
      }
      const brand = header?.querySelector('.site-brand');
      if (brand && brand.scrollWidth > brand.clientWidth + 1) {
        out.push({w, page, what: 'wordmark', scroll: brand.scrollWidth, client: brand.clientWidth});
      }
      if (brand && testTheme) {
        // Exercise a wider fallback even on hosts where the bundled font fits.
        brand.style.fontFamily = 'monospace';
        brand.style.fontSize = '2rem';
        if (brand.scrollWidth > brand.clientWidth + 1) {
          out.push({w, page, what: 'wordmark with a wider fallback font',
            scroll: brand.scrollWidth, client: brand.clientWidth});
        }
        brand.style.removeProperty('font-family');
        brand.style.removeProperty('font-size');
      }
      if (header && sidebar) {
        const initiallyVisible = sidebar.checked;
        for (const visible of [!initiallyVisible, initiallyVisible]) {
          if (sidebar.checked !== visible) sidebar.click();
          const top = header.getBoundingClientRect().top;
          if (top !== 0) out.push({w, page, top, what: 'header with sidebar ' + (visible ? 'visible' : 'hidden')});
          if (w === 1080 && visible) {
            await sleep(350);
            checkTableWidths(d, w, page + ' with the sidebar open');
            checkCodeBreaks(d, w, page + ' with the sidebar open');
          }
        }
      }
      if (w === 1440 && page === 'docs/commands.html') {
        f.contentWindow.location.hash = 'ks-completions';
        await sleep(300);
        const headerBottom = header?.getBoundingClientRect().bottom ?? 0;
        const rail = d.querySelector('.page-contents')?.getBoundingClientRect();
        if (!rail || rail.top < headerBottom || rail.bottom > f.clientHeight || rail.height === 0) {
          out.push({w, page, what: 'contents rail does not fit below the header at ks completions'});
        }
      }
      f.remove();
    }
  }
}
run().then(() => {
  const pre = document.createElement('pre');
  pre.id = 'result';
  pre.textContent = JSON.stringify(out);
  document.body.appendChild(pre);
});
</script></body></html>
"""


def find_browser(env=None):
    """A Chrome or Chromium binary: $CHROME, then the usual names, then the macOS app."""
    env = os.environ if env is None else env
    chosen = env.get("CHROME")
    if chosen:
        return chosen if shutil.which(chosen) or Path(chosen).is_file() else None
    for name in BROWSER_NAMES:
        found = shutil.which(name)
        if found:
            return found
    return MAC_CHROME if Path(MAC_CHROME).is_file() else None


def css_table_problems(css):
    """Static guard for the table rules, for runs where no browser is available."""
    problems = []
    table_code = re.search(r"#main table code:not\(pre code\)[^{]*\{([^}]*)\}", css)
    if not table_code or not re.search(r"white-space:\s*nowrap\b", table_code[1]):
        problems.append("knack.css: table code must set `white-space: nowrap` to keep short tokens together")
    long_token = re.search(r"#main table \.table-code-break[^\{]*\{([^}]*)\}", css)
    if not long_token or not re.search(r"overflow-wrap:\s*anywhere\b", long_token[1]):
        problems.append("knack.css: marked long table tokens must set `overflow-wrap: anywhere`")
    narrow = re.search(r"@container table-frame \(max-width: 600px\)\s*\{(.*)", css, re.DOTALL)
    if not narrow or not re.search(r"\.content tr\s*,?[^{]*\{[^}]*", narrow[1]) or "display: block" not in narrow[1]:
        problems.append("knack.css: the narrow table rules must stack table rows with `display: block`")
    return problems


def _run_browser(browser, url, profile):
    command = [
        browser,
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--no-first-run",
        f"--user-data-dir={profile}",
        "--virtual-time-budget=120000",
        "--dump-dom",
        url,
    ]
    result = subprocess.run(command, capture_output=True, text=True, timeout=240, check=False)
    # Chrome can crash while shutting down after it has printed the page (seen on macOS),
    # so a missing result, not the exit status, is the failure.
    if not result.stdout.strip():
        raise DocsError(f"the browser printed nothing (exit {result.returncode}): {result.stderr.strip()[:300]}")
    return result.stdout


def _check_browser_controls(browser, url, profile, screenshots=None):
    """Exercise real pointer and keyboard input through Chrome's DevTools pipe."""
    # Chrome uses descriptors 3 and 4 for null-delimited JSON. Map both to
    # the child end of a full-duplex socket before replacing the helper with Chrome.
    launch = """import os, sys
fd = int(sys.argv[1])
os.dup2(fd, 3)
os.dup2(fd, 4)
if fd not in (3, 4):
    os.close(fd)
os.execvp(sys.argv[2], sys.argv[2:])
"""
    parent, child = socket.socketpair()
    with parent, child, subprocess.Popen(
        [
            sys.executable, "-I", "-c", launch, str(child.fileno()), browser,
            "--headless=new", "--disable-gpu", "--no-sandbox", "--no-first-run",
            f"--user-data-dir={profile}", "--remote-debugging-pipe",
        ],
        pass_fds=(child.fileno(),),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    ) as process:
        child.close()
        parent.settimeout(15)
        pending = b""
        request_id = 0
        session = None

        def call(method, **params):
            nonlocal pending, request_id
            request_id += 1
            request = {"id": request_id, "method": method, "params": params}
            if session:
                request["sessionId"] = session
            parent.sendall(json.dumps(request).encode() + b"\0")
            while True:
                while b"\0" not in pending:
                    chunk = parent.recv(65536)
                    if not chunk:
                        raise DocsError(f"the browser closed its DevTools pipe during {method}")
                    pending += chunk
                message, pending = pending.split(b"\0", 1)
                response = json.loads(message)
                if response.get("id") == request_id:
                    if "error" in response:
                        raise DocsError(f"{method}: {response['error']['message']}")
                    return response["result"]

        def evaluate(expression):
            result = call("Runtime.evaluate", expression=expression, returnByValue=True, awaitPromise=True)
            if "exceptionDetails" in result:
                raise DocsError(f"browser controls: {result['result'].get('description', expression)}")
            return result["result"].get("value")

        def click(selector, hold=0):
            x, y = evaluate(f"""(() => {{
                const button = document.querySelector({json.dumps(selector)});
                const r = button.getBoundingClientRect();
                return [r.x + r.width / 2, r.y + r.height / 2];
            }})()""")
            call("Input.dispatchMouseEvent", type="mousePressed", x=x, y=y, button="left", clickCount=1)
            if hold:
                time.sleep(hold)
            call("Input.dispatchMouseEvent", type="mouseReleased", x=x, y=y, button="left", clickCount=1)

        try:
            target = call("Target.createTarget", url="about:blank")
            session = call("Target.attachToTarget", targetId=target["targetId"], flatten=True)["sessionId"]
            call("Emulation.setDeviceMetricsOverride", width=390, height=800, deviceScaleFactor=1, mobile=False)
            call("Page.navigate", url=url)
            deadline = time.monotonic() + 10
            while not evaluate("Boolean(document.querySelector('.copy-code') && document.readyState === 'complete')"):
                if time.monotonic() >= deadline:
                    raise DocsError("the book page did not load for the browser controls check")
                time.sleep(0.05)
            problems = _check_book_controls(call, evaluate, click)
            problems += _check_page_copy(call, evaluate, click, url, screenshots)
            problems += _check_page_copy_fallback(evaluate, click)
            long_title = urljoin(url, "registry-staging-checklist.html")
            return problems + _check_page_copy(call, evaluate, click, long_title, screenshots, widths=(320,))
        except OSError as error:
            raise DocsError(f"browser controls: {error}") from error
        finally:
            # Close the pipe so Chrome can stop without a shutdown command.
            parent.close()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()


def _press_key(call, key, virtual_key, modifiers=0):
    for event_type in ("keyDown", "keyUp"):
        text = {"text": "\r", "unmodifiedText": "\r"} if key == "Enter" and event_type == "keyDown" else {}
        call(
            "Input.dispatchKeyEvent", type=event_type, key=key, code=key,
            windowsVirtualKeyCode=virtual_key, modifiers=modifiers, **text,
        )


def _check_page_copy(call, evaluate, click, url, screenshots, widths=(320, 390, 820, 1440)):
    origin = urlsplit(url)
    page = Path(origin.path).stem
    call("Browser.grantPermissions", origin=f"{origin.scheme}://{origin.netloc}",
         permissions=["clipboardReadWrite", "clipboardSanitizedWrite"])
    problems = []
    for theme in ("light", "dark"):
        call("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": theme}])
        for width in widths:
            prefix = f"{page} at {width}px {theme}"
            call("Emulation.setDeviceMetricsOverride", width=width, height=900, deviceScaleFactor=1, mobile=False)
            call("Page.navigate", url=url)
            deadline = time.monotonic() + 10
            while not evaluate("document.readyState === 'complete' && document.querySelector('main h1') !== null"):
                if time.monotonic() >= deadline:
                    raise DocsError("the book page did not load for the copy page check")
                time.sleep(0.05)
            evaluate("document.fonts.ready.then(() => true)")
            if not evaluate("Boolean(document.querySelector('.copy-page'))"):
                problems.append(f"{prefix}: no Copy page button")
                continue
            if not evaluate("""(() => {
                const rect = selector => document.querySelector(selector)?.getBoundingClientRect();
                const overlaps = (a, b) => b && a.left < b.right && a.right > b.left &&
                    a.top < b.bottom && a.bottom > b.top;
                const controls = rect('.page-actions');
                return controls.left >= 0 && controls.right <= innerWidth &&
                    !overlaps(controls, rect('main h1')) &&
                    !overlaps(controls, rect('.page-contents'));
            })()"""):
                problems.append(f"{prefix}: Copy page overlaps the heading, contents, or viewport edge")
            toggle = ".page-actions-toggle"
            expanded = "document.querySelector('.page-actions-toggle').getAttribute('aria-expanded') === 'true'"
            focused = "document.activeElement.matches('.page-actions-toggle')"
            click(toggle)
            if not evaluate(expanded):
                problems.append(f"{prefix}: pointer did not open the copy menu")
            if screenshots is not None:
                screenshot = call("Page.captureScreenshot", format="png")["data"]
                (screenshots / f"{page}-{width}-{theme}.png").write_bytes(base64.b64decode(screenshot))
            click("main h1")
            if evaluate(expanded):
                problems.append(f"{prefix}: outside click did not close the copy menu")
            evaluate(f"document.querySelector('{toggle}').focus()")
            _press_key(call, "Enter", 13)
            if not evaluate(expanded):
                problems.append(f"{prefix}: Enter did not open the copy menu")
            _press_key(call, "Tab", 9)
            if not evaluate("document.activeElement.matches('.page-actions-menu .copy-page-option')"):
                problems.append(f"{prefix}: Tab did not focus the menu's Copy page option")
            _press_key(call, "Tab", 9)
            if not evaluate("document.activeElement.matches('.page-actions-menu .view-markdown')"):
                problems.append(f"{prefix}: Tab did not focus View as Markdown")
            _press_key(call, "Escape", 27)
            if evaluate(expanded) or not evaluate(focused):
                problems.append(f"{prefix}: Escape did not close the copy menu and return focus")
            click(".copy-page")
            status = "document.querySelector('.page-copy-status').textContent"
            deadline = time.monotonic() + 1.5
            while not evaluate(status) and time.monotonic() < deadline:
                time.sleep(0.05)
            if evaluate(status) != "Copied":
                problems.append(f"{prefix}: page copy did not announce Copied")
            if not evaluate("""Promise.all([
                navigator.clipboard.readText(),
                fetch(document.querySelector('.view-markdown').href).then(response => response.text())
            ]).then(([clipboard, markdown]) => clipboard === markdown && markdown.startsWith('---\\n'))"""):
                problems.append(f"{prefix}: clipboard does not contain the Markdown twin")
            if width == 390 and theme == "light":
                if evaluate(f"new Promise(resolve => setTimeout(() => resolve({status}), 2100))"):
                    problems.append(f"{prefix}: page copy confirmation stays visible")
    return problems


def _check_page_copy_fallback(evaluate, click):
    evaluate("""(async () => {
        const clipboard = navigator.clipboard;
        await clipboard.writeText('Clipboard fallback test');
        const button = document.querySelector('.copy-page');
        let clickHandlerReturned = false;
        button.addEventListener('click', () => { clickHandlerReturned = true; }, {once: true});
        Object.defineProperty(navigator, 'clipboard', {
            configurable: true,
            value: {
                writeText(text) {
                    window.fallbackWasSynchronous = !clickHandlerReturned;
                    return clipboard.writeText(text);
                },
                readText: () => clipboard.readText()
            }
        });
    })()""")
    click(".copy-page")
    deadline = time.monotonic() + 1.5
    while not evaluate("typeof window.fallbackWasSynchronous === 'boolean'"):
        if time.monotonic() >= deadline:
            return ["the page copy fallback did not call writeText"]
        time.sleep(0.05)
    if not evaluate("window.fallbackWasSynchronous"):
        return ["the page copy fallback called writeText after the click handler returned"]
    if not evaluate("""Promise.all([
        navigator.clipboard.readText(),
        fetch(document.querySelector('.view-markdown').href).then(response => response.text())
    ]).then(([clipboard, markdown]) => clipboard === markdown)"""):
        return ["the page copy fallback did not copy the Markdown twin"]
    return []


def _check_book_controls(call, evaluate, click):
    toggle = "#mdbook-theme-toggle"
    state = """(() => {
        const toggle = document.querySelector('#mdbook-theme-toggle');
        const menu = document.querySelector('#mdbook-theme-list');
        return [toggle.getAttribute('aria-expanded') === 'true',
            getComputedStyle(menu).display !== 'none', document.activeElement === toggle];
    })()"""
    problems = []

    def expect_open(expected, failure):
        if evaluate(state)[:2] != [expected, expected]:
            problems.append(failure)

    def open_menu():
        if not evaluate(state)[0]:
            click(toggle)
        expect_open(True, "theme menu does not open")

    def press(key, virtual_key, modifiers=0):
        _press_key(call, key, virtual_key, modifiers)

    open_menu()
    click(toggle)
    expect_open(False, "theme menu stays open after a second toggle click")
    open_menu()
    evaluate("""document.querySelector('#mdbook-theme-toggle').addEventListener('pointerdown', event => {
        event.preventDefault();
        document.activeElement.blur();
    }, {once: true})""")
    click(toggle, hold=0.05)
    expect_open(False, "theme menu stays open when a toggle press blurs without focusing the button")
    open_menu()
    click("main h1")
    expect_open(False, "theme menu stays open after an outside click")
    open_menu()
    press("Tab", 9, modifiers=8)
    if evaluate(state) != [True, True, True]:
        problems.append("Shift+Tab does not move focus from the open theme menu to the toggle")
    press("Tab", 9)
    if evaluate(state) != [False, False, False]:
        problems.append("the theme menu stays open when Tab moves focus beyond the toggle")
    open_menu()
    press("Escape", 27)
    if evaluate(state) != [False, False, True]:
        problems.append("Escape does not close the theme menu and return focus")

    button = ".copy-code"
    status = "document.querySelector('.copy-status').textContent"
    evaluate("""(() => {
        // Control when the write resolves without touching the system clipboard.
        Object.defineProperty(navigator, 'clipboard', {
            value: {writeText: () => new Promise(resolve => { window.finishCopy = resolve; })}
        });
        document.querySelector('.copy-code').scrollIntoView({block: 'center'});
    })()""")
    evaluate("new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")
    click(button)
    evaluate("window.finishCopy()")
    if evaluate(status) != "Copied":
        problems.append("copy does not display confirmation")
    click(button)
    if evaluate(status) != "":
        problems.append("a second copy does not clear the previous confirmation")
    evaluate("window.finishCopy()")
    if evaluate(status) != "Copied":
        problems.append("a second copy does not display confirmation")
    if evaluate(f"new Promise(resolve => setTimeout(() => resolve({status}), 2300))"):
        problems.append("copy confirmation stays visible")

    return problems


def layout_problems(build_dir, browser, widths=LAYOUT_WIDTHS, run_browser=_run_browser, check_controls=None):
    """Check every page's layout at each width in a headless browser."""
    root = Path(build_dir)
    pages = sorted(p.relative_to(root).as_posix() for p in root.rglob("*.html") if p.name not in NOT_BOOK_PAGES)
    harness = (LAYOUT_HARNESS % {"widths": json.dumps(list(widths)), "pages": json.dumps(pages)}).encode()

    class Handler(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=str(build_dir), **kwargs)

        def do_GET(self):
            if self.path == "/__layout.html":
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(harness)))
                self.end_headers()
                self.wfile.write(harness)
            else:
                super().do_GET()

        def log_message(self, *args):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        origin = f"http://127.0.0.1:{server.server_address[1]}"
        with tempfile.TemporaryDirectory() as profile:
            dom = run_browser(browser, f"{origin}/__layout.html", profile)
        problems = []
        if check_controls is not None:
            with tempfile.TemporaryDirectory() as profile:
                failures = check_controls(browser, f"{origin}/docs/commands.html", profile)
            problems.extend(f"docs/commands.html: {failure}" for failure in failures)
    finally:
        server.shutdown()
        server.server_close()
    match = re.search(r'<pre id="result">(.*?)</pre>', dom, re.S)
    if not match:
        raise DocsError("the browser layout check produced no result")
    found = json.loads(html.unescape(match.group(1)))
    for item in found:
        message = f"{item['page']} at {item['w']}px: {item['what']}"
        if "top" in item:
            message += f" starts at {item['top']}px instead of 0px"
        elif "scroll" in item:
            message += f" scrolls sideways ({item['scroll']}px of content in {item['client']}px)"
        problems.append(message)
    return problems


# ---------------------------------------------------------------- staging


def summary_pages(text):
    """Local page paths linked from SUMMARY.md, in order, without fragments."""
    pages = []
    for match in re.finditer(r"\[[^\]]*\]\(([^)\s]+)\)", text):
        target = match.group(1)
        if re.match(r"^[a-z][a-z0-9+.-]*:", target, re.I) or target.startswith("#"):
            continue
        pages.append(target.split("#", 1)[0])
    return pages


_DIAGRAM_IMAGE = re.compile(r"^!\[([^\]]+)\]\(diagrams/([a-z0-9-]+\.svg)\)\s*$")
_SVG_NAMESPACE = "http://www.w3.org/2000/svg"
_SVG_ELEMENTS = {"svg", "title", "desc", "g", "rect", "path", "text"}
_SVG_ATTRIBUTES = {
    "class", "id", "role", "aria-labelledby", "viewBox", "x", "y", "width", "height", "rx", "d",
    "fill", "stroke", "stroke-width", "stroke-linejoin",
    "font-family", "font-size", "font-weight", "text-anchor",
}
# Waxed Canvas light colours keep standalone diagrams readable in either GitHub theme.
_SVG_FALLBACKS = {"none", "#f3f4ee", "#eaede1", "#dce3bf", "#272819", "#575b47", "#515b1e", "#828570"}
_SVG_THEME_CLASSES = {
    "fill": {"diagram-paper", "diagram-panel", "diagram-card", "diagram-accent", "diagram-text", "diagram-muted"},
    "stroke": {"diagram-panel", "diagram-card", "diagram-accent", "diagram-line"},
}


def read_diagram(path):
    """Validate a static SVG and serialize it for an mdBook HTML block."""
    try:
        source = path.read_text(encoding="utf-8")
        if "<!DOCTYPE" in source or re.search(r"<\?(?!xml\s)", source):
            raise DocsError(f"{path}: SVG cannot contain a doctype or processing instruction")
        root = ET.fromstring(source)
    except (ET.ParseError, UnicodeDecodeError) as error:
        raise DocsError(f"{path}: invalid XML: {error}") from error
    prefix = f"{{{_SVG_NAMESPACE}}}"
    if root.tag != prefix + "svg":
        raise DocsError(f"{path}: needs an SVG root")
    # SVG inherits paint, and CSS classes override presentation attributes.
    inherited_paint = {root: {"fill": "black", "stroke": "none"}}
    for element in root.iter():
        tag = element.tag.removeprefix(prefix)
        if not element.tag.startswith(prefix) or tag not in _SVG_ELEMENTS:
            raise DocsError(f"{path}: unsupported SVG element {tag}")
        for name, value in element.attrib.items():
            if name not in _SVG_ATTRIBUTES:
                raise DocsError(f"{path}: unsupported SVG attribute {name}")
            if name in {"fill", "stroke"} and value not in _SVG_FALLBACKS:
                raise DocsError(f"{path}: {name} must use a diagram fallback colour")
        classes = set(element.get("class", "").split())
        paint = {
            name: "theme" if classes & _SVG_THEME_CLASSES[name] else element.get(name, inherited)
            for name, inherited in inherited_paint[element].items()
        }
        if tag in {"rect", "path", "text"} and any(value not in {"none", "theme"} for value in paint.values()):
            raise DocsError(f"{path}: painted {tag} needs a diagram theme class for each fill or stroke")
        for child in element:
            inherited_paint[child] = paint
        element.tag = tag
    labels = [root.findall(tag) for tag in ("title", "desc")]
    if any(len(nodes) != 1 or not (nodes[0].text or "").strip() for nodes in labels):
        raise DocsError(f"{path}: needs one nonempty title and desc")
    ids = [nodes[0].get("id") for nodes in labels]
    expected = [f"{path.stem}-title", f"{path.stem}-desc"]
    all_ids = [node.get("id") for node in root.iter() if "id" in node.attrib]
    if ids != expected or sorted(all_ids) != sorted(expected):
        raise DocsError(f"{path}: use {expected[0]} and {expected[1]} as the only IDs")
    if root.get("role") != "img" or root.get("aria-labelledby", "").split() != ids:
        raise DocsError(f"{path}: role and aria-labelledby must identify the diagram and its title and desc")
    root.set("xmlns", _SVG_NAMESPACE)
    svg = ET.tostring(root, encoding="unicode")
    return "".join(line.strip() for line in svg.splitlines())


def inline_diagrams(text, diagrams, page):
    lines = text.splitlines(keepends=True)
    used = set()
    for number, line, in_fence in _non_code_lines(text):
        match = None if in_fence else _DIAGRAM_IMAGE.fullmatch(line)
        if match:
            caption, name = match.groups()
            if name not in diagrams:
                raise DocsError(f"{page}:{number}: missing diagram {name}")
            if name in used:
                raise DocsError(f"{page}:{number}: diagram {name} appears more than once")
            used.add(name)
            caption_id = f"{Path(name).stem}-caption"
            lines[number - 1] = (
                f'<figure class="site-diagram" aria-labelledby="{caption_id}">{diagrams[name]}'
                f'<figcaption id="{caption_id}">{html.escape(caption)}</figcaption></figure>\n'
            )
    return "".join(lines)


def stage(docs, site, out):
    """Copy SUMMARY.md and exactly the pages it lists, inlining static diagrams."""
    docs, site, out = Path(docs), Path(site), Path(out)
    summary = site / "SUMMARY.md"
    if not summary.is_file():
        raise DocsError(f"{summary} does not exist")
    pages = summary_pages(summary.read_text(encoding="utf-8"))
    docs_root = docs.resolve()
    for page in pages:
        parts = Path(page).parts
        if Path(page).is_absolute() or ".." in parts:
            raise DocsError(f"{page}: SUMMARY.md pages must be relative paths inside docs/ without '..'")
        source = (docs / page).resolve()
        if docs_root not in source.parents:
            raise DocsError(f"{page} is outside the docs folder")
        if not source.is_file():
            raise DocsError(f"SUMMARY.md lists {page}, which does not exist in docs/")
    diagrams = {
        path.name: read_diagram(path) for path in sorted((docs / "diagrams").glob("*.svg"))
    }
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    out_root = out.resolve()
    shutil.copyfile(summary, out / "SUMMARY.md")
    for page in pages:
        destination = (out / page).resolve()
        if out_root not in destination.parents:
            raise DocsError(f"{page} would be written outside the stage folder")
        destination.parent.mkdir(parents=True, exist_ok=True)
        text = (docs / page).read_text(encoding="utf-8")
        destination.write_text(inline_diagrams(text, diagrams, page), encoding="utf-8")
    return pages


_FENCE = re.compile(r"^\s*(`{3,}|~{3,})(.*)$")
_LINK = re.compile(
    r"(?<!!)\[(?P<label>(?:`[^`]*`|[^\]`])*)\]\((?P<target><[^>]+>|[^)\s]+)(?:\s+\"[^\"]*\")?\)"
)
_REF_DEF = re.compile(r"^\s{0,3}\[[^\]]+\]:\s*(<[^>]+>|\S+)")
_INLINE_CODE = re.compile(r"`[^`]*`")
_MARKER = re.compile(r"<!--\s*diataxis:\s*([a-z-]+)\s*-->")
_EMOJI = re.compile(
    "[\U0001F000-\U0001FAFF\U00002600-\U000027BF\U00002B00-\U00002BFF\U0001F1E6-\U0001F1FF\U0000FE0F]"
)


def _non_code_lines(text):
    fence = None
    for number, line in enumerate(text.splitlines(), 1):
        match = _FENCE.match(line)
        if match and fence is None:
            fence = match[1]
            continue
        if match and match[1].startswith(fence) and not match[2].strip():
            fence = None
            continue
        yield number, line, fence is not None


def source_problems(stage_dir, docs_dir):
    """Problems in the staged markdown: links, markers, banned characters."""
    stage_dir, docs_dir = Path(stage_dir), Path(docs_dir)
    problems = []
    for path in sorted(stage_dir.rglob("*.md")):
        rel = path.relative_to(stage_dir).as_posix()
        text = path.read_text(encoding="utf-8")
        if rel != "SUMMARY.md":
            marker = _MARKER.search(text)
            if not marker or marker.group(1) not in DIATAXIS_TYPES:
                problems.append(f"{rel}: needs a '<!-- diataxis: <type> -->' marker ({', '.join(DIATAXIS_TYPES)})")
        for number, line, in_fence in _non_code_lines(text):
            if "—" in line:
                problems.append(f"{rel}:{number}: em dash")
            if _EMOJI.search(line):
                problems.append(f"{rel}:{number}: emoji")
            if in_fence or rel == "SUMMARY.md":
                continue
            plain = _INLINE_CODE.sub("", line)
            targets = [match["target"] for match in _LINK.finditer(plain)]
            definition = _REF_DEF.match(plain)
            if definition:
                targets.append(definition.group(1))
            for target in targets:
                target = target.strip("<>")
                if re.match(r"^[a-z][a-z0-9+.-]*:", target, re.I) or target.startswith("#"):
                    continue
                file_part = target.split("#", 1)[0]
                if not file_part:
                    continue
                resolved = (path.parent / file_part).resolve()
                staged = resolved.is_file() and stage_dir.resolve() in resolved.parents
                if staged:
                    continue
                in_docs = (docs_dir / resolved.relative_to(stage_dir.resolve())).is_file() if stage_dir.resolve() in resolved.parents else False
                if in_docs:
                    problems.append(f"{rel}:{number}: link to {file_part}, which is not on the site (list it in site/SUMMARY.md or link its GitHub URL)")
                else:
                    problems.append(f"{rel}:{number}: link to {file_part}, which does not exist")
    return problems


# ---------------------------------------------------------------- HTML checks


class _Page(html.parser.HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.base = None
        self.lang = None
        self.title = None
        self._in_title = False
        self.headings = []  # (level, in_main)
        self.ids = set()
        self.links = []
        self.assets = []
        self.images_without_alt = 0
        self.has_skip_link = False
        self._main_depth = 0
        self._stack = []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if "id" in a:
            self.ids.add(a["id"])
        if a.get("src"):
            self.assets.append(a["src"])
        if tag not in ("a", "base") and a.get("href"):
            self.assets.append(a["href"])
        if tag == "meta" and a.get("property") == "og:image" and a.get("content"):
            url = a["content"]
            self.assets.append(url.removeprefix(SITE_ORIGIN) if url.startswith(SITE_ORIGIN + "/") else url)
        if tag == "base":
            self.base = a.get("href")
        if tag == "html":
            self.lang = a.get("lang")
        elif tag == "title":
            self._in_title = True
            self.title = ""
        elif tag == "main":
            self._main_depth += 1
        elif tag == "img":
            if a.get("alt") is None:
                self.images_without_alt += 1
        elif re.fullmatch(r"h[1-6]", tag):
            self.headings.append((int(tag[1]), self._main_depth > 0))
        elif tag == "a":
            href = a.get("href")
            if href is not None:
                self.links.append(href)
                cls = a.get("class") or ""
                if "skip-link" in cls and href.startswith("#"):
                    self.has_skip_link = True

    def handle_endtag(self, tag):
        if tag == "title":
            self._in_title = False
        elif tag == "main" and self._main_depth:
            self._main_depth -= 1

    def handle_data(self, data):
        if self._in_title and self.title is not None:
            self.title += data


def needs_fingerprint(base, reference):
    url = urlsplit(urljoin(base, reference))
    path = Path(unquote(url.path))
    return (
        not (url.scheme or url.netloc)
        and path.suffix.lower() in FINGERPRINT_SUFFIXES
        and path.as_posix() not in ROOT_ICON_ALIASES
        and not FINGERPRINT.search(path.name)
    )


def html_problems(build_dir):
    """Structural accessibility, link and asset fingerprint problems in a built site."""
    build_dir = Path(build_dir).resolve()
    problems = []
    if any(build_dir.rglob("CNAME")):
        problems.append("CNAME: the built site must not contain a CNAME file; the domain is set in Cloudflare")
    pages = {}
    for path in sorted(build_dir.rglob("*.html")):
        parser = _Page()
        parser.feed(path.read_text(encoding="utf-8"))
        pages[path.relative_to(build_dir).as_posix()] = parser
    for rel, page in pages.items():
        for kind, references in (("asset", page.assets), ("link", page.links)):
            for reference in references:
                if needs_fingerprint(page.base or "/" + rel, reference):
                    problems.append(f"{rel}: {kind} {reference} needs a fingerprint")
        if rel == "docs/toc.html":
            continue
        if not page.lang:
            problems.append(f"{rel}: <html> has no lang attribute")
        if not (page.title or "").strip():
            problems.append(f"{rel}: no <title>")
        if page.images_without_alt:
            problems.append(f"{rel}: {page.images_without_alt} image(s) without alt text")
        if not page.has_skip_link:
            problems.append(f"{rel}: no skip link")
        main_h1 = [h for h in page.headings if h[0] == 1 and h[1]]
        if len(main_h1) != 1:
            problems.append(f"{rel}: expected one h1 in <main>, found {len(main_h1)}")
        previous = 0
        for level, in_main in page.headings:
            if not in_main:
                continue
            if previous and level > previous + 1:
                problems.append(f"{rel}: heading level jumps from h{previous} to h{level}")
            previous = level
        for kind, references in (("asset", page.assets), ("link", page.links)):
            for reference in references:
                if kind == "link" and "target/" in reference:
                    problems.append(f"{rel}: link {reference} points into the build folder")
                url = urlsplit(reference)
                if url.scheme or url.netloc:
                    continue
                path = unquote(url.path)
                if path.startswith("/"):
                    target = build_dir / path.lstrip("/")
                elif path:
                    base = build_dir / page.base.lstrip("/") if page.base else (build_dir / rel).parent
                    target = base / path
                else:
                    target = build_dir / rel
                if target.is_dir() and kind == "link":
                    target /= "index.html"
                try:
                    target_rel = target.resolve().relative_to(build_dir).as_posix()
                except ValueError:
                    problems.append(f"{rel}: {kind} {reference} leaves the site")
                    continue
                if not (build_dir / target_rel).is_file():
                    problems.append(f"{rel}: {kind} {reference} points at a missing file")
                    continue
                fragment = unquote(url.fragment)
                if kind == "link" and fragment and target_rel in pages and fragment not in pages[target_rel].ids:
                    problems.append(f"{rel}: link {reference} points at a missing anchor #{fragment}")
    for path in sorted(build_dir.rglob("*.css")):
        rel = path.relative_to(build_dir).as_posix()
        for match in CSS_ASSET_URL.finditer(path.read_text(encoding="utf-8")):
            reference = match["url"]
            if needs_fingerprint("/" + rel, reference):
                problems.append(f"{rel}: asset {reference} needs a fingerprint")
    return problems


# ---------------------------------------------------------------- contrast


def _hex_to_rgb(value):
    value = value.strip().lstrip("#")
    if len(value) == 3:
        value = "".join(c * 2 for c in value)
    if not re.fullmatch(r"[0-9a-fA-F]{6}", value):
        raise ValueError(f"not a hex colour: {value}")
    return tuple(int(value[i : i + 2], 16) for i in (0, 2, 4))


def _luminance(rgb):
    def channel(c):
        c /= 255
        return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = (channel(c) for c in rgb)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def _colour_luminance(value):
    match = re.fullmatch(r"oklch\(([.\d]+) ([.\d]+) ([.\d]+)\)", value)
    if not match:
        return _luminance(_hex_to_rgb(value))

    # CSS Color 4 conversion from OKLCH through OKLab to linear sRGB.
    lightness, chroma, hue = map(float, match.groups())
    a = chroma * math.cos(math.radians(hue))
    b = chroma * math.sin(math.radians(hue))
    long = (lightness + 0.3963377774 * a + 0.2158037573 * b) ** 3
    m = (lightness - 0.1055613458 * a - 0.0638541728 * b) ** 3
    s = (lightness - 0.0894841775 * a - 1.2914855480 * b) ** 3
    red = 4.0767416621 * long - 3.3077115913 * m + 0.2309699292 * s
    green = -1.2684380046 * long + 2.6097574011 * m - 0.3413193965 * s
    blue = -0.0041960863 * long - 0.7034186147 * m + 1.7076147010 * s
    return sum(
        weight * min(1, max(0, channel))
        for weight, channel in zip((0.2126, 0.7152, 0.0722), (red, green, blue))
    )


def contrast_ratio(foreground, background):
    a = _colour_luminance(foreground)
    b = _colour_luminance(background)
    high, low = max(a, b), min(a, b)
    return (high + 0.05) / (low + 0.05)


def _theme_tokens(css, theme):
    tokens = {}
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.DOTALL)
    for block in re.finditer(r"([^{}]+)\{([^{}]*)\}", css):
        selectors = [s.strip() for s in block.group(1).split(",")]
        if f".{theme}" not in selectors and ":root" not in selectors:
            continue
        for name, value in re.findall(r"(--[a-z0-9-]+)\s*:\s*([^;]+);", block.group(2)):
            tokens[name] = value.strip()
    return tokens


def _resolve(tokens, name, seen=()):
    value = tokens.get(name)
    if value is None:
        return None
    ref = re.fullmatch(r"var\((--[a-z0-9-]+)\)", value)
    if ref:
        if ref.group(1) in seen:
            return None
        return _resolve(tokens, ref.group(1), seen + (name,))
    return value


def contrast_problems(css, pairs=CONTRAST_PAIRS, themes=THEMES):
    problems = []
    for theme in themes:
        tokens = _theme_tokens(css, theme)
        for fg, bg, minimum in pairs:
            fg_value, bg_value = _resolve(tokens, fg), _resolve(tokens, bg)
            if fg_value is None or bg_value is None:
                missing = fg if fg_value is None else bg
                problems.append(f".{theme}: token {missing} is not defined (needed for {fg} on {bg})")
                continue
            try:
                ratio = contrast_ratio(fg_value, bg_value)
            except ValueError as error:
                problems.append(f".{theme}: {fg} on {bg}: {error}")
                continue
            if ratio < minimum:
                problems.append(f".{theme}: {fg} on {bg} is {ratio:.2f}:1, below {minimum}:1")
    return problems


# ---------------------------------------------------------------- mdBook


def _platform():
    system, machine = platform.system(), platform.machine().lower()
    if system == "Darwin" and machine in ("arm64", "aarch64"):
        return "aarch64-apple-darwin"
    if system == "Linux" and machine in ("x86_64", "amd64"):
        return "x86_64-unknown-linux-gnu"
    return None


def _mdbook_version(binary):
    try:
        out = subprocess.run([str(binary), "--version"], capture_output=True, text=True, timeout=20).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    match = re.search(r"mdbook v?(\d+\.\d+\.\d+)", out)
    return match.group(1) if match else None


def ensure_mdbook():
    found = shutil.which("mdbook")
    if found and _mdbook_version(found) == MDBOOK_VERSION:
        return Path(found)
    binary = TOOLS / f"mdbook-{MDBOOK_VERSION}" / "mdbook"
    if binary.is_file() and _mdbook_version(binary) == MDBOOK_VERSION:
        return binary
    triple = _platform()
    if triple is None or triple not in MDBOOK_SHA256:
        raise DocsError(
            f"no pinned mdBook download for this machine; install mdbook {MDBOOK_VERSION} and put it on PATH"
        )
    url = f"https://github.com/rust-lang/mdBook/releases/download/v{MDBOOK_VERSION}/mdbook-v{MDBOOK_VERSION}-{triple}.tar.gz"
    print(f"downloading mdbook {MDBOOK_VERSION} ({triple})", file=sys.stderr)
    with urllib.request.urlopen(url, timeout=120) as response:  # noqa: S310 (fixed https URL)
        data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != MDBOOK_SHA256[triple]:
        raise DocsError(f"mdbook download checksum mismatch: got {digest}")
    binary.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        try:
            extracted = archive.extractfile(archive.getmember("mdbook"))
        except KeyError:
            extracted = None
        if extracted is None:
            raise DocsError("the mdbook archive has no mdbook binary")
        binary.write_bytes(extracted.read())
    binary.chmod(0o755)
    return binary


# ---------------------------------------------------------------- commands


def _report(title, problems):
    if problems:
        print(f"{title}: {len(problems)} problem(s)", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return False
    print(f"{title}: ok")
    return True


def cmd_stage():
    pages = stage(DOCS, SITE, STAGE)
    print(f"staged {len(pages)} pages into {STAGE}")
    return _report("sources", source_problems(STAGE, DOCS))


def _check_layout():
    browser = find_browser()
    if browser:
        return _report("layout", layout_problems(BUILD, browser, check_controls=_check_browser_controls))
    if os.environ.get("DOCS_REQUIRE_BROWSER"):
        print("layout: no Chrome or Chromium found (set CHROME)", file=sys.stderr)
        return False
    print("layout: skipped, no Chrome or Chromium found (set CHROME, or DOCS_REQUIRE_BROWSER=1 to require one)")
    return True


def cmd_check():
    ok = True
    palette = (SITE / "assets" / "palette.css").read_text(encoding="utf-8")
    variables = (SITE / "theme" / "css" / "variables.css").read_text(encoding="utf-8")
    ok &= _report("contrast", contrast_problems(palette + "\n" + variables))
    knack = SITE / "theme" / "knack.css"
    ok &= _report("table css", css_table_problems(knack.read_text(encoding="utf-8")))
    if BUILD.is_dir():
        ok &= _report("output", output_problems(BUILD, SITE / "_redirects"))
        ok &= _report("html", html_problems(BUILD))
        ok &= _report("markdown", markdown_link_problems(BUILD))
        ok &= _check_layout()
    else:
        print(f"no build at {BUILD}; run build first", file=sys.stderr)
        ok = False
    return ok


def output_problems(build_dir, redirects):
    """Check the two entry points and the shipped legacy redirects."""
    problems = []
    for name in ("index.html", "404.html", "docs/index.html"):
        if not (build_dir / name).is_file():
            problems.append(f"missing {name}")
    emitted = build_dir / "_redirects"
    if not emitted.is_file() or emitted.read_bytes() != redirects.read_bytes():
        problems.append("missing or stale _redirects")
    for line in redirects.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        rule = re.fullmatch(r"/[^/\s]+/? (/docs/[a-z0-9-]+\.html) 301", line)
        if not rule or not (build_dir / rule[1].removeprefix("/")).is_file():
            problems.append(f"invalid legacy redirect: {line}")
    return problems


def clean_environment(env):
    """The environment for mdBook: no MDBOOK_* variable may override book.toml."""
    return {k: v for k, v in env.items() if not k.upper().startswith("MDBOOK_")}


def bundle_site_assets(source, build_dir):
    """Publish shared assets under names that include their final content hashes."""
    files = {
        "/assets/" + path.relative_to(source).as_posix(): path
        for path in source.rglob("*")
        if path.is_file()
    }
    published = {}
    visiting = set()

    def rewrite(pattern, text, base, origin=""):
        def replace(match):
            url = urlsplit(urljoin(base, match["url"]))
            path = unquote(url.path)
            if url.scheme or url.netloc or path not in files:
                return match[0]
            target = url._replace(path=publish(path)).geturl()
            quote = match["quote"] or ""
            return match["prefix"] + quote + origin + target + quote

        return pattern.sub(replace, text)

    def publish(path):
        if path not in published:
            if path in visiting:
                raise DocsError(f"circular stylesheet reference to {path}")
            visiting.add(path)
            file = files[path]
            if file.suffix == ".css":
                data = rewrite(CSS_ASSET_URL, file.read_text(encoding="utf-8"), path).encode()
            else:
                data = file.read_bytes()
            digest = hashlib.sha256(data).hexdigest()[:8]
            target = Path(path).with_name(f"{file.stem}-{digest}{file.suffix}").as_posix()
            output = build_dir / target.lstrip("/")
            output.parent.mkdir(parents=True, exist_ok=True)
            output.write_bytes(data)
            published[path] = target
            visiting.remove(path)
        return published[path]

    for page in build_dir.rglob("*.html"):
        base = "/" + page.relative_to(build_dir).as_posix()
        before = page.read_text(encoding="utf-8")
        after = rewrite(HTML_ASSET_URL, before, base)
        after = rewrite(SOCIAL_ASSET_URL, after, base, SITE_ORIGIN)
        if before != after:
            page.write_text(after, encoding="utf-8")
    for path, file in files.items():
        if file.suffix == ".txt":
            output = build_dir / path.lstrip("/")
            output.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(file, output)
    for name in ROOT_ICON_ALIASES:
        name = name.lstrip("/")
        shutil.copyfile(source / name, build_dir / name)


# ---------------------------------------------------------------- Markdown and discovery


def page_history(docs, pages):
    """Read the last change to each source page when complete Git history is available."""
    def git(*args, timeout=10):
        return subprocess.run(
            ["git", *args], cwd=docs, capture_output=True, encoding="utf-8",
            errors="replace", timeout=timeout, check=False,
            env={**os.environ, "GIT_TERMINAL_PROMPT": "0"},
        )

    def shallow_status():
        result = git("rev-parse", "--is-shallow-repository")
        return result.stdout.strip() if result.returncode == 0 else None

    dates = {}
    try:
        status = shallow_status()
        if status == "true":
            if git("fetch", "--unshallow", timeout=30).returncode != 0:
                return {}
            status = shallow_status()
        if status != "false":
            return {}
        for page in pages:
            result = git("log", "-1", "--no-show-signature", "--format=%cs%x00%an", "--", page)
            date, _, author = result.stdout.rstrip("\n").partition("\x00")
            if result.returncode == 0 and re.fullmatch(r"\d{4}-\d{2}-\d{2}", date):
                dates[page] = (date, author if "@" not in author else "")
    except (OSError, subprocess.TimeoutExpired):
        return {}
    return dates


def agent_sections(summary):
    """Read part headings or the current book's top-level chapters as sections."""
    sections = {}
    section = "Overview"
    part = None
    for line in summary.splitlines():
        heading = re.fullmatch(r"#\s+(.+)", line)
        if heading and heading[1] != "Summary":
            part = section = heading[1]
        link = _LINK.search(line)
        targets = summary_pages(line)
        if not link or not targets:
            continue
        label = link["label"]
        if part is None and line.startswith("- "):
            section = label
        sections.setdefault(section, []).append((label, targets[0]))
    return sections


_CODE_SPAN = r"(?P<code>(?<!`)(?P<ticks>`+)(?!`).*?(?<!`)(?P=ticks)(?!`))"
_AGENT_MARKUP = re.compile(_CODE_SPAN + "|" + _LINK.pattern)


def markdown_link_problems(build_dir):
    """Check every published twin for Markdown destinations without an absolute URL."""
    problems = []
    code_span = re.compile(_CODE_SPAN)
    for path in sorted((build_dir / "docs").rglob("*.md")):
        for number, line, in_fence in _non_code_lines(path.read_text(encoding="utf-8")):
            if in_fence:
                continue
            plain = code_span.sub("", line)
            targets = [match["target"] for match in _LINK.finditer(plain)]
            definition = _REF_DEF.match(plain)
            if definition:
                targets.append(definition[1])
            for target in targets:
                url = urlsplit(target.strip("<>"))
                if not (url.scheme or url.netloc) and unquote(url.path).endswith(".md"):
                    problems.append(f"{path.relative_to(build_dir)}:{number}: relative Markdown link {target.strip('<>')}")
    return problems


def agent_markdown(text, page, pages, diagrams):
    """Rewrite published destinations while retaining original code and diagram descriptions."""
    lines = text.splitlines(keepends=True)
    related = []

    def replace_target(target):
        original = target.strip("<>")
        if not urlsplit(original).path:
            return target
        destination = urljoin(BOOK_URL + quote(page), original)
        parsed = urlsplit(destination)
        if not destination.startswith(BOOK_URL):
            return target
        relative = unquote(parsed.path.removeprefix("/docs/"))
        if relative in pages:
            if relative != page and relative not in related:
                related.append(relative)
        elif relative not in diagrams:
            return target
        return f"<{destination}>" if target.startswith("<") else destination

    for number, line, in_fence in _non_code_lines(text):
        if in_fence:
            continue
        original = lines[number - 1]
        if _MARKER.fullmatch(line.strip()):
            lines[number - 1] = ""
            continue
        diagram = _DIAGRAM_IMAGE.fullmatch(line)
        definition = _REF_DEF.match(line)
        if diagram:
            target = "diagrams/" + diagram[2]
            if target in diagrams:
                lines[number - 1] = original.replace(f"({target})", f"({BOOK_URL + target})", 1)
        elif definition:
            start, end = definition.span(1)
            lines[number - 1] = original[:start] + replace_target(definition[1]) + original[end:]
        else:
            def rewrite_link(match):
                if match["code"]:
                    return match[0]
                start, end = match.span("target")
                return original[match.start():start] + replace_target(match["target"]) + original[end:match.end()]

            lines[number - 1] = _AGENT_MARKUP.sub(rewrite_link, original)
    return "".join(lines).strip() + "\n", related


def markdown_note(body):
    """Use the first prose sentence as a short, single-line index description."""
    prose = "\n".join("" if in_fence else line for _, line, in_fence in _non_code_lines(body))
    for paragraph in re.split(r"\n\s*\n", prose):
        if paragraph and not re.match(r"(?:[#<>|]|!\[|(?:[-+*]|\d+[.)])\s)", paragraph):
            plain = _LINK.sub(r"\g<label>", paragraph)
            plain = " ".join(plain.split()).replace("`", "")
            sentence = re.split(r"(?<=[.!?])\s+", plain, maxsplit=1)[0]
            return sentence if len(sentence) <= 160 else sentence[:157].rsplit(" ", 1)[0] + "..."
    return ""


def add_agent_html(path, markdown_path, date):
    text = path.read_text(encoding="utf-8")
    discovery = (
        f'<link rel="alternate" type="text/markdown" href="{markdown_path}">\n'
        '<link rel="describedby" href="/llms.txt">\n'
    )
    updated = (
        f'<p class="page-updated">Last updated <time datetime="{date}">{date}</time></p>'
        if date else ""
    )
    title, count = re.subn(
        r"<h1\b[^>]*>.*?</h1>",
        lambda match: (
            '<header class="article-heading"><div class="article-title">'
            f'{match[0]}<div class="page-actions">'
            f'<a class="view-markdown" href="{markdown_path}">View as Markdown</a>'
            f'</div></div>{updated}</header>'
        ),
        text.replace("</head>", discovery + "</head>", 1), count=1, flags=re.S,
    )
    if count != 1:
        raise DocsError(f"{path}: expected an HTML page heading")
    path.write_text(title, encoding="utf-8")


def publish_agent_pages(docs, site, build_dir, dates):
    sections = agent_sections((site / "SUMMARY.md").read_text(encoding="utf-8"))
    pages = {page for entries in sections.values() for _, page in entries}
    book = build_dir / "docs"
    diagrams = set()
    for path in sorted((docs / "diagrams").glob("*.svg")):
        destination = book / "diagrams" / path.name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, destination)
        diagrams.add(destination.relative_to(book).as_posix())
    with (site / "book.toml").open("rb") as config:
        description = tomllib.load(config)["book"]["description"]
    index = ["# knacksack", "", f"> {description}", ""]
    full = []
    sitemap = ET.Element("urlset", xmlns="http://www.sitemaps.org/schemas/sitemap/0.9")

    def sitemap_entry(url, date=None):
        entry = ET.SubElement(sitemap, "url")
        ET.SubElement(entry, "loc").text = url
        if date:
            ET.SubElement(entry, "lastmod").text = date

    sitemap_entry(SITE_ORIGIN + "/")
    for section, entries in sections.items():
        index.extend([f"## {section}", ""])
        for position, (label, page) in enumerate(entries):
            original = (docs / page).read_text(encoding="utf-8")
            body, related = agent_markdown(original, page, pages, diagrams)
            heading = re.search(r"^# (.+)$", body, re.M)
            title = heading[1].replace("`", "") if heading else label
            html_page = Path(page).with_suffix(".html").as_posix()
            # Cloudflare's auto-trailing-slash mode serves directory indexes at the directory URL.
            url = BOOK_URL + quote(page.removesuffix("index.md") if Path(page).name == "index.md"
                                   else page.removesuffix(".md"))
            date, author = dates.get(page, ("", ""))
            fields = {"title": title, "url": url}
            if date:
                fields["updated"] = date
            if author:
                fields["updated_by"] = author
            fields.update(
                source="https://github.com/doyled-it/knacksack/blob/main/docs/" + quote(page),
                section=section, docs_index=DOCS_INDEX,
            )
            nearby = sorted(range(len(entries)), key=lambda other: abs(position - other))
            neighbours = [entries[other][1] for other in nearby if other != position and entries[other][1] not in related]
            links = [BOOK_URL + quote(other) for other in (related + neighbours)[:5]]
            front = [f"{key}: {json.dumps(value, ensure_ascii=False)}" for key, value in fields.items()]
            front += ["related:", *(f"  - {json.dumps(link)}" for link in links)] if links else ["related: []"]
            twin = "\n".join(["---", *front, "---", "", f"> Index of all pages: {DOCS_INDEX}", "", body])
            (book / page).write_text(twin, encoding="utf-8")
            full.append(twin)
            note = markdown_note(body)
            index.append(f"- [{label}]({BOOK_URL + quote(page)})" + (f": {note}" if note else ""))
            sitemap_entry(url, date)
            add_agent_html(book / html_page, "/docs/" + quote(page), date)
        index.append("")
    (build_dir / "llms.txt").write_text("\n".join(index), encoding="utf-8")
    (build_dir / "llms-full.txt").write_text("\n".join(full), encoding="utf-8")
    ET.indent(sitemap)
    ET.ElementTree(sitemap).write(build_dir / "sitemap.xml", encoding="utf-8", xml_declaration=True)
    (build_dir / "robots.txt").write_text(
        f"User-agent: *\nAllow: /\nSitemap: {SITE_ORIGIN}/sitemap.xml\n", encoding="utf-8",
    )


def write_cache_headers(build_dir):
    # Cloudflare joins matching assignments unless the more specific rule detaches first.
    rules = ["/*\n  Cache-Control: no-cache\n"]
    for path in sorted(build_dir.rglob("*")):
        if path.is_file() and FINGERPRINT.search(path.name):
            url = "/" + path.relative_to(build_dir).as_posix()
            rules.append(f"{url}\n  ! Cache-Control\n  Cache-Control: public, max-age=31536000, immutable\n")
    rules.extend([
        "/docs/*.md\n  Content-Type: text/markdown; charset=utf-8\n"
        f'  X-Robots-Tag: noindex\n  Link: <{BOOK_URL}:splat>; rel="canonical"\n',
        # These patterns sort after /docs/*.md so the directory canonical replaces the general one.
        f'/docs/*/index.md\n  ! Link\n  Link: <{BOOK_URL}:splat/>; rel="canonical"\n',
        f'/docs/index.md\n  ! Link\n  Link: <{BOOK_URL}>; rel="canonical"\n',
    ])
    if len(rules) > 100:
        raise DocsError("the generated _headers exceeds Cloudflare's 100-rule limit")
    (build_dir / "_headers").write_text("\n".join(rules), encoding="utf-8")


def mark_table_code(text):
    """Give table code break points between words and inside exceptionally long tokens."""
    def token_markup(token, preserve_short):
        length = len(html.unescape(token))
        if length > TABLE_CODE_TOKEN_LIMIT:
            return f'<span class="table-code-break">{token}</span>'
        if length > NARROW_TABLE_CODE_TOKEN_LIMIT:
            return f'<span class="table-code-narrow-break">{token}</span>'
        if preserve_short:
            return f'<span class="table-code-token">{token}</span>'
        return token

    def mark_code(match):
        opening, code, closing = match.groups()
        if opening is None:
            return match[0]  # An entire preformatted block.
        multiple_words = len(code.split()) > 1
        marked = re.sub(r"\S+", lambda token: token_markup(token[0], multiple_words), code)
        if multiple_words:
            marked = f'<span class="table-code-words">{marked}</span>'
        return opening + marked + closing

    def mark_table(match):
        opening, body, closing = match.groups()
        return opening + TABLE_CODE_HTML.sub(mark_code, body) + closing

    return TABLE_HTML.sub(mark_table, text)


def cmd_build():
    if not cmd_stage():
        return False
    mdbook = ensure_mdbook()
    if BUILD.exists():
        shutil.rmtree(BUILD)
    env = clean_environment(os.environ)
    result = subprocess.run([str(mdbook), "build", str(SITE)], env=env, check=False)
    if result.returncode != 0:
        return False
    for page in (BUILD / "docs").rglob("*.html"):
        original = page.read_text(encoding="utf-8")
        marked = mark_table_code(original)
        if marked != original:
            page.write_text(marked, encoding="utf-8")
    for name in ("index.html", "404.html", "_redirects"):
        shutil.copyfile(SITE / name, BUILD / name)
    pages = summary_pages((SITE / "SUMMARY.md").read_text(encoding="utf-8"))
    publish_agent_pages(DOCS, SITE, BUILD, page_history(DOCS, pages))
    bundle_site_assets(SITE / "assets", BUILD)
    write_cache_headers(BUILD)
    return cmd_check()


def main(argv):
    commands = {"build": cmd_build, "stage": cmd_stage, "check": cmd_check}
    if len(argv) != 2 or argv[1] not in commands:
        print(__doc__, file=sys.stderr)
        return 2
    try:
        return 0 if commands[argv[1]]() else 1
    except DocsError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
