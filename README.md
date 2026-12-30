# Ash Cloud

A Rust service for sharing Ash snapshots, publishing static sites and transferring files on a trusted LAN. The console, HTTPS server and SQLite engine ship in one binary. The running service needs no cloud provider, account, DNS server, container or separate reverse proxy.

## Install a release

[中文快速开始](QUICKSTART.zh-CN.md)

Only the hosting device needs this CLI. Extract the matching archive to a stable directory. The binary includes the console and SQLite. No build tools are required to run it.

| Host | Package | Executable |
| --- | --- | --- |
| macOS on Apple silicon or Intel | `ash-cloud-macos-universal.tar.gz` | `ash-cloud` |
| Linux x86_64 | `ash-cloud-linux-x64.tar.gz` | `ash-cloud` |
| Linux aarch64 | `ash-cloud-linux-arm64.tar.gz` | `ash-cloud` |
| Windows x64 | `ash-cloud-windows-x64.zip` | `ash-cloud.exe` |

Open a terminal in the extracted directory. Replace the sample IP with the host's assigned private IPv4 address. Check the host network settings, `ip -4 addr` on Linux or `ipconfig` on Windows.

### macOS and Linux

```sh
./ash-cloud up --lan 192.168.1.10
./ash-cloud status
./ash-cloud token
```

### Windows PowerShell

```powershell
.\ash-cloud.exe up --lan 192.168.1.10
.\ash-cloud.exe status
.\ash-cloud.exe token
```

### Manage the server

- `up` starts a background process and checks the local health endpoint. `status` shows the console, LAN address, CA path and data directory. `down` requests a clean shutdown through that directory. The commands do not change system startup settings or firewall rules.
- `start` runs in the foreground. Use `start --lan 192.168.1.10` in an OS service manager if the host must restart unattended. Use the same account and data directory. Run one instance per data directory.
- Without `--lan`, both start modes use loopback only. To change the port, pass `--port 8976` on startup and on local upload, share and publish commands. The following port is reserved for private chat links.
- Default data lives under `~/.local/share/ash-cloud` on Unix (`$XDG_DATA_HOME/ash-cloud` if set) and `%LOCALAPPDATA%\Ash Cloud` on Windows. Use `--data-dir` or `ASH_CLOUD_DATA` to override it for every command. Keep this directory private, outside any published content. **When upgrading a standalone install that previously used `./data`, pass its original absolute path explicitly.**
- Open [the local console](http://127.0.0.1:8876/) on the host and enter the output of `token`. The tab keeps it in session storage. Sign out on shared computers. The address in the header opens connection details.

## Connect another device

The service always offers local HTTP on 127.0.0.1. LAN mode adds HTTPS listeners on one private address. It accepts loopback or private IPv4 peers. Use a trusted LAN, keep the IP stable, and do not forward the ports to the internet.

1. Transfer **only** `ash-cloud-ca.crt` from the server's data directory to the device using a trusted channel. Compare the SHA-256 fingerprint with the server if needed using `openssl x509 -in ash-cloud-ca.crt -noout -fingerprint -sha256`. Never distribute `ca.key`, `admin.token` or the database.
2. Trust the certificate in the client OS or browser used to open the links. On macOS, import into the login keychain and enable SSL trust for this certificate. On Windows, import into the current user's Trusted Root Certification Authorities store. Only install a root from a server you control. Ash Cloud never changes system trust settings automatically.
3. Open the printed LAN URL, for example `https://192.168.1.10:8876/`. The admin console needs the key. Readers only need the published URL, network reachability and certificate trust.
4. When a firewall is in use, allow inbound TCP from trusted clients to the web port, the private port if needed, and each published site's assigned port. Keep the network private. Check connectivity from the second device if requests time out.

To check HTTPS without installing the root, use the certificate explicitly.

```sh
curl --cacert ash-cloud-ca.crt -i https://192.168.1.10:8876/health
```

### Connect Ash Desktop

Open **Settings → Ash Cloud** in the Ash Agent Window. Desktop searches for local servers when this section opens. Choose a server and confirm its address against the CLI output, or enter the LAN HTTPS origin manually. Use the LAN address even on the host to create links that other devices can open. No service is selected by default. Every publishing client needs to trust the certificate. Only the server needs the CLI.

- **Share** works after connecting. Each new link uses its own owner key. Enable **Open shared chats only in Ash** for `ash://share/` links using the next port on the same host. Each private link contains a reader credential. Only send it to intended readers.
- **Sites** and **Files** require the admin key. Run `ash-cloud token` using the same data directory on the server and enter it in **Admin key** on a trusted client. This grants full administration of that server. Desktop uses encrypted machine storage when available. The browser and clients without secure storage keep the key in memory. Use **Disconnect and forget key** on a shared computer.
- **Manage Sites** publishes a single HTML file or an entire static output directory and copies the site address. Check the selected files before publishing. You can also switch versions or take a site offline. **Manage Files** uploads privately and can create or revoke download links.

For managed installations, the corresponding non-secret settings are

```json
{
  "ashCloud.serverUrl": "https://192.168.1.10:8876",
  "ashCloud.privateChat": false
}
```

Switching servers does not move or revoke existing links. Select the original server in the original profile to manage those links. No provider fallback is used.

Discovery is limited to private IPv4 interfaces. With `--lan`, the service listens for Ash Cloud v1 queries on UDP multicast `239.255.77.76:48876`. A unicast reply contains only a request nonce and the web port. Discovery does not authenticate servers or distribute keys. Allow local network access on the desktop and inbound UDP 48876 on the host, or use manual entry across subnets and networks that filter multicast. Discovery does not replace HTTPS verification.

## Use the CLI

The CLI works on the server and contacts its loopback API directly. It reads the admin key from the data directory and prints JSON. An agent can call these commands without embedding the key in prompts or scripts.

```sh
./ash-cloud share report.md --title "Weekly report" --ttl 86400
./ash-cloud publish report ./dist --spa
./ash-cloud publish report ./dist --spa --update
./ash-cloud publish landing ./landing.html
./ash-cloud upload document.pdf
./ash-cloud upload document.pdf --share --ttl 3600
```

The management page supports the same operations, plus expiration edits, revocation, private downloads, version history, rollback, unpublishing and deletion. Use `--ttl 0` for a permanent link. The default is seven days. Recipients can retain downloaded copies after access ends.

- **Share** handles Markdown notes, immutable chat snapshots and sandboxed Ash HTML exports. The existing Ash v1 client supplies a per-link owner credential. Any reachable LAN client can create a new snapshot using the Ash protocol. The server limits non-admin writes to 60 per minute per source IP and stores up to 512 MiB of snapshot bodies. Chat and note JSON are limited to 1 MiB, chat to 2,000 messages, and HTML exports to 64 pages and 4 MiB. Expiry is checked on reads and an automatic cleanup runs every minute.
- **Sites** serves static output including JavaScript. Build locally and inspect the output for secrets. Publish a single HTML file or a directory containing `index.html`. The CLI skips dotfiles and `node_modules`, rejects links and special files, and requires `--update` to overwrite an existing deployment. Each site uses its own origin and a stable port starting at 18080. Anyone on the trusted network who can reach the site can read its assets. A publish replaces the entire manifest in one transaction, retaining earlier versions. SHA-256 deduplication saves disk space. Each upload sends the full build. SPA mode falls back to the index on HTML navigation. Server execution and service workers are disabled.
- **Files** stores private downloads until a link is created. Creating another link invalidates its predecessor. Downloads are served as attachments. One upload or site build is limited to 64 MiB. A site accepts up to 2,048 files.

## HTTP endpoints

All management calls for Sites, Files, `GET /v1/info` and `GET /v1/shares` require the admin bearer token. A single administrator controls this installation. There are no per-user workspaces.

| Method and path | Behavior |
| --- | --- |
| `GET /health` | 204 with `X-Ash-Share-Protocol: 1`. The adjacent private port also returns `X-Ash-Share-Mode: private`. |
| `PUT /v1/shares/{id}?ttl=seconds` | Ash v1 owner bearer and HTML page array or `application/vnd.ash.chat+json`. The console and CLI also accept `application/vnd.ash.note+json` with title and text. |
| `GET / PATCH / DELETE /v1/shares/{id}` | Inspect, change TTL, or revoke. Send the current version in `If-Match` for updates and TTL changes. |
| `GET /s/{id}/` | Read a web snapshot. A second path component selects an HTML subpage. |
| `GET /v1/read/{id}` | Private listener only. Requires a reader bearer matching the independent `X-Ash-Share-Reader` used at creation. |
| `GET / POST /v1/files` | List or upload a single multipart file. |
| `GET / DELETE /v1/files/{id}` | Download privately or delete the file. |
| `POST / DELETE /v1/files/{id}/link` | Create or revoke a download URL. POST takes optional `?ttl=seconds`. |
| `GET /f/{key}` | Download via a live link. |
| `GET /v1/sites` | List deployments and active versions. |
| `PUT /v1/sites/{name}?spa=true` | Multipart upload. Set each field name to its relative path, for example `assets/main.js`. Use `If-Match` with the active revision, or 0 when inactive. |
| `GET / DELETE /v1/sites/{name}` | Inspect version history or delete all versions. |
| `POST /v1/sites/{name}/rollback/{version}` | Make the specified version active. |
| `POST /v1/sites/{name}/unpublish` | Disable serving while preserving history. |

## Backup and updates

Stop the process before copying the **whole data directory** to protected storage. SQLite contains the files, site bytes, versions, share content and metadata. Keep its WAL and sidecar files with it. The directory also contains the private CA key and admin token. To restore, stop the service, restore the directory with owner-only access, and start with the same address and ports. Do not start multiple processes on the same directory. Deleting `admin.token` while stopped causes the next start to generate a new key.

To upgrade, run `down`, back up the data directory, replace the executable and run your original `up --lan` command. If the old checkout used the Mac launchctl wrapper, use its original `down` command first. A fresh server certificate is issued at each LAN start using the persistent local CA. Restart at least annually to renew it.

## Build from source

A current stable Rust toolchain, a native C toolchain and CMake are required. On Windows use a Visual Studio developer shell with the C++ build tools and Windows SDK. Run `cargo build --release --locked` or `cargo install --path . --locked`. The checkout launcher `./ash-cloud build` builds the native executable on Unix.

For packaging from macOS, install the Rust targets below, Xcode command line tools, Zig and MinGW-w64. The build uses the existing Rustls provider, bundled SQLite and the self-contained musl linker on Linux. The Windows GNU build uses the assembly objects shipped with aws-lc-sys. No provider credentials are needed.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-pc-windows-gnu
for target in aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-pc-windows-gnu; do
    ./scripts/build-target.sh "$target" || exit 1
done
python3 scripts/package.py
(cd target/dist && shasum -a 256 -c SHA256SUMS)
```

The macOS package has a local ad hoc signature. These local artifacts carry no notarization or Windows publisher signature. Verify release provenance before installing. To package one target, use `python3 scripts/package.py --platform linux-arm64` or its matching platform name. The native Windows MSVC build can be packaged with `--platform windows-x64 --windows-toolchain msvc` after building with the explicit `--target x86_64-pc-windows-msvc`.

## Verification

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
python3 scripts/smoke.py target/release/ash-cloud
ASH_CLOUD_TEST_LAN="$(ipconfig getifaddr en0)" cargo test --locked --test service -- --include-ignored
./scripts/check-ash.sh
```

On Windows run `python scripts/smoke.py target/release/ash-cloud.exe`. The smoke test runs the standalone binary in temporary storage, exercises lifecycle commands, publishes content, then checks persistence across a restart. Pass `--lan` followed by the host address to test TLS. A manual workflow in `.github/workflows/native-tests.yml` runs the native suite on all three systems.

The opt-in Rust test uses a temporary data directory and HTTPS listeners on the assigned LAN address. It validates the server using the generated CA, tests the three modules and restarts the process. The last script uses the adjacent Ash checkout, its installed esbuild, and Node to run the existing Worker test file against a disposable local server. The first two cases use HTTP and the remaining three test the original in-memory implementation.
