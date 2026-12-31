# Ash Cloud architecture

Each host runs a single executable. The CLI starts the server, talks to its loopback API and manages local backups, verification and offline compaction. No JavaScript runtime, external database or third-party account is required on the server.

## Workspace

The root `ash-cloud` package is the only executable. The sixteen libraries are Cargo workspace members. Each can be tested with `cargo test --locked -p ash-cloud-NAME`. Cargo resolves the dependencies below in-process.

| Library | Direct workspace dependencies | Responsibility |
| --- | --- | --- |
| `crates/protocol` | None | Shared limits, lifetime calculations, pairing grammar and proof inputs |
| `crates/storage` | None | SQLite, typed transactions, migrations, cleanup and integrity checks |
| `crates/auth` | protocol | Bearer validation, master credentials, pairing proof and single-use codes |
| `crates/accounts` | auth, storage | Single-owner device enrollment, authorization, names, last access and revocation |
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
| Main port on loopback or LAN | Collaboration rooms, channels and calls | Separate deployment, member and resource credentials. Browser origins require an explicit allowlist. |
| Optional dedicated loopback port | Collaboration API behind a local HTTPS reverse proxy such as Tailscale Serve | Loopback peer, configured HTTPS authority and forwarded protocol. Same collaboration credentials and browser origin checks as the main port. |
| Main port plus one | Private chat snapshots | Separate owner and reader credentials, with no public pages or installation routes. |
| Assigned site port | Assets of one active deployment | A separate browser origin with no console or management API. |

The installation routes have no cross-origin browser grants. The server mounts them on the loopback listener only. A device ID is a random public handle independent of the token verifier. Revocation removes one verifier. Subsequent content authorization requests must succeed with a different credential. A capability already distributed for a particular link has its own lifetime.

LAN discovery carries a nonce and service port. The Ash desktop client keeps discovery, trust and credential handling in `src/ash/platform/ashCloud` and its settings and scanner in `src/ash/sessions/contrib/share`. A future mobile client can use the same [pairing contract](pairing-v1.md), native camera, scoped trust and secure storage.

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

Schema v1 starts with `migrations/001_initial.sql`. It creates the migration ledger, device registry, file and site storage, release history, share metadata, deduplicated bodies, indexes and cleanup triggers. Only an empty database can start without a ledger. Step 002 rebuilds metadata with stronger constraints and adds share revisions. Step 003 backfills release statistics, storage counters, policies and targeted cleanup. Step 004 adds operation history and step 005 starts a new change journal. Existing rows enter the first catalog pull without fabricated history. The checker reconstructs the expected schema from the applied steps in memory, so it can validate earlier versions without upgrading them.

1. Append `NNN_name.sql` to `migrations/`. Register the step in `crates/storage/src/migrations.rs`. Keep published SQL immutable.
2. Before upgrading, stop the service and back up the entire private directory. Run the new binary's `admin check` against that directory. It reads one SQLite snapshot, checks history, SQLite integrity, foreign keys and content digests, and lists pending steps. It does not execute pending SQL.
3. Startup validates `PRAGMA user_version` and the migration ledger before opening listeners. The ledger records version, name, SQL checksum and application time. Checksums normalize CRLF to LF.
4. Pending steps, foreign key validation, ledger and schema version commit in one immediate transaction. A newer schema, missing history, checksum mismatch or failed step stops startup. A failed transaction preserves the previous schema. Restore the full pre-upgrade backup before downgrading.
5. Test fresh, repeated and failed migrations. `cargo test --locked --workspace` exercises the storage crate and server together. The native smoke suite also covers two devices, restart, revocation and offline diagnostics.

## Extension points

Add domain behavior in its owning crate and HTTP adapters in `crates/server/src/http/`. Choose an explicit listener and permission policy. Add typed persistence methods under `crates/storage/src/` and exercise allowed and denied requests in process tests. If the service gains scoped device roles, enforce them at authorization and service boundaries. Remote command execution would require its own permission and approval flow. Current pairing grants content management only.
