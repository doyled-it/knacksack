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
import subprocess
import sys
import tarfile
import tempfile
import threading
import urllib.request
from pathlib import Path
from urllib.parse import unquote, urljoin, urlsplit

REPO = Path(__file__).resolve().parent.parent
DOCS = REPO / "docs"
SITE = REPO / "site"
TARGET = REPO / "target"
STAGE = TARGET / "docs-stage"
BUILD = TARGET / "docs-site"
TOOLS = TARGET / "docs-tools"

MDBOOK_VERSION = "0.5.4"
MDBOOK_SHA256 = {
    "aarch64-apple-darwin": "03e8a6d8b13a2971e0b3280affd03b388373c1485e26f73407c3a76b0b1838df",
    "x86_64-unknown-linux-gnu": "3f28de05dafca9d0f2eab99c662116b0e37b89b1d96a08f8f430b9eeae958cd7",
}

DIATAXIS_TYPES = ("tutorial", "how-to", "reference", "explanation", "landing")
FINGERPRINT = re.compile(r"-[0-9a-f]{8}(?:\.min)?\.[^.]+$")
HTML_ASSET_URL = re.compile(r"""(?P<prefix>\b(?:href|src)\s*=\s*)(?P<quote>["'])(?P<url>[^"']+)(?P=quote)""")
CSS_ASSET_URL = re.compile(r"""(?P<prefix>url\(\s*|@import\s+)(?P<quote>["']?)(?P<url>[^"')\s]+)(?P=quote)""")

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
function checkThemeMenu(d, w, page) {
  const toggle = d.getElementById('mdbook-theme-toggle');
  const menu = d.getElementById('mdbook-theme-list');
  const closed = () => toggle.getAttribute('aria-expanded') === 'false' && d.defaultView.getComputedStyle(menu).display === 'none';
  toggle.click();
  if (closed()) {
    out.push({w, page, what: 'theme menu does not open'});
    return;
  }
  d.querySelector('main').click();
  if (!closed()) out.push({w, page, what: 'theme menu stays open after an outside click'});
  if (closed()) toggle.click();
  d.activeElement.dispatchEvent(new d.defaultView.KeyboardEvent('keydown', {key: 'Escape', bubbles: true}));
  if (!closed() || d.activeElement !== toggle) {
    out.push({w, page, what: 'Escape does not close the theme menu and return focus'});
  }
}

function checkCodeBreaks(d, w, page) {
  const measure = d.createElement('canvas').getContext('2d');
  const range = d.createRange();
  for (const code of d.querySelectorAll('#main :is(p, li, dt, dd) code:not(pre code, table code)')) {
    if (!code.textContent.includes('-')) continue;
    const style = d.defaultView.getComputedStyle(code);
    measure.font = style.fontSize + ' ' + style.fontFamily;
    const padding = parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
    const available = code.closest('p, li, dt, dd').clientWidth - padding - 1;
    const walker = d.createTreeWalker(code, d.defaultView.NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      for (const segment of node.data.matchAll(/[^/]+/g)) {
        // A segment wider than its entire column may use the emergency wrap.
        if (measure.measureText(segment[0]).width > available) continue;
        for (const hyphen of segment[0].matchAll(/-(?=\S)/g)) {
          const start = segment.index + hyphen.index;
          range.setStart(node, start);
          range.setEnd(node, start + 2);
          if (range.getClientRects().length > 1) {
            out.push({w, page, what: 'inline code breaks at a hyphen in ' + JSON.stringify(code.textContent)});
            return;
          }
        }
      }
    }
  }
}

async function run() {
  for (const w of widths) {
    for (const page of pages) {
      const f = document.createElement('iframe');
      f.style.cssText = 'position:fixed;left:0;top:0;border:0;visibility:hidden;height:800px;width:' + w + 'px';
      const testTheme = w === 320 && page === 'docs/index.html';
      if (testTheme) localStorage.setItem('mdbook-theme', 'navy');
      f.src = '/' + page;
      document.body.appendChild(f);
      await new Promise((r) => { f.onload = r; });
      await sleep(300);
      const d = f.contentDocument;
      d.querySelectorAll('#main .table-wrapper').forEach((el, i) => {
        if (el.scrollWidth > el.clientWidth + 1) out.push({w, page, what: 'table ' + (i + 1), scroll: el.scrollWidth, client: el.clientWidth});
      });
      const root = d.documentElement;
      if (testTheme) {
        const autoTheme = f.contentWindow.matchMedia('(prefers-color-scheme: dark)').matches ? 'coal' : 'light';
        if (localStorage.getItem('mdbook-theme') !== null || !root.classList.contains(autoTheme) || root.classList.contains('navy')) {
          out.push({w, page, what: 'saved navy theme did not fall back to Auto'});
        }
        localStorage.removeItem('mdbook-theme');
      }
      if (w === 390 && page === 'docs/index.html') checkThemeMenu(d, w, page);
      if (w === 390 || w === 1440) checkCodeBreaks(d, w, page);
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
      if (header && sidebar) {
        const initiallyVisible = sidebar.checked;
        for (const visible of [!initiallyVisible, initiallyVisible]) {
          if (sidebar.checked !== visible) sidebar.click();
          const top = header.getBoundingClientRect().top;
          if (top !== 0) out.push({w, page, top, what: 'header with sidebar ' + (visible ? 'visible' : 'hidden')});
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
    rule = re.search(r"\.content table code\s*\{([^}]*)\}", css)
    if not rule:
        return ["knack.css: no rule for `.content table code`, so inline code in table cells cannot wrap"]
    body = rule.group(1)
    if not re.search(r"white-space:\s*normal", body):
        problems.append("knack.css: `.content table code` must set `white-space: normal`")
    if not re.search(r"overflow-wrap:\s*(anywhere|break-word)", body):
        problems.append("knack.css: `.content table code` must set `overflow-wrap: break-word` or `anywhere`")
    phone = re.search(r"@media \(max-width: 600px\)\s*\{(.*)", css, re.S)
    if not phone or not re.search(r"\.content tr\s*,?[^{]*\{[^}]*", phone.group(1)) or "display: block" not in phone.group(1):
        problems.append("knack.css: the phone rules must stack table rows with `display: block`")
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


def layout_problems(build_dir, browser, widths=LAYOUT_WIDTHS, run_browser=_run_browser):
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
        with tempfile.TemporaryDirectory() as profile:
            dom = run_browser(browser, f"http://127.0.0.1:{server.server_address[1]}/__layout.html", profile)
    finally:
        server.shutdown()
        server.server_close()
    match = re.search(r'<pre id="result">(.*?)</pre>', dom, re.S)
    if not match:
        raise DocsError("the browser layout check produced no result")
    found = json.loads(html.unescape(match.group(1)))
    problems = []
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


def stage(docs, site, out):
    """Copy SUMMARY.md and exactly the pages it lists into `out`."""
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
        shutil.copyfile(docs / page, destination)
    return pages


_FENCE = re.compile(r"^\s*(```|~~~)")
_LINK = re.compile(r"(?<!!)\[[^\]]*\]\((<[^>]+>|[^)\s]+)(?:\s+\"[^\"]*\")?\)")
_REF_DEF = re.compile(r"^\s{0,3}\[[^\]]+\]:\s*(<[^>]+>|\S+)")
_INLINE_CODE = re.compile(r"`[^`]*`")
_MARKER = re.compile(r"<!--\s*diataxis:\s*([a-z-]+)\s*-->")
_EMOJI = re.compile(
    "[\U0001F000-\U0001FAFF\U00002600-\U000027BF\U00002B00-\U00002BFF\U0001F1E6-\U0001F1FF\U0000FE0F]"
)


def _non_code_lines(text):
    in_fence = False
    for number, line in enumerate(text.splitlines(), 1):
        if _FENCE.match(line):
            in_fence = not in_fence
            continue
        yield number, line, in_fence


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
            targets = [m.group(1) for m in _LINK.finditer(plain)]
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
        if tag in ("script", "iframe") and a.get("src"):
            self.assets.append(a["src"])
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
            if a.get("src"):
                self.assets.append(a["src"])
        elif tag == "link" and a.get("href"):
            self.assets.append(a["href"])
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


def html_problems(build_dir):
    """Structural accessibility and link problems in a built site."""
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
                url = urlsplit(reference)
                path = Path(unquote(url.path))
                if not (url.scheme or url.netloc) and path.suffix in {".css", ".js"} and not FINGERPRINT.search(path.name):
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
        return _report("layout", layout_problems(BUILD, browser))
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

    def rewrite(pattern, text, base):
        def replace(match):
            url = urlsplit(urljoin(base, match["url"]))
            path = unquote(url.path)
            if url.scheme or url.netloc or path not in files:
                return match[0]
            target = url._replace(path=publish(path)).geturl()
            return match["prefix"] + match["quote"] + target + match["quote"]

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
        if before != after:
            page.write_text(after, encoding="utf-8")
    for path, file in files.items():
        if file.suffix == ".txt":
            output = build_dir / path.lstrip("/")
            output.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(file, output)
    for name in ("favicon.ico", "apple-touch-icon.png"):
        shutil.copyfile(source / name, build_dir / name)


def write_cache_headers(build_dir):
    # Cloudflare joins matching assignments unless the more specific rule detaches first.
    rules = ["/*\n  Cache-Control: no-cache\n"]
    for path in sorted(build_dir.rglob("*")):
        if path.is_file() and FINGERPRINT.search(path.name):
            url = "/" + path.relative_to(build_dir).as_posix()
            rules.append(f"{url}\n  ! Cache-Control\n  Cache-Control: public, max-age=31536000, immutable\n")
    if len(rules) > 100:
        raise DocsError("the generated _headers exceeds Cloudflare's 100-rule limit")
    (build_dir / "_headers").write_text("\n".join(rules), encoding="utf-8")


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
    for name in ("index.html", "404.html", "_redirects"):
        shutil.copyfile(SITE / name, BUILD / name)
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
