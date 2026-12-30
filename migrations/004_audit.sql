-- Store public handles only. Revoking a device must not erase its history.
CREATE TABLE audit_logs (
    id INTEGER PRIMARY KEY,
    created INTEGER NOT NULL,
    actor TEXT NOT NULL CHECK(actor IN ('master','device','owner','pairing','system')),
    device_id TEXT,
    action TEXT NOT NULL CHECK(action IN (
        'device.pair','device.rename','device.revoke','policy.update',
        'share.create','share.replace','share.renew','share.revoke','share.expire',
        'file.upload','file.link','file.unlink','file.expire','file.delete',
        'site.publish','site.rollback','site.unpublish','site.delete','release.delete','release.prune'
    )),
    target TEXT,
    -- Only the master or a pairing grant manages devices. For other
    -- operations the relevant device is the one that performed the write.
    related_device TEXT AS (
        CASE WHEN action GLOB 'device.*' THEN target ELSE device_id END
    ) VIRTUAL,
    version INTEGER CHECK(version>0),
    CHECK((actor='device' AND device_id IS NOT NULL AND length(device_id)=32
        AND device_id NOT GLOB '*[^0-9a-f]*') OR (actor<>'device' AND device_id IS NULL))
) STRICT;
CREATE INDEX audit_by_device ON audit_logs(related_device,id DESC) WHERE related_device IS NOT NULL;
CREATE TRIGGER trim_audit AFTER INSERT ON audit_logs BEGIN
    DELETE FROM audit_logs WHERE id<=NEW.id-10000;
END;
