#!/usr/bin/env bash
set -eu
# cc-rs passes Rust triples, while Zig expects arch-os-abi.
args=()
for arg in "$@"; do
    case "$arg" in
        --target=*) ;;
        *) args+=("$arg") ;;
    esac
done
exec zig cc -target "${TARGET%%-*}-linux-musl" "${args[@]}"
