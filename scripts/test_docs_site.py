"""Tests for scripts/docs_site.py. Run: python3 -I -m unittest scripts/test_docs_site.py"""

import hashlib
import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))

import docs_site  # noqa: E402

PAGE = """<!DOCTYPE html>
<html lang="en"><head><title>{title}</title></head>
<body><a class="skip-link" href="#main">Skip</a>
<div class="menu-title">knacksack</div>
<main id="main">{body}</main></body></html>
"""


def write(root, rel, text):
    path = Path(root) / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


class SummaryTests(unittest.TestCase):
    def test_folder_marketplace_guide_follows_authoring(self):
        text = (docs_site.REPO / "site/SUMMARY.md").read_text()
        pages = docs_site.summary_pages(text)
        self.assertEqual(pages[pages.index("authoring.md") + 1], "try-local-changes.md")

    def test_pages_lists_local_links_in_order_and_ignores_external(self):
        text = (
            "# Summary\n\n[Home](index.md)\n\n# Guides\n\n"
            "- [A](a.md)\n  - [B](sub/b.md#frag)\n- [Ext](https://example.org/x.md)\n"
        )
        self.assertEqual(docs_site.summary_pages(text), ["index.md", "a.md", "sub/b.md"])


class LandingTests(unittest.TestCase):
    def setUp(self):
        self.page = (docs_site.SITE / "index.html").read_text(encoding="utf-8")

    def test_static_page_contains_the_review_and_both_install_links(self):
        self.assertNotIn("\N{EM DASH}", self.page)
        self.assertIn('id="terminal-transcript"', self.page)
        for text in (
            "ks add -g superpowers --git https://github.com/obra/superpowers",
            "What it can do",
            "On Claude Code:",
            "On Codex:",
            "What the code does",
            "ks could not follow 1 place",
            "yes, install everything",
            "no, install nothing",
            "1 package in",
            "note: created ~/.config/knacksack/ks.toml",
        ):
            self.assertIn(text, self.page)
        self.assertEqual(self.page.count('href="/docs/install.html"'), 2)
        summary = (docs_site.SITE / "SUMMARY.md").read_text(encoding="utf-8")
        self.assertIn("install.md", docs_site.summary_pages(summary))

    def test_static_transcript_matches_the_global_install_summary(self):
        transcript = self.page.split('id="terminal-transcript">', 1)[1].split("</pre>", 1)[0]
        text = re.sub(r"<[^>]+>", "", transcript)
        self.assertIn("Resolved 1 package in 4.25s\nInstalled 1 package in 9.31s", text)
        self.assertTrue(text.endswith("note: created ~/.config/knacksack/ks.toml"))
        self.assertNotIn("the agent has yet to trust this project", text)
        self.assertNotIn("/Users/", text)

    def test_landing_assets_are_fingerprinted_with_the_social_image(self):
        with tempfile.TemporaryDirectory() as build_dir:
            build = Path(build_dir)
            index = write(build, "index.html", self.page)
            docs_site.bundle_site_assets(docs_site.SITE / "assets", build)
            page = index.read_text(encoding="utf-8")
            self.assertRegex(page, r"/assets/landing-[a-f0-9]{8}\.js")
            self.assertRegex(page, r'content="https://knacksack\.doyled-it\.com/assets/social-[a-f0-9]{8}\.png"')
            stylesheet, = (build / "assets").glob("landing-*.css")
            self.assertIn("prefers-reduced-motion: reduce", stylesheet.read_text(encoding="utf-8"))
            self.assertTrue(any((build / "assets").glob("social-*.png")))

    def test_landing_palette_contrast(self):
        palette = (docs_site.SITE / "assets" / "palette.css").read_text(encoding="utf-8")
        pairs = [
            ("--ink", "--paper", 4.5),
            ("--muted", "--paper", 4.5),
            ("--ink", "--nav-surface", 4.5),
            ("--action", "--nav-surface", 4.5),
            ("--action", "--paper", 4.5),
            ("--terminal-text", "--terminal", 4.5),
            ("--terminal-muted", "--terminal", 4.5),
            ("--terminal-primary", "--terminal", 4.5),
            ("--terminal-success", "--terminal", 4.5),
            ("--terminal-warning", "--terminal", 4.5),
            ("--terminal-error", "--terminal", 4.5),
        ]
        self.assertEqual(docs_site.contrast_problems(palette, pairs=pairs), [])


class StageTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.docs = self.root / "docs"
        self.site = self.root / "site"
        self.out = self.root / "stage"
        write(self.docs, "a.md", "<!-- diataxis: how-to -->\n# A\n")
        write(self.docs, "secret.md", "# Secret\n")
        write(self.docs, "superpowers/specs/design.md", "# Design\n")
        write(self.docs, "checksum-reference.py", "print(1)\n")
        write(self.site, "SUMMARY.md", "# Summary\n\n[A](a.md)\n")

    def test_stage_copies_only_listed_pages_and_the_summary(self):
        docs_site.stage(self.docs, self.site, self.out)
        staged = sorted(p.relative_to(self.out).as_posix() for p in self.out.rglob("*") if p.is_file())
        self.assertEqual(staged, ["SUMMARY.md", "a.md"])

    def test_stage_replaces_a_previous_stage(self):
        write(self.out, "old.md", "stale\n")
        docs_site.stage(self.docs, self.site, self.out)
        self.assertFalse((self.out / "old.md").exists())

    def test_stage_fails_for_a_listed_page_that_does_not_exist(self):
        write(self.site, "SUMMARY.md", "# Summary\n\n[A](a.md)\n[Gone](gone.md)\n")
        with self.assertRaises(docs_site.DocsError) as ctx:
            docs_site.stage(self.docs, self.site, self.out)
        self.assertIn("gone.md", str(ctx.exception))

    def test_stage_refuses_a_page_outside_the_docs_folder(self):
        write(self.site, "SUMMARY.md", "# Summary\n\n[Up](../README.md)\n")
        with self.assertRaises(docs_site.DocsError):
            docs_site.stage(self.docs, self.site, self.out)

    def diagram(self, body='<rect class="diagram-paper" fill="#f3f4ee"/>'):
        return (
            '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 360 160" '
            'role="img" aria-labelledby="flow-title flow-desc">\n\n'
            '<title id="flow-title">Flow</title><desc id="flow-desc">A short summary.</desc>'
            f'{body}</svg>'
        )

    def test_stage_inlines_a_diagram_before_its_visible_description(self):
        write(self.docs, "diagrams/flow.svg", self.diagram(
            '<g class="diagram-paper"><rect fill="none"/><rect/></g>'
        ))
        markdown = '![Flow & checks](diagrams/flow.svg)\n\n1. A full description.\n'
        write(self.docs, "a.md", markdown)
        docs_site.stage(self.docs, self.site, self.out)
        staged = (self.out / "a.md").read_text()
        figure, description = staged.split("\n\n", 1)
        self.assertTrue(
            figure.startswith('<figure class="site-diagram" aria-labelledby="flow-caption"><svg')
        )
        self.assertTrue(
            figure.endswith('</svg><figcaption id="flow-caption">Flow &amp; checks</figcaption></figure>')
        )
        self.assertIn('aria-labelledby="flow-title flow-desc"', figure)
        self.assertEqual(description, "1. A full description.\n")
        self.assertEqual((self.docs / "a.md").read_text(), markdown)

    def test_stage_validates_even_unreferenced_diagrams(self):
        for svg, problem in (
            ("<svg>", "invalid XML"),
            (self.diagram().replace('<desc id="flow-desc">A short summary.</desc>', ""), "title and desc"),
            (self.diagram("<script/>"), "script"),
            (self.diagram('<text onclick="alert(1)">Run</text>'), "onclick"),
            (self.diagram('<rect href="https://example.org/asset.svg"/>'), "href"),
            (self.diagram('<rect fill="url(https://example.org/paint.svg)"/>'), "fill"),
            (self.diagram('<rect fill="red"/>'), "fill"),
            (self.diagram('<rect fill="#272819"/>'), "diagram theme class"),
            (self.diagram('<g class="diagram-mono"><rect/></g>'), "diagram theme class"),
            (self.diagram('<g class="diagram-paper"><rect fill="#272819"/></g>'), "diagram theme class"),
            (self.diagram('<rect style="fill:#fff"/>'), "style"),
            (self.diagram().replace("flow-title flow-desc", "elsewhere"), "aria-labelledby"),
            ('<!DOCTYPE svg SYSTEM "https://example.org/diagram.dtd">' + self.diagram(), "doctype"),
            ('<?xml-stylesheet href="https://example.org/diagram.css"?>' + self.diagram(), "processing instruction"),
        ):
            with self.subTest(problem=problem):
                write(self.docs, "diagrams/flow.svg", svg)
                with self.assertRaisesRegex(docs_site.DocsError, problem):
                    docs_site.stage(self.docs, self.site, self.out)

    def test_stage_reports_a_missing_diagram_but_leaves_fenced_examples(self):
        example = "![Flow](diagrams/flow.svg)\n"
        write(self.docs, "a.md", f"```markdown\n{example}```\n")
        docs_site.stage(self.docs, self.site, self.out)
        self.assertIn(example, (self.out / "a.md").read_text())
        write(self.docs, "a.md", example)
        with self.assertRaisesRegex(docs_site.DocsError, "flow.svg"):
            docs_site.stage(self.docs, self.site, self.out)


class StageSafetyTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.docs = self.root / "docs"
        self.site = self.root / "site"
        self.out = self.root / "stage"
        write(self.docs, "a.md", "x")

    def test_parent_components_are_refused_even_when_they_come_back_into_docs(self):
        write(self.site, "SUMMARY.md", "# Summary\n\n[A](../docs/a.md)\n")
        with self.assertRaises(docs_site.DocsError):
            docs_site.stage(self.docs, self.site, self.out)
        self.assertFalse((self.root / "docs" / "a.md").read_text() != "x")

    def test_absolute_paths_are_refused(self):
        write(self.site, "SUMMARY.md", f"# Summary\n\n[A]({self.docs / 'a.md'})\n")
        with self.assertRaises(docs_site.DocsError):
            docs_site.stage(self.docs, self.site, self.out)

    def test_missing_summary_is_a_docs_error(self):
        with self.assertRaises(docs_site.DocsError) as ctx:
            docs_site.stage(self.docs, self.site, self.out)
        self.assertIn("SUMMARY.md", str(ctx.exception))


class SourceCheckTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.docs = Path(self.tmp.name) / "docs"
        self.stage = Path(self.tmp.name) / "stage"
        write(self.docs, "a.md", "x")
        write(self.docs, "unlisted.md", "x")

    def test_link_to_a_staged_page_is_fine(self):
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\n[B](b.md#top)\n")
        write(self.stage, "b.md", "<!-- diataxis: reference -->\n")
        self.assertEqual(docs_site.source_problems(self.stage, self.docs), [])

    def test_link_to_a_page_that_is_not_on_the_site_is_reported(self):
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\n[U](unlisted.md)\n")
        problems = docs_site.source_problems(self.stage, self.docs)
        self.assertEqual(len(problems), 1)
        self.assertIn("unlisted.md", problems[0])
        self.assertIn("not on the site", problems[0])

    def test_link_to_a_missing_page_is_reported(self):
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\n[U](nope.md)\n")
        self.assertIn("nope.md", docs_site.source_problems(self.stage, self.docs)[0])

    def test_external_and_fragment_links_are_ignored(self):
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\n[E](https://example.org/x.md) [F](#here)\n")
        self.assertEqual(docs_site.source_problems(self.stage, self.docs), [])

    def test_links_inside_code_fences_are_ignored(self):
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\n```\n[X](nope.md)\n```\n")
        self.assertEqual(docs_site.source_problems(self.stage, self.docs), [])

    def test_links_inside_inline_code_are_ignored(self):
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\nUse `[x](nope.md)` here.\n")
        self.assertEqual(docs_site.source_problems(self.stage, self.docs), [])

    def test_angle_bracket_targets_and_reference_definitions_are_checked(self):
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\n[A](<nope.md>)\n[B][ref]\n\n[ref]: gone.md\n")
        text = "\n".join(docs_site.source_problems(self.stage, self.docs))
        self.assertIn("nope.md", text)
        self.assertIn("gone.md", text)

    def test_page_without_a_diataxis_marker_is_reported(self):
        write(self.stage, "a.md", "# A\n")
        self.assertIn("diataxis", docs_site.source_problems(self.stage, self.docs)[0])

    def test_marker_must_name_a_known_type(self):
        write(self.stage, "a.md", "<!-- diataxis: guide -->\n")
        self.assertIn("diataxis", docs_site.source_problems(self.stage, self.docs)[0])

    def test_em_dash_and_emoji_are_reported_with_line_numbers(self):
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\nfine\nbad — dash\nbad \U0001F600 face\n")
        problems = docs_site.source_problems(self.stage, self.docs)
        self.assertEqual(len(problems), 2)
        self.assertIn("a.md:3", problems[0])
        self.assertIn("a.md:4", problems[1])

    def test_summary_is_not_checked_for_a_marker(self):
        write(self.stage, "SUMMARY.md", "# Summary\n\n[A](a.md)\n")
        write(self.stage, "a.md", "<!-- diataxis: how-to -->\n")
        self.assertEqual(docs_site.source_problems(self.stage, self.docs), [])


class HtmlCheckTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.build = Path(self.tmp.name)

    def page(self, name, body, title="T"):
        write(self.build, name, PAGE.format(title=title, body=body))

    def test_local_styles_and_scripts_need_fingerprints_on_every_page(self):
        write(self.build, "assets/palette.css", "")
        write(self.build, "docs/toc.js", "")
        write(self.build, "docs/book-1234abcd.min.js", "")
        self.page("index.html", '<h1>Home</h1><link rel="stylesheet" href="/assets/palette.css">')
        self.page(
            "docs/toc.html",
            '<script src="toc.js"></script><script src="book-1234abcd.min.js"></script>'
            '<script src="https://example.org/library.js"></script>',
        )
        problems = docs_site.html_problems(self.build)
        self.assertEqual(len(problems), 2)
        self.assertIn("index.html: asset /assets/palette.css needs a fingerprint", problems)
        self.assertIn("docs/toc.html: asset toc.js needs a fingerprint", problems)

    def test_a_good_site_has_no_problems(self):
        self.page("index.html", '<h1 id="home">Home</h1><h2>Part</h2><a href="a.html#x">A</a>')
        write(self.build, "i-0123abcd.png", "x")
        self.page("a.html", '<h1>A</h1><h2 id="x">X</h2><img src="i-0123abcd.png" alt="logo">')
        self.assertEqual(docs_site.html_problems(self.build), [])

    def test_images_and_fonts_in_html_and_css_need_fingerprints(self):
        self.page(
            "docs/index.html",
            '<h1>Home</h1><img src="/assets/logo.svg?v=1" alt="Logo">'
            '<link rel="preload" as="font" href="/assets/reading.woff2">'
            '<link rel="icon" href="/favicon.ico"><link rel="apple-touch-icon" href="/apple-touch-icon.png">'
            '<a href="/assets/favicon.ico">Icon</a>',
        )
        for name in ("assets/logo.svg", "assets/reading.woff2", "assets/favicon.ico",
                     "favicon.ico", "apple-touch-icon.png"):
            write(self.build, name, "")
        write(
            self.build,
            "docs/site-0123abcd.css",
            '''@font-face { src: url("../assets/reading.woff2?#font"); }
            a { background: url(../assets/mark.webp), URL( '/assets/grain.png' ); }
            b { background: url(mark-0123abcd.svg), url(/favicon.ico), url(/apple-touch-icon.png); }
            c { background: url(https://example.org/hi.png), url(data:image/png;base64,AA==), url(#mask); }''',
        )
        self.assertCountEqual(
            docs_site.html_problems(self.build),
            [
                "docs/index.html: asset /assets/logo.svg?v=1 needs a fingerprint",
                "docs/index.html: asset /assets/reading.woff2 needs a fingerprint",
                "docs/index.html: link /assets/favicon.ico needs a fingerprint",
                "docs/site-0123abcd.css: asset ../assets/reading.woff2?#font needs a fingerprint",
                "docs/site-0123abcd.css: asset ../assets/mark.webp needs a fingerprint",
                "docs/site-0123abcd.css: asset /assets/grain.png needs a fingerprint",
            ],
        )

    def test_broken_internal_link_and_anchor_are_reported(self):
        self.page("index.html", '<h1>Home</h1><a href="gone.html">G</a><a href="a.html#nope">N</a>')
        self.page("a.html", "<h1>A</h1>")
        text = "\n".join(docs_site.html_problems(self.build))
        self.assertIn("gone.html", text)
        self.assertIn("#nope", text)

    def test_missing_lang_title_h1_and_alt_are_reported(self):
        write(self.build, "index.html", "<html><head></head><body><main><h2>x</h2><img src='a.png'></main></body></html>")
        text = "\n".join(docs_site.html_problems(self.build))
        for needle in ("lang", "title", "h1", "alt"):
            self.assertIn(needle, text)

    def test_two_h1_in_the_main_content_are_reported(self):
        self.page("index.html", "<h1>One</h1><h1>Two</h1>")
        self.assertIn("h1", "\n".join(docs_site.html_problems(self.build)))

    def test_skipped_heading_level_is_reported(self):
        self.page("index.html", "<h1>One</h1><h3>Three</h3>")
        self.assertIn("heading", "\n".join(docs_site.html_problems(self.build)))

    def test_missing_skip_link_is_reported(self):
        write(self.build, "index.html", '<html lang="en"><head><title>T</title></head><body><main id="main"><h1>H</h1></main></body></html>')
        self.assertIn("skip", "\n".join(docs_site.html_problems(self.build)))

    def test_missing_local_assets_are_reported(self):
        write(self.build, "index.html", PAGE.format(title="T", body='<h1>H</h1><img src="gone.png" alt="x"><script src="gone.js"></script><link rel="stylesheet" href="gone.css">'))
        text = "\n".join(docs_site.html_problems(self.build))
        for name in ("gone.png", "gone.js", "gone.css"):
            self.assertIn(name, text)

    def test_a_link_into_the_build_folder_is_reported(self):
        self.page("index.html", '<h1>H</h1><a href="https://github.com/x/y/edit/main/docs/../target/docs-stage/a.md">Edit</a>')
        self.assertIn("build folder", "\n".join(docs_site.html_problems(self.build)))

    def test_a_cname_file_is_reported(self):
        self.page("index.html", "<h1>H</h1>")
        write(self.build, "CNAME", "knacksack.doyled-it.com\n")
        self.assertIn("CNAME", "\n".join(docs_site.html_problems(self.build)))

    def test_links_and_assets_can_cross_between_the_landing_page_and_book(self):
        self.page("index.html", '<h1>H</h1><a href="/docs/#topic">Docs</a>')
        self.page("docs/index.html", '<h1 id="topic">Topic</h1><a href="/">Home</a>')
        self.page("docs/404.html", '<h1>Missing</h1><script src="book-1234abcd.js"></script>')
        write(self.build, "docs/book-1234abcd.js", "")
        self.assertEqual(docs_site.html_problems(self.build), [])

    def test_links_and_assets_cannot_escape_the_site(self):
        self.page("docs/index.html", '<h1>H</h1><a href="../../outside">X</a>'
                  '<script src="/../outside"></script><a href="/missing/">Missing</a>')
        problems = "\n".join(docs_site.html_problems(self.build))
        self.assertEqual(problems.count("leaves the site"), 2)
        self.assertIn("/missing/ points at a missing file", problems)


class ContrastTests(unittest.TestCase):
    def test_ratio_of_black_on_white_is_21(self):
        self.assertAlmostEqual(docs_site.contrast_ratio("#000000", "#ffffff"), 21.0, places=2)

    def test_oklch_black_and_white_match_hex(self):
        self.assertAlmostEqual(docs_site.contrast_ratio("oklch(0 0 0)", "oklch(1 0 0)"), 21.0)

    def test_short_hex_is_accepted(self):
        self.assertAlmostEqual(docs_site.contrast_ratio("#fff", "#000"), 21.0, places=2)

    def test_pairs_below_the_minimum_are_reported(self):
        css = ".light { --fg: #777777; --bg: #ffffff; }\n.coal { --fg: #ffffff; --bg: #000000; }\n"
        problems = docs_site.contrast_problems(css, [("--fg", "--bg", 4.5)], ["light", "coal"])
        self.assertEqual(len(problems), 1)
        self.assertIn(".light", problems[0])
        self.assertIn("--fg", problems[0])

    def test_missing_token_is_reported(self):
        css = ".light { --bg: #ffffff; }\n"
        problems = docs_site.contrast_problems(css, [("--fg", "--bg", 4.5)], ["light"])
        self.assertIn("--fg", problems[0])

    def test_admonition_titles_are_checked_on_the_page_background(self):
        pairs = [pair for pair in docs_site.CONTRAST_PAIRS if pair[0].startswith("--blockquote-")]
        self.assertEqual(
            set(pairs),
            {
                (f"--blockquote-{kind}-color", "--bg", 4.5)
                for kind in ("note", "tip", "important", "warning", "caution")
            },
        )

    def test_code_and_navigation_pairs_cover_their_surfaces(self):
        self.assertTrue(
            {
                ("--code-muted", "--code-bg", 4.5),
                ("--code-focus", "--code-bg", 3.0),
                ("--button-fg", "--action", 4.5),
                ("--sidebar-non-existant", "--sidebar-bg", 4.5),
                ("--sidebar-active", "--selection-bg", 4.5),
                ("--links", "--quote-bg", 4.5),
            }.issubset(docs_site.CONTRAST_PAIRS)
        )

    def test_token_may_reference_another_token(self):
        css = ".light { --a: #000; --fg: var(--a); --bg: #fff; }\n"
        self.assertEqual(docs_site.contrast_problems(css, [("--fg", "--bg", 4.5)], ["light"]), [])


class MdbookDownloadTests(unittest.TestCase):
    def test_a_download_with_the_wrong_checksum_is_refused(self):
        import io
        import tarfile
        from unittest import mock

        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
            info = tarfile.TarInfo("mdbook")
            data = b"#!/bin/sh\necho evil\n"
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
        payload = buffer.getvalue()

        class Response(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

        import contextlib

        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stderr(io.StringIO()):
            with (
                mock.patch.object(docs_site, "TOOLS", Path(tmp)),
                mock.patch.object(docs_site, "_platform", return_value="aarch64-apple-darwin"),
                mock.patch.object(docs_site.shutil, "which", return_value=None),
                mock.patch.object(docs_site.urllib.request, "urlopen", return_value=Response(payload)),
            ):
                with self.assertRaises(docs_site.DocsError) as ctx:
                    docs_site.ensure_mdbook()
            self.assertIn("checksum", str(ctx.exception))
            self.assertEqual(list(Path(tmp).rglob("mdbook")), [])

    def test_build_environment_drops_every_mdbook_override(self):
        env = docs_site.clean_environment({"PATH": "/bin", "MDBOOK_BOOK__TITLE": "x", "MDBOOK_OUTPUT__HTML__CNAME": "evil.example.org"})
        self.assertEqual(env, {"PATH": "/bin"})


GOOD_TABLE_CSS = """
#main table code:not(pre code) { white-space: nowrap; }
#main table .table-code-break { white-space: normal; overflow-wrap: anywhere; }
@container table-frame (max-width: 600px) {
    .content table, .content tr, .content td { display: block; }
}
"""


class TableCssTests(unittest.TestCase):
    def test_the_shipped_stylesheet_passes(self):
        css = (docs_site.SITE / "theme" / "knack.css").read_text(encoding="utf-8")
        self.assertEqual(docs_site.css_table_problems(css), [])

    def test_wrapping_code_and_stacked_rows_pass(self):
        self.assertEqual(docs_site.css_table_problems(GOOD_TABLE_CSS), [])

    def test_code_that_breaks_short_tokens_is_reported(self):
        css = GOOD_TABLE_CSS.replace("white-space: nowrap", "white-space: pre-wrap")
        self.assertIn("white-space: nowrap", "\n".join(docs_site.css_table_problems(css)))

    def test_missing_emergency_wrap_is_reported(self):
        css = GOOD_TABLE_CSS.replace("overflow-wrap: anywhere", "overflow-wrap: normal")
        self.assertIn("overflow-wrap: anywhere", "\n".join(docs_site.css_table_problems(css)))

    def test_missing_narrow_table_stacking_is_reported(self):
        css = GOOD_TABLE_CSS.split("@container")[0]
        self.assertIn("stack table rows", "\n".join(docs_site.css_table_problems(css)))


class TableCodeTests(unittest.TestCase):
    def test_marks_only_table_inline_code_and_preserves_escaped_text(self):
        long_token = "https://example.org/packages/source?name=example"
        short_token = "x" * (40 - len("<tag>")) + "&lt;tag&gt;"
        single = f"<code>{long_token}</code>"
        words = f"<code>--branch &lt;branch&gt;  {long_token}</code>"
        escape = f'<span class="table-code-break">{long_token}</span>'
        source = f"<p>{single}</p><table><tr><td>{single}{words}<code>{short_token}</code><pre>{single}</pre></td></tr></table>"
        expected_words = (
            '<span class="table-code-words"><span class="table-code-token">--branch</span> '
            '<span class="table-code-token">&lt;branch&gt;</span>  ' + escape + '</span>'
        )
        expected = (
            f"<p>{single}</p><table><tr><td><code>{escape}</code><code>{expected_words}</code>"
            f'<code><span class="table-code-narrow-break">{short_token}</span></code>'
            f"<pre>{single}</pre></td></tr></table>"
        )
        self.assertEqual(docs_site.mark_table_code(source), expected)


class LayoutCheckTests(unittest.TestCase):
    def build(self, tmp):
        for name in ("index.html", "wide.html", "print.html", "404.html"):
            write(tmp, f"docs/{name}", "<html></html>")
        write(tmp, "index.html", "<html></html>")

    def dom(self, items):
        import html
        import json

        return f'<html><body><pre id="result">{html.escape(json.dumps(items))}</pre></body></html>'

    def test_sideways_scrolling_is_reported_with_page_width_and_sizes(self):
        seen = {}

        def browser(binary, url, profile):
            seen["url"] = url
            return self.dom([{"w": 390, "page": "wide.html", "what": "table 2", "scroll": 610, "client": 350}])

        with tempfile.TemporaryDirectory() as tmp:
            self.build(tmp)
            problems = docs_site.layout_problems(tmp, "chrome", run_browser=browser)
        self.assertEqual(problems, ["wide.html at 390px: table 2 scrolls sideways (610px of content in 350px)"])
        self.assertTrue(seen["url"].endswith("/__layout.html"))

    def test_a_clean_run_has_no_problems(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.build(tmp)
            problems = docs_site.layout_problems(tmp, "chrome", run_browser=lambda *a: self.dom([]))
        self.assertEqual(problems, [])

    def test_header_offset_is_reported_with_page_width_and_sidebar_state(self):
        issue = {"w": 320, "page": "docs/index.html", "what": "header with sidebar visible", "top": 96}
        with tempfile.TemporaryDirectory() as tmp:
            self.build(tmp)
            problems = docs_site.layout_problems(tmp, "chrome", run_browser=lambda *a: self.dom([issue]))
        self.assertEqual(problems, ["docs/index.html at 320px: header with sidebar visible starts at 96px instead of 0px"])

    def test_the_harness_lists_landing_and_book_pages_and_all_widths_but_not_print_or_404(self):
        captured = {}

        def browser(binary, url, profile):
            import urllib.request

            captured["harness"] = urllib.request.urlopen(url).read().decode()
            return self.dom([])

        with tempfile.TemporaryDirectory() as tmp:
            self.build(tmp)
            docs_site.layout_problems(tmp, "chrome", run_browser=browser)
        harness = captured["harness"]
        self.assertIn('["docs/index.html", "docs/wide.html", "index.html"]', harness)
        self.assertIn("[320, 390, 820, 1080, 1440, 1920]", harness)

    def test_a_browser_that_prints_no_result_is_an_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.build(tmp)
            with self.assertRaises(docs_site.DocsError):
                docs_site.layout_problems(tmp, "chrome", run_browser=lambda *a: "<html></html>")

    def test_browser_is_taken_from_the_chrome_variable(self):
        self.assertEqual(docs_site.find_browser({"CHROME": sys.executable}), sys.executable)
        self.assertIsNone(docs_site.find_browser({"CHROME": "/no/such/browser"}))


class OutputTests(unittest.TestCase):
    def test_all_legacy_urls_redirect_to_the_book(self):
        legacy_pages = (
            "404", "authoring", "checksum", "commands", "concepts", "doctor-adopt",
            "environment", "executable-parts", "getting-started", "install", "lock",
            "manage-packages", "manifest", "migrate", "planned", "registry-deploy",
            "registry-index", "registry-keys", "registry-mirror", "registry-service",
            "registry-staging-checklist", "resolution", "sandbox", "toc", "try-local-changes",
        )
        expected = ["/index.html /docs/index.html 301"]
        expected.extend(
            f"/{page}{suffix} /docs/{page}.html 301"
            for page in legacy_pages
            for suffix in (".html", "", "/")
        )
        redirects = (docs_site.SITE / "_redirects").read_text(encoding="utf-8")
        rules = [line for line in redirects.splitlines() if line and not line.startswith("#")]
        self.assertCountEqual(rules, expected)

    def test_build_stages_the_root_files_next_to_the_book(self):
        with tempfile.TemporaryDirectory() as tmp:
            build = Path(tmp) / "site"
            write(build, "stale.html", "previous build")

            def mdbook(command, **kwargs):
                self.assertEqual(command, ["mdbook", "build", str(docs_site.SITE)])
                write(
                    build,
                    "docs/index.html",
                    '<link href="/assets/chrome.css" rel="stylesheet"><img src="/assets/logo.svg" alt="">',
                )
                write(build, "docs/book-1234abcd.js", "mdBook resource")
                return subprocess.CompletedProcess(command, 0)

            with (
                patch.object(docs_site, "BUILD", build),
                patch.object(docs_site, "cmd_stage", return_value=True),
                patch.object(docs_site, "ensure_mdbook", return_value="mdbook"),
                patch.object(docs_site.subprocess, "run", side_effect=mdbook),
                patch.object(docs_site, "cmd_check", return_value=True) as check,
            ):
                self.assertTrue(docs_site.cmd_build())
                check.assert_called_once_with()
            self.assertFalse((build / "stale.html").exists())
            chrome, = (build / "assets").glob("chrome-*.css")
            font, = (build / "assets/fonts").glob("atkinson-next-*.woff2")
            logo, = (build / "assets").glob("logo-*.svg")
            favicon, = (build / "assets").glob("favicon-32-*.png")
            touch_icon, = (build / "assets").glob("apple-touch-icon-*.png")
            self.assertIn(f'url("/assets/fonts/{font.name}")', chrome.read_text())
            for name in ("index.html", "404.html"):
                self.assertIn(f'href="/assets/{favicon.name}"', (build / name).read_text())
            page = (build / "docs/index.html").read_text()
            self.assertIn(f'href="/assets/{chrome.name}"', page)
            self.assertIn(f'src="/assets/{logo.name}"', page)
            for path in (chrome, font, logo, favicon, touch_icon):
                self.assertIn(hashlib.sha256(path.read_bytes()).hexdigest()[:8], path.name)
            self.assertFalse((build / "assets/chrome.css").exists())
            self.assertEqual((build / "apple-touch-icon.png").read_bytes(), touch_icon.read_bytes())
            self.assertEqual((build / "favicon.ico").read_bytes()[:6], b"\x00\x00\x01\x00\x02\x00")
            headers = (build / "_headers").read_text()
            self.assertIn("/*\n  Cache-Control: no-cache\n", headers)
            self.assertIn(f"/assets/{chrome.name}\n  ! Cache-Control\n  Cache-Control: public, max-age=31536000, immutable", headers)
            self.assertIn("/docs/book-1234abcd.js\n  ! Cache-Control\n", headers)
            self.assertNotIn("/apple-touch-icon.png\n", headers)
            self.assertEqual((build / "_redirects").read_bytes(), (docs_site.SITE / "_redirects").read_bytes())

    def test_legacy_redirects_need_a_built_book_and_valid_targets(self):
        with tempfile.TemporaryDirectory() as tmp:
            build = Path(tmp) / "site"
            redirects = write(tmp, "source_redirects", "/commands.html /docs/commands.html 301\n")
            self.assertIn("missing docs/index.html", docs_site.output_problems(build, redirects))
            write(build, "index.html", "")
            write(build, "404.html", "")
            write(build, "docs/index.html", "")
            write(build, "_redirects", redirects.read_text())
            self.assertEqual(
                docs_site.output_problems(build, redirects),
                ["invalid legacy redirect: /commands.html /docs/commands.html 301"],
            )
            write(build, "docs/commands.html", "")
            self.assertEqual(docs_site.output_problems(build, redirects), [])


class WorkerConfigTests(unittest.TestCase):
    """wrangler.jsonc must serve exactly the folder the build writes."""

    def config(self):
        text = (docs_site.REPO / "wrangler.jsonc").read_text(encoding="utf-8")
        lines = [line for line in text.splitlines() if not line.lstrip().startswith("//")]
        return json.loads("\n".join(lines))

    def test_assets_directory_is_the_build_folder(self):
        directory = (docs_site.REPO / self.config()["assets"]["directory"]).resolve()
        self.assertEqual(directory, docs_site.BUILD.resolve())

    def test_the_worker_is_assets_only_with_the_404_page(self):
        config = self.config()
        self.assertEqual(config["name"], "knacksack-docs")
        self.assertNotIn("main", config)
        self.assertEqual(config["assets"]["not_found_handling"], "404-page")
        self.assertRegex(config["compatibility_date"], r"^\d{4}-\d{2}-\d{2}$")


if __name__ == "__main__":
    unittest.main()
