# Ash Cloud architecture

Each host runs a single executable. The CLI starts the server, talks to its loopback API and can check the database while the service is stopped. No JavaScript runtime, external database or third-party account is required on the server.

## Workspace

The root `ash-cloud` package is the only executable. The nine libraries are Cargo workspace members. Each can be tested with `cargo test --locked -p ash-cloud-NAME`. Cargo resolves the dependencies below in-process.

| Library | Direct workspace dependencies | Responsibility |
| --- | --- | --- |
| `crates/protocol` | None | Shared limits, lifetime calculations, pairing grammar and proof inputs |
| `crates/storage` | None | SQLite, typed transactions, migrations, cleanup and integrity checks |
| `crates/auth` | protocol | Bearer validation, master credentials, pairing proof and single-use codes |
| `crates/accounts` | auth, storage | Single-owner device enrollment, authorization, names, last access and revocation |
| `crates/share` | protocol, storage | Snapshot validation, ownership, retry windows, versions, expiry, quota and page rendering |
| `crates/files` | protocol, storage | Private uploads, file names, link rotation, expiry and downloads |
| `crates/sites` | protocol, storage | Static manifests, revisions, rollback, port reservation and asset lookup |
| `crates/sync` | files, share, sites, storage | Consistent catalog reads and revisions for conditional pulls |
| `crates/server` | All eight libraries above | Axum adapters, permission checks, console assets, TLS, LAN discovery, startup and shutdown |

`src/cli/` owns process control, interface selection, QR display and management commands. It calls the server and protocol libraries, and uses storage directly only for `admin check`. The server's `src/http/` maps transport types to domain operations. Its `src/admin/` wires the management routes and fixed console asset list. `src/runtime/` owns listeners, certificates and the instance lock. `sites::Host` lets the server provide TLS and listener handles without a reverse dependency on the server.

| Root directory | Use |
| --- | --- |
| `admin/` | Browser console, HTML, CSS and ES modules embedded with `include_str!` |
| `migrations/` | Ordered SQL scripts embedded in the storage crate |
| `deploy/` | Release targets, cross-compilation helpers and packaging |
| `tests/` and `scripts/` | Process integration, compatibility and deployment tests |

All three platforms use one process, one data directory and one `ash-cloud up` command. No source directories or auxiliary services are needed at runtime.

## Access boundaries

| Listener | Purpose | Who can use it |
| --- | --- | --- |
| Loopback HTTP on the main port | Console, content management, `/v1/admin/*` and pairing code issuance | Original admin token for installation management. A paired token can only manage content. |
| LAN HTTPS on the main port | Public Share, download links, console, content management and pair redemption | Pair with a one-time code. Manage content with a paired token or the original key. |
| Main port plus one | Private chat snapshots | Separate owner and reader credentials, with no public pages or installation routes. |
| Assigned site port | Assets of one active deployment | A separate browser origin with no console or management API. |

The installation routes have no cross-origin browser grants. The server mounts them on the loopback listener only. A device ID is a random public handle independent of the token verifier. Revocation removes one verifier. Subsequent content authorization requests must succeed with a different credential. A capability already distributed for a particular link has its own lifetime.

LAN discovery carries a nonce and service port. The Ash desktop client keeps discovery, trust and credential handling in `src/ash/platform/ashCloud` and its settings and scanner in `src/ash/sessions/contrib/share`. A future mobile client can use the same [pairing contract](pairing-v1.md), native camera, scoped trust and secure storage.

## Storage and transactions

`Db::run` executes typed operations on a blocking worker. `Db::transaction` also allows a domain error to roll back the operation. A mutex serializes access to one SQLite connection. Each transaction is synchronous. Keep network I/O, payload parsing, response rendering and user interaction outside the transaction. Site publication reserves a socket before commit. Listener activation and retirement run in commit order after successful commits. A rollback drops the reservation.

A share write goes from `server/src/http/share.rs` through `share/src/snapshot.rs` and `share/src/service.rs` to `storage::shares`. Reads use the public or private storage query with expiry checks. Only public reads enter `view.rs`. The service checks ownership, the creation window, expected version, quota and lifetime in the same transaction as the write. An identical retry preserves the original lifetime. Only page exports may replace existing bodies. Expired or revoked links retain a deletion marker until their original creation window closes.

`shares` contains link metadata. `share_bodies` stores one canonical payload per SHA-256 version. The 512 MiB quota counts bytes for every live public and private link. A replacement excludes its previous body from the calculation. Indexed triggers release the previous body after the last reference disappears. The once-per-minute cleanup clears expired links. Reads enforce expiry immediately.

Sites and Files share a separate `blobs` table. A site upload cannot infer the existence of private chat content from the amount of new data stored. A blob stays live as long as a file or any retained release refers to it. Admin usage reports body bytes, excluding SQLite page overhead, metadata, free pages and the write-ahead log.

## Catalog synchronization

The console pulls `GET /v1/sync` with its content credential. The sync crate reads public share summaries, sites with deployment histories, and the authorized file list in one transaction at one time. Link expiry is applied before serialization. The server reuses each individual list endpoint's representation. This keeps URLs, hashes and timestamps identical for existing clients.

The response includes a strong `ETag` over the serialized representation. The console keeps the snapshot and its tag together in memory and discards them at logout. Each later request reauthorizes the caller before checking `If-None-Match`. A matching tag returns 304 with no body. A change returns a complete replacement catalog. Private chat records, device records, owners and readers stay outside the catalog. Live file download URLs are sensitive and require the normal management credential to list.

This first sync API covers one installation's catalog. It does not replicate bodies between servers, merge offline writes or create a new database schema. Existing mutation endpoints retain their version checks.

## Schema changes

| Version | Change |
| --- | --- |
| 1 | Files, sites, releases, assets, ports and inline snapshots |
| 2 | Paired device verifiers |
| 3 | Public device IDs, labels and last access times, preserving existing verifiers |
| 4 | Deduplicated Share bodies, foreign keys, expiry indexes and collection triggers |

1. Append `NNN_name.sql` to `migrations/`. Register the step in `crates/storage/src/migrations.rs`. Keep published SQL immutable. Register a preflight function when old data must satisfy an additional invariant.
2. Before upgrading, stop the service and back up the entire private directory. Run the new binary's `admin check` against that directory. It reads one SQLite snapshot, checks history, SQLite integrity, foreign keys and content digests, and lists pending steps. It does not execute pending SQL.
3. Startup validates `PRAGMA user_version` and the migration ledger before opening listeners. Legacy versions 1 and 2 receive baseline entries with unknown application times. The ledger records version, name, SQL checksum and application time. Checksums normalize CRLF to LF.
4. Pending steps, foreign key validation, ledger and schema version commit in one immediate transaction. A newer schema, missing history, checksum mismatch or failed step stops startup. A failed transaction preserves the previous schema. Restore the full pre-upgrade backup before downgrading.
5. Test fresh, legacy, repeated and failed migrations. `cargo test --locked --workspace` exercises the storage crate and server together. The native smoke suite also covers two devices, restart, revocation and offline diagnostics.

## Extension points

Add domain behavior in its owning crate and HTTP adapters in `crates/server/src/http/`. Choose an explicit listener and permission policy. Add typed persistence methods under `crates/storage/src/` and exercise allowed and denied requests in process tests. If the service gains scoped device roles, enforce them at authorization and service boundaries. Remote command execution would require its own permission and approval flow. Current pairing grants content management only.
