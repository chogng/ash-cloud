# Ash Cloud releases

End users need one executable on the host. Extract the matching archive, run `./ash-cloud up` on macOS or Linux or `.\ash-cloud.exe up` in PowerShell, then pair from Ash. The executable embeds the admin assets and all SQL migrations. Keep the private data directory separate from this checkout.

## Build and package

`targets.json` maps each archive to its Rust targets. Build a target with `./deploy/build-target.sh TARGET`. On macOS, Linux builds use the Zig wrappers in this directory and Windows x64 uses MinGW-w64. A native Windows build can use MSVC. The build requirements and complete target list are in the [source build instructions](../README.md#build-from-source).

Run `python3 deploy/package.py` after building all targets. Select one with `--platform linux-arm64`, `--platform linux-x64`, `--platform macos-universal` or `--platform windows-x64`. Pass `--windows-toolchain msvc` for native MSVC output. The macOS universal archive requires both architectures, `lipo` and `codesign`.

The packager stages the executable and documentation in a fresh directory, writes archives and `SHA256SUMS` to `target/dist/`, and never copies an installation's private directory. Existing `scripts/build-target.sh` and `scripts/package.py` calls forward here.

## Verification

Run `python3 scripts/smoke.py PATH_TO_EXECUTABLE --auto` on a host with a private IPv4 address. The harness starts in a temporary directory and checks pairing, content, conditional catalog requests, device revocation, offline diagnostics and restart. Add `--discovery` on a test host with UDP 48876 free. On Windows use `python` and the executable ending in `.exe`. The native CI matrix runs the same tests.
