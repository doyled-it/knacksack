"""Verify checksum vectors from a Markdown spec or a JSON description file."""

import hashlib
import json
from pathlib import Path
import re
import sys


TAGS = {"tree": b"knacksack-tree-v1\0", "exec": b"knacksack-exec-v1\0"}


def checksum(domain, entries):
    """Return the checksum of framed entries in UTF-8 path order."""
    paths = {}
    for entry in entries:
        path = entry["path"]
        segments = path.split("/")
        if (
            re.match(r"^[A-Za-z]:/", path)
            or any(segment in {"", ".", "..", ".git"} for segment in segments)
            or "\\" in path
            or "\0" in path
        ):
            raise ValueError(f"invalid path {path!r}")
        encoded = path.encode("utf-8")
        if encoded in paths:
            raise ValueError(f"duplicate path {path!r}")
        kind = entry["kind"]
        if kind not in {"f", "x", "l"}:
            raise ValueError(f"invalid kind {kind!r}")
        paths[encoded] = (kind.encode("ascii"), bytes.fromhex(entry["bytes_hex"]))

    digest = hashlib.sha256(TAGS[domain])
    for path, (kind, content) in sorted(paths.items()):
        segments = path.split(b"/")
        if any(b"/".join(segments[:i]) in paths for i in range(1, len(segments))):
            raise ValueError(f"directory prefix conflicts with {path!r}")
        digest.update(kind)
        for field in (path, content):
            digest.update(len(field).to_bytes(8, "big"))
            digest.update(field)
    return "sha256:" + digest.hexdigest()


def read_vectors(text):
    if text.lstrip().startswith(("{", "[")):
        data = json.loads(text)
        yield from data if isinstance(data, list) else [data]
        return

    _, *blocks = text.split("```checksum-vector")
    for block in blocks:
        payload, fence, _ = block.partition("```")
        if not fence:
            raise ValueError("unclosed checksum vector")
        yield json.loads(payload)


def main():
    args = sys.argv[1:]
    if len(args) > 1:
        print(f"usage: {sys.argv[0]} [VECTOR_FILE]", file=sys.stderr)
        return 1

    path = Path(args[0]) if args else Path(__file__).with_name("checksum.md")
    name = str(path)
    try:
        count = 0
        for vector in read_vectors(path.read_text(encoding="utf-8")):
            name = vector["name"]
            actual = checksum(vector["domain"], vector["entries"])
            expected = vector["checksum"]
            if actual != expected:
                print(f"{name}: expected {expected}, got {actual}", file=sys.stderr)
                return 1
            count += 1
        if not count:
            raise ValueError("no checksum vectors found")
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        print(f"{name}: {error}", file=sys.stderr)
        return 1

    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
