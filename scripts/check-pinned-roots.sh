#!/bin/sh
set -eu

case $# in
    0) file=crates/knacksack/src/registry_client/pinned.rs ;;
    2)
        if [ "$1" != --file ]; then
            printf 'Usage: %s [--file PATH]\n' "$0" >&2
            exit 2
        fi
        file=$2
        ;;
    *)
        printf 'Usage: %s [--file PATH]\n' "$0" >&2
        exit 2
        ;;
esac

exec python3 -I - "$file" <<'PY'
import base64
import binascii
import ipaddress
import os
from pathlib import Path
import re
import sys
from urllib.parse import urlsplit


def pinned_block(text):
    lines = text.splitlines()
    begin = [i for i, line in enumerate(lines) if line.strip() == "// BEGIN PINNED"]
    end = [i for i, line in enumerate(lines) if line.strip() == "// END PINNED"]
    if len(begin) != 1 or len(end) != 1 or begin[0] >= end[0]:
        raise ValueError("expected one ordered BEGIN PINNED and END PINNED marker pair")
    return "\n".join(
        line for line in lines[begin[0] + 1 : end[0]] if not line.lstrip().startswith("//")
    )


def read_constants(block):
    string = r'"([^"\\\r\n]*)"'
    entry = rf"\(\s*{string}\s*,\s*{string}\s*,?\s*\)"
    client = rf"(?:None|Some\(\s*{string}\s*\))"
    constants = re.fullmatch(
        rf'\s*pub const URL:\s*&str\s*=\s*{string}\s*;\s*'
        r'pub const ROOT_KEYS:\s*&\[\(\s*&str\s*,\s*&str\s*\)\]\s*=\s*&\[([^\]]*)\]\s*;\s*'
        rf'pub const OIDC_AUDIENCE:\s*&str\s*=\s*{string}\s*;\s*'
        rf'pub const OAUTH_CLIENT_ID:\s*Option<&str>\s*=\s*{client}\s*;\s*',
        block,
    )
    if constants is None:
        raise ValueError("expected URL, ROOT_KEYS, OIDC_AUDIENCE and OAUTH_CLIENT_ID literals inside the markers")
    url, roots, audience, client_id = constants.groups()
    if not re.fullmatch(rf"\s*(?:{entry}\s*(?:,\s*{entry}\s*)*,?\s*)?", roots):
        raise ValueError("ROOT_KEYS must be an array of literal key id and public key pairs")
    return url, re.findall(entry, roots), audience, client_id


def check_url(url):
    invalid = "URL must be a valid HTTPS registry URL"
    try:
        parts = urlsplit(url)
        host = (parts.hostname or "").removesuffix(".")
        port = parts.port
    except ValueError:
        return invalid
    if (
        parts.scheme != "https"
        or not host
        or port == 0
        or "@" in parts.netloc
        or any(c in url for c in "\\?#")
        or any(not 33 <= ord(c) <= 126 for c in url)
    ):
        return invalid
    try:
        ipaddress.ip_address(host)
    except ValueError:
        # Older URL parsers also accept abbreviated, hexadecimal and octal IPv4.
        ip_literal = all(re.fullmatch(r"(?:[0-9]+|0x[0-9a-f]+)", label) for label in host.split("."))
    else:
        ip_literal = True
    reserved = ("example.com", "example.net", "example.org", "example", "invalid", "localhost", "test")
    if ip_literal or "." not in host or any(host == name or host.endswith("." + name) for name in reserved):
        return "URL host must be a production hostname"
    if any(not re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label) for label in host.split(".")):
        return invalid
    return None


def check_roots(roots, forbidden):
    if len(roots) < 2:
        yield "ROOT_KEYS must contain at least two entries"
    seen_ids = set()
    seen_keys = set()
    for i, (key_id, public) in enumerate(roots, 1):
        entry = f"ROOT_KEYS entry {i}"
        if not key_id or any(c.isspace() or not c.isprintable() or c in ":," for c in key_id):
            yield f"{entry} has an invalid key id"
        if key_id in seen_ids:
            yield f"{entry} has a duplicate key id"
        seen_ids.add(key_id)
        try:
            decoded = base64.b64decode(public, validate=True)
        except (binascii.Error, ValueError):
            decoded = b""
        if len(decoded) != 32 or base64.b64encode(decoded).decode("ascii") != public:
            yield f"{entry} must encode exactly 32 bytes of base64"
        else:
            if decoded in seen_keys:
                yield f"{entry} has a duplicate public key"
            seen_keys.add(decoded)
        if key_id in forbidden or public in forbidden:
            yield f"{entry} matches KS_FORBIDDEN_KEYS"


def main():
    try:
        url, roots, audience, client_id = read_constants(pinned_block(Path(sys.argv[1]).read_text(encoding="utf-8")))
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1

    forbidden = os.environ.get("KS_FORBIDDEN_KEYS", "")
    errors = list(check_roots(roots, set(forbidden.split())))
    if "," in forbidden:
        errors.append("KS_FORBIDDEN_KEYS entries must be space-separated")
    if error := check_url(url):
        errors.insert(0, error)
    if audience != "knacksack-registry":
        errors.append("OIDC_AUDIENCE must be knacksack-registry")
    if not client_id or not client_id.strip():
        errors.append("OAUTH_CLIENT_ID must be Some with a non-empty production client ID")
    for error in errors:
        print(error, file=sys.stderr)
    return int(bool(errors))


sys.exit(main())
PY
