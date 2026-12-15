## Screen inspection (author's pass, before gate S)

Pages were opened from the built site at 390 px (phone), 820 px (tablet) and 1280 px (desktop), in light and in dark through `prefers-color-scheme`, in Chromium. At 390 px every page was measured for horizontal page overflow: none had any. Screenshots are kept outside the repository. The accessibility checks that run in CI are structural (`lang`, `title`, one `h1` in `main`, heading order, image alt text, skip link, internal links and anchors, local assets) plus the contrast ratio of every colour pair the theme uses, in both themes. Gate S adds the reader's own inspection and a browser accessibility audit on top of these.

## What read badly, and what changed

- Fixed: mdBook's default template gave every page two `h1` headings (the title bar and the page) and no skip link. The title bar is now a plain element, and a skip link leads to `main`.
- Fixed: five built-in themes, of which Coal, Navy and Ayu fell below 4.5:1 for link text and some code colours. The site now offers Light and Coal (and Auto, which follows the system), with palettes whose pairs are checked by `scripts/docs_site.py`. The check also covers the blockquote alert colours and the dimmed sidebar entries, which the first version missed.
- Fixed: code blocks wider than a phone were cut off with no scrollbar, and could not be reached with the keyboard, because the scrolling element was the inner `code` element. Code blocks and tables that scroll now get a keyboard stop and a label. The table keeps its own semantics: the focus stop is on the wrapper mdBook puts around it.
- Fixed: the sidebar numbered chapters 1 to 16 across the parts, which read like steps of one procedure. Section numbers are off.
- Fixed: the tutorial said `ks` treats a Git root as a project edge but not that `ks add` refuses to run inside a package folder, so a reader who stayed in `hello-skill` hit an error with no explanation on the page.
- Fixed: the commands page defined a project as a folder with a `ks.toml`. A project needs `[dependencies]` or a lock. A package folder is not one.
- Not changed: on a phone, a flag such as `--tag` in running text can wrap after its first hyphen. Keeping every inline code span on one line would push long ones such as URLs off the screen.
- Not changed: the browser console logs a warning for each `checksum-vector` and `executable-parts-vector` block on the format pages, because the highlighter does not know those names. The blocks render as plain text.
- Not changed: the tutorial and how-to pages show a command and its output in two boxes. It keeps the command copyable without a prompt character.
