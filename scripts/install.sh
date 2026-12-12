#!/bin/sh
set -u

default_base=https://github.com/doyled-it/knacksack/releases
release_base=${KS_RELEASE_BASE_URL:-$default_base}
release_base=${release_base%/}
tmp=
stage=
replace_ks=no
replace_knacksack=no
committed=no
green=
red=
reset=
if [ -t 1 ] && [ -t 2 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-dumb}" != dumb ]; then
    green=$(printf '\033[1;32m')
    red=$(printf '\033[1;31m')
    reset=$(printf '\033[0m')
fi

status() {
    printf '%s%s%s %s\n' "$green" "$1" "$reset" "$2" >&2
}

fail() {
    printf '%serror:%s %s\n' "$red" "$reset" "$1" >&2
    [ -z "${2:-}" ] || printf '  cause: %s\n' "$2" >&2
    [ -z "${3:-}" ] || printf '  help: %s\n' "$3" >&2
    exit 1
}

cleanup() {
    if [ -n "$stage" ]; then
        recovered=yes
        if [ "$committed" = no ]; then
            [ "$replace_ks" = no ] || restore ks || recovered=no
            [ "$replace_knacksack" = no ] || restore knacksack || recovered=no
        fi
        if [ "$recovered" = yes ]; then
            rm -rf "$stage"
        else
            printf 'error: could not restore the previous installation\n  cause: recovery files are in %s\n' "$stage" >&2
        fi
    fi
    [ -z "$tmp" ] || rm -rf "$tmp"
}

restore() {
    if [ -e "$stage/$1.old" ] || [ -L "$stage/$1.old" ]; then
        mv -f "$stage/$1.old" "$install_dir/$1"
    else
        rm -f "$install_dir/$1"
    fi
}

is_loopback_url() {
    case "$1" in
        http://*|https://*)
            # Reject authorities with credentials, extra hosts, or nonnumeric ports.
            authority=${1#*://}
            authority=${authority%%/*}
            case "$authority" in
                127.0.0.1|localhost) return 0 ;;
                127.0.0.1:*|localhost:*)
                    case "${authority#*:}" in *[!0-9]*|'') ;; *) return 0 ;; esac ;;
            esac ;;
    esac
    return 1
}

validate_url() {
    case "$1" in
        https://*) return 0 ;;
        http://*) is_loopback_url "$release_base" && is_loopback_url "$1" ;;
        *) return 1 ;;
    esac
}

# Perform one request so each redirect can be checked before visiting it.
request() {
    url=$1
    output=$2
    validate_url "$url" || return 1
    downloaded=yes
    location=
    if [ "$downloader" = curl ]; then
        curl -q --globoff --silent --show-error --fail --proto '=https,http' \
            --noproxy 127.0.0.1,localhost --connect-timeout 15 --max-time 120 \
            --dump-header "$tmp/headers" --output "$output" "$url" 2>"$tmp/download-error" ||
            return 1
    else
        # GNU Wget returns a failure status for redirects when redirect following is disabled.
        set --
        if is_loopback_url "$url"; then set -- --no-proxy; fi
        wget --no-config --server-response --max-redirect=0 --timeout=30 --tries=1 \
            "$@" -O "$output" "$url" 2>"$tmp/headers" || downloaded=no
    fi
    response=$(awk '/^[ \t]*HTTP\// { code=$2 } END { print code }' "$tmp/headers")
    case "$response" in
        2??) [ "$downloaded" = yes ] && [ -f "$output" ] && return 0 ;;
        301|302|303|307|308)
            location=$(awk '
                /^[ \t]*HTTP\// { location="" }
                tolower($1) == "location:" {
                    sub(/^[ \t]*[^:]*:[ \t]*/, "")
                    sub(/[ \t\r]+$/, "")
                    sub(/ \[following\]$/, "")
                    location=$0
                }
                END { print location }
            ' "$tmp/headers")
            case "$location" in
                /*)
                    case "$location" in //*) return 1 ;; esac
                    origin=${url#*://}
                    location=${url%%://*}://${origin%%/*}$location ;;
            esac
            validate_url "$location" && return 0 ;;
    esac
    return 1
}

download() {
    source_url=$1
    target_file=$2
    case "$source_url" in
        file:///*)
            if [ -f "${source_url#file://}" ]; then
                cp "${source_url#file://}" "$target_file"
            elif command -v curl >/dev/null 2>&1; then
                curl -q --globoff --silent --show-error --fail --proto '=file' --output "$target_file" "$source_url"
            else
                return 1
            fi
            return ;;
    esac
    redirects=0
    while [ "$redirects" -lt 10 ]; do
        request "$source_url" "$target_file" || return 1
        case "$response" in 2??) return 0 ;; esac
        source_url=$location
        redirects=$((redirects + 1))
    done
    return 1
}

case "${1:-}" in
    -h|--help)
        printf '%s\n' 'Install ks and knacksack for the current user.' \
            'Usage: sh install.sh' 'Example: KS_VERSION=1.2.3 sh install.sh' \
            'Set KS_INSTALL_DIR to choose a destination (default: ~/.local/bin).'
        exit 0 ;;
    '') ;;
    *) fail 'unknown argument' "$1" 'run sh install.sh --help' ;;
esac

os=$(uname -s) || fail 'could not detect the operating system'
arch=$(uname -m) || fail 'could not detect the architecture'
case "$arch" in
    arm64|aarch64) cpu=aarch64 ;;
    x86_64) cpu=x86_64 ;;
    *) fail "unsupported architecture: $arch" '' 'run uname -m on a supported x86_64 or arm64 host' ;;
esac
case "$os" in
    Darwin) target=$cpu-apple-darwin ;;
    Linux) target=$cpu-unknown-linux-musl ;;
    *) fail "unsupported operating system: $os" '' 'run sh install.sh on macOS or Linux' ;;
esac
if command -v sha256sum >/dev/null 2>&1; then
    hash_file() { sha256sum "$1"; }
elif command -v shasum >/dev/null 2>&1; then
    hash_file() { shasum -a 256 "$1"; }
else
    fail 'no SHA-256 tool found' 'sha256sum and shasum are missing from PATH' \
        'run command -v sha256sum || command -v shasum after installing GNU coreutils or Perl Digest::SHA'
fi
for tool in awk chmod cp mkdir mktemp mv rm sed tar; do
    command -v "$tool" >/dev/null 2>&1 ||
        fail "required tool is missing: $tool" "$tool is missing from PATH"
done

case "$release_base" in
    file:///*)
        [ -n "${KS_VERSION:-}" ] ||
            fail 'a version is required for a file release URL' 'file URLs do not redirect' \
                'run KS_VERSION=1.2.3 sh install.sh with a version present in the release fixture' ;;
    *)
        if [ "$release_base" != "$default_base" ] && ! is_loopback_url "$release_base"; then
            fail 'unsupported release URL' 'KS_RELEASE_BASE_URL must use file:/// or HTTP(S) to 127.0.0.1 or localhost' \
                'run unset KS_RELEASE_BASE_URL to restore the default release URL'
        fi
        if command -v curl >/dev/null 2>&1; then
            downloader=curl
        else
            case "$(wget --version 2>/dev/null)" in
                'GNU Wget '*) downloader=wget ;;
                *) fail 'no supported download tool found' 'curl is missing from PATH and the fallback requires GNU Wget' \
                    'run command -v curl after installing curl' ;;
            esac
        fi ;;
esac

if [ -n "${KS_INSTALL_DIR:-}" ]; then
    install_dir=$KS_INSTALL_DIR
elif [ -n "${HOME:-}" ]; then
    install_dir=$HOME/.local/bin
else
    fail 'could not choose an installation directory' 'HOME and KS_INSTALL_DIR are unset' \
        "run KS_INSTALL_DIR=\"\$(pwd)/bin\" sh install.sh"
fi
case "$install_dir" in /*) ;; *) install_dir=$PWD/$install_dir ;; esac
while [ "${install_dir%/}" != "$install_dir" ] && [ "$install_dir" != / ]; do
    install_dir=${install_dir%/}
done
trap cleanup EXIT
trap 'fail "installation interrupted"' HUP INT TERM
umask 077
tmp=$(mktemp -d "${TMPDIR:-/tmp}/knacksack.XXXXXXXX") || fail 'could not create a temporary directory'

version=${KS_VERSION:-}
status Preparing "knacksack for $target"
if [ -z "$version" ]; then
    request "$release_base/latest" "$tmp/latest" ||
        fail 'could not resolve the latest release' "$release_base/latest" \
            'run KS_VERSION=1.2.3 sh install.sh with a published version'
    case "$response:$location" in
        3*:*'/tag/v'*) version=${location##*/} ;;
        *) fail 'latest release did not redirect to a version tag' "$release_base/latest" \
            'run KS_VERSION=1.2.3 sh install.sh with a published version' ;;
    esac
fi
version=${version#v}
printf '%s\n' "$version" |
    awk 'NR == 1 && /^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$/ { valid=1 }
         END { exit !(NR == 1 && valid) }' ||
    fail 'invalid release version' "$version" 'run KS_VERSION=1.2.3 sh install.sh with a published version'

package=knacksack-$version-$target
archive=$package.tar.gz
release=$release_base/download/v$version
status Downloading "$archive"
for asset in "$archive" SHA256SUMS; do
    download "$release/$asset" "$tmp/$asset" ||
        fail "could not download $asset" "$release/$asset" \
            'run sh install.sh again or set KS_VERSION to a published version'
done
expected=$(LC_ALL=C awk -v asset="$archive" '
    substr($0, 65, 2) == "  " && substr($0, 67) == asset {
        hash=substr($0, 1, 64)
        if (hash ~ /^[0-9A-Fa-f]+$/) { print tolower(hash); count++ }
    }
    END { if (count != 1) exit 1 }
' "$tmp/SHA256SUMS") || fail 'could not find a unique checksum' "$archive in SHA256SUMS" 'run sh install.sh again'
actual=$(hash_file "$tmp/$archive") || fail 'could not compute SHA-256' "$archive"
actual=${actual%% *}
[ "$actual" = "$expected" ] ||
    fail 'checksum mismatch' "$archive did not match SHA256SUMS" 'run sh install.sh again to download a fresh archive'

tar -xzf "$tmp/$archive" -C "$tmp" "$package/ks" "$package/knacksack" 2>"$tmp/tar-error" ||
    fail 'could not extract knacksack' "$archive must contain ks and knacksack" 'run sh install.sh again'
for binary in ks knacksack; do
    [ -f "$tmp/$package/$binary" ] && [ ! -L "$tmp/$package/$binary" ] ||
        fail 'archive contains an invalid binary' "$package/$binary must be a regular file"
done

mkdir -p "$install_dir" || fail 'could not create the installation directory' "$install_dir" \
    "run KS_INSTALL_DIR=\"\$HOME/.local/bin\" sh install.sh or choose a writable directory"
stage_path=$install_dir/.knacksack-install
if mkdir "$stage_path" 2>/dev/null; then
    stage=$stage_path
elif [ -e "$stage_path" ] || [ -L "$stage_path" ]; then
    quoted=$(printf '%s\n' "$stage_path" | sed "s/'/'\\\\''/g")
    fail 'could not stage the installation' "$stage_path already exists" \
        "after any other installer finishes, run rm -rf -- '$quoted'"
else
    fail 'could not stage the installation' "$stage_path is not writable" \
        "run KS_INSTALL_DIR=\"\$HOME/.local/bin\" sh install.sh or choose a writable directory"
fi
for binary in ks knacksack; do
    destination=$install_dir/$binary
    [ ! -d "$destination" ] || fail "could not replace $binary" "$destination is a directory" \
        "run KS_INSTALL_DIR=\"\$HOME/.local/bin\" sh install.sh or choose a different directory"
    if [ -e "$destination" ] || [ -L "$destination" ]; then
        [ -f "$destination" ] || [ -L "$destination" ] || fail "could not replace $binary" "$destination is not a regular file"
        cp -pP "$destination" "$stage/$binary.old" || fail "could not back up $binary" "$destination"
    fi
    if ! cp "$tmp/$package/$binary" "$stage/$binary" || ! chmod 755 "$stage/$binary"; then
        fail "could not stage $binary" "$install_dir"
    fi
done
replace_ks=yes
mv -f "$stage/ks" "$install_dir/ks" || fail 'could not install ks' "$install_dir"
replace_knacksack=yes
mv -f "$stage/knacksack" "$install_dir/knacksack" || fail 'could not install knacksack' "$install_dir"
committed=yes

status Installed "knacksack $version in $install_dir"
case ":${PATH:-}:" in
    *":$install_dir:"*) printf '  Run ks --version\n' >&2 ;;
    *)
        quoted=$(printf '%s\n' "$install_dir" | sed "s/'/'\\\\''/g")
        printf "  Run export PATH='%s':\"\$PATH\" to use ks in this shell\n" "$quoted" >&2 ;;
esac
