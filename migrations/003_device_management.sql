-- Public device handles are independent of the credential verifier.
CREATE TABLE devices (
    id TEXT PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))),
    hash TEXT UNIQUE NOT NULL,
    label TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL,
    last_seen INTEGER
) STRICT;
INSERT INTO devices(hash, created) SELECT hash, created FROM paired_devices;
DROP TABLE paired_devices;
