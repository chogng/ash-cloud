#!/bin/sh
# Keep execution inside a function so a truncated pipe cannot start installation.
install_ash_cloud() (
    set -eu
    umask 077
    fail() { printf 'ash-cloud: %s\n' "$*" >&2; exit 1; }
    fetch() {
        curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 --connect-timeout 20 \
            --max-time 600 -o "$2" "$1"
    }
    case "$(uname -s)/$(uname -m)" in
        Linux/x86_64|Linux/amd64) platform=linux-x64 ;;
        Linux/aarch64|Linux/arm64) platform=linux-arm64 ;;
        Darwin/x86_64|Darwin/arm64) platform=macos-universal ;;
        *) fail "Unsupported system: $(uname -s) $(uname -m)" ;;
    esac
    bin=${ASH_CLOUD_BIN_DIR:-"$HOME/.local/bin"}
    case "$bin" in /*) ;; *) fail "ASH_CLOUD_BIN_DIR must be absolute" ;; esac
    target=$bin/ash-cloud
    if [ -e "$target" ] || [ -L "$target" ]; then
        fail "$target already exists. Use ash-cloud update or your package manager."
    fi
    mkdir -p "$bin"
    tmp=$(mktemp -d "$bin/.ash-cloud-install.XXXXXXXX")
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    releases=https://github.com/chogng/ash-cloud/releases
    if [ -z "${ASH_CLOUD_VERSION:-}" ]; then
        fetch "$releases/latest/download/version.txt" "$tmp/version"
        ASH_CLOUD_VERSION=$(cat "$tmp/version")
    fi
    version=${ASH_CLOUD_VERSION#v}
    case "$version" in *[!0-9.]*|'') fail 'Invalid release version' ;; esac
    printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail 'Expected X.Y.Z'
    base=$releases/download/v$version
    name=ash-cloud-$platform.tar.gz
    fetch "$base/SHA256SUMS" "$tmp/sums"
    fetch "$base/$name" "$tmp/$name"
    expected=$(awk -v file="$name" '$2 == file {print $1}' "$tmp/sums")
    if command -v sha256sum >/dev/null 2>&1; then
        digest=$(sha256sum < "$tmp/$name")
    else
        digest=$(shasum -a 256 < "$tmp/$name")
    fi
    [ "${digest%% *}" = "$expected" ] || fail 'SHA-256 verification failed'
    tar -xzf "$tmp/$name" -C "$tmp" ash-cloud
    [ -f "$tmp/ash-cloud" ] && [ ! -L "$tmp/ash-cloud" ] || fail 'Invalid archive'
    chmod 755 "$tmp/ash-cloud"
    [ "$("$tmp/ash-cloud" --version)" = "ash-cloud $version" ] || fail 'Unexpected binary version'
    ln "$tmp/ash-cloud" "$target"
    printf 'Installed ash-cloud %s at %s\n' "$version" "$target"
    case ":$PATH:" in
        *":$bin:"*) printf 'Start on a trusted LAN with: ash-cloud up\n' ;;
        *) printf 'Add %s to PATH or start with: "%s" up\n' "$bin" "$target" ;;
    esac
)
install_ash_cloud
