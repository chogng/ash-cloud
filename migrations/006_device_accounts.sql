-- Only the local owner can enroll a device. Revocation deletes its membership.
-- Existing content devices receive no execution identity during upgrade.
CREATE TABLE device_accounts (
    device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
    account TEXT NOT NULL CHECK(length(account) BETWEEN 1 AND 32),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 31),
    UNIQUE(account, name)
) STRICT;
