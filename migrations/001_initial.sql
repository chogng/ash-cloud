CREATE TABLE schema_migrations (
    version INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE,
    checksum TEXT NOT NULL, applied_at INTEGER NOT NULL
) STRICT;

-- Metadata and bytes commit together. Shared content is collected only after
-- the last file or deployment referencing it has been removed.
CREATE TABLE blobs (
    hash TEXT PRIMARY KEY, bytes BLOB NOT NULL
) STRICT;
CREATE TABLE files (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, hash TEXT NOT NULL REFERENCES blobs,
    created INTEGER NOT NULL, link TEXT UNIQUE, expires INTEGER
) STRICT;
CREATE INDEX files_by_hash ON files(hash);
CREATE TABLE sites (
    name TEXT PRIMARY KEY, port INTEGER NOT NULL UNIQUE, active INTEGER,
    created INTEGER NOT NULL, modified INTEGER NOT NULL,
    FOREIGN KEY (name, active) REFERENCES releases(site, version) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE releases (
    site TEXT NOT NULL REFERENCES sites ON DELETE CASCADE, version INTEGER NOT NULL,
    created INTEGER NOT NULL, spa INTEGER NOT NULL, PRIMARY KEY(site, version)
) STRICT;
CREATE TABLE assets (
    site TEXT NOT NULL, version INTEGER NOT NULL, path TEXT NOT NULL,
    hash TEXT NOT NULL REFERENCES blobs, PRIMARY KEY(site,version,path),
    FOREIGN KEY(site,version) REFERENCES releases ON DELETE CASCADE
) STRICT;
CREATE INDEX assets_by_hash ON assets(hash);
CREATE TABLE retired_ports (port INTEGER PRIMARY KEY) STRICT;

-- Public device handles are independent of the credential verifier.
CREATE TABLE devices (
    id TEXT PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))),
    hash TEXT UNIQUE NOT NULL,
    label TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL,
    last_seen INTEGER
) STRICT;

-- Keep snapshot deduplication independent of the site/file blob namespace.
-- A publish must never disclose that a private chat has matching bytes.
CREATE TABLE share_bodies (
    version TEXT PRIMARY KEY, bytes BLOB NOT NULL
) STRICT;

-- A null version marks a revoked or expired link.
CREATE TABLE shares (
    id TEXT PRIMARY KEY, private INTEGER NOT NULL CHECK(private IN (0,1)),
    owner TEXT NOT NULL, reader TEXT, version TEXT REFERENCES share_bodies,
    created INTEGER NOT NULL, expires INTEGER, deadline INTEGER NOT NULL,
    kind TEXT, title TEXT,
    CHECK ((version IS NULL AND reader IS NULL AND kind IS NULL AND title IS NULL AND expires IS NULL)
        OR (version IS NOT NULL AND kind IS NOT NULL AND title IS NOT NULL
            AND ((private=1 AND reader IS NOT NULL) OR (private=0 AND reader IS NULL))))
) STRICT;
CREATE INDEX share_version ON shares(version);
CREATE INDEX share_expiry ON shares(expires) WHERE expires IS NOT NULL;
CREATE INDEX share_tombstones ON shares(deadline) WHERE version IS NULL;
CREATE INDEX share_public ON shares(created DESC) WHERE private=0 AND version IS NOT NULL;
CREATE INDEX file_link_expiry ON files(expires) WHERE expires IS NOT NULL;

-- Look up just the previous version when a link is replaced or revoked.
-- Expiry also takes this path before its tombstone is eventually discarded.
CREATE TRIGGER release_share_body AFTER UPDATE OF version ON shares
WHEN OLD.version IS NOT NULL AND OLD.version IS NOT NEW.version
BEGIN
    DELETE FROM share_bodies
    WHERE version=OLD.version AND NOT EXISTS (SELECT 1 FROM shares WHERE version=OLD.version);
END;
CREATE TRIGGER delete_share_body AFTER DELETE ON shares
WHEN OLD.version IS NOT NULL
BEGIN
    DELETE FROM share_bodies
    WHERE version=OLD.version AND NOT EXISTS (SELECT 1 FROM shares WHERE version=OLD.version);
END;
