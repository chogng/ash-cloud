# Ash Cloud architecture

Each host runs a single executable. The CLI starts the server, talks to its loopback API and manages local backups, verification and offline compaction. No JavaScript runtime, external database or third-party account is required on the server.

## Workspace

The root `ash-cloud` package is the only executable. The sixteen libraries are Cargo workspace members. Each can be tested with `cargo test --locked -p ash-cloud-NAME`. Cargo resolves the dependencies below in-process.

| Library | Direct workspace dependencies | Responsibility |
| --- | --- | --- |
| `crates/protocol` | None | Shared limits, lifetime calculations, pairing grammar and proof inputs |
| `crates/storage` | None | SQLite, typed transactions, migrations, cleanup and integrity checks |
| `crates/auth` | protocol | Bearer validation, master credentials, pairing proof and single-use codes |
| `crates/accounts` | auth, protocol, storage | Owner-issued content and execution credentials, account membership, names, last access and revocation |
| `crates/share` | protocol, storage | Snapshot validation, ownership, retry windows, versions, expiry, quota and page rendering |
| `crates/files` | protocol, storage | Private uploads, file names, link rotation, expiry and downloads |
| `crates/sites` | protocol, storage | Static manifests, revisions, rollback, port reservation and asset lookup |
| `crates/sync` | files, share, sites, storage | Full reads, conditional requests, paginated bootstrap and incremental catalog pulls |
| `crates/collaboration-api` | None | Shared interfaces with optional HTTP, call and channel types |
| `crates/collab` | collaboration-api | Document rooms, editing, presence, invitations and synchronization |
| `crates/channel` | collaboration-api | Spaces, membership, messages and resource grants |
| `crates/call` | collaboration-api | Call store, operation locks, reconciliation and room rotation |
| `crates/meeting` | collaboration-api | Consent, leases, transcripts, minutes, task claims and retention |
| `crates/media` | collaboration-api | LiveKit client, tickets, process ownership and diagnostics |
| `crates/collaboration` | collaboration-api, collab, channel, call, meeting, media | Composes domain services and supplies HTTP authentication, request limits and host configuration |
| `crates/server` | accounts, auth, files, protocol, share, sites, storage, sync, collaboration | Axum adapters, permission checks, console assets, TLS, LAN discovery, startup and shutdown |

`src/cli/` owns process control, interface selection, QR display and management commands. It calls the server and protocol libraries. The server backup module coordinates SQLite snapshots and installation credentials. The server's `src/http/` maps transport types to domain operations. Its `src/admin/` wires the management routes and fixed console asset list. `src/runtime/` owns listeners, certificates and the instance lock. `sites::Host` lets the server provide TLS and listener handles without a reverse dependency on the server.

| Root directory | Use |
| --- | --- |
| `admin/` | React and TypeScript console. HTML, CSS and the compiled ES module are embedded with `include_str!` |
| `migrations/` | Ordered SQL scripts embedded in the storage crate |
| `deploy/` | Release targets, cross-compilation helpers and packaging |
| `tests/` and `scripts/` | Process integration, compatibility and deployment tests |

All three platforms use one data directory and one `ash-cloud up` command. The default deployment is a single process. Calls optionally connect to an external or separately installed LiveKit server.

## Access boundaries

| Listener | Purpose | Who can use it |
| --- | --- | --- |
| Loopback HTTP on the main port | Console, content management, `/v1/admin/*` and pairing code issuance | Original admin token for installation management. A paired token can only manage content. |
| LAN HTTPS on the main port | Public Share, download links, console, content management and pair redemption | Pair with a one-time code. Manage content with a paired token or the original key. |
| LAN HTTPS and WSS on the main port | Execution device directory and relay | Native clients with an execution device token. A job requires a live grant from the target to a controller in the same account. |
| Main port on loopback or LAN | Collaboration rooms, channels and calls | Separate deployment, member and resource credentials. Browser origins require an explicit allowlist. |
| Optional dedicated loopback port | Collaboration API behind a local HTTPS reverse proxy such as Tailscale Serve | Loopback peer, configured HTTPS authority and forwarded protocol. Same collaboration credentials and browser origin checks as the main port. |
| Main port plus one | Private chat snapshots | Separate owner and reader credentials, with no public pages or installation routes. |
| Assigned site port | Assets of one active deployment | A separate browser origin with no console or management API. |

The installation routes have no cross-origin browser grants. The server mounts them on the loopback listener only. A device ID is a random public handle independent of the token verifier. Revocation removes one verifier. Subsequent content authorization requests must succeed with a different credential. A capability already distributed for a particular link has its own lifetime.

LAN discovery carries a nonce and service port. The Ash desktop client keeps discovery, trust and credential handling in `src/ash/platform/cloud` and its settings and scanner in `src/ash/sessions/contrib/cloud`. A future mobile client can use the same [pairing contract](pairing-v1.md), native camera, scoped trust and secure storage.

## Cloud device execution

The loopback administrator enrolls devices under installation-local accounts with `pair --account ACCOUNT --name NAME` or the console. The [execution pairing profile](pairing-v1.md#execution-devices) binds these fields to the invitation on the server. Schema v6 stores the immutable account and device name against a randomly generated device ID. Editing a display label leaves this mapping intact. Execution credentials have a separate verifier domain. Content devices, installation keys and collaboration identities cannot initiate execution.

The CLI makes outbound HTTPS and WSS requests to the paired LAN address with the verified installation CA. The target resolves `device serve --allow` once and pins the selected controller ID for the process lifetime. A registration binds the controller ID, target ID and target OS to one WSS connection. The relay derives the caller ID from its bearer, checks both persisted memberships and requires the exact grant before routing a request. Registration and revocation are serialized with database transactions. Execution routes reject browser Origin headers.

The v2 wire types in `crates/protocol/src/execution.rs` define Start, List, Read and Cancel. Cloud serializes short exchanges per target, allowing an observer and a separate cancellation request to share one registration. Start carries an expected OS, argument vector and optionally a Git tree ID, declared size and binary pack up to 512 MiB. The relay supplies the controller ID and checks the OS. The runner checks both again. WebSocket messages are limited to 64 KiB. The host terminates TLS on both sides and must be trusted with the transferred data. It keeps no durable job queue or payload log.

The target's `src/cli/device/jobs.rs` uses `ash-exec-server` and `ProcessExecutor::start_retained_session`. The local grant owns the session, process tree and optional temporary checkout across socket changes. The controller ID is the Ash session owner. One job runs at a time with closed stdin and the target user's environment and full OS permissions. Ordinary commands run in the selected directory. Tests share Git snapshot creation with SSH. A runner that supports incremental updates advertises up to two idle project and tree ID pairs in its v2 status report. The relay holds these only in the authorized slot. Absence of the field selects the original disposable full transfer.

The controller derives a project key from both device IDs, the canonical repository path and the untracked-file policy. It saves the last acknowledged list of tree and blob IDs locally. Only IDs derived from the current temporary index can enter a pack. Matching bases allow object-set subtraction even for previous uncommitted edits. The same tree sends zero pack bytes. A missing index for a changed tree or a missing target baseline sends a complete pack.

The runner moves the private directory from the idle list to checkout and then to the executor. It checks the advertised base, imports the pack, restores tracked files and cleans untracked output except for selected cache directories. Recognized dependency changes trigger a complete clean. Normal exits, including failed assertions, return the directory to the idle list. Checkout failures, cancellation, timeout and ending the grant discard the directory. Acknowledgement follows startup. Only reads are retried automatically.

The native pipe adapter in `src/cli/device/output.rs` captures bytes before Ash's text conversion. A cursor counts payload bytes across stdout and stderr, excluding channel tags. Each read delivers up to 512 KiB in at most 128 frames, followed by the retained start offset, next cursor and any final outcome. The controller publishes a page only after verifying its cursor. After a connection loss it can repeat the read without duplicating output. The target keeps at most eight jobs, expiring completed jobs after one hour. Each log drops old chunks above 8 MiB or 8192 chunks. Readers receive a warning if their cursor predates the retained range.

A heartbeat detects stale connections. An accepted job continues while the controller or relay is offline, subject to the target timeout. The runner checks the original identities again on reconnect. A committed revocation closes matching relay sessions. The target stops work and clears its in-memory history on receipt of revocation, on failed membership validation or on local shutdown. An offline runner learns of a revocation only when it reconnects. Reusing a device name does not restore an earlier grant.

### Desktop lifetime and authority

Ash Desktop packages the native client as `bin/ash-cloud-device` with the platform suffix. Electron Main launches it with the fixed arguments `device desktop` over private pipes. It never starts a Cloud listener on the desktop. The service uses one request per process, with a long-lived process for an active inbound grant. Parent pipe EOF stops the runner, including when the desktop crashes. The execution credential, full controller ID and selected target ID and OS live in a machine-encrypted application storage record. A fresh installation has no inbound grant.

Only the authenticated sessions window can request actions. The renderer receives projections of devices and jobs. It cannot supply credentials, executable paths for the helper, or a local repository path to upload. Native dialogs collect the host's grant and the sender's project selection. The runner restores an existing grant by ID after restart. The server still validates both memberships. An authenticated 401 retires a revoked identity. Transient network errors preserve the grant. A manual grant withdrawal also works while offline.

The CLI and desktop share the same snapshot builder, Ash process executor, job history and WSS protocol. Interactive desktop transcripts combine both streams and decode UTF-8 after a byte cursor has been verified. The CLI also supports binary output with separate streams. Job data stays in the runner process. The encrypted preferences do not include transcripts or commands.

## SSH and remote tests

`src/cli/remote` runs outside the web service. `ash-cloud ssh HOST` invokes the system client for a login. `remote check` and `remote test` invoke one fixed command, `ash-cloud remote receive-v1`, over a non-PTY OpenSSH connection with strict host verification, batch authentication and forwarding disabled. The SSH account is the authority. The receiver reads its inherited stdin once and exits. It never binds a listener. The desktop client, paired device registry and admin token are outside this path.

The sender copies the Git index, directs new Git objects into temporary storage and uses the original object store as an alternate. Git stages the working contents in that temporary index and packs only objects reachable from the resulting tree. A separate Git repository in the target's temporary directory receives the pack, checks it with `index-pack --strict`, creates a synthetic commit and verifies a clean checkout. The target account runs the requested program directly. This is full-account execution. Use trusted peers and projects.

The receiver announces `ash-cloud-test/1` with OS, architecture, CLI and Git versions. The client checks compatibility and any OS constraint before writing a request. A JSON null ends a probe. A test carries the tree ID, pack length and argument vector, followed by the pack bytes. Each JSON or stdout frame has a four-byte big-endian length and at most 64 KiB of payload. Stderr passes through SSH. A zero-length stdout frame followed by a signed big-endian 32-bit process code marks completion after cleanup. Both this record and a successful SSH exit are required. A truncated session is never replayed automatically.

## Collaboration

Each of the five collaboration libraries can be built without the other four. `tests/domains.rs` checks the Cargo graph. The host passes `OpenCall` to channels, `CallEvents` and `CallMedia` to calls, and `ChannelAccess`, `CallAccess` and `RecorderMedia` to meetings. Media converts the LiveKit roster to identities and microphone track IDs. Meeting code never issues a publisher grant. Only the media crate links the LiveKit SDK. The upstream Ash libraries remain pinned together and share their existing channel-backed grant implementation.

Each library owns the SQL for its tables. They share the installation's existing SQLite file to revalidate membership and commit a consent withdrawal and media rotation in one transaction. Only the call implementation reads or updates call snapshots. The console uses a separate read-only connection and paged projections. Names and roles are fetched separately with member credentials. Admin commands use the same authority checks as client actions. Configuration changes and meeting cleanup use their respective owners.

The collaboration crate mounts `/v1/document-collaboration/rooms/*`, `/v1/channels/*` and `/v1/calls/*` on the main Axum router. The optional proxy listener mounts only these routes. All listeners share a single collaboration runtime and LiveKit launcher. Origin and bearer checks run separately from the content CORS layer. Up to 48 of 64 concurrent requests can be long polls. Tokio watch notifications wake waiting requests after a change. Polls recheck persisted state every 250 ms and return after 25 seconds.

The HTTP adapter uses the pinned Ash room, channel and call stores. Their component migrations own `collaboration.sqlite3`. This preserves the standalone schema and keeps the content ledger and database integrity checks independent. The installation lock protects a single coordinator. Per-call locks serialize media operations. Unfinished work stays in the call store and is retried after restart. Only the LiveKit administration adapter is linked into Cloud. [Deployment details](collaboration.md) cover credentials, data import and optional child ownership.

## Storage and transactions

`Db::run` executes typed operations on a blocking worker. `Db::transaction` also allows a domain error to roll back the operation. A mutex serializes access to one SQLite connection. Each transaction is synchronous. Keep network I/O, payload parsing, response rendering and user interaction outside the transaction. Site publication reserves a socket before commit. Listener activation and retirement run in commit order after successful commits. A rollback drops the reservation.

A share write goes from `server/src/http/share.rs` through `share/src/snapshot.rs` and `share/src/service.rs` to `storage::shares`. Reads use the public or private storage query with expiry checks. Only public reads enter `view.rs`. The service checks ownership, the creation window, expected version, quota and lifetime in the same transaction as the write. An identical retry preserves the original lifetime. Only page exports may replace existing bodies. Expired or revoked links retain a deletion marker until their original creation window closes.

`shares` contains link metadata. `share_bodies` stores one canonical payload per SHA-256 version. The 512 MiB quota counts bytes for every live public and private link. A replacement excludes its previous body from the calculation. Indexed triggers release the previous body after the last reference disappears. The once-per-minute cleanup clears expired links. Reads enforce expiry immediately.

Sites and Files share a separate `blobs` table. A site upload cannot infer the existence of private chat content from the amount of new data stored. A blob stays live as long as a file or any retained release refers to it. Admin usage reports body bytes, excluding SQLite page overhead, metadata, free pages and the write-ahead log.

Each share carries a numeric revision and update timestamp. For the first revision, including migrated links, the public validator equals the original body digest. Subsequent validators combine the digest with the revision in a 64-character token. Both TTL changes and body replacements advance the revision. Retries compare the stored digest and reader separately. Catalog and management responses project the same validator.

Schema v3 stores global byte counters and one installation policy. Triggers update physical bytes on insertion and collection, and update per-link bytes before an old body can be removed. Live totals subtract indexed expired links before scheduled cleanup. Each upload checks available disk space, stages changes in a savepoint, and compares final deduplicated usage against the configured limit. A rejected operation rolls back pruning and associated accounting.

Sites store a high-water mark for version allocation. Release summaries are computed on publish and backfilled during upgrade. Catalog reads join sites to release summaries in one query. Deletion triggers on files and assets check only the released hash against both reference indexes. Automatic retention ranks versions per site and protects the active and newest versions.

The SQLite backup API reads a pinned snapshot through a separate connection. The installation backup stages a standalone database and stable credentials in a sibling directory, verifies the manifest and content, then renames it into place. Restore only copies known files to a new installation. The optional scheduler uses the same path and rotates only managed snapshots. Vacuum acquires the service directory lock.

## Console

The console uses hash navigation, an in-memory catalog and optional tab session storage for the bearer. Local-only pages are hidden when `/v1/info` reports no local admin access. The server independently enforces listener and credential checks. Web pairing uses the same in-memory invitation as the CLI and renders its QR locally. No request or asset depends on a CDN.

The local maintenance endpoint runs checks and snapshot jobs on blocking workers. It accepts UUIDs for existing web snapshots and allocates new destination names on the server. It rejects symlink directories and keeps the live installation untouched during restore. A process-local job status survives browser navigation. The CLI and web share snapshot verification, file allowlists and staging.

## Operation history

A request-scoped `Db` carries the authenticated actor into a transaction. A paired bearer resolves to its public device ID. A share owner, master, pairing and the system each have distinct categories. Each successful mutation writes a structured audit row in the same transaction. Savepoint or transaction rollback removes its rows. Expiration and automatic release pruning use the system actor. Device revocation retains the public ID in prior entries.

Only the loopback master can query `/v1/admin/audit`. Pages walk descending IDs using an exclusive upper bound, with optional device and millisecond time filters. The database keeps 10,000 rows. There are no free-form request fields, private share IDs, credentials or URLs. Audit records are local operational history and follow database restores.

## Catalog synchronization

The original `GET /v1/sync` builds a full catalog in a single transaction. A strong ETag covers its serialized representation, including origins. A matching `If-None-Match` yields 304. Both paths expose an equivalent `X-Ash-Sync-Cursor`. The server authorizes the caller before checking either a tag or a cursor. Each page shares its metadata representation with the individual lists. Private chats, device records and credentials stay outside the catalog. Live file URLs remain sensitive.

Schema v5 stores a bounded sequence of changed public keys. Triggers on shares, sites, release removal and files commit with their source mutations. A sync transaction first materializes any due public expirations so an idle client also learns about time-based changes. Each page reads its head and resolves keys to current metadata or deletions within that transaction. Duplicate keys can coalesce, and a key can recur across pages. Clients replace records by key.

Bootstrap starts at the current sequence and walks ordered primary keys across shares, sites and files. Each continuation carries that original sequence and the last key. After the walk, clients replay changes since that sequence, including inserts and deletes behind the scan position. Subsequent pulls read at most 200 journal rows at a time. A cursor tag binds a position's random marker, origin and continuation. Divergent restores cannot silently reuse the same sequence. The journal keeps the last 50,000 changes plus one preceding cursor position. A missing position or mismatched tag returns 410. The integrity checker also verifies sequence continuity.

The console stages pages in memory and replaces its catalog and cursor together when caught up. It retries an expired cursor once from an empty cache, clears state on logout, searches all cached rows and renders 25 at a time. Device management is separate from content sync. Existing mutation endpoints retain their concurrency checks.

## Schema changes

Schema v1 starts with `migrations/001_initial.sql`. It creates the migration ledger, device registry, file and site storage, release history, share metadata, deduplicated bodies, indexes and cleanup triggers. Only an empty database can start without a ledger. Step 002 rebuilds metadata with stronger constraints and adds share revisions. Step 003 backfills release statistics, storage counters, policies and targeted cleanup. Step 004 adds operation history and step 005 starts a new change journal. Existing rows enter the first catalog pull without fabricated history. Step 006 adds an initially empty execution membership table. Existing credentials keep their original scope. The checker reconstructs the expected schema from the applied steps in memory, so it can validate earlier versions without upgrading them.

1. Append `NNN_name.sql` to `migrations/`. Register the step in `crates/storage/src/migrations.rs`. Keep published SQL immutable.
2. Before upgrading, stop the service and back up the entire private directory. Run the new binary's `admin check` against that directory. It reads one SQLite snapshot, checks history, SQLite integrity, foreign keys and content digests, and lists pending steps. It does not execute pending SQL.
3. Startup validates `PRAGMA user_version` and the migration ledger before opening listeners. The ledger records version, name, SQL checksum and application time. Checksums normalize CRLF to LF.
4. Pending steps, foreign key validation, ledger and schema version commit in one immediate transaction. A newer schema, missing history, checksum mismatch or failed step stops startup. A failed transaction preserves the previous schema. Restore the full pre-upgrade backup before downgrading.
5. Test fresh, repeated and failed migrations. `cargo test --locked --workspace` exercises the storage crate and server together. The native smoke suite also covers two devices, restart, revocation and offline diagnostics.

## Extension points

Add domain behavior in its owning crate and HTTP adapters in `crates/server/src/http/`. Choose an explicit listener and permission policy. Add typed persistence methods under `crates/storage/src/` and exercise allowed and denied requests in process tests. Keep content and execution credentials separate at authorization and service boundaries. Execution also requires a target-side grant to the exact controller ID.
