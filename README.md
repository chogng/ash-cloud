# Ash Cloud

A Rust service for sharing snapshots, publishing sites, transferring files and collaborating on a trusted LAN. The console, HTTPS server and SQLite engine ship in one binary. The running service needs no cloud provider, account, DNS server, container or separate reverse proxy.

[Encrypted phone access](docs/mobile-relay.md) uses independent Web and
relay deployments for Ash distributions. The relay forwards encrypted
sessions. Both deployments leave the LAN console and pairing routes private.

## Install a release

[中文快速开始](QUICKSTART.zh-CN.md) · [Architecture](docs/architecture.md) · [Pairing v1](docs/pairing-v1.md) · [Collaboration and LiveKit](docs/collaboration.md)

Only the hosting device needs this CLI. Extract the matching archive to a stable directory. The binary includes the console and SQLite. No build tools are required to run it.

| Host | Package | Executable |
| --- | --- | --- |
| macOS on Apple silicon or Intel | `ash-cloud-macos-universal.tar.gz` | `ash-cloud` |
| Linux x86_64 | `ash-cloud-linux-x64.tar.gz` | `ash-cloud` |
| Linux aarch64 | `ash-cloud-linux-arm64.tar.gz` | `ash-cloud` |
| Windows x64 | `ash-cloud-windows-x64.zip` | `ash-cloud.exe` |

**Upgrading from ash-collab-server?** [Import its database](docs/collaboration.md#import-an-existing-host) before starting this version for the first time.

Open a terminal in the extracted directory on a trusted network.

### macOS and Linux

```sh
./ash-cloud up
```

### Windows PowerShell

```powershell
.\ash-cloud.exe up
```

Open **Settings → Ash Cloud** in Ash Desktop on the same LAN. Select **Pair with QR code** to scan the terminal with a camera or choose a QR image. Confirm the address and administrator access. You can also choose the discovered server and type the pairing code. This connects Share, Sites and Files. No OS certificate installation or manual admin key is needed for Ash Desktop.

### Manage the server

- `up` selects a private LAN IPv4 address, starts a background process and displays a QR and a matching single-use code valid for five minutes. Redirected output omits the QR by default. Use `up --qr` or `pair --qr` to include it. Treat the entire output as private. Use `ash-cloud pair` for each additional device or to replace an expired or unused code. Only share codes with trusted administrators.
- `status` shows the console, LAN address and data directory. `down` requests a clean shutdown through that directory. These commands leave system startup settings and firewall rules unchanged.
- `start` runs in the foreground. Use `start --lan 192.168.1.10` in an OS service manager if the host must restart unattended. Use the same account and data directory. Run one instance per data directory.
- To choose a specific interface, use `up --lan 192.168.1.10`. Use `up --local` or `start` for loopback only. A separately configured collaboration proxy remains reachable through its reverse proxy. The `ASH_CLOUD_LAN` environment variable also selects an address. To change the port, pass `--port 8976` on startup and on local upload, share and publish commands. The following port is reserved for private chat links.
- Default data lives under `~/.local/share/ash-cloud` on Unix (`$XDG_DATA_HOME/ash-cloud` if set) and `%LOCALAPPDATA%\Ash Cloud` on Windows. Use `--data-dir` or `ASH_CLOUD_DATA` to override it for every command. Keep this directory private, outside any published content.
- Open [the local console](http://127.0.0.1:8876/) on the host and enter the output of `token`. The optional sign-in preference keeps the key in tab session storage. The browser signs out after 30 idle minutes by default. Change this in **系统设置**. Open **概览 → 连接信息** for client settings.

## Channels, shared documents and calls

The loopback console has a **协作服务** section with dedicated channels, documents, calls, meetings and media pages. The [console guide](docs/collaboration.md#local-console) covers member credentials, LiveKit checks, editor origins and meeting retention.

The main listener also hosts document collaboration, channels, notes and messages. Use `./ash-cloud collaboration-token` on the host to create a space. Each member joins using a separate invitation. Configure the editor origin for notes and documents. LiveKit can run externally, launch on demand, or start with Cloud and restart automatically after an exit. A dedicated loopback listener lets [Tailscale Serve](docs/collaboration.md#tailscale-serve) keep existing collaboration addresses without exposing the console. See [connection, migration and media settings](docs/collaboration.md).

## Connect another device

The service always offers local HTTP on 127.0.0.1. LAN mode adds HTTPS listeners on one private address. It accepts loopback or private IPv4 peers. Use a trusted LAN, keep the IP stable, and do not forward the ports to the internet.

### Connect Ash Desktop

A camera or screenshot can pair without network discovery. Ash decodes QR images locally. A screenshot grants the same access as the code, so keep it private and delete it after pairing. For manual pairing, select the discovered server or enter the full LAN HTTPS address, even when using Ash on the server itself. Enter the code shown by `up` or `pair`. Spaces and hyphens are optional. Pairing verifies the server certificate against the code and grants content management access using a separate device token. Ash keeps the server authority and token in encrypted machine storage. If secure storage is unavailable, the connection lasts until Ash exits.

Use **Disconnect and forget server** to remove the local credential and trust. Changing the server address or replacing the data directory requires a new pairing. Restarting with the same data and address keeps existing clients connected.

- **Share** works after connecting. Each new link uses its own owner key. Enable **Open shared chats only in Ash** for `ash://share/` links using the next port on the same host. Each private link contains a reader credential. Only send it to intended readers.
- **Manage Sites** publishes a single HTML file or an entire static output directory and copies the site address. Check the selected files before publishing. You can also switch versions or take a site offline. **Manage Files** uploads privately and can create or revoke download links.

For managed installations, the corresponding non-secret settings are

```json
{
  "ashCloud.serverUrl": "https://192.168.1.10:8876",
  "ashCloud.privateChat": false
}
```

Switching servers does not move or revoke existing links. Select the original server in the original profile to manage those links. No provider fallback is used.

Discovery is limited to private IPv4 interfaces. In LAN mode, the service listens for Ash Cloud v1 queries on UDP multicast `239.255.77.76:48876`. A unicast reply contains only a request nonce and the web port. Discovery does not authenticate servers or distribute keys. Allow local network access on the desktop and inbound UDP 48876 on the host, or use manual entry across subnets and networks that filter multicast. Discovery does not replace HTTPS verification.

### External browsers and link recipients

Pairing is scoped to Ash Desktop and leaves the operating system trust store unchanged. External browsers need separate certificate trust for HTTPS links. Never give a reader the pairing code.

1. Transfer **only** `ash-cloud-ca.crt` from the server's data directory to the device using a trusted channel. Compare the SHA-256 fingerprint with the server if needed using `openssl x509 -in ash-cloud-ca.crt -noout -fingerprint -sha256`. Never distribute `ca.key`, `admin.token` or the database.
2. Trust the certificate in the client OS or browser used to open the links. On macOS, import into the login keychain and enable SSL trust for this certificate. On Windows, import into the current user's Trusted Root Certification Authorities store. Only install a root from a server you control. Ash Cloud never changes system trust settings automatically.
3. Open the printed LAN URL, for example `https://192.168.1.10:8876/`. The admin console needs the key. Readers only need the published URL, network reachability and certificate trust.
4. When a firewall is in use, allow inbound TCP from trusted clients to the web port, the private port if needed, and each published site's assigned port. Keep the network private. Check connectivity from the second device if requests time out.

To check HTTPS without installing the root, use the certificate explicitly.

```sh
curl --cacert ash-cloud-ca.crt -i https://192.168.1.10:8876/health
```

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

- **Share** handles Markdown notes, immutable chat snapshots and sandboxed Ash HTML exports. The existing Ash v1 client supplies a per-link owner credential. Any reachable LAN client can create a new snapshot using the Ash protocol. The server limits non-admin writes to 60 per minute per source IP and limits the combined size of live snapshots to 512 MiB. Duplicate snapshots count once per link toward that limit. Identical bodies share one stored copy until the last reference is released. Chat and note JSON are limited to 1 MiB, chat to 2,000 messages, and HTML exports to 64 pages and 4 MiB. Expiry is checked on reads and an automatic cleanup runs every minute.
- **Sites** serves static output including JavaScript. Build locally and inspect the output for secrets. Publish a single HTML file or a directory containing `index.html`. The CLI skips dotfiles and `node_modules`, rejects links and special files, and requires `--update` to overwrite an existing deployment. Each site uses its own origin and a stable port starting at 18080. Anyone on the trusted network who can reach the site can read its assets. A publish replaces the entire manifest in one transaction, retaining earlier versions according to the configured policy. SHA-256 deduplication saves disk space. Each upload sends the full build. SPA mode falls back to the index on HTML navigation. Server execution and service workers are disabled.
- **Files** stores private downloads until a link is created. Creating another link invalidates its predecessor. Downloads are served as attachments. One upload or site build is limited to 64 MiB. A site accepts up to 2,048 files.

## Manage this installation

On the host, sign in to the [local console](http://127.0.0.1:8876/) with the original admin key and open **设备管理**. You can generate or replace a one-time pairing QR and code when LAN mode is enabled. Open **数据库** for health checks, migration history, storage and backups. Use **系统设置** to cancel an unused code. Last access is recorded at most once per minute. The CLI finds the current port from the selected data directory. Replace `DEVICE_ID` with a complete 32-character ID from the device list.

```sh
./ash-cloud admin status
./ash-cloud admin devices
./ash-cloud admin audit --limit 25
./ash-cloud admin audit --device DEVICE_ID
./ash-cloud admin rename DEVICE_ID "Studio laptop"
./ash-cloud admin revoke DEVICE_ID
```

Revocation blocks future management requests from that device. Existing links, downloaded files, separate per-link credentials and other devices remain usable. Pair the device again to grant new access. The list never includes token verifiers or bearer tokens.

`./ash-cloud admin check` works before or after an upgrade, including while stopped. It opens the existing SQLite database read-only, reports pending migrations, checks SQLite integrity, foreign keys and the actual schema including triggers and indexes, and verifies every content digest. It also checks for unreferenced bodies, inconsistent storage totals, invalid ports, incomplete releases and invalid link states. It may take time on large installations. The command exits unsuccessfully on a missing database or a failed check. It does not apply migrations, change credentials or repair data.

### Operation history

**操作审计** shows the latest 10,000 committed operations, newest first. Choose **操作记录** on a device to see its activity. The filter includes actions by that device and its own pairing, rename and revocation events. You can still query a revoked ID. Use `admin audit --before ID` with the previous page's `nextBefore` and repeat any device filter. The CLI defaults to 50 records per page.

History begins at the upgrade. It covers device and storage policy changes, share changes, file uploads, links, deletions, site releases and automatic cleanup. Each item contains a time, actor category, public device ID when applicable, action, target and optional release version. Private share targets are omitted. The log excludes credentials, URLs, file names, titles and bodies. Reads, failed requests and offline operations are outside its scope. Restoring a backup also restores its history.

### Storage policy

Open **系统设置 → 存储与清理策略** on the local console with the original admin key. The CLI offers the same settings. Omitted options keep their existing values.

```sh
./ash-cloud admin policy --limit-mib 10240 --reserve-mib 256
./ash-cloud admin policy --keep-versions 0 --max-age-days 0
```

- The default budget covers 10 GiB of deduplicated payloads across Share, Sites and Files. The 512 MiB live-link Share quota still applies independently. The server checks for the incoming payload size plus 256 MiB of free disk space before staging an upload. SQLite indexes, free pages, the WAL, backups and other processes also use disk space. Monitor actual free space in `admin status`.
- An upload that would increase usage beyond the budget or fail the disk check returns HTTP 507. Lowering the limit preserves existing data. Deletion and link revocation remain available.
- Both retention rules default to 0 (disabled). A positive version count keeps the N newest releases per site. A positive age in days expires older releases based on publication time. Exceeding either rule permanently removes an inactive version on publish or during the minute cleanup, including at startup. Automatic cleanup always protects the active and newest releases, including after rollback. Make a backup before enabling retention.
- Under **站点管理 → 历史版本**, delete individual inactive releases or restore one. A file or asset is collected only after its last reference disappears. Version numbers increase even after deleting the newest release.

## HTTP endpoints

All management calls for Sites, Files, `GET /v1/info`, `GET /v1/sync` and `GET /v1/shares` require the admin bearer token or a paired device token. One installation administrator controls the content catalog. Collaboration spaces have independent members and permissions.

| Method and path | Behavior |
| --- | --- |
| `GET /v1/sync` | Pull a consistent `{shares, sites, files}` catalog. Send the previous `ETag` as `If-None-Match` for a 304 response when unchanged. Private chats are excluded. |
| `GET /v1/sync?limit=100` or `GET /v1/sync?since=CURSOR&limit=100` | Start or continue a paginated catalog pull. See [Incremental pulls](#incremental-pulls). |
| `GET /v1/admin/audit` | Loopback and original admin key only. Optional `limit`, exclusive `before` ID, full `device` ID and time bounds `from` (inclusive) and `until` (exclusive) in Unix milliseconds. Returns `{items, nextBefore}` with a null continuation at the end. |
| `GET / POST / DELETE /v1/admin/invite` | Loopback master only. Check availability, generate a one-use code with QR modules, or invalidate the pending invitation. |
| `GET / POST /v1/admin/maintenance` | Loopback master only. GET returns the most recent job and web backups. POST accepts JSON with `action` set to `check`, `backup`, `verify` or `restore`. The last two require a listed backup `id`. A 202 starts a background job. |
| `GET /v1/admin/status` | Loopback and original admin key only. Returns schema version, ordered migration history, storage use and counts. |
| `PATCH /v1/admin/policy` | Same local access. Send any of `limitMiB`, `reserveMiB`, `keepVersions` or `maxAgeDays` as integers. GET status includes the current policy. |
| `GET /v1/admin/devices` | Same local access. Lists public device IDs, labels, creation and last-use timestamps. |
| `PATCH /v1/admin/devices/{id}` | Same local access. Send `{"label":"Studio laptop"}` with 1 to 64 characters. |
| `DELETE /v1/admin/devices/{id}` | Same local access. Revokes one credential. Returns 204 or 404 for an unknown ID. |
| `POST /v1/pair/code` | Loopback only. Requires the original admin token. Rotates the short-lived pairing code. |
| `GET /v1/pair` | LAN HTTPS only. Returns the public CA and a proof bound to the origin, active leaf certificate and CA. |
| `POST /v1/pair` | LAN HTTPS only. Redeems the verified code once, issuing an independent device token and public `deviceId`. |
| `GET /health` | 204 with `X-Ash-Share-Protocol: 1`. The adjacent private port also returns `X-Ash-Share-Mode: private`. |
| `PUT /v1/shares/{id}?ttl=seconds` | Ash v1 owner bearer and HTML page array or `application/vnd.ash.chat+json`. The console and CLI also accept `application/vnd.ash.note+json` with title and text. |
| `GET / PATCH / DELETE /v1/shares/{id}` | Inspect, change TTL, or revoke. Send the latest opaque `version` in `If-Match` for updates and TTL changes. Save the new value after every edit. On 409 refresh before retrying. |
| `GET /s/{id}/` | Read a web snapshot. A second path component selects an HTML subpage. |
| `GET /v1/read/{id}` | Private listener only. Requires a reader bearer matching the independent `X-Ash-Share-Reader` used at creation. |
| `GET / POST /v1/files` | List or upload a single multipart file. |
| `GET / DELETE /v1/files/{id}` | Download privately or delete the file. |
| `POST / DELETE /v1/files/{id}/link` | Create or revoke a download URL. POST takes optional `?ttl=seconds`. |
| `GET /f/{key}` | Download via a live link. |
| `GET /v1/sites` | List deployments and active versions. |
| `PUT /v1/sites/{name}?spa=true` | Multipart upload. Set each field name to its relative path, for example `assets/main.js`. Use `If-Match` with the active revision, or 0 when inactive. |
| `GET / DELETE /v1/sites/{name}` | Inspect version history or delete all versions. |
| `DELETE /v1/sites/{name}/versions/{version}` | Delete an inactive release. An active release returns 409. |
| `POST /v1/sites/{name}/rollback/{version}` | Make the specified version active. |
| `POST /v1/sites/{name}/unpublish` | Disable serving while preserving history. |

The share, site, file and device list endpoints accept `?limit=100&offset=0`. They still return arrays. Omit both parameters for the full list. A site includes its full release history even at a page boundary. The HTTP page size defaults to 100 when paging and accepts 1–200.

### Incremental pulls

1. Check `syncPageLimit` in `/v1/info` for support. Start with an empty catalog and request `GET /v1/sync?limit=100`. Alternatively take the full catalog and its `X-Ash-Sync-Cursor` header from a 200 response or reuse the matching cached catalog on a 304.
2. Each paged response contains `shares`, `sites`, `files`, `deleted`, `cursor` and `more`. Remove keys listed in the corresponding arrays under `deleted`. Replace or insert each returned object by share ID, site name or file ID. A page may contain fewer items than requested because multiple changes to the same key resolve to the current state.
3. While `more` is true, pass the URL-encoded cursor as `since` on the next request. Save the resulting catalog and cursor together. Reuse the last cursor on future refreshes. An idle pull returns empty arrays. Expired shares appear as deletions and expired file links as file updates.
4. After a 410, discard the cursor and rebuild from an empty catalog. This can happen after 50,000 newer changes, an origin change or a restore onto a different history. A malformed cursor returns 400. Every page requires a valid credential.

## Backup and updates

**数据库** manages web snapshots in `web-backups/` under the selected data directory. Only one console job runs at a time. GET the maintenance status until the job ends. The last job report is kept in memory until another job or restart. A restore verifies its source and creates a separate installation under `web-restores/`. Record the returned directory, stop the original service and point `--data-dir` at the new installation to switch. Protect these directories and copy important backups to separate storage. CLI snapshots and scheduled retention remain independent.

A manual backup works while running or stopped. Choose a new private directory outside any published content. Snapshots contain the admin token, all content, device credentials and, when present, the collaboration database and bootstrap credential, CA key and certificate. Back up the host's `collaboration.json`, LiveKit executable, YAML and media secret separately. Treat backups as secrets. Store them on a protected volume with enough free space for the complete database.

```sh
./ash-cloud admin backup ./private-snapshots/before-upgrade
./ash-cloud admin verify-backup ./private-snapshots/before-upgrade
./ash-cloud admin restore ./private-snapshots/before-upgrade --data-dir ./restored
./ash-cloud admin check --data-dir ./restored
```

The snapshot includes committed WAL data. Verification checks its file manifest, credential formats, CA key pairing, schema, consistency and content digests. Restore verifies again before publishing the new directory. The destination must not already exist. To switch installations, stop the original process and use the restored directory on every subsequent command with the original address and ports. Review device and link access after restoring an older snapshot, as it can undo later revocations. Never start an instance directly in a backup directory.

For automatic daily backups set `ASH_CLOUD_BACKUP_DIR` to a dedicated private directory in the environment of `up` or `start`. The server checks at startup and hourly, creates at most one managed snapshot per UTC day and keeps the seven newest for that admin key. Manual backups are separate. Failures are reported on stderr or in `service.log` and retried on the next check. Automatic backups are disabled by default.

Before upgrading, stop the service, make and verify a backup, and run the new binary's `admin check`. A stopped full-directory copy including WAL sidecars is also supported. The first start applies pending migrations through schema v5. Databases from before the v1 migration ledger are incompatible. Keep those directories intact and select a fresh empty directory with `--data-dir` or `ASH_CLOUD_DATA`. Each fresh installation has its own CA and credentials.

After large deletions, SQLite can reuse free pages. To shrink the file, back up first, stop the service and run `./ash-cloud admin vacuum` with ample temporary disk space. It verifies integrity before and after compaction. Deleting `admin.token` while stopped causes the next start to generate a new key and invalidate all paired device credentials.

A fresh server certificate is issued at each LAN start using the persistent local CA. Restart at least annually to renew it.

## Uninstall

Run `./ash-cloud uninstall` to preview the executable and data paths. Include the same `--data-dir` or `ASH_CLOUD_DATA` used at startup. Add `--purge` to preview the local files marked for permanent deletion. Review the plan and [back up](#backup-and-updates) anything needed for recovery first. On Windows use `.\ash-cloud.exe`.

| Command | Result |
| --- | --- |
| `./ash-cloud uninstall --yes` | Stop the selected instance and its managed LiveKit. Remove the running CLI executable and retain data for reinstallation. |
| `./ash-cloud uninstall --purge --yes` | Also delete the installation's databases, credentials, certificates, settings, logs and standard runtime files under `livekit/`. |
| `./ash-cloud uninstall --purge --keep-binary --yes` | Remove only the selected installation's local data. Useful for a binary shared by multiple instances. |

Removal uses known installation filenames and the instance lock. Backups, web restores, other files and external media paths remain in place and can contain secrets. The command leaves Tailscale Serve, OS trust and external startup jobs unchanged. In a source checkout the launcher and repository remain. Running the launcher again rebuilds a missing native executable.

## Build from source

The [workspace architecture](docs/architecture.md) separates sixteen Rust libraries from the single CLI. Console assets in `admin/` and SQL in `migrations/` are compiled into the executable. The release tooling and target definitions live in `deploy/`.

For frontend development, use Node.js 22 or newer, then run `npm ci --prefix admin` and `npm run build --prefix admin` before rebuilding Rust. Commit the generated `admin/dist/app.js` with the React and TypeScript sources. The build type-checks the console and tests cursor handling. Normal Cargo builds and installed binaries use the embedded assets without Node.js.

A current stable Rust toolchain, a native C toolchain and CMake are required. Cargo fetches the shared Ash collaboration libraries from a pinned Git revision. A sibling checkout is only needed for the optional desktop compatibility scripts. On Windows use a Visual Studio developer shell with the C++ build tools and Windows SDK. Run `cargo build --release --locked` or `cargo install --path . --locked`. The checkout launcher `./ash-cloud build` builds the native executable on Unix.

For packaging from macOS, install the Rust targets below, Xcode command line tools, Zig and MinGW-w64. The build uses the existing Rustls provider, bundled SQLite and the self-contained musl linker on Linux. The Windows GNU build uses the assembly objects shipped with aws-lc-sys. No provider credentials are needed.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-pc-windows-gnu
for target in aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-pc-windows-gnu; do
    ./deploy/build-target.sh "$target" || exit 1
done
python3 deploy/package.py
(cd target/dist && shasum -a 256 -c SHA256SUMS)
```

The macOS package has a local ad hoc signature. These local artifacts carry no notarization or Windows publisher signature. Verify release provenance before installing. To package one target, use `python3 deploy/package.py --platform linux-arm64` or its matching platform name. The native Windows MSVC build can be packaged with `--platform windows-x64 --windows-toolchain msvc` after building with the explicit `--target x86_64-pc-windows-msvc`.

## Verification

```sh
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --locked --release
python3 scripts/smoke.py target/release/ash-cloud
ASH_CLOUD_TEST_LAN="$(ipconfig getifaddr en0)" cargo test --locked --test service -- --include-ignored
./scripts/check-ash.sh
node scripts/check-sync.mjs
node scripts/check-pairing.mjs
```

On Windows run `python scripts/smoke.py target/release/ash-cloud.exe`. The smoke test runs the standalone binary in temporary storage, exercises lifecycle commands, publishes content, then checks persistence across a restart. Pass `--auto` to test automatic selection, authenticated TLS pairing, code replacement, replay rejection and single-device revocation across a restart. Add `--discovery` on an isolated LAN host with UDP 48876 free. A manual workflow in `.github/workflows/native-tests.yml` runs the native suite on all three systems.

The opt-in Rust test uses a temporary data directory and HTTPS listeners on the assigned LAN address. It validates the server using the generated CA, tests the three modules and restarts the process. The pairing test exercises real terminal QR decoding with the Ash client. `check-ash.sh` uses the adjacent Ash checkout, its installed esbuild, and Node to run the existing Worker test file against a disposable local server. The first two cases use HTTP and the remaining three test the original in-memory implementation.
