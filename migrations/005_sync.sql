-- A bounded list of invalidated keys. Resolve their current state on pull.
-- A random marker per position detects forks after restoring a snapshot.
CREATE TABLE change_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    stamp TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))) CHECK(length(stamp)=32),
    collection TEXT NOT NULL,
    object_key TEXT NOT NULL,
    CHECK((seq=0 AND collection='base' AND object_key='') OR
          (seq>0 AND collection IN ('shares','sites','files') AND length(object_key)>0))
) STRICT;
INSERT INTO change_log(seq,collection,object_key) VALUES(0,'base','');
CREATE TRIGGER trim_changes AFTER INSERT ON change_log BEGIN
    DELETE FROM change_log WHERE seq<NEW.seq-50000;
END;

CREATE INDEX devices_by_date ON devices(created DESC,id);
CREATE INDEX share_bootstrap ON shares(id) WHERE private=0 AND version IS NOT NULL;
CREATE TRIGGER sync_share_insert AFTER INSERT ON shares
WHEN NEW.private=0 AND NEW.version IS NOT NULL BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('shares',NEW.id);
END;
CREATE TRIGGER sync_share_update AFTER UPDATE OF version,expires,revision ON shares
WHEN NEW.private=0 AND (NEW.version IS NOT NULL OR OLD.version IS NOT NULL) BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('shares',NEW.id);
END;
CREATE TRIGGER sync_share_delete AFTER DELETE ON shares
WHEN OLD.private=0 AND OLD.version IS NOT NULL BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('shares',OLD.id);
END;
CREATE TRIGGER sync_file_insert AFTER INSERT ON files BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('files',NEW.id);
END;
CREATE TRIGGER sync_file_update AFTER UPDATE OF link,expires ON files
WHEN OLD.link IS NOT NEW.link OR OLD.expires IS NOT NEW.expires BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('files',NEW.id);
END;
CREATE TRIGGER sync_file_delete AFTER DELETE ON files BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('files',OLD.id);
END;
-- Publish, rollback, unpublish and manual release deletion all update the site.
CREATE TRIGGER sync_site_insert AFTER INSERT ON sites BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('sites',NEW.name);
END;
CREATE TRIGGER sync_site_update AFTER UPDATE OF active,modified ON sites BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('sites',NEW.name);
END;
CREATE TRIGGER sync_site_delete AFTER DELETE ON sites BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('sites',OLD.name);
END;
-- Retention can remove history without changing the active revision.
CREATE TRIGGER sync_release_delete AFTER DELETE ON releases
WHEN EXISTS(SELECT 1 FROM sites WHERE name=OLD.site) BEGIN
    INSERT INTO change_log(collection,object_key) VALUES('sites',OLD.site);
END;
