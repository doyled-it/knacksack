"""Rebuild the favicons from the Buckled Pack mark.

Run with uv run --no-project --with resvg-py==0.6.0 python -I scripts/docs_icons.py.
"""

from pathlib import Path
from struct import pack

from resvg_py import svg_to_bytes


def main():
    assets = Path(__file__).resolve().parents[1] / "site" / "assets"
    mark = (assets / "logo.svg").read_bytes()
    (assets / "favicon.svg").write_bytes(mark)
    fallback = []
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
        if size < 180:
            fallback.append((size, png))

    # An ICO directory can point directly to PNG payloads.
    directory = bytearray(pack("<3H", 0, 1, len(fallback)))
    offset = len(directory) + 16 * len(fallback)
    for size, png in fallback:
        directory.extend(pack("<4B2H2I", size, size, 0, 0, 1, 32, len(png), offset))
        offset += len(png)
    payload = b"".join(png for _, png in fallback)
    (assets / "favicon.ico").write_bytes(directory + payload)


if __name__ == "__main__":
    main()
