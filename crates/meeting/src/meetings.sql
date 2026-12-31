CREATE TABLE IF NOT EXISTS meeting_sources (
    call_id TEXT NOT NULL,
    epoch INTEGER NOT NULL,
    participant TEXT NOT NULL,
    member TEXT NOT NULL,
    microphone INTEGER NOT NULL,
    PRIMARY KEY(call_id, participant)
);
CREATE TABLE IF NOT EXISTS meetings (
    ordinal INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT UNIQUE NOT NULL,
    call_id TEXT NOT NULL,
    creator TEXT NOT NULL,
    operation TEXT NOT NULL,
    ended INTEGER NOT NULL DEFAULT 0,
    data TEXT NOT NULL,
    UNIQUE(call_id, creator, operation)
);
CREATE UNIQUE INDEX IF NOT EXISTS current_meeting ON meetings(call_id) WHERE ended=0;
CREATE INDEX IF NOT EXISTS channel_history ON meetings(call_id, ordinal);
CREATE TABLE IF NOT EXISTS meeting_segments (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id TEXT NOT NULL,
    generation TEXT NOT NULL,
    nonce TEXT NOT NULL,
    participant TEXT NOT NULL,
    track TEXT NOT NULL,
    member TEXT NOT NULL,
    speaker TEXT NOT NULL,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER NOT NULL,
    text TEXT NOT NULL,
    UNIQUE(meeting_id, generation, nonce)
);
CREATE INDEX IF NOT EXISTS meeting_timeline ON meeting_segments(meeting_id, seq);
CREATE TABLE IF NOT EXISTS meeting_assignments (
    meeting_id TEXT NOT NULL,
    item_key TEXT NOT NULL,
    member TEXT NOT NULL,
    claim_id TEXT NOT NULL,
    released INTEGER NOT NULL DEFAULT 0,
    run_id TEXT,
    PRIMARY KEY(meeting_id, claim_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS active_meeting_assignment ON meeting_assignments(meeting_id,item_key) WHERE released=0;
CREATE TABLE IF NOT EXISTS meeting_outputs (
    meeting_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    author TEXT NOT NULL,
    operation TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY(meeting_id, version),
    UNIQUE(meeting_id, author, operation)
);

-- Opt in explicitly. A missing row means indefinite retention.
CREATE TABLE IF NOT EXISTS meeting_policy (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    days INTEGER NOT NULL CHECK(days BETWEEN 0 AND 3650)
);
CREATE INDEX IF NOT EXISTS meeting_expiry ON meetings(ended) WHERE ended>0;
