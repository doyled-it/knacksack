"""Verify checksum and executable-parts vectors from Markdown or JSON."""

import hashlib
import json
import math
import re
import sys
import unicodedata
from collections import deque
from itertools import chain
from pathlib import Path

TAGS = {"tree": b"knacksack-tree-v1\0", "exec": b"knacksack-exec-v2\0"}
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
        for field in (path.encode("utf-8"), entry_bytes(entry)):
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


MANIFESTS = (".claude-plugin/plugin.json", ".codex-plugin/plugin.json")
MANIFEST_INERT = {
    "name",
    "version",
    "description",
    "author",
    "homepage",
    "repository",
    "license",
    "keywords",
    "interface",
    "skills",
    "commands",
    "agents",
    "dependencies",
    "hooks",
    "mcpServers",
    "lspServers",
    "monitors",
}
MCP_FILES = (".mcp.json", ".codex-mcp.json")
COMMAND_SETTINGS = ("statusLine", "subagentStatusLine")
TEXT_AND_IMAGES = {
    "rst",
    "adoc",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "svg",
    "webp",
    "ico",
    "pdf",
}
ASCII_LOWER = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz")
INERT_PREFIXES = ("license", "copying", "notice", "authors", "changelog", "readme")
INERT_NAMES = {".gitignore", ".gitattributes", ".editorconfig"}
MARKETPLACES = {".claude-plugin/marketplace.json", ".agents/plugins/marketplace.json"}


def entry_bytes(entry):
    if "text" in entry:
        return entry["text"].encode("utf-8")
    return bytes.fromhex(entry["bytes_hex"])


def framed(field):
    return len(field).to_bytes(8, "big") + field


def strict_json(raw):
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError(f"duplicate JSON key {key!r}")
            result[key] = value
        return result

    def reject(text):
        raise ValueError(f"invalid JSON number {text!r}")

    value = json.loads(
        raw.decode("utf-8-sig"),
        object_pairs_hook=unique,
        parse_int=lambda text: -0.0 if text == "-0" else int(text),
        parse_constant=reject,
    )
    # Reject unpaired surrogates even where the field is inert.
    json.dumps(value, ensure_ascii=False, allow_nan=False).encode("utf-8")
    return value


def canonical_json(value):
    def quoted(text):
        result = ['"']
        for char in text:
            if char in {'"', "\\"}:
                result.append("\\" + char)
            elif ord(char) < 32:
                result.append(f"\\u{ord(char):04x}")
            else:
                result.append(char)
        return "".join(result) + '"'

    def encode(item):
        if isinstance(item, dict):
            fields = sorted(item, key=lambda key: key.encode("utf-8"))
            return (
                "{"
                + ",".join(quoted(key) + ":" + encode(item[key]) for key in fields)
                + "}"
            )
        if isinstance(item, (tuple, list)):
            return "[" + ",".join(map(encode, item)) + "]"
        if isinstance(item, str):
            return quoted(item)
        if (
            isinstance(item, float)
            or type(item) is int
            and not -(2**63) <= item < 2**63
        ):
            raise ValueError("expected a signed 64-bit JSON integer")
        return json.dumps(item, allow_nan=False)

    return encode(value).encode("utf-8")


SIMPLE_FOLD_EXCEPTIONS = str.maketrans(
    {
        "µ": "μ",
        "ſ": "s",
        "\u0345": "ι",
        "ς": "σ",
        "ϐ": "β",
        "ϑ": "θ",
        "ϕ": "φ",
        "ϖ": "π",
        "ϰ": "κ",
        "ϱ": "ρ",
        "ϵ": "ε",
        "ᲀ": "в",
        "ᲁ": "д",
        "ᲂ": "о",
        "ᲃ": "с",
        "ᲄ": "т",
        "ᲅ": "т",
        "ᲆ": "ъ",
        "ᲇ": "ѣ",
        "ᲈ": "ꙋ",
        "\u1c89": "\u1c8a",
        "ẛ": "ṡ",
        "ι": "ι",
        "ΐ": "ΐ",
        "ΰ": "ΰ",
        "ﬅ": "ﬆ",
    }
    | {chr(cp): chr(cp - 8) for cp in range(0x13F8, 0x13FE)}
    | {chr(cp): chr(cp - 0x97D0) for cp in range(0xAB70, 0xABC0)}
)


def folded_path(path):
    normalized = unicodedata.normalize("NFC", path).lower()
    return unicodedata.normalize("NFC", normalized.translate(SIMPLE_FOLD_EXCEPTIONS))


def link_resolver(tree):
    directories = {""}
    for path in tree:
        while "/" in path:
            path = path.rsplit("/", 1)[0]
            directories.add(path)

    def target_parts(link):
        target = entry_bytes(link).decode("utf-8")
        if (
            not target
            or target.startswith("/")
            or re.search(r"^[A-Za-z]:|[\\\x00]", target)
        ):
            raise ValueError("unresolved symlink")
        return target.split("/")

    def resolve(link):
        current = folded_path(link["path"]).rpartition("/")[0]
        pending = deque(target_parts(link))
        remaining_links = 39
        while pending:
            if current in tree:
                return None
            segment = pending.popleft()
            if segment in ("", "."):
                continue
            if segment == "..":
                if not current:
                    return None
                current = current.rpartition("/")[0]
                continue
            current = "/".join(filter(None, (current, folded_path(segment))))
            entry = tree.get(current)
            if entry is None:
                if current not in directories:
                    return None
            elif entry["kind"] == "l":
                if not remaining_links:
                    return None
                remaining_links -= 1
                pending.extendleft(reversed(target_parts(entry)))
                current = current.rpartition("/")[0]
        return current

    return resolve


def linked_paths(entries):
    tree = {folded_path(entry["path"]): entry for entry in entries}
    resolve = link_resolver(tree)
    targets = set()
    for entry in entries:
        if entry["kind"] == "l":
            try:
                target = resolve(entry)
            except ValueError:
                continue
            if target is not None:
                targets.add(target)
    return {
        entry["path"]
        for path, entry in tree.items()
        if path in targets or any(target in targets for target in parent_paths(path))
    }


def parent_paths(path):
    while path:
        path = path.rpartition("/")[0]
        yield path


def document_basename(name):
    stem, dot, extension = name.rpartition(".")
    if not dot or extension not in {"md", "mdx", "txt", "rst", "adoc"}:
        stem = name
    return any(
        stem.startswith(prefix)
        and re.fullmatch(r"(?:[-_][a-z0-9_-]*)?", stem[len(prefix) :])
        for prefix in INERT_PREFIXES
    )


def name_strings(value):
    if isinstance(value, str):
        yield folded_path(value)
    elif isinstance(value, dict):
        for item in value.values():
            yield from name_strings(item)
    elif isinstance(value, list):
        for item in value:
            yield from name_strings(item)


def shared_entry(entry, loaded, linked, strings):
    if entry["kind"] != "f" or entry["path"] in linked:
        return entry
    actual = entry["path"]
    path = actual.translate(ASCII_LOWER)
    name = path.rsplit("/", 1)[-1]
    suffix = name.rpartition(".")[2] if "." in name else ""
    markdown = suffix in {"md", "mdx"}
    inert_candidate = (
        actual in loaded
        or markdown
        or suffix in TEXT_AND_IMAGES
        or name in INERT_NAMES
        or path in MARKETPLACES
        or path == "ks.toml"
        or document_basename(name)
    )
    if not inert_candidate:
        return entry
    folded = folded_path(actual)
    basename = folded.rsplit("/", 1)[-1]
    if any(folded in text or basename in text for text in strings):
        return entry
    if not markdown or actual in loaded:
        return None

    block = markdown_frontmatter(entry_bytes(entry))
    if block is not None and (
        b"\\" in block or b"hooks" in block.lower() or b"mcpservers" in block.lower()
    ):
        return {"path": actual, "kind": "f", "bytes_hex": block.hex()}
    return None


MARKDOWN_LINE_BREAK = re.compile(rb"\r\n|[\r\n\v\f]|\xc2\x85|\xe2\x80[\xa8\xa9]")
UNICODE_WHITESPACE = (
    " \t\r\n\v\f\x85\xa0\u1680\u2000\u2001\u2002\u2003\u2004\u2005"
    "\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000"
)


def trimmed_line(line):
    try:
        return line.decode("utf-8").strip(UNICODE_WHITESPACE)
    except UnicodeDecodeError:
        return ""


def markdown_frontmatter(raw):
    raw = raw.removeprefix(b"\xef\xbb\xbf")
    breaks = MARKDOWN_LINE_BREAK.finditer(raw)
    opening = next(breaks, None)
    if opening is None or not raw.startswith(b"---"):
        return None
    start = opening.end()
    line = start
    for boundary in breaks:
        if trimmed_line(raw[line : boundary.start()]).startswith("---"):
            return raw[start:line]
        line = boundary.end()
    if trimmed_line(raw[line:]).startswith("---"):
        return raw[start:line]
    return raw[start:]


def mentions_hooks(block):
    return block is not None and (b"\\" in block or b"hooks" in block.lower())


# The vectors use scalar keys, block mappings and sequences, and YAML flow
# collections. Keep this reader independent of the crate and of PyYAML.
YAML_QUOTED = re.compile(r'"(?:[^"\\]|\\.)*"' r"|'(?:[^']|'')*'")
YAML_FLOAT = re.compile(r"[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?")


def yaml_positions(text, delimiter):
    stack = []
    index = 0
    while index < len(text):
        char = text[index]
        if char in "\"'" and (index == 0 or text[index - 1] in " \t:{[,"):
            quoted = YAML_QUOTED.match(text, index)
            if not quoted:
                raise ValueError("invalid frontmatter YAML quote")
            index = quoted.end()
            continue
        if char == "#" and (index == 0 or text[index - 1].isspace()):
            if delimiter == "#" and not stack:
                yield index
            break
        if char == delimiter and not stack:
            yield index
        if char in "[{":
            stack.append("]" if char == "[" else "}")
        elif char in "]}" and (not stack or stack.pop() != char):
            raise ValueError("invalid frontmatter YAML collection")
        index += 1
    if stack:
        raise ValueError("invalid frontmatter YAML collection")


def yaml_pair(text, flow=False):
    for index in yaml_positions(text, ":"):
        key = text[:index].strip()
        after = text[index + 1 :]
        if not after or after[0].isspace() or flow and key.startswith(("'", '"')):
            return key, after.strip()
    return None


def yaml_scalar(text, under_hooks):
    if text.startswith(("'", '"')):
        if not YAML_QUOTED.fullmatch(text):
            raise ValueError("invalid frontmatter YAML quote")
        if text[0] == "'":
            return text[1:-1].replace("''", "'")
        escapes = dict(
            zip('0abtnvfre /\\"N_LP', '\0\a\b\t\n\v\f\r\x1b /\\"\x85\xa0\u2028\u2029')
        )

        def unescape(match):
            escape = match[1]
            if escape[0] in "xuU":
                return chr(int(escape[1:], 16))
            if escape not in escapes:
                raise ValueError("invalid frontmatter YAML escape")
            return escapes[escape]

        return re.sub(
            r"\\(x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8}|.)",
            unescape,
            text[1:-1],
        )
    if text in {"", "~", "null", "Null", "NULL"}:
        return None
    if text in {"true", "True", "TRUE", "false", "False", "FALSE"}:
        return text.lower() == "true"
    if re.fullmatch(r"[+-]?[0-9]+|0x[0-9a-fA-F]+|0o[0-7]+", text):
        number = int(text, 0) if text.startswith(("0x", "0o")) else int(text)
        if -(1 << 63) <= number < (1 << 63):
            return number
        if under_hooks:
            raise ValueError("integer exceeds signed 64-bit range")
    if YAML_FLOAT.fullmatch(text):
        if under_hooks:
            raise ValueError("floats are not supported under hooks")
        number = float(text)
        return (
            str(int(number))
            if math.isfinite(number) and number.is_integer()
            else str(number)
        )
    if text in {
        ".inf",
        ".Inf",
        ".INF",
        "+.inf",
        "+.Inf",
        "+.INF",
        "-.inf",
        "-.Inf",
        "-.INF",
        ".nan",
        ".NaN",
        ".NAN",
    }:
        if under_hooks:
            raise ValueError("floats are not supported under hooks")
        return text.lstrip("+").lower()
    return text


class FrontmatterYaml:
    def __init__(self, block):
        self.lines = deque()
        if len(block) > 1024 * 1024:
            raise ValueError("frontmatter exceeds the byte limit")
        text = block.decode("utf-8")
        if "\ufeff" in text:
            raise ValueError("byte order mark inside frontmatter is not supported")
        if any(char in text for char in "\v\f\x85\u2028\u2029"):
            raise ValueError("ambiguous line break in frontmatter")
        document_ended = False
        for line in re.split(r"\r\n|\r|\n", text):
            stripped = line.lstrip(" ")
            comment = next(yaml_positions(stripped, "#"), len(stripped))
            token = stripped[:comment].rstrip()
            if not token:
                continue
            if document_ended:
                raise ValueError("more than one YAML document in frontmatter")
            if token == "..." and line == stripped:
                document_ended = True
            else:
                self.lines.append((len(line) - len(stripped), token))

    def parse(self):
        if not self.lines:
            return None
        value = self.block(self.lines[0][0], 0, False)
        if self.lines:
            raise ValueError("invalid frontmatter YAML indentation")
        return value

    @staticmethod
    def sequence(text):
        return text == "-" or text.startswith("- ")

    @staticmethod
    def check_depth(depth):
        if depth >= 16:
            raise ValueError("frontmatter nesting exceeds 16 levels")

    def block(self, indent, depth, under_hooks):
        first = self.lines[0][1]
        if self.sequence(first):
            self.check_depth(depth)
            result = []
            while (
                self.lines
                and self.lines[0][0] == indent
                and self.sequence(self.lines[0][1])
            ):
                _, line = self.lines.popleft()
                item = line[1:].lstrip(" ")
                if item and not item.startswith(("{", "[")) and yaml_pair(item):
                    nested_indent = indent + len(line) - len(item)
                    self.lines.appendleft((nested_indent, item))
                    result.append(self.block(nested_indent, depth + 1, under_hooks))
                else:
                    result.append(self.block_value(item, indent, depth, under_hooks))
            return result
        if not first.startswith(("{", "[")) and yaml_pair(first):
            self.check_depth(depth)
            result = {}
            while self.lines and self.lines[0][0] == indent:
                _, line = self.lines.popleft()
                pair = yaml_pair(line)
                if pair is None:
                    raise ValueError("invalid frontmatter YAML mapping")
                key, value = pair
                key, child_hooks = self.key(key, result, depth, under_hooks)
                result[key] = self.block_value(value, indent, depth, child_hooks)
            return result
        self.lines.popleft()
        return self.inline(first, depth, under_hooks)

    def block_value(self, item, indent, depth, under_hooks):
        if not item and self.lines:
            nested_indent, child = self.lines[0]
            if (
                nested_indent > indent
                or nested_indent == indent
                and self.sequence(child)
            ):
                return self.block(nested_indent, depth + 1, under_hooks)
        return self.inline(item, depth + 1, under_hooks)

    def key(self, text, entries, depth, under_hooks):
        key = self.inline(text, depth + 1, under_hooks)
        if isinstance(key, (list, dict)):
            raise TypeError("YAML mapping keys must be scalars")
        if not isinstance(key, str):
            key = json.dumps(key)
        if key == "<<":
            raise ValueError("YAML merge keys are not supported")
        hooks_key = depth == 0 and key.translate(ASCII_LOWER) == "hooks"
        if (
            key in entries
            or hooks_key
            and any(other.translate(ASCII_LOWER) == "hooks" for other in entries)
        ):
            raise ValueError(f"duplicate YAML key {key!r}")
        return key, under_hooks or hooks_key

    def inline(self, text, depth, under_hooks):
        for prefix, label in (("&", "anchors"), ("*", "aliases"), ("!", "tags")):
            if text.startswith(prefix):
                raise ValueError(f"YAML {label} are not supported")
        if not text.startswith(("{", "[")):
            return yaml_scalar(text, under_hooks)
        self.check_depth(depth)
        mapping = text.startswith("{")
        inner = text[1:-1]
        if not text.endswith("}" if mapping else "]"):
            raise ValueError("invalid frontmatter YAML collection")
        items = []
        start = 0
        for end in chain(yaml_positions(inner, ","), (len(inner),)):
            items.append(inner[start:end].strip())
            start = end + 1
        if not items[-1]:
            items.pop()
        if not mapping:
            return [self.inline(item, depth + 1, under_hooks) for item in items]
        result = {}
        for item in items:
            pair = yaml_pair(item, flow=True)
            if pair is None:
                raise ValueError("invalid frontmatter YAML flow mapping")
            key, value = pair
            key, child_hooks = self.key(key, result, depth, under_hooks)
            result[key] = self.inline(value, depth + 1, child_hooks)
        return result


def relative_path(path, *, allow_root=False):
    if not path or path.startswith("/") or re.search(r"[:?#\\\x00-\x1f\x7f-\x9f]", path):
        raise ValueError(f"invalid component path {path!r}")
    segments = [segment for segment in path.split("/") if segment not in {"", "."}]
    if (not segments and not allow_root) or ".." in segments:
        raise ValueError(f"invalid component path {path!r}")
    return "/".join(segments)


def module_path(loader, path):
    if not path or path.startswith("/") or re.search(r"[:?#\\\x00-\x1f\x7f-\x9f]", path):
        raise ValueError(f"invalid module path {path!r}")
    if any(char in path for char in "$~%"):
        raise ValueError(f"invalid module path {path!r}. Module paths cannot contain '$', '~', or '%'")
    if path.endswith("/"):
        raise ValueError(f"invalid module path {path!r}. Module paths cannot end with '/'")
    segments = loader.split("/")[:-1]
    seen_name = False
    for segment in path.split("/"):
        if segment == "..":
            if seen_name:
                raise ValueError(
                    f"invalid module path {path!r}. Parent segments ('..') must precede all named segments"
                )
            if not segments:
                raise ValueError(f"invalid module path {path!r}")
            segments.pop()
        elif segment not in {"", "."}:
            segments.append(segment)
            seen_name = True
    if not segments:
        raise ValueError(f"invalid module path {path!r}")
    return "/".join(segments)


def hook_event_id(event):
    event = re.sub(r"(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])", "_", event)
    return event.translate(ASCII_LOWER)


def executable_parts(entries, *, include_sources=False):
    paths = {}
    for entry in entries:
        paths.setdefault(folded_path(entry["path"]), []).append(entry)
    loaded = {}
    remainders = {}
    definitions = {}
    sources = {}
    module_tree = None
    resolve_module_link = None

    def load(requested, role, required=False):
        matches = paths.get(folded_path(requested), [])
        if not matches:
            if required:
                raise ValueError(f"missing loader {requested!r}")
            return None
        if len(matches) != 1:
            raise ValueError(
                f"multiple loader paths differ only by case or Unicode form, or repeat: {requested}"
            )
        entry = matches[0]
        path = entry["path"]
        if entry["kind"] == "l":
            raise ValueError(f"symlink loader {path!r}")
        if path not in loaded:
            raw = entry_bytes(entry)
            if len(raw) > 1024 * 1024:
                raise ValueError("JSON file exceeds the 1048576 byte limit")
            value = strict_json(raw)
            loaded[path] = value
            remainders[path] = value.copy() if isinstance(value, dict) else {}
        value = loaded[path]
        if role != "monitors":
            object_field(value)
        remainder = remainders[path]
        if role == "manifest":
            excluded = MANIFEST_INERT
            experimental = remainder.get("experimental")
            if isinstance(experimental, dict) and "monitors" in experimental:
                experimental = experimental.copy()
                experimental.pop("monitors")
                if experimental:
                    remainder["experimental"] = experimental
                else:
                    remainder.pop("experimental")
        elif role in {"mcpServers", "lspServers"}:
            excluded = {role} if role in value else value.keys()
        elif role == "hooks":
            excluded = {"hooks", "modules"}
        elif role == "settings":
            excluded = {
                key for key in COMMAND_SETTINGS if command_setting(value.get(key))
            }
        else:
            excluded = {role}
        for field in excluded:
            remainder.pop(field, None)
        return path, value

    def object_field(value):
        if not isinstance(value, dict):
            raise TypeError("expected an object")
        return value

    def array_field(value, field):
        if not isinstance(value, list):
            raise TypeError(f"{field} must be a JSON array")
        return value

    def command_setting(value):
        return isinstance(value, dict) and isinstance(value.get("command"), str)

    def add(kind, part_id, path, definition):
        key = (kind, part_id)
        definitions.setdefault(key, []).append((path, definition))

    def add_hooks(path, events, source=None):
        if not isinstance(events, dict):
            raise TypeError(f"{path}: hooks must be a JSON object")
        for event in sorted(events, key=lambda key: (hook_event_id(key), key)):
            groups = events[event]
            if not event or ":" in event or not isinstance(groups, list):
                raise ValueError(f"invalid hook event {event!r}")
            for group_index, group in enumerate(groups):
                metadata = object_field(group).copy()
                hooks = metadata.pop("hooks", None)
                if not isinstance(hooks, list):
                    raise TypeError("hook group must contain a hooks array")
                for hook_index, hook in enumerate(hooks):
                    part_id = (
                        f"{path}:{hook_event_id(event)}:{group_index}:{hook_index}"
                    )
                    add(
                        "hook",
                        part_id,
                        path,
                        {"event": event, "group": metadata, "hook": object_field(hook)},
                    )
                    if source is not None:
                        sources[f"hook:{part_id}"] = source

    def check_name(name, kind):
        if not isinstance(name, str) or not re.fullmatch(
            r"[A-Za-z0-9._-]{1,128}", name
        ):
            raise ValueError(f"invalid {kind} name {name!r}")

    def add_servers(path, servers, kind):
        for name, server in object_field(servers).items():
            check_name(name, kind.upper() + " server")
            add(kind, name, path, object_field(server))

    def add_monitors(path, monitors):
        for monitor in array_field(monitors, "monitors"):
            monitor = object_field(monitor)
            name = monitor.get("name")
            check_name(name, "monitor")
            if not isinstance(monitor.get("command"), str):
                raise TypeError(f"monitor {name!r} must have a string command")
            add("monitor", name, path, monitor)

    manifests = [found for path in MANIFESTS if (found := load(path, "manifest"))]
    for path, manifest in manifests:
        commands = manifest.get("commands")
        if not isinstance(commands, dict):
            continue
        for command in commands.values():
            content = command.get("content") if isinstance(command, dict) else None
            if isinstance(content, str) and mentions_hooks(
                markdown_frontmatter(content.encode())
            ):
                raise ValueError(
                    f"{path}: hooks in inline command content are not supported"
                )
    component_roots = {}
    bare_skill = not manifests and any(
        folded_path(entry["path"]) == "skill.md" and entry["kind"] != "l"
        for entry in entries
    )
    source_order = ("skill", "command", "agent")
    for _, manifest in manifests:
        for field, source in zip(("skills", "commands", "agents"), source_order):
            value = manifest.get(field)
            listed = value.values() if isinstance(value, dict) else value
            if not isinstance(value, (list, dict)):
                listed = [value]
            for item in listed:
                path = item.get("source") if isinstance(item, dict) else item
                if isinstance(path, str):
                    key = folded_path(relative_path(path, allow_root=True))
                    prior = component_roots.get(key, source)
                    component_roots[key] = min(prior, source, key=source_order.index)
    for entry in entries:
        path = entry["path"]
        folded = folded_path(path)
        root = folded.partition("/")[0]
        component = bare_skill or root in {"skills", "commands", "agents"}
        listed = min(
            (
                component_roots[parent]
                for parent in (*parent_paths(folded), folded)
                if parent in component_roots
            ),
            key=source_order.index,
            default=None,
        )
        if entry["kind"] == "l":
            if (
                component
                or listed
                or any(key.startswith(folded + "/") for key in component_roots)
            ):
                raise ValueError(f"{path}: cannot copy plugin symlink")
            continue
        basename = path.rsplit("/", 1)[-1].translate(ASCII_LOWER)
        if not (component or listed) or not basename.endswith((".md", ".mdx")):
            continue
        block = markdown_frontmatter(entry_bytes(entry))
        if not mentions_hooks(block):
            continue
        try:
            document = FrontmatterYaml(block).parse()
        except (TypeError, ValueError) as error:
            raise ValueError(f"{path}: {error}") from error
        if isinstance(document, dict):
            source = (
                "skill"
                if bare_skill
                else {"agents": "agent", "commands": "command"}.get(root, "skill")
            )
            if listed in {"skill", "command"} or (listed and not component):
                source = listed
            for key, value in document.items():
                if key.translate(ASCII_LOWER) == "hooks" and value not in (None, ""):
                    add_hooks(path, value, source)
    if found := load("settings.json", "settings"):
        path, value = found
        if "hooks" in value:
            raise ValueError(f"{path}: hooks in plugin settings.json are not supported")
        for key in COMMAND_SETTINGS:
            if command_setting(value.get(key)):
                add("setting", key, path, value[key])

    for field, defaults in (
        ("hooks", ("hooks/hooks.json",)),
        ("mcpServers", MCP_FILES),
    ):
        requested = dict.fromkeys(defaults, False)
        for path, manifest in manifests:
            if field not in manifest:
                continue
            inline = manifest[field]
            if isinstance(inline, str):
                requested[relative_path(inline)] = True
            elif isinstance(inline, dict):
                if field == "hooks":
                    events = inline.get("hooks", inline)
                    if (
                        "modules" in inline
                        or isinstance(events, dict)
                        and "modules" in events
                    ):
                        raise ValueError(
                            f"{path}: modules in an inline hooks object are not supported; "
                            "list them in hooks/hooks.json"
                        )
                    if "hooks" in inline and len(inline) != 1:
                        raise ValueError(
                            "inline hooks wrapper may only contain `hooks`"
                        )
                    add_hooks(path, events)
                else:
                    if field in inline:
                        raise ValueError(
                            f"inline {field} must be a server map without a wrapper"
                        )
                    add_servers(path, inline, "mcp")
            else:
                raise TypeError(f"{field} must be an object or a relative file path")
        layouts = dict(
            found
            for path, required in requested.items()
            if (found := load(path, field, required))
        )
        for path, layout in layouts.items():
            if field == "mcpServers":
                add_servers(path, layout.get(field, layout), "mcp")
                continue
            for key in layout:
                if key not in {"hooks", "modules", "description"}:
                    raise ValueError(f"unexpected key {json.dumps(key)} next to hooks")
            if "hooks" in layout:
                add_hooks(path, layout["hooks"])
            elif "modules" not in layout:
                raise ValueError("missing hooks object")
            if "modules" in layout:
                for relative in array_field(layout["modules"], "modules"):
                    if not isinstance(relative, str):
                        raise TypeError("modules must contain string paths")
                    part_id = module_path(path, relative)
                    matches = paths.get(folded_path(part_id), [])
                    if len(matches) != 1:
                        raise ValueError(f"expected one matching module file {part_id!r}")
                    if matches[0]["kind"] == "l":
                        if module_tree is None:
                            module_tree = {
                                key: items[0] for key, items in paths.items()
                                if len(items) == 1
                            }
                            resolve_module_link = link_resolver(module_tree)
                        try:
                            target = resolve_module_link(matches[0])
                        except ValueError:
                            target = None
                        if target not in module_tree:
                            raise ValueError(
                                f"module file {part_id!r} must resolve inside the plugin"
                            )
                    add("module", part_id, path, part_id)

    def wrapped(value, field):
        if isinstance(value, dict) and field in value:
            if len(value) != 1:
                raise ValueError(f"{field} wrapper may only contain `{field}`")
            return value[field]
        return value

    lsp_paths = set()
    if found := load(".lsp.json", "lspServers"):
        path, value = found
        add_servers(path, wrapped(value, "lspServers"), "lsp")
        lsp_paths.add(folded_path(path))
    if found := load("monitors/monitors.json", "monitors"):
        path, value = found
        add_monitors(path, wrapped(value, "monitors"))

    for path, manifest in manifests:
        if "lspServers" in manifest:
            value = manifest["lspServers"]
            for item in value if isinstance(value, list) else [value]:
                if isinstance(item, str):
                    requested = relative_path(item)
                    folded = folded_path(requested)
                    if folded in lsp_paths:
                        continue
                    lsp_paths.add(folded)
                    loader, layout = load(requested, "lspServers", True)
                    add_servers(loader, wrapped(layout, "lspServers"), "lsp")
                else:
                    if isinstance(item, dict) and "lspServers" in item:
                        raise ValueError("inline lspServers must be a server map without a wrapper")
                    add_servers(path, item, "lsp")
        experimental = manifest.get("experimental")
        monitor_sources = [manifest["monitors"]] if "monitors" in manifest else []
        if isinstance(experimental, dict) and "monitors" in experimental:
            monitor_sources.append(experimental["monitors"])
        for value in monitor_sources:
            if isinstance(value, str):
                loader, layout = load(relative_path(value), "monitors", True)
                add_monitors(loader, wrapped(layout, "monitors"))
            else:
                add_monitors(path, value)

    strings = {
        text
        for candidates in definitions.values()
        for _, definition in candidates
        for text in name_strings(definition)
    }
    for remainder in remainders.values():
        strings.update(name_strings(remainder))
    linked = linked_paths(entries)
    shared = [
        found
        for entry in entries
        if (found := shared_entry(entry, loaded, linked, strings))
    ]
    code = checksum("exec", shared)
    tail = b"".join(
        framed(path.encode("utf-8")) + framed(canonical_json(remainders[path]))
        for path in sorted(remainders)
        if remainders[path]
    ) + framed(bytes.fromhex(code.removeprefix("sha256:")))
    parts = {}
    for (kind, part_id), candidates in definitions.items():
        candidates.sort(key=lambda pair: pair[0])
        path = candidates[0][0]
        if kind == "hook" and len(candidates) > 1:

            def handler(part):
                hook = part[1]["hook"]
                command, handler_type = hook.get("command"), hook.get("type")
                return (
                    command if isinstance(command, str) else "",
                    handler_type if isinstance(handler_type, str) else None,
                )

            if any(
                handler(candidate) != handler(candidates[0])
                for candidate in candidates[1:]
            ):
                raise ValueError(f"duplicate hook ID {part_id!r}")
        if kind in {"lsp", "monitor"} and len(candidates) > 1:
            first = canonical_json(candidates[0][1])
            if any(canonical_json(value) != first for _, value in candidates[1:]):
                raise ValueError(f"duplicate {kind} ID {part_id!r}")
        unique = []
        for candidate in candidates:
            # Comparing canonical bytes preserves the distinction between bools and integers.
            encoded = canonical_json(candidate)
            if not unique or encoded != unique[-1][1]:
                unique.append((candidate, encoded))
        definition = [pair for pair, _ in unique]
        digest = hashlib.sha256(b"knacksack-part-v1\0")
        for field in (
            kind.encode("utf-8"),
            part_id.encode("utf-8"),
            canonical_json(definition),
        ):
            digest.update(framed(field))
        digest.update(tail)
        parts[f"{kind}:{part_id}"] = {
            "path": path,
            "digest": "sha256:" + digest.hexdigest(),
        }
    result = {
        "shared": sorted(entry["path"] for entry in shared),
        "code": code,
        "parts": parts,
    }
    if include_sources:
        result["sources"] = sources
    return result


def executable_entries(vector, previous):
    entries = previous.get(vector.get("base"), []).copy()
    edits = dict.fromkeys(vector.get("remove", []))
    for entry in vector["entries"]:
        edits[entry["path"]] = entry
    entries = [entry for entry in entries if entry["path"] not in edits]
    entries.extend(entry for entry in edits.values() if entry is not None)
    return entries


def verify(vector, previous):
    if "domain" in vector:
        try:
            actual = {"checksum": checksum(vector["domain"], vector["entries"])}
        except ChecksumError as error:
            actual = {"expect_error": error.kind}
        expected = {
            key: vector[key] for key in ("checksum", "expect_error") if key in vector
        }
    else:
        entries = executable_entries(vector, previous)
        previous[vector["name"]] = entries
        try:
            actual = executable_parts(
                entries, include_sources="sources" in vector.get("expected", {})
            )
        except (TypeError, ValueError) as error:
            expected_error = vector.get("expect_error")
            if expected_error and expected_error in str(error):
                return
            raise
        expected = vector.get("expected", {"expect_error": vector.get("expect_error")})
    if actual != expected:
        raise ValueError(f"expected {expected!r}, got {actual!r}")


def main():
    args = sys.argv[1:]
    if len(args) > 1:
        print(f"usage: {sys.argv[0]} [VECTOR_FILE]", file=sys.stderr)
        return 1

    paths = (
        [Path(args[0])]
        if args
        else [
            Path(__file__).with_name(name)
            for name in ("checksum.md", "executable-parts.md")
        ]
    )
    failed = False
    for path in paths:
        previous = {}
        try:
            vectors = list(read_vectors(path.read_text(encoding="utf-8")))
            if not vectors:
                raise ValueError("no checksum vectors found")
        except (OSError, ValueError) as error:
            print(f"FAIL {path.name}: {error}", file=sys.stderr)
            failed = True
            continue
        for vector in vectors:
            name = vector["name"]
            try:
                verify(vector, previous)
            except (ValueError, KeyError, TypeError, AttributeError) as error:
                print(f"FAIL {name}: {error}", file=sys.stderr)
                failed = True
            else:
                print(f"PASS {name}")
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
