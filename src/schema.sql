-- Metadata and bytes commit together. Shared content is collected only after
-- the last file or deployment referencing it has been removed.
CREATE TABLE IF NOT EXISTS blobs (
    hash TEXT PRIMARY KEY, bytes BLOB NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS files (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, hash TEXT NOT NULL REFERENCES blobs,
    created INTEGER NOT NULL, link TEXT UNIQUE, expires INTEGER
) STRICT;
CREATE INDEX IF NOT EXISTS files_by_hash ON files(hash);
CREATE TABLE IF NOT EXISTS sites (
    name TEXT PRIMARY KEY, port INTEGER NOT NULL UNIQUE, active INTEGER,
    created INTEGER NOT NULL, modified INTEGER NOT NULL,
    FOREIGN KEY (name, active) REFERENCES releases(site, version) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE IF NOT EXISTS releases (
    site TEXT NOT NULL REFERENCES sites ON DELETE CASCADE, version INTEGER NOT NULL,
    created INTEGER NOT NULL, spa INTEGER NOT NULL, PRIMARY KEY(site, version)
) STRICT;
CREATE TABLE IF NOT EXISTS assets (
    site TEXT NOT NULL, version INTEGER NOT NULL, path TEXT NOT NULL,
    hash TEXT NOT NULL REFERENCES blobs, PRIMARY KEY(site,version,path),
    FOREIGN KEY(site,version) REFERENCES releases ON DELETE CASCADE
) STRICT;
CREATE INDEX IF NOT EXISTS assets_by_hash ON assets(hash);
CREATE TABLE IF NOT EXISTS retired_ports (port INTEGER PRIMARY KEY) STRICT;
-- A null version is a short-lived tombstone that blocks delayed creates.
CREATE TABLE IF NOT EXISTS shares (
    id TEXT PRIMARY KEY, private INTEGER NOT NULL, owner TEXT NOT NULL, reader TEXT,
    version TEXT, created INTEGER NOT NULL, expires INTEGER, deadline INTEGER NOT NULL,
    kind TEXT, title TEXT, content BLOB
) STRICT;
CREATE INDEX IF NOT EXISTS share_expiry ON shares(expires);
PRAGMA user_version = 1;
