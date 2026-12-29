"""Rebuild the favicons from the Buckled Pack mark.

Run with uv run --no-project --with resvg-py==0.6.0 python -I scripts/docs_icons.py.
"""

from pathlib import Path

from resvg_py import svg_to_bytes


def main():
    assets = Path(__file__).resolve().parents[1] / "site" / "assets"
    mark = (assets / "logo.svg").read_bytes()
    (assets / "favicon.svg").write_bytes(mark)
    for name, size in (
        ("favicon-16.png", 16),
        ("favicon-32.png", 32),
        ("apple-touch-icon.png", 180),
    ):
        # A light tile keeps the static fallbacks legible on dark tab strips.
        png = svg_to_bytes(
            svg_string=mark.decode(),
            width=size,
            height=size,
            background="#f3f4ee",
            skip_system_fonts=True,
        )
        (assets / name).write_bytes(png)


if __name__ == "__main__":
    main()
