-- Keep snapshot deduplication independent of the site/file blob namespace.
-- A publish must never disclose that a private chat has matching bytes.
CREATE TABLE share_bodies (
    version TEXT PRIMARY KEY, bytes BLOB NOT NULL
) STRICT;
INSERT INTO share_bodies(version, bytes)
    SELECT version, content FROM shares WHERE version IS NOT NULL
    ON CONFLICT(version) DO NOTHING;

CREATE TABLE share_metadata (
    id TEXT PRIMARY KEY, private INTEGER NOT NULL CHECK(private IN (0,1)),
    owner TEXT NOT NULL, reader TEXT, version TEXT REFERENCES share_bodies,
    created INTEGER NOT NULL, expires INTEGER, deadline INTEGER NOT NULL,
    kind TEXT, title TEXT,
    CHECK ((version IS NULL AND reader IS NULL AND kind IS NULL AND title IS NULL AND expires IS NULL)
        OR (version IS NOT NULL AND kind IS NOT NULL AND title IS NOT NULL
            AND ((private=1 AND reader IS NOT NULL) OR (private=0 AND reader IS NULL))))
) STRICT;
INSERT INTO share_metadata(id, private, owner, reader, version, created, expires, deadline, kind, title)
    SELECT id, private, owner, reader, version, created, expires, deadline, kind, title FROM shares;
DROP TABLE shares;
ALTER TABLE share_metadata RENAME TO shares;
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
