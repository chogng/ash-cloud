# Ash Cloud releases

End users need one executable on the host. Extract the matching archive, run `./ash-cloud up` on macOS or Linux or `.\ash-cloud.exe up` in PowerShell, then pair from Ash. The executable embeds the admin assets and all SQL migrations. Keep the private data directory separate from this checkout.

## Publish a stable version

1. Set a stable `X.Y.Z` in the workspace manifest. Update the lockfile, embedded console if needed, and [release notes](release-notes.md). Check that all pinned Git dependencies are public and available.
2. Run **Ash Cloud release** on main. A manual run with **Publish** off creates the tested artifact only. With **Publish** enabled it creates the release and tag at the tested commit after all checks pass. Pushing a matching `vX.Y.Z` tag also runs the publishing workflow. Never reuse a published version.
3. Verify the public installer URLs, then run **Refresh formula** in [chogng/homebrew-tap](https://github.com/chogng/homebrew-tap). The tap independently verifies the archives and updates the formula with its own repository token.

The workflow builds musl Linux binaries on native x86_64 and ARM64 runners, native Windows x64 with MSVC and both macOS slices. The package jobs install from the actual archives using local substitutes for network requests, check rejection of invalid checksums and duplicate installs, and run the lifecycle, pairing and device tests. Disposable Linux runners also exercise systemd. The final job assembles the tested archives, both installers, `version.txt` and `SHA256SUMS`. Keep these asset names stable for previously installed clients.

## Build and package

`targets.json` maps each archive to its Rust targets. Build a target with `./deploy/build-target.sh TARGET`. On macOS, Linux builds use the Zig wrappers in this directory and Windows x64 uses MinGW-w64. A native Windows build can use MSVC. The build requirements and complete target list are in the [source build instructions](../README.md#build-from-source).

Run `python3 deploy/package.py` after building all targets. Select one with `--platform linux-arm64`, `--platform linux-x64`, `--platform macos-universal` or `--platform windows-x64`. Pass `--windows-toolchain msvc` for native MSVC output. The macOS universal archive requires both architectures, `lipo` and `codesign`.

The packager stages the executable and documentation in a fresh directory and never copies an installation's private directory. Set `--output` to an empty directory for a partial build. Only archives from the current invocation are listed in the checksums.

## Verification

Run `python3 scripts/smoke.py PATH_TO_EXECUTABLE --auto` on a host with a private IPv4 address. The harness starts in a temporary directory and checks pairing, content, conditional catalog requests, device revocation, offline diagnostics and restart. Add `--discovery` on a test host with UDP 48876 free. On Windows use `python` and the executable ending in `.exe`. The native CI matrix runs the same tests.
