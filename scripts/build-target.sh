#!/usr/bin/env bash
# Native Rust builds, plus optional cross compilation from a Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
target="${1:?Pass a Rust target triple}"
shift
case "$target" in
    x86_64-unknown-linux-musl|aarch64-unknown-linux-musl)
        if [[ "$(uname -s)" != Linux ]]; then
            key="${target//-/_}"
            export "CC_$key=$PWD/scripts/zig-cc.sh"
            export "AR_$key=$PWD/scripts/zig-ar.sh"
            # rust-lld links Rust's self-contained musl, without Zig's UBSan runtime.
            export "CFLAGS_$key=-fno-sanitize=undefined"
            export "CARGO_TARGET_$(echo "$key" | tr '[:lower:]' '[:upper:]')_LINKER=rust-lld"
        fi
        ;;
    x86_64-pc-windows-gnu)
        export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
        export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
        export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
        export AWS_LC_SYS_PREBUILT_NASM=1
        ;;
    x86_64-pc-windows-msvc|aarch64-pc-windows-msvc)
        export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static"
        ;;
    aarch64-apple-darwin|x86_64-apple-darwin) ;;
    *) echo "Unsupported build target: $target" >&2; exit 2 ;;
esac
exec cargo build --locked --release --target "$target" "$@"
