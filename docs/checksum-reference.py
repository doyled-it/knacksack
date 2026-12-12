"""Verify checksum and executable-parts vectors from Markdown or JSON."""

import hashlib
import json
import re
import sys
from pathlib import Path

TAGS = {"tree": b"knacksack-tree-v1\0", "exec": b"knacksack-exec-v1\0"}
SEGMENT_ERRORS = {
    "": "EmptySegment",
    ".": "DotSegment",
    "..": "DotDotSegment",
    ".git": "GitSegment",
}


class ChecksumError(ValueError):
    def __init__(self, kind, path):
        super().__init__(f"{kind}: {path!r}")
        self.kind = kind


def validate_path(path):
    if not path:
        raise ChecksumError("EmptyPath", path)
    if path.startswith("/") or re.match(r"^[A-Za-z]:/", path):
        raise ChecksumError("AbsolutePath", path)
    if "\\" in path:
        raise ChecksumError("Backslash", path)
    if "\0" in path:
        raise ChecksumError("Nul", path)
    for segment in path.split("/"):
        if segment in SEGMENT_ERRORS:
            raise ChecksumError(SEGMENT_ERRORS[segment], path)


def checksum(domain, entries):
    """Return the checksum of framed entries in UTF-8 path order."""
    entries = sorted(entries, key=lambda entry: entry["path"].encode("utf-8"))
    paths = {entry["path"] for entry in entries}
    digest = hashlib.sha256(TAGS[domain])
    previous = None
    for entry in entries:
        path = entry["path"]
        validate_path(path)
        if path == previous:
            raise ChecksumError("DuplicatePath", path)
        previous = path
        segments = path.split("/")
        if any("/".join(segments[:i]) in paths for i in range(1, len(segments))):
            raise ChecksumError("DirectoryPrefix", path)
        kind = entry["kind"]
        if kind not in {"f", "x", "l"}:
            raise ValueError(f"invalid kind {kind!r}")
        digest.update(kind.encode("ascii"))
        for field in (path.encode("utf-8"), bytes.fromhex(entry["bytes_hex"])):
            digest.update(len(field).to_bytes(8, "big"))
            digest.update(field)
    return "sha256:" + digest.hexdigest()


def read_vectors(text):
    if text.lstrip().startswith(("{", "[")):
        data = json.loads(text)
        yield from data if isinstance(data, list) else [data]
        return

    _, *blocks = re.split(r"```(?:checksum-vector|executable-parts-vector)", text)
    for block in blocks:
        payload, fence, _ = block.partition("```")
        if not fence:
            raise ValueError("unclosed checksum vector")
        yield json.loads(payload)


def verify_executable_parts(vector):
    selected = [
        entry
        for entry in vector["entries"]
        if entry["kind"] == "x"
        or entry["path"].startswith(("hooks/", "bin/", "scripts/", "mcp/"))
    ]
    paths = sorted(
        (entry["path"] for entry in selected), key=lambda path: path.encode("utf-8")
    )
    expected = vector["selected"]
    if paths != expected:
        raise ValueError(f"expected selected paths {expected!r}, got {paths!r}")
    actual = checksum("exec", selected)
    expected = vector["checksum"]
    if actual != expected:
        raise ValueError(f"expected checksum {expected}, got checksum {actual}")


def main():
    args = sys.argv[1:]
    if len(args) > 1:
        print(f"usage: {sys.argv[0]} [VECTOR_FILE]", file=sys.stderr)
        return 1

    path = Path(args[0]) if args else Path(__file__).with_name("checksum.md")
    name = str(path)
    try:
        count = 0
        executable_names = []
        for vector in read_vectors(path.read_text(encoding="utf-8")):
            name = vector["name"]
            if "selected" in vector:
                verify_executable_parts(vector)
                executable_names.append(name)
                count += 1
                continue
            expected_field = "checksum" if "checksum" in vector else "expect_error"
            expected = vector[expected_field]
            try:
                actual = checksum(vector["domain"], vector["entries"])
            except ChecksumError as error:
                actual_field, actual = "expect_error", error.kind
            else:
                actual_field = "checksum"
            if (actual_field, actual) != (expected_field, expected):
                print(
                    f"{name}: expected {expected_field} {expected}, got {actual_field} {actual}",
                    file=sys.stderr,
                )
                return 1
            count += 1
        if path.name == "executable-parts.md":
            expected_names = ["P1", "P2", "P3", "P4", "P5", "P6"]
            if executable_names != expected_names:
                name = str(path)
                raise ValueError(
                    f"expected executable parts vectors {expected_names!r}, got {executable_names!r}"
                )
        if not count:
            raise ValueError("no checksum vectors found")
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        print(f"{name}: {error}", file=sys.stderr)
        return 1

    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
