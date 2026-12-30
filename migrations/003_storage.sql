-- Counts include all physical payloads, and one logical copy per non-tombstone
-- share. Reads subtract expired links using share_expiry until cleanup runs.
CREATE TABLE storage_usage (
    id INTEGER PRIMARY KEY CHECK(id=1),
    blob_bytes INTEGER NOT NULL CHECK(blob_bytes>=0),
    body_bytes INTEGER NOT NULL CHECK(body_bytes>=0),
    link_bytes INTEGER NOT NULL CHECK(link_bytes>=0)
) STRICT;
INSERT INTO storage_usage VALUES(1,
    (SELECT coalesce(sum(length(bytes)),0) FROM blobs),
    (SELECT coalesce(sum(length(bytes)),0) FROM share_bodies),
    (SELECT coalesce(sum(length(bytes)),0) FROM shares JOIN share_bodies USING(version)));
CREATE TABLE storage_policy (
    id INTEGER PRIMARY KEY CHECK(id=1),
    limit_mib INTEGER NOT NULL CHECK(limit_mib BETWEEN 1 AND 2147483647),
    reserve_mib INTEGER NOT NULL CHECK(reserve_mib BETWEEN 0 AND 2147483647),
    keep_versions INTEGER NOT NULL CHECK(keep_versions BETWEEN 0 AND 1000000),
    max_age_days INTEGER NOT NULL CHECK(max_age_days BETWEEN 0 AND 36500)
) STRICT;
INSERT INTO storage_policy VALUES(1,10240,256,0,0);

CREATE TRIGGER count_blob AFTER INSERT ON blobs BEGIN
    UPDATE storage_usage SET blob_bytes=blob_bytes+length(NEW.bytes);
END;
CREATE TRIGGER uncount_blob AFTER DELETE ON blobs BEGIN
    UPDATE storage_usage SET blob_bytes=blob_bytes-length(OLD.bytes);
END;
CREATE TRIGGER count_body AFTER INSERT ON share_bodies BEGIN
    UPDATE storage_usage SET body_bytes=body_bytes+length(NEW.bytes);
END;
CREATE TRIGGER uncount_body AFTER DELETE ON share_bodies BEGIN
    UPDATE storage_usage SET body_bytes=body_bytes-length(OLD.bytes);
END;
CREATE TRIGGER count_share AFTER INSERT ON shares WHEN NEW.version IS NOT NULL BEGIN
    UPDATE storage_usage SET link_bytes=link_bytes+(SELECT length(bytes) FROM share_bodies WHERE version=NEW.version);
END;
-- Account for the old body before the AFTER trigger can collect it.
CREATE TRIGGER change_share BEFORE UPDATE OF version ON shares WHEN OLD.version IS NOT NEW.version BEGIN
    UPDATE storage_usage SET link_bytes=link_bytes
        -coalesce((SELECT length(bytes) FROM share_bodies WHERE version=OLD.version),0)
        +coalesce((SELECT length(bytes) FROM share_bodies WHERE version=NEW.version),0);
END;
CREATE TRIGGER uncount_share BEFORE DELETE ON shares WHEN OLD.version IS NOT NULL BEGIN
    UPDATE storage_usage SET link_bytes=link_bytes-(SELECT length(bytes) FROM share_bodies WHERE version=OLD.version);
END;

-- Collect only the previous hash, including during cascading release deletion.
CREATE TRIGGER release_file_blob AFTER DELETE ON files BEGIN
    DELETE FROM blobs WHERE hash=OLD.hash
        AND NOT EXISTS (SELECT 1 FROM files WHERE hash=OLD.hash)
        AND NOT EXISTS (SELECT 1 FROM assets WHERE hash=OLD.hash);
END;
CREATE TRIGGER release_asset_blob AFTER DELETE ON assets BEGIN
    DELETE FROM blobs WHERE hash=OLD.hash
        AND NOT EXISTS (SELECT 1 FROM files WHERE hash=OLD.hash)
        AND NOT EXISTS (SELECT 1 FROM assets WHERE hash=OLD.hash);
END;

-- Never reuse a deleted version number, even after rollback or unpublish.
ALTER TABLE sites ADD COLUMN last_version INTEGER NOT NULL DEFAULT 0 CHECK(last_version>=0);
UPDATE sites SET last_version=coalesce((SELECT max(version) FROM releases WHERE site=name),0);
ALTER TABLE releases ADD COLUMN file_count INTEGER NOT NULL DEFAULT 0 CHECK(file_count>=0);
ALTER TABLE releases ADD COLUMN byte_count INTEGER NOT NULL DEFAULT 0 CHECK(byte_count>=0);
UPDATE releases SET (file_count,byte_count)=(
    SELECT count(*),coalesce(sum(length(bytes)),0) FROM assets a JOIN blobs USING(hash)
    WHERE a.site=releases.site AND a.version=releases.version
);
