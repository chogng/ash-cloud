# Ash Cloud

A Rust service for sharing snapshots, publishing sites, transferring files and collaborating on a trusted LAN. The console, HTTPS server and SQLite engine ship in one binary. The running service needs no cloud provider, account, DNS server, container or separate reverse proxy.

[Encrypted phone access](docs/mobile-relay.md) uses independent Web and
relay deployments for Ash distributions. The relay forwards encrypted
sessions. Both deployments leave the LAN console and pairing routes private.

## Install a release

[中文快速开始](QUICKSTART.zh-CN.md) · [Architecture](docs/architecture.md) · [Pairing v1](docs/pairing-v1.md) · [Collaboration and LiveKit](docs/collaboration.md)

For hosting, only the server needs this CLI. [Running commands and tests through Cloud](#test-a-local-change-on-another-computer) is available in Ash Desktop builds with the Cloud device component, or via the CLI on both computers. Choose one method below. No build tools are required.

### Install from the terminal

**macOS and Linux** (x86_64 and ARM64)

```sh
curl -fsSL https://github.com/chogng/ash-cloud/releases/latest/download/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
```

**Homebrew** on macOS or Linux

```sh
brew install chogng/tap/ash-cloud
```

**Windows x64** in PowerShell

```powershell
irm https://github.com/chogng/ash-cloud/releases/latest/download/install.ps1 | iex
```

The scripts download the latest stable release, check its SHA-256 digest and version, and refuse to overwrite an existing executable. They do not start the server. The shell installer uses `~/.local/bin`. Add it to your shell profile if absent. PowerShell adds `%LOCALAPPDATA%\Programs\ash-cloud\bin` to the user PATH. Set `ASH_CLOUD_BIN_DIR` to choose an absolute directory (manage PATH yourself) or `ASH_CLOUD_VERSION` to pin a release such as `0.1.1`. Review the [shell](https://github.com/chogng/ash-cloud/blob/main/deploy/install.sh) or [PowerShell](https://github.com/chogng/ash-cloud/blob/main/deploy/install.ps1) script before running if desired.

**Upgrading from ash-collab-server?** [Import its database](docs/collaboration.md#import-an-existing-host) before starting this version for the first time.

On a trusted private network, run `ash-cloud up`, then pair in Ash Desktop. Use `ash-cloud up --local` for loopback only. Throughout this guide replace `./ash-cloud` or `.\ash-cloud.exe` with `ash-cloud` for a PATH installation.

### Manual download

Get the [latest release](https://github.com/chogng/ash-cloud/releases/latest), compare your archive with `SHA256SUMS` and extract it to a stable directory. The macOS binary has an ad hoc signature and is not notarized. The Windows binary has no publisher signature.

| Host | Package | Executable |
| --- | --- | --- |
| macOS on Apple silicon or Intel | `ash-cloud-macos-universal.tar.gz` | `ash-cloud` |
| Linux x86_64 | `ash-cloud-linux-x64.tar.gz` | `ash-cloud` |
| Linux aarch64 | `ash-cloud-linux-arm64.tar.gz` | `ash-cloud` |
| Windows x64 | `ash-cloud-windows-x64.zip` | `ash-cloud.exe` |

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

### Linux startup and background service

On a systemd host, use the same Unix account and data directory for every command. Stop a manual instance with `ash-cloud down` before installing the service. Do not start a second instance with `up`.

```sh
ash-cloud service install
ash-cloud service status
ash-cloud pair
```

Installation starts the server and enables the user unit at login. It detects a private LAN on each start. Use `service install --local` for loopback or `service install --lan 192.168.1.10 --port 8976` for a fixed address. To run at boot without an interactive login, enable lingering for this account with `loginctl enable-linger "$USER"` if appropriate. This setting affects all the account's user services. Environment variables from your interactive shell do not automatically persist in systemd. Configure any needed server environment separately.

Use `ash-cloud service start`, `stop`, `restart` or `status` and inspect logs with `journalctl --user -u ash-cloud.service`. Run `ash-cloud service uninstall` before removing the executable or changing the startup arguments. It stops and disables the unit and retains data. For Homebrew-managed startup, use `brew services start ash-cloud` and `brew services stop ash-cloud` instead of installing a second service.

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

Pairing scopes certificate trust to the client and leaves the operating system trust store unchanged. External browsers need separate certificate trust for HTTPS links. Never give a reader the pairing code.

1. Transfer **only** `ash-cloud-ca.crt` from the server's data directory to the device using a trusted channel. Compare the SHA-256 fingerprint with the server if needed using `openssl x509 -in ash-cloud-ca.crt -noout -fingerprint -sha256`. Never distribute `ca.key`, `admin.token` or the database.
2. Trust the certificate in the client OS or browser used to open the links. On macOS, import into the login keychain and enable SSL trust for this certificate. On Windows, import into the current user's Trusted Root Certification Authorities store. Only install a root from a server you control. Ash Cloud never changes system trust settings automatically.
3. Open the printed LAN URL, for example `https://192.168.1.10:8876/`. The admin console needs the key. Readers only need the published URL, network reachability and certificate trust.
4. When a firewall is in use, allow inbound TCP from trusted clients to the web port, the private port if needed, and each published site's assigned port. Keep the network private. Check connectivity from the second device if requests time out.

To check HTTPS without installing the root, use the certificate explicitly.

```sh
curl --cacert ash-cloud-ca.crt -i https://192.168.1.10:8876/health
```

## Use the CLI

The following content commands run on the server and contact its loopback API directly. It reads the admin key from the data directory and prints JSON. An agent can call these commands without embedding the key in prompts or scripts.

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

## Test a local change on another computer

Run commands on Windows from a Mac through one trusted LAN Cloud host. This can be the Mac itself. Use execution protocol v2 on the host and both clients. Existing execution pairings remain valid. Both devices make outbound connections to the main HTTPS port. No SSH setup or additional inbound listener is required.

Start the host with `./ash-cloud up`. In the [local console](http://127.0.0.1:8876/#devices) choose **设备管理 → 添加执行设备**. Use one account, such as `studio`, and a different name for each machine. This account is local to the Cloud installation. Desktop sign-in and content-management credentials carry no execution authority.

### Ash Desktop

Use Settings → Ash Cloud → Remote execution on each computer. Enroll each device once with a separate code from the host console. Inbound access is off by default. On the target, choose the controller, verify its full ID in the native prompt and allow access until revoked. This permits **arbitrary programs with the signed-in OS user’s privileges**. Use a dedicated unprivileged account. Grant the reverse direction separately if needed. One target accepts one controller and one running job at a time.

On the controller, select the execution environment, enter a program with literal arguments and choose **Test Git project** for a tracked snapshot or **Run command** for the remote home directory. The command palette also offers both actions. The selection applies to Cloud commands and tests. Recent jobs show output and exit codes and support cancellation. Once a job appears, the controller can disconnect. The host and both clients must support execution protocol v2.

The desktop stores the execution credential, selected target and grant using machine-local encryption. The Windows tray keeps an authorized target online after closing the last window. Login startup is an existing optional setting. Quitting the target stops its jobs and discards logs. Starting Ash restores the grant until revoked. A new device ID always needs new consent. The CLI and desktop register separate execution identities. Choose one enrollment method per device name.

### Command-line enrollment

1. Create `studio/mac` in the console or run `./ash-cloud pair --account studio --name mac` on the host. On the Mac run `./ash-cloud device connect https://192.168.1.10:8876` with the actual LAN address shown. Enter the code when prompted.
2. After the Mac connects, create `studio/win` or run `./ash-cloud pair --account studio --name win`. In Windows PowerShell run `.\ash-cloud.exe device connect https://192.168.1.10:8876` with the same address and enter the new code. Codes are single use, last five minutes and replace any pending code.
3. On Windows verify the controller with `.\ash-cloud.exe device list`. Run `.\ash-cloud.exe device serve --allow mac` as a dedicated, unprivileged user. For an explicit ID, copy the command from **远程执行** in the console. Leave the terminal open until done.

**This grants the selected device full command execution as the current OS user.** The grant binds to the device ID for the life of this process. Use `--dir` for the starting directory of ordinary commands and `--timeout` for a per-job limit in seconds (default 3600, maximum 43200, including upload and checkout). One job runs at a time. Cloud relays the commands, code and results over two TLS connections and can see their contents. The relay does not persist them. The target reconnects after a temporary outage without replaying interrupted jobs.

On the Mac, use `exec` for a program already on Windows and `test` for a private checkout of your local working tree. Both machines need recent Git for `test`. Install test tools on Windows. The CLI returns stdout, stderr and process status. Use the actual project path in place of `../ash`.

```sh
./ash-cloud device list
./ash-cloud device exec win --os windows -- git --version
./ash-cloud device test win --repo ../ash --os windows --dry-run -- cargo test --locked
./ash-cloud device test win --repo ../ash --os windows -- cargo test --locked
```

Cloud accepts packs up to 512 MiB. See [snapshot behavior](#snapshot-behavior) for file selection and dependency setup. The CLI saves one identity per data directory under `device/`. Keep it private. Use `device disconnect` to revoke the current identity and clear the saved connection. For an unreachable host, `device disconnect --local-only` clears local credentials only. Revoke the old device on the host separately. Revocation ends the grant as soon as the target receives the notice or revalidates membership on reconnect. To stop a job while the target is offline, press Ctrl+C on the target. Reusing a name never transfers a running grant.

### Recover a job after disconnecting

Wait for the target to acknowledge startup with a job ID before closing the Mac. Both `device exec` and `device test` accept `--detach`, which prints the ID to stdout and returns immediately after startup. Use `--os windows` to reject a different OS before transferring the command or snapshot. Devices never fall back to executing locally.

```sh
job=$(./ash-cloud device test win --repo ../ash --os windows --detach -- cargo test --locked)
./ash-cloud device jobs win
./ash-cloud device resume win "$job"
echo $?
```

- The target keeps running the accepted job even if the controller and Cloud host both go offline. A connected observer tries to reconnect for 30 seconds after detecting an interruption. Ctrl+C on the controller detaches the observer.
- After opening a new terminal, get the ID from `device jobs win`. The list is newest first. A running job has a null `outcome`. If startup confirmation was lost, check the list before submitting again.
- `device resume win JOB_ID` replays retained stdout and stderr, follows live output and returns the remote exit code. Add `--from BYTES` to skip a known prefix counted across both streams. Use `device cancel win JOB_ID` to stop a running job.
- Keep Windows awake and leave `device serve` open. It holds up to eight jobs in memory for an hour after completion. Each log retains the latest 8 MiB or 8192 chunks, whichever limit is reached first. A warning reports missing bytes. Stopping the runner ends its grant, terminates active work and discards this history.

### Optional direct SSH connection

You can also connect directly through OpenSSH without a running Cloud service. Job recovery is specific to the Cloud device commands.

1. Install a recent Git and this version of `ash-cloud` on both computers. Put the target binary and test tools on the SSH account's noninteractive `PATH`. For Windows, enable [OpenSSH Server](https://learn.microsoft.com/en-us/windows-server/administration/openssh/openssh_install_firstuse) and set up [key authentication](https://learn.microsoft.com/en-us/windows-server/administration/openssh/openssh_keymanagement) for a dedicated, non-administrator test account.
2. Configure an alias such as `win` in the Mac's `~/.ssh/config` or replace it with `user@hostname`. Use `ash-cloud ssh win` to sign in and verify the host key against the Windows machine. Exit the session. Check and test require an already trusted host and noninteractive authentication.
3. From the local project, check the target, preview what will be sent and start a test.

```sh
ash-cloud remote check win
ash-cloud remote test win --os windows --dry-run -- cargo test --locked
ash-cloud remote test win --os windows -- cargo test --locked
```

The SSH check prints the target OS, architecture, Git and helper versions.

### Snapshot behavior

For both transports, the OS guard stops a mismatch before any source is sent. Use `--repo ../ash` to select another repository. A path inside the repository still selects its entire tree. The temporary checkout includes the current contents of tracked files, staged additions and deletions. Untracked files are skipped by default. Review the list with `--dry-run` and stage specific files or add `--include-untracked` to send all non-ignored new files. Already tracked secrets are included even when an ignore rule matches. Keep credentials outside the tree.

The target checks out a synthetic root commit. The source repository's history and remotes stay on the sender. Keep local dependencies and build products ignored. Submodules and nested repositories are rejected when present in the snapshot.

**Repeat Cloud tests.** The first test uploads a complete tree. When both helpers and the relay support incremental sync, subsequent tests send only changed Git objects, including the directory changes for deletes and renames. An identical tree needs no pack. The CLI reports the sync mode and compressed bytes. The controller records Git object IDs under `snapshot-index/` in its data directory. A missing baseline falls back to a full transfer. With an older relay or helper, each run uses a disposable full checkout.

The authorized runner keeps the two most recently completed project checkouts. Each is scoped to the device pair, local repository path and tracked-only or include-untracked selection. The runner restores source files and removes other generated files before each test. Common dependency and build directories such as `node_modules/`, `target/`, `.venv/` and `.gradle/` stay in place when recognized dependency inputs are unchanged. Changes to files such as `package.json`, `pnpm-lock.yaml`, `Cargo.lock` or `pyproject.toml` clear those caches. Run the project's setup on the target when needed. A command that always reinstalls dependencies still does so. A relay or sender reconnect preserves the checkout while the runner stays alive. Ending the grant or restarting the runner drops it. Cancelled and timed-out jobs discard their checkout.

**SSH tests.** Each run sends a full pack to a disposable checkout. For repeated Rust builds on a trusted project, pass a dedicated target directory such as `-- cargo test --locked --target-dir C:/build-cache/ash`. Keep separate caches for different projects.

The command after `--` receives literal arguments and runs from the repository root with closed stdin. For multiple steps, invoke a checked-in script such as `-- powershell.exe -NoProfile -NonInteractive -File scripts/test.ps1`. The target account has normal OS permissions. The temporary directory protects existing checkouts from synchronization changes, but does not sandbox code. Use trusted code and a trusted target.

Output streams back to the caller. Exit codes 0–255 pass through. Larger or negative codes are reported as failures with the original value. SSH removes its temporary checkout on normal completion. A broken connection reports an error without retrying the command. Check the target before rerunning because work may still be running and an interrupted process can leave a temporary directory. This mode is intended for command-line tests. Tests requiring a signed-in desktop may need an interactive runner.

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
| `POST /v1/pair/device-code` | Loopback master only. Bind a single-use execution code to an account and device name. |
| `POST /v1/pair/device` | LAN HTTPS only. Redeem a device code for a separate execution credential. |
| `GET /v1/execution/devices` | LAN HTTPS, execution credential only. Returns the caller and same-account peers, including any grants to this caller. |
| `DELETE /v1/execution/device` | LAN HTTPS, execution credential only. Revoke the calling device. |
| `GET /v1/execution/serve/{controller}?os=windows&version=2` | LAN WSS. Register the target and allow one controller ID in the same account for this connection. |
| `GET /v1/execution/run/{target}` | LAN WSS. Start, list, read or cancel jobs on a connected target that explicitly granted access to the caller. |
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

### Updating the program

**Upgrading from v0.1.0** — The first release cannot validate GitHub's HTTPS certificate. Homebrew users can upgrade normally with Homebrew. For a portable installation, stop the server, back up the data and replace just the executable with the verified v0.1.1 or later download. Keep the original data directory and startup options. Run `ash-cloud admin check` on an existing database before restarting. Subsequent releases support the built-in updater.

For a shell, PowerShell or manually extracted installation, use `ash-cloud update --check` to query GitHub without installing, `ash-cloud update` for the latest stable version, or `ash-cloud update --version X.Y.Z` for a specific newer release. Downgrades are refused. Supply the original `--data-dir` or `ASH_CLOUD_DATA`. Finish active calls and jobs first.

The updater verifies the archive checksum and executable version before stopping a running local server. For an initialized installation it creates a verified snapshot under `update-backups/`, runs the candidate's read-only database check, and replaces the executable. It restarts a previously running instance on its original port and network, or uses the installed systemd unit. A stopped instance stays stopped. Keep the original environment available on restart. Protect snapshots and move important copies off the host. They contain credentials and are not rotated automatically.

For external supervisors, multiple instances sharing a binary or additional relay and device processes, stop those processes first and back up each installation. Manage Homebrew and Cargo installations with their package managers. Stop the server, back up, run `brew update && brew upgrade ash-cloud` or reinstall with Cargo, then run `ash-cloud admin check` before starting again.

### Snapshots and recovery

**数据库** manages web snapshots in `web-backups/` under the selected data directory. Only one console job runs at a time. GET the maintenance status until the job ends. The last job report is kept in memory until another job or restart. A restore verifies its source and creates a separate installation under `web-restores/`. Record the returned directory, stop the original service and point `--data-dir` at the new installation to switch. Protect these directories and copy important backups to separate storage. CLI snapshots and scheduled retention remain independent.

A manual backup works while running or stopped. Choose a new private directory outside any published content. Snapshots contain the admin token, all content, device verifiers and, when present, the collaboration database and bootstrap credential, CA key and certificate. The local execution client's `device/` directory is excluded. Back up the host's `collaboration.json`, LiveKit executable, YAML and media secret separately. Treat backups as secrets. Store them on a protected volume with enough free space for the complete database.

```sh
./ash-cloud admin backup ./private-snapshots/before-upgrade
./ash-cloud admin verify-backup ./private-snapshots/before-upgrade
./ash-cloud admin restore ./private-snapshots/before-upgrade --data-dir ./restored
./ash-cloud admin check --data-dir ./restored
```

The snapshot includes committed WAL data. Verification checks its file manifest, credential formats, CA key pairing, schema, consistency and content digests. Restore verifies again before publishing the new directory. The destination must not already exist. To switch installations, stop the original process and use the restored directory on every subsequent command with the original address and ports. Review device and link access after restoring an older snapshot, as it can undo later revocations. Never start an instance directly in a backup directory.

For automatic daily backups set `ASH_CLOUD_BACKUP_DIR` to a dedicated private directory in the environment of `up` or `start`. The server checks at startup and hourly, creates at most one managed snapshot per UTC day and keeps the seven newest for that admin key. Manual backups are separate. Failures are reported on stderr or in `service.log` and retried on the next check. Automatic backups are disabled by default.

Before a manual upgrade, stop the service, make and verify a backup, and run the new binary's `admin check`. A stopped full-directory copy including WAL sidecars is also supported. The first start applies pending migrations through schema v6. Databases from before the v1 migration ledger are incompatible. Keep those directories intact and select a fresh empty directory with `--data-dir` or `ASH_CLOUD_DATA`. Each fresh installation has its own CA and credentials.

After large deletions, SQLite can reuse free pages. To shrink the file, back up first, stop the service and run `./ash-cloud admin vacuum` with ample temporary disk space. It verifies integrity before and after compaction. Deleting `admin.token` while stopped causes the next start to generate a new key and invalidate all paired device credentials.

A fresh server certificate is issued at each LAN start using the persistent local CA. Restart at least annually to renew it.

## Uninstall

Remove managed startup first with `ash-cloud service uninstall` on Linux or `brew services stop ash-cloud` for a Homebrew service. For package installations, stop any manual server and use `brew uninstall ash-cloud` or `cargo uninstall ash-cloud`. This keeps the data. If you also need to remove server data, review the purge options below before removing the package. The PowerShell installer's user PATH entry can be removed from Windows Environment Variables if no longer needed.

On an execution device, run `./ash-cloud device disconnect` first to revoke the credential and remove it locally. The server purge leaves the private `device/` directory alone.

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

Use rustup with the repository’s `rust-toolchain.toml`, a native C toolchain and CMake. Cargo fetches the shared Ash execution and collaboration libraries from a pinned Git revision. A sibling checkout is only needed for the optional desktop compatibility scripts. On Windows use a Visual Studio developer shell with the C++ build tools and Windows SDK. Run `cargo build --release --locked` or `cargo install --path . --locked`. The checkout launcher `./ash-cloud build` builds the native executable on Unix.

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

On Windows run `python scripts/smoke.py target/release/ash-cloud.exe`. The smoke test runs the standalone binary in temporary storage, exercises lifecycle commands, publishes content, then checks persistence across a restart. Pass `--auto` to test automatic selection, authenticated TLS pairing, code replacement, replay rejection and single-device revocation across a restart. Add `--discovery` on an isolated LAN host with UDP 48876 free. Run `python3 scripts/device_smoke.py target/release/ash-cloud` for a local four-device simulation covering authorization, snapshot transfers, offline completion, log recovery, timeout and revocation. Add `--cargo` to exercise real offline Cargo artifact reuse. Device names in this test are labels. Each process reports the actual host OS. With the adjacent Ash checkout and its JavaScript dependencies installed, `node scripts/check-desktop.mjs target/debug/ash-cloud` runs the actual desktop settings model, sessions IPC and native helper against a temporary installation. It substitutes native dialogs and the credential vault. A manual workflow in `.github/workflows/native-tests.yml` runs the native suite on all three systems.

The opt-in Rust test uses a temporary data directory and HTTPS listeners on the assigned LAN address. It validates the server using the generated CA, tests the three modules and restarts the process. The pairing test exercises real terminal QR decoding with the Ash client. `check-ash.sh` uses the adjacent Ash checkout, its installed esbuild, and Node to run the existing Worker test file against a disposable local server. The first two cases use HTTP and the remaining three test the original in-memory implementation.
