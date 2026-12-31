//! Channel meetings use the existing call grant. Only the recorder receives a media
//! ticket. Client-provided identities, display names and track permissions are never trusted.
mod assignments;
mod minutes;

use super::{Host, Input};
use anyhow::{Result, anyhow};
use ash_collab::channels::{
    self, ChannelCredential, ChannelMember, ChannelResourceKind, ChannelResourceParams, ChannelRole,
};
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use call::{CallSnapshot, MediaState, MemberCredential};
use livekit_protocol::{ParticipantInfo, TrackSource, TrackType};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{
    Connection, Row, SqliteConnection,
    sqlite::{SqliteConnectOptions, SqliteRow},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

const LEASE_MS: u64 = 12_000;
const PAGE: usize = 40;
const DENIED: StatusCode = StatusCode::FORBIDDEN;
const STALE: StatusCode = StatusCode::CONFLICT;
const INVALID: StatusCode = StatusCode::BAD_REQUEST;
const UNAVAILABLE: StatusCode = StatusCode::SERVICE_UNAVAILABLE;

fn reject(status: StatusCode) -> anyhow::Error {
    anyhow!(status)
}

fn require(ok: bool, status: StatusCode) -> Result<()> {
    if !ok {
        return Err(reject(status));
    }
    Ok(())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Segment {
    nonce: String,
    participant_id: String,
    track_id: String,
    start_ms: u64,
    end_ms: u64,
    text: String,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Action {
    Read {
        meeting_id: Option<String>,
        after: u64,
    },
    Start {
        title: String,
        operation_id: String,
        lease: String,
    },
    Consent {
        meeting_id: String,
        accept: bool,
    },
    Pause {
        meeting_id: String,
    },
    Resume {
        meeting_id: String,
        lease: String,
    },
    Stop {
        meeting_id: String,
    },
    Tick {
        meeting_id: String,
        lease: String,
        generation: String,
        connected: bool,
        segments: Vec<Segment>,
    },
    Failed {
        meeting_id: String,
        lease: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct History {
    space_id: String,
    channel_id: String,
    meeting_id: Option<String>,
    after: u64,
    before: u64,
    #[serde(default)]
    include_minutes: bool,
    #[serde(default)]
    include_assignments: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Gap {
    start_ms: u64,
    end_ms: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct Meeting {
    id: String,
    title: String,
    host: String,
    host_id: String,
    started: u64,
    ended: u64,
    confirmed: BTreeSet<String>,
    readers: BTreeSet<String>,
    pending: usize,
    lease_hash: String,
    deadline: u64,
    epoch: u64,
    generation: String,
    recording: bool,
    failure: bool,
    tracks: BTreeSet<String>,
    #[serde(default)]
    gaps: Vec<Gap>,
}

impl Meeting {
    fn from_row(row: &SqliteRow) -> Result<Self> {
        Ok(serde_json::from_str(&row.try_get::<String, _>("data")?)?)
    }

    fn state(&self) -> &'static str {
        if self.ended > 0 {
            "ended"
        } else if self.deadline <= now() {
            "paused"
        } else if self.pending > 0 {
            "waiting"
        } else if self.recording {
            "recording"
        } else {
            "starting"
        }
    }

    fn info(&self, ordinal: i64, actor: &ChannelMember) -> Value {
        json!({
            "id": self.id,
            "ordinal": ordinal,
            "title": self.title,
            "host": self.host,
            "startedAt": self.started,
            "endedAt": self.ended,
            "state": self.state(),
            "confirmed": self.confirmed.contains(&actor.id),
            "canManage": actor.role == ChannelRole::Owner,
            "pending": self.pending,
            "canRead": self.readers.contains(&actor.id),
            "failure": self.failure || (self.deadline != 0 && self.deadline <= now())
        })
    }

    fn close_gap(&mut self) {
        if let Some(gap) = self.gaps.last_mut().filter(|gap| gap.end_ms == 0) {
            gap.end_ms = now().saturating_sub(self.started).max(gap.start_ms).max(1);
        }
    }

    fn invalidate(&mut self) {
        if self.recording {
            // If a recorder vanished, the last heartbeat is our last known good time.
            let until = if self.deadline <= now() {
                self.deadline.saturating_sub(LEASE_MS)
            } else {
                now()
            };
            self.gaps.push(Gap {
                start_ms: until.saturating_sub(self.started),
                end_ms: 0,
            });
        }
        self.generation = id();
        self.recording = false;
        self.tracks.clear();
    }

    fn pause(&mut self, failure: bool) {
        self.invalidate();
        self.lease_hash.clear();
        self.deadline = 0;
        self.failure = failure;
    }

    fn end(&mut self) {
        // A call can close after a lease expires but before the recovery task runs.
        // Only a recorder with a live lease was recording up to this stop.
        if self.deadline > now() {
            self.recording = false;
        }
        self.pause(false);
        self.close_gap();
        self.ended = now();
    }

    fn acquire(&mut self, lease: &str, actor: &ChannelMember) -> Result<()> {
        require(
            lease.len() == 64 && lease.bytes().all(|c| c.is_ascii_hexdigit()),
            INVALID,
        )?;
        self.invalidate();
        self.host_id = actor.id.clone();
        self.host = actor.name.clone();
        self.lease_hash = digest(lease);
        self.deadline = now() + LEASE_MS;
        self.failure = false;
        self.confirmed.insert(actor.id.clone());
        self.readers.insert(actor.id.clone());
        Ok(())
    }

    fn owns(&self, lease: &str, actor: &ChannelMember) -> bool {
        self.host_id == actor.id && self.lease_hash == digest(lease) && self.deadline > now()
    }

    fn bot(&self) -> String {
        format!("meeting-{}", self.generation)
    }

    async fn save(&self, db: &mut SqliteConnection) -> Result<()> {
        sqlx::query("UPDATE meetings SET data=?,ended=? WHERE id=?")
            .bind(serde_json::to_string(self)?)
            .bind(self.ended as i64)
            .bind(&self.id)
            .execute(db)
            .await?;
        Ok(())
    }
}

pub(super) struct Meetings(Mutex<SqliteConnection>);
impl Meetings {
    pub(super) async fn open(path: &Path) -> Result<Self> {
        let mut db = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(path)
                .busy_timeout(Duration::from_secs(5)),
        )
        .await?;
        sqlx::raw_sql(include_str!("meetings.sql"))
            .execute(&mut db)
            .await?;
        Ok(Self(Mutex::new(db)))
    }

    pub(super) async fn register(&self, grant: &call::JoinGrant) -> Result<()> {
        let mut db = self.0.lock().await;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM meeting_sources WHERE call_id=? AND epoch<?")
            .bind(&grant.call.id)
            .bind(grant.call.media_epoch as i64)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT OR REPLACE INTO meeting_sources VALUES(?,?,?,?,?)")
            .bind(&grant.call.id)
            .bind(grant.call.media_epoch as i64)
            .bind(&grant.participant_id)
            .bind(&grant.member.id)
            .bind(grant.microphone)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(super) async fn finish(&self, call_id: &str) -> Result<()> {
        let mut db = self.0.lock().await;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(row) = active(&mut tx, call_id).await? {
            let mut m = Meeting::from_row(&row)?;
            m.end();
            m.save(&mut tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    // Also runs when the recorder disappears without sending a final request.
    pub(super) async fn recover(&self, media: &super::media::Media) -> Result<()> {
        let mut stale = vec![];
        {
            let mut db = self.0.lock().await;
            let rows = sqlx::query(
                "SELECT m.call_id FROM meetings m JOIN media_calls c ON m.call_id=c.id
                 WHERE m.ended=0 AND (json_extract(c.snapshot,'$.mediaState.state') IN ('closed','closing')
                 OR json_extract(m.data,'$.deadline') BETWEEN 1 AND ?)",
            )
            .bind(now() as i64)
            .fetch_all(&mut *db)
            .await?;
            for row in rows {
                let call_id: String = row.try_get(0)?;
                let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
                let Some(row) = active(&mut tx, &call_id).await? else {
                    continue;
                };
                let mut m = Meeting::from_row(&row)?;
                let call = snapshot(&mut tx, &call_id).await?;
                if matches!(call.media_state, MediaState::Closed | MediaState::Closing) {
                    m.end();
                } else if m.deadline != 0 && m.deadline <= now() {
                    stale.push((call.media_room, m.bot()));
                    m.pause(true);
                } else {
                    continue;
                }
                m.save(&mut tx).await?;
                tx.commit().await?;
            }
        }
        for (room, bot) in stale {
            let _ = media.rooms.remove_participant(&room, &bot).await;
        }
        Ok(())
    }
}

async fn snapshot(db: &mut SqliteConnection, call_id: &str) -> Result<CallSnapshot> {
    let row = sqlx::query("SELECT snapshot FROM media_calls WHERE id=?")
        .bind(call_id)
        .fetch_one(db)
        .await?;
    Ok(serde_json::from_str(&row.try_get::<String, _>(0)?)?)
}

async fn active(db: &mut SqliteConnection, call_id: &str) -> Result<Option<SqliteRow>> {
    Ok(
        sqlx::query("SELECT ordinal,data FROM meetings WHERE call_id=? AND ended=0")
            .bind(call_id)
            .fetch_optional(db)
            .await?,
    )
}

async fn identity(db: &mut SqliteConnection, token: &str) -> Result<(String, ChannelMember)> {
    channels::resource_identity(db, &digest(token), ChannelResourceKind::Call)
        .await
        .map_err(|_| reject(DENIED))?
        .ok_or_else(|| reject(DENIED))
}

fn page(meetings: Vec<Value>, segments: Vec<Value>, more: bool) -> Value {
    json!({"meetings":meetings,"segments":segments,"hasMore":more})
}

async fn detail(
    db: &mut SqliteConnection,
    m: &Meeting,
    ordinal: i64,
    actor: &ChannelMember,
    after: Option<u64>,
) -> Result<Value> {
    let info = m.info(ordinal, actor);
    let Some(after) = after.filter(|_| m.readers.contains(&actor.id)) else {
        return Ok(page(vec![info], vec![], false));
    };
    let rows = sqlx::query(
        "SELECT seq,member,speaker,start_ms,end_ms,text FROM meeting_segments
         WHERE meeting_id=? AND seq>? ORDER BY seq LIMIT ?",
    )
    .bind(&m.id)
    .bind(i64::try_from(after)?)
    .bind(PAGE as i64 + 1)
    .fetch_all(db)
    .await?;
    let mut segments = vec![];
    for r in rows.iter().take(PAGE) {
        segments.push(json!({
            "sequence": r.try_get::<i64, _>(0)?,
            "memberId": r.try_get::<String, _>(1)?,
            "speaker": r.try_get::<String, _>(2)?,
            "startMs": r.try_get::<i64, _>(3)?,
            "endMs": r.try_get::<i64, _>(4)?,
            "text": r.try_get::<String, _>(5)?
        }));
    }
    Ok(page(vec![info], segments, rows.len() > PAGE))
}

async fn channel_grant(
    host: &Host,
    token: &str,
    space_id: String,
    channel_id: String,
) -> Result<String> {
    let account = ChannelCredential::parse(token.into()).map_err(|_| reject(DENIED))?;
    let grant = host
        .channels
        .resource(
            &account,
            ChannelResourceParams {
                space_id,
                channel_id,
            },
            ChannelResourceKind::Call,
        )
        .await
        .map_err(|_| reject(DENIED))?;
    Ok(grant.credential)
}

async fn history(host: &Host, request: &Input<'_>) -> Result<Value> {
    let p: History = request.decode().ok_or_else(|| reject(INVALID))?;
    let grant = channel_grant(host, request.token, p.space_id, p.channel_id).await?;
    let mut db = host.meetings.0.lock().await;
    let mut tx = db.begin().await?;
    let (call_id, actor) = identity(&mut tx, &grant).await?;
    let result = if let Some(id) = p.meeting_id {
        let row = sqlx::query("SELECT ordinal,data FROM meetings WHERE call_id=? AND id=?")
            .bind(&call_id)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| reject(DENIED))?;
        let m = Meeting::from_row(&row)?;
        require(m.readers.contains(&actor.id), DENIED)?;
        let mut page = detail(&mut tx, &m, row.try_get(0)?, &actor, Some(p.after)).await?;
        if p.include_assignments {
            page["readerId"] = json!(actor.id);
        }
        if p.include_minutes {
            page["gaps"] = json!(m.gaps);
            if p.after == 0
                && let Some(output) = minutes::latest(&mut tx, &m.id).await?
            {
                if p.include_assignments {
                    page["assignments"] = assignments::list(&mut tx, &m.id, &output).await?;
                }
                page["minutes"] = output;
            }
        }
        page
    } else {
        let rows = sqlx::query(
            "SELECT ordinal,data FROM meetings WHERE call_id=? AND ordinal<?
             AND EXISTS(SELECT 1 FROM json_each(data,'$.readers') WHERE value=?) ORDER BY ordinal DESC LIMIT ?",
        )
        .bind(&call_id)
        .bind(if p.before == 0 { i64::MAX } else { i64::try_from(p.before)? })
        .bind(&actor.id)
        .bind(PAGE as i64 + 1)
        .fetch_all(&mut *tx)
        .await?;
        let mut items = vec![];
        for row in rows.iter().take(PAGE) {
            items.push(Meeting::from_row(row)?.info(row.try_get(0)?, &actor));
        }
        page(items, vec![], rows.len() > PAGE)
    };
    tx.commit().await?;
    Ok(result)
}

#[derive(Default)]
struct Roster {
    present: BTreeSet<String>,
    unknown: usize,
    publishers: BTreeMap<String, ChannelMember>,
    // Track SID to authenticated participant identity, never a display name.
    tracks: BTreeMap<String, String>,
    bots: BTreeSet<String>,
}

impl Roster {
    async fn load(
        db: &mut SqliteConnection,
        call: &CallSnapshot,
        people: Vec<ParticipantInfo>,
    ) -> Result<Self> {
        let members = channels::resource_members(db, &call.id)
            .await?
            .ok_or_else(|| reject(DENIED))?;
        let mut roster = Self::default();
        for person in people {
            if person.identity.starts_with("meeting-") {
                roster.bots.insert(person.identity);
                continue;
            }
            let source = sqlx::query(
                "SELECT member,microphone FROM meeting_sources
                 WHERE call_id=? AND epoch=? AND participant=?",
            )
            .bind(&call.id)
            .bind(call.media_epoch as i64)
            .bind(&person.identity)
            .fetch_optional(&mut *db)
            .await?;
            let Some(source) = source else {
                roster.unknown += 1;
                continue;
            };
            let member: String = source.try_get(0)?;
            let Some(actor) = members.iter().find(|a| a.id == member) else {
                roster.unknown += 1;
                continue;
            };
            roster.present.insert(member);
            if !source.try_get::<bool, _>(1)? || actor.role == ChannelRole::Viewer {
                continue;
            }
            for track in &person.tracks {
                if track.r#type() == TrackType::Audio && track.source() == TrackSource::Microphone {
                    roster
                        .tracks
                        .insert(track.sid.clone(), person.identity.clone());
                    roster
                        .publishers
                        .insert(person.identity.clone(), actor.clone());
                }
            }
        }
        Ok(roster)
    }

    fn pending(&self, m: &Meeting) -> usize {
        self.unknown + self.present.difference(&m.confirmed).count()
    }

    async fn append(
        &self,
        db: &mut SqliteConnection,
        m: &Meeting,
        segments: &[Segment],
    ) -> Result<()> {
        require(segments.len() <= 8, INVALID)?;
        for s in segments {
            if !m.tracks.contains(&s.track_id)
                || self.tracks.get(&s.track_id) != Some(&s.participant_id)
            {
                continue;
            }
            let Some(actor) = self.publishers.get(&s.participant_id) else {
                continue;
            };
            require(
                s.start_ms <= s.end_ms
                    && s.end_ms <= now().saturating_sub(m.started) + 2000
                    && !s.text.trim().is_empty()
                    && s.text.len() <= 4096
                    && (1..=64).contains(&s.nonce.len()),
                INVALID,
            )?;
            sqlx::query(
                "INSERT INTO meeting_segments(
                 meeting_id,generation,nonce,participant,track,member,speaker,start_ms,end_ms,text
                 ) VALUES(?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(meeting_id,generation,nonce) DO NOTHING",
            )
            .bind(&m.id)
            .bind(&m.generation)
            .bind(&s.nonce)
            .bind(&s.participant_id)
            .bind(&s.track_id)
            .bind(&actor.id)
            .bind(&actor.name)
            .bind(s.start_ms as i64)
            .bind(s.end_ms as i64)
            .bind(s.text.trim())
            .execute(&mut *db)
            .await?;
        }
        Ok(())
    }
}

// Invalidate the room itself on explicit withdrawal. Removing a participant
// alone leaves a previously issued self-hosted LiveKit ticket usable.
async fn rotate(db: &mut SqliteConnection, mut call: CallSnapshot) -> Result<()> {
    call.media_state = MediaState::Rotating {
        previous_room: call.media_room.clone(),
    };
    call.media_epoch = call
        .media_epoch
        .checked_add(1)
        .ok_or_else(|| reject(STALE))?;
    call.revision = call.revision.checked_add(1).ok_or_else(|| reject(STALE))?;
    call.media_room = MemberCredential::generate().expose().to_owned();
    sqlx::query("UPDATE media_calls SET snapshot=? WHERE id=?")
        .bind(serde_json::to_string(&call)?)
        .bind(&call.id)
        .execute(db)
        .await?;
    Ok(())
}

async fn control(host: &Host, request: &Input<'_>) -> Result<Value> {
    let action: Action = request.decode().ok_or_else(|| reject(INVALID))?;
    let calls = host.calls.as_ref().ok_or_else(|| reject(UNAVAILABLE))?;
    let credential = MemberCredential::parse(request.token.into()).map_err(|_| reject(DENIED))?;
    let call = calls
        .store
        .read(&credential)
        .await
        .map_err(|_| reject(DENIED))?;
    require(call.channel_id.is_some(), DENIED)?;
    let lock = calls
        .operation_lock(&call.id)
        .map_err(|_| reject(UNAVAILABLE))?;
    let _guard = lock.lock().await;
    // A withdrawal remains effective even if the SFU is temporarily unreachable.
    let declining = matches!(action, Action::Consent { accept: false, .. });
    let inspect = matches!(
        action,
        Action::Start { .. } | Action::Tick { .. } | Action::Consent { .. } | Action::Resume { .. }
    );
    let service = if matches!(action, Action::Tick { .. }) {
        Some(calls.media.ready().await.map_err(|_| reject(UNAVAILABLE))?)
    } else {
        None
    };
    let people = if inspect && call.media_state == MediaState::Ready {
        match calls.media.rooms.list_participants(&call.media_room).await {
            Ok(people) => Some(people),
            Err(_) if declining => None,
            Err(_) => return Err(reject(UNAVAILABLE)),
        }
    } else {
        require(!inspect || declining, STALE)?;
        None
    };
    let mut db = host.meetings.0.lock().await;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let (call_id, actor) = identity(&mut tx, request.token).await?;
    require(
        call_id == call.id && snapshot(&mut tx, &call_id).await? == call,
        STALE,
    )?;
    let current = active(&mut tx, &call_id).await?;
    if let Action::Read { meeting_id, after } = action {
        let Some(row) = current else {
            return Ok(page(vec![], vec![], false));
        };
        let m = Meeting::from_row(&row)?;
        let cursor = (meeting_id.as_ref() == Some(&m.id)).then_some(after);
        let result = detail(&mut tx, &m, row.try_get(0)?, &actor, cursor).await?;
        tx.commit().await?;
        return Ok(result);
    }
    let roster = if let Some(people) = people {
        Roster::load(&mut tx, &call, people).await?
    } else {
        Roster::default()
    };
    let owner = actor.role == ChannelRole::Owner;
    let present = roster.present.contains(&actor.id);
    if let Action::Start {
        title,
        operation_id,
        lease,
    } = &action
    {
        require(owner && present, DENIED)?;
        require(
            (1..=96).contains(&operation_id.len())
                && (1..=120).contains(&title.trim().chars().count()),
            INVALID,
        )?;
        if let Some(row) = sqlx::query(
            "SELECT ordinal,data FROM meetings WHERE call_id=? AND creator=? AND operation=?",
        )
        .bind(&call_id)
        .bind(&actor.id)
        .bind(operation_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            let m = Meeting::from_row(&row)?;
            require(m.title == title.trim(), STALE)?;
            require(m.deadline == 0 || m.owns(lease, &actor), STALE)?;
            return Ok(page(vec![m.info(row.try_get(0)?, &actor)], vec![], false));
        }
        require(current.is_none(), STALE)?;
        let mut m = Meeting {
            id: id(),
            title: title.trim().to_owned(),
            started: now(),
            epoch: call.media_epoch,
            ..Default::default()
        };
        m.acquire(lease, &actor)?;
        m.pending = roster.pending(&m);
        let inserted = sqlx::query(
            "INSERT INTO meetings(id,call_id,creator,operation,data) VALUES(?,?,?,?,?)",
        )
        .bind(&m.id)
        .bind(&call_id)
        .bind(&actor.id)
        .bind(operation_id)
        .bind(serde_json::to_string(&m)?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(page(
            vec![m.info(inserted.last_insert_rowid(), &actor)],
            vec![],
            false,
        ));
    }
    let row = current.ok_or_else(|| reject(STALE))?;
    let mut m = Meeting::from_row(&row)?;
    let previous = m.bot();
    let mut response = None;
    let mut subscribe = vec![];
    let mut withdraw = false;
    match action {
        Action::Consent { meeting_id, accept } if meeting_id == m.id => {
            if accept {
                require(present, DENIED)?;
                m.confirmed.insert(actor.id.clone());
                m.readers.insert(actor.id.clone());
                m.pending = roster.pending(&m);
                if m.pending > 0 && m.recording {
                    m.invalidate();
                }
            } else {
                require(present || m.confirmed.contains(&actor.id), DENIED)?;
                withdraw = m.confirmed.remove(&actor.id)
                    && m.epoch == call.media_epoch
                    && call.media_state == MediaState::Ready;
                m.pause(false);
                m.pending = m.pending.max(1);
            }
        }
        Action::Pause { meeting_id } if meeting_id == m.id => {
            require(owner, DENIED)?;
            m.pause(false);
        }
        Action::Resume { meeting_id, lease } if meeting_id == m.id => {
            require(owner && present, DENIED)?;
            require(
                m.state() == "paused" && m.confirmed.contains(&actor.id),
                STALE,
            )?;
            m.acquire(&lease, &actor)?;
            m.epoch = call.media_epoch;
            m.pending = roster.pending(&m);
        }
        Action::Stop { meeting_id } if meeting_id == m.id => {
            require(owner, DENIED)?;
            m.end();
        }
        Action::Failed { meeting_id, lease } if meeting_id == m.id => {
            require(m.owns(&lease, &actor), DENIED)?;
            m.pause(true);
        }
        Action::Tick {
            meeting_id,
            lease,
            generation,
            connected,
            segments,
        } if meeting_id == m.id => {
            require(owner && m.owns(&lease, &actor), DENIED)?;
            if m.epoch != call.media_epoch {
                m.invalidate();
                m.epoch = call.media_epoch;
            }
            m.pending = roster.pending(&m);
            let mut ticket = Value::Null;
            let mut publishers = BTreeMap::new();
            if !present {
                if roster.present.is_empty() && roster.unknown == 0 {
                    m.end()
                } else {
                    m.pause(true)
                }
            } else {
                m.deadline = now() + LEASE_MS;
                if m.pending > 0 {
                    if m.recording || roster.bots.contains(&m.bot()) || connected {
                        m.invalidate();
                    }
                } else {
                    let online = roster.bots.contains(&m.bot());
                    if connected && generation == m.generation && online {
                        if m.recording {
                            roster.append(&mut tx, &m, &segments).await?;
                        }
                        m.close_gap();
                        m.recording = true;
                        let tracks = roster.tracks.keys().cloned().collect::<BTreeSet<_>>();
                        subscribe = tracks.difference(&m.tracks).cloned().collect();
                        m.tracks = tracks;
                        publishers = roster.tracks;
                    } else {
                        if m.recording {
                            m.invalidate();
                        }
                        let grant = service.ok_or_else(|| reject(UNAVAILABLE))?.issue_join(
                            &call.media_room,
                            &m.bot(),
                            livekit_api::MediaPermissions {
                                microphone: false,
                                screen: false,
                                subscribe: true,
                            },
                        )?;
                        ticket = json!({"serverUrl":grant.server_url,"token":grant.token()});
                    }
                }
            }
            response = Some(json!({
                "generation": m.generation,
                "elapsedMs": now().saturating_sub(m.started),
                "publishers": publishers,
                "ticket": ticket,
                "recording": m.recording,
                "stopped": m.deadline == 0
            }));
        }
        _ => return Err(reject(STALE)),
    }
    if withdraw {
        rotate(&mut tx, call.clone()).await?;
    }
    m.save(&mut tx).await?;
    tx.commit().await?;
    drop(db);
    if withdraw {
        host.updates.send_replace(());
    }
    if previous != m.bot() {
        let _ = calls
            .media
            .rooms
            .remove_participant(&call.media_room, &previous)
            .await;
    }
    if !subscribe.is_empty() {
        calls
            .media
            .rooms
            .update_subscriptions(&call.media_room, &m.bot(), subscribe, true)
            .await
            .map_err(|_| reject(UNAVAILABLE))?;
    }
    Ok(response.unwrap_or(page(vec![m.info(row.try_get(0)?, &actor)], vec![], false)))
}

pub(super) async fn handle(host: &Host, request: &Input<'_>) -> Response {
    let result = if request.method != "POST" {
        Err(reject(INVALID))
    } else if request.uri.path() == "/v1/channels/meetings" {
        history(host, request).await
    } else if request.uri.path() == "/v1/channels/meeting-minutes" {
        minutes::save(host, request).await
    } else if request.uri.path() == "/v1/channels/meeting-assignment" {
        assignments::change(host, request).await
    } else {
        control(host, request).await
    };
    match result {
        Ok(body) => Json(body).into_response(),
        Err(error) => {
            let status = error
                .downcast_ref::<StatusCode>()
                .copied()
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let code = match status {
                DENIED => "accessDenied",
                INVALID => "invalidInput",
                STALE => "revisionConflict",
                _ => "serviceUnavailable",
            };
            (status, Json(json!({"error":{"code":code}}))).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> ChannelMember {
        ChannelMember {
            id: "owner".into(),
            name: "Host".into(),
            role: ChannelRole::Owner,
        }
    }

    #[test]
    fn expiry_and_pause_retire_the_old_lease_and_generation() {
        let mut m = Meeting::default();
        let lease = MemberCredential::generate();
        m.acquire(lease.expose(), &owner()).unwrap();
        let first = m.bot();
        assert!(m.owns(lease.expose(), &owner()));
        m.deadline = now().saturating_sub(1);
        assert_eq!(m.state(), "paused");
        assert!(!m.owns(lease.expose(), &owner()));
        m.pause(true);
        let next = MemberCredential::generate();
        m.acquire(next.expose(), &owner()).unwrap();
        assert_ne!(m.bot(), first);
        assert!(!m.owns(lease.expose(), &owner()));
        assert!(m.owns(next.expose(), &owner()));
        m.end();
        assert!(!m.owns(next.expose(), &owner()));
        assert_eq!(m.state(), "ended");
    }

    #[test]
    fn closing_a_call_retains_an_expired_recorders_gap_without_adding_a_normal_stop_gap() {
        let mut m = Meeting {
            started: now() - LEASE_MS - 2000,
            deadline: now() - 500,
            recording: true,
            ..Default::default()
        };
        m.end();
        assert_eq!(m.gaps.len(), 1);
        assert!(m.gaps[0].end_ms >= m.gaps[0].start_ms + LEASE_MS);

        let mut live = Meeting {
            started: now() - 1000,
            deadline: now() + LEASE_MS,
            recording: true,
            ..Default::default()
        };
        live.end();
        assert!(live.gaps.is_empty());
    }

    #[test]
    fn unknown_attendees_block_and_only_confirmed_people_can_read() {
        let mut m = Meeting::default();
        m.acquire(MemberCredential::generate().expose(), &owner())
            .unwrap();
        let mut roster = Roster::default();
        roster.present.extend(["owner".into(), "viewer".into()]);
        roster.unknown = 1;
        assert_eq!(roster.pending(&m), 2);
        let viewer = ChannelMember {
            id: "viewer".into(),
            name: "Guest".into(),
            role: ChannelRole::Viewer,
        };
        let info = m.info(1, &viewer);
        assert_eq!(info["canRead"], false);
        assert_eq!(info["canManage"], false);
        assert!(!info.to_string().contains(&m.lease_hash));
        m.confirmed.insert(viewer.id);
        assert_eq!(roster.pending(&m), 1);
        roster.unknown = 0;
        assert_eq!(roster.pending(&m), 0);
    }
}
