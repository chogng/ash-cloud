-- Rebuild metadata only. Neither payload table is copied during an upgrade.
DROP TRIGGER release_share_body;
DROP TRIGGER delete_share_body;
ALTER TABLE shares RENAME TO old_shares;
CREATE TABLE shares (
    id TEXT PRIMARY KEY, private INTEGER NOT NULL CHECK(private IN (0,1)),
    owner TEXT NOT NULL, reader TEXT, version TEXT REFERENCES share_bodies,
    created INTEGER NOT NULL, expires INTEGER, deadline INTEGER NOT NULL,
    kind TEXT, title TEXT,
    revision INTEGER NOT NULL DEFAULT 1 CHECK(revision > 0),
    updated_at INTEGER NOT NULL,
    CHECK ((version IS NULL AND reader IS NULL AND kind IS NULL AND title IS NULL AND expires IS NULL)
        OR (version IS NOT NULL AND kind IS NOT NULL AND kind IN ('pages','note','chat') AND title IS NOT NULL
            AND ((private=1 AND reader IS NOT NULL AND reader<>owner AND kind='chat')
                OR (private=0 AND reader IS NULL))))
) STRICT;
INSERT INTO shares SELECT *,1,created FROM old_shares;
DROP TABLE old_shares;
CREATE INDEX share_version ON shares(version);
CREATE INDEX share_expiry ON shares(expires) WHERE expires IS NOT NULL;
CREATE INDEX share_tombstones ON shares(deadline) WHERE version IS NULL;
CREATE INDEX share_public ON shares(created DESC,id) WHERE private=0 AND version IS NOT NULL;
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

ALTER TABLE devices RENAME TO old_devices;
CREATE TABLE devices (
    id TEXT PRIMARY KEY DEFAULT (lower(hex(randomblob(16))))
        CHECK(length(id)=32 AND id NOT GLOB '*[^0-9a-f]*'),
    hash TEXT UNIQUE NOT NULL,
    label TEXT NOT NULL DEFAULT '' CHECK(length(label)<=64),
    created INTEGER NOT NULL, last_seen INTEGER
) STRICT;
INSERT INTO devices SELECT * FROM old_devices;
DROP TABLE old_devices;

ALTER TABLE files RENAME TO old_files;
CREATE TABLE files (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, hash TEXT NOT NULL REFERENCES blobs,
    created INTEGER NOT NULL, link TEXT UNIQUE, expires INTEGER,
    CHECK(link IS NOT NULL OR expires IS NULL)
) STRICT;
INSERT INTO files SELECT * FROM old_files;
DROP TABLE old_files;
CREATE INDEX files_by_hash ON files(hash);
CREATE INDEX file_link_expiry ON files(expires) WHERE expires IS NOT NULL;
CREATE INDEX files_by_date ON files(created DESC,id);

ALTER TABLE retired_ports RENAME TO old_ports;
CREATE TABLE retired_ports (port INTEGER PRIMARY KEY CHECK(port BETWEEN 18080 AND 28079)) STRICT;
INSERT INTO retired_ports SELECT * FROM old_ports;
DROP TABLE old_ports;

ALTER TABLE sites RENAME TO old_sites;
ALTER TABLE releases RENAME TO old_releases;
ALTER TABLE assets RENAME TO old_assets;
CREATE TABLE sites (
    name TEXT PRIMARY KEY, port INTEGER NOT NULL UNIQUE CHECK(port BETWEEN 18080 AND 28079),
    active INTEGER, created INTEGER NOT NULL, modified INTEGER NOT NULL,
    FOREIGN KEY (name,active) REFERENCES releases(site,version) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE releases (
    site TEXT NOT NULL REFERENCES sites ON DELETE CASCADE,
    version INTEGER NOT NULL CHECK(version>0), created INTEGER NOT NULL,
    spa INTEGER NOT NULL CHECK(spa IN (0,1)), PRIMARY KEY(site,version)
) STRICT;
CREATE TABLE assets (
    site TEXT NOT NULL, version INTEGER NOT NULL, path TEXT NOT NULL,
    hash TEXT NOT NULL REFERENCES blobs, PRIMARY KEY(site,version,path),
    FOREIGN KEY(site,version) REFERENCES releases ON DELETE CASCADE
) STRICT;
INSERT INTO sites SELECT * FROM old_sites;
INSERT INTO releases SELECT * FROM old_releases;
INSERT INTO assets SELECT * FROM old_assets;
DROP TABLE old_assets;
DROP TABLE old_releases;
DROP TABLE old_sites;
CREATE INDEX assets_by_hash ON assets(hash);
CREATE INDEX sites_by_date ON sites(modified DESC,name);

-- Payloads are immutable. A replacement always uses a new digest.
CREATE TRIGGER blob_digest BEFORE INSERT ON blobs
WHEN length(NEW.hash)<>64 OR NEW.hash GLOB '*[^0-9a-f]*'
BEGIN SELECT RAISE(ABORT,'Invalid blob digest'); END;
CREATE TRIGGER body_digest BEFORE INSERT ON share_bodies
WHEN length(NEW.version)<>64 OR NEW.version GLOB '*[^0-9a-f]*'
BEGIN SELECT RAISE(ABORT,'Invalid share digest'); END;
CREATE TRIGGER immutable_blob BEFORE UPDATE ON blobs
BEGIN SELECT RAISE(ABORT,'Immutable blob'); END;
CREATE TRIGGER immutable_body BEFORE UPDATE ON share_bodies
BEGIN SELECT RAISE(ABORT,'Immutable share body'); END;
