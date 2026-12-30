//! Initial pages walk immutable keys. A cursor remembers the journal head
//! from the first page, so writes racing the walk are replayed afterwards.
use super::{Catalog, Db, Result, Tx, digest, files, now};
use ash_cloud_storage::{
    Selection,
    catalog::{Collection, Position},
};
use std::collections::BTreeSet;

pub struct Cursor {
    seq: i64,
    tag: String,
    after: Option<(Collection, String)>,
}

impl Cursor {
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 200 {
            return None;
        }
        let mut parts = raw.splitn(4, '.');
        let seq = parts.next()?.parse::<i64>().ok()?;
        let tag = parts.next()?;
        if seq < 0 || tag.len() != 32 || !tag.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let after = match parts.next() {
            None => None,
            Some(kind) => Some((Collection::parse(kind)?, parts.next()?.to_owned())),
        };
        Some(Self {
            seq,
            tag: tag.to_owned(),
            after,
        })
    }

    fn tag(position: &Position, origin: &str, after: Option<&(Collection, String)>) -> String {
        let suffix = Self::suffix(after);
        digest(format!(
            "v1/{origin}/{}/{}/{suffix}",
            position.seq, position.stamp
        ))[..32]
            .to_owned()
    }

    fn suffix(after: Option<&(Collection, String)>) -> String {
        after
            .map(|(kind, key)| format!(".{}.{key}", kind.name()))
            .unwrap_or_default()
    }

    fn encode(position: &Position, origin: &str, after: Option<&(Collection, String)>) -> String {
        format!(
            "{}.{}{}",
            position.seq,
            Self::tag(position, origin, after),
            Self::suffix(after)
        )
    }
}

#[derive(Default)]
pub struct Keys {
    pub shares: Vec<String>,
    pub sites: Vec<String>,
    pub files: Vec<String>,
}

impl Keys {
    fn add(&mut self, kind: Collection, key: String) {
        match kind {
            Collection::Shares => self.shares.push(key),
            Collection::Sites => self.sites.push(key),
            Collection::Files => self.files.push(key),
        }
    }

    fn resolve(mut self, tx: &Tx<'_>, time: i64) -> Result<(Catalog, Self)> {
        let shares = if self.shares.is_empty() {
            vec![]
        } else {
            tx.select_shares(time, Selection::Keys(&self.shares))?
        };
        let sites = if self.sites.is_empty() {
            vec![]
        } else {
            tx.select_sites(Selection::Keys(&self.sites))?
        };
        let files = if self.files.is_empty() {
            vec![]
        } else {
            files::selected(tx, time, Selection::Keys(&self.files))?
        };
        fn deleted<'a>(keys: &mut Vec<String>, live: impl Iterator<Item = &'a String>) {
            let live: BTreeSet<_> = live.collect();
            keys.sort_unstable();
            keys.dedup();
            keys.retain(|key| !live.contains(key));
        }
        deleted(&mut self.shares, shares.iter().map(|s| &s.id));
        deleted(&mut self.sites, sites.iter().map(|s| &s.name));
        deleted(&mut self.files, files.iter().map(|f| &f.id));
        Ok((
            Catalog {
                shares,
                sites,
                files,
            },
            self,
        ))
    }
}

pub struct Page {
    pub catalog: Catalog,
    pub deleted: Keys,
    pub cursor: String,
    pub more: bool,
}

impl Page {
    // None indicates that the retained history cannot continue this cursor.
    pub async fn load(
        db: &Db,
        origin: String,
        since: Option<Cursor>,
        limit: u32,
    ) -> Result<Option<Self>> {
        db.run(move |tx| Self::read(tx, &origin, since, limit, now()))
            .await
    }

    fn read(
        tx: &Tx<'_>,
        origin: &str,
        since: Option<Cursor>,
        limit: u32,
        time: i64,
    ) -> Result<Option<Self>> {
        let limit = limit.clamp(1, super::MAX_PAGE_SIZE);
        tx.sync_expiry(time)?;
        let head = tx.latest_position()?;
        let (mut position, mut after) = if let Some(cursor) = since {
            let Some(position) = tx.change_position(cursor.seq)? else {
                return Ok(None);
            };
            if cursor.tag != Cursor::tag(&position, origin, cursor.after.as_ref()) {
                return Ok(None);
            }
            (position, cursor.after)
        } else {
            (head.clone(), Some((Collection::Shares, String::new())))
        };
        let mut keys = Keys::default();
        if let Some((kind, last)) = after.take() {
            let mut remaining = limit;
            let mut tail = None;
            for collection in Collection::ALL.into_iter().skip_while(|c| *c != kind) {
                let start = if collection == kind {
                    last.as_str()
                } else {
                    ""
                };
                let batch = tx.catalog_keys(collection, start, remaining + 1)?;
                let overflow = batch.len() > remaining as usize;
                for key in batch.into_iter().take(remaining as usize) {
                    tail = Some((collection, key.clone()));
                    keys.add(collection, key);
                    remaining -= 1;
                }
                if overflow {
                    after = tail;
                    break;
                }
            }
        } else if position.seq < head.seq {
            let changes = tx.changes_after(position.seq, limit)?;
            for change in changes {
                // A missing intermediate invalidation would leave stale data
                // in the client indefinitely. Force a fresh walk instead.
                if change.position.seq != position.seq + 1 {
                    return Ok(None);
                }
                position = change.position;
                keys.add(change.collection, change.key);
            }
        }
        let (catalog, deleted) = keys.resolve(tx, time)?;
        Ok(Some(Self {
            catalog,
            deleted,
            cursor: Cursor::encode(&position, origin, after.as_ref()),
            more: after.is_some() || position.seq < head.seq,
        }))
    }
}

impl Catalog {
    pub async fn full_with_cursor(db: &Db, origin: String) -> Result<(Self, String)> {
        db.run(move |tx| {
            let time = now();
            tx.sync_expiry(time)?;
            let cursor = Cursor::encode(&tx.latest_position()?, &origin, None);
            Ok((Self::read(tx, time)?, cursor))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash_cloud_storage::shares::Snapshot;

    fn chat(id: &str, private: bool) -> Snapshot<'_> {
        Snapshot {
            id,
            private,
            owner: "owner",
            reader: private.then_some("reader"),
            created: 1,
            expires: Some(10),
            deadline: 20,
            kind: "chat",
            title: id,
            bytes: b"body",
        }
    }

    fn page(tx: &Tx<'_>, previous: Option<&Page>, limit: u32, time: i64) -> Result<Page> {
        let cursor = previous.map(|p| Cursor::parse(&p.cursor).unwrap());
        Ok(Page::read(tx, "local", cursor, limit, time)?.unwrap())
    }

    #[tokio::test]
    async fn initial_walk_catches_unknown_inserts_and_removals_behind_the_cursor() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let first = db
            .run(|tx| {
                tx.put_share(chat("b", false))?;
                tx.put_share(chat("secret", true))?;
                tx.create_site("app", 18080, 1)?;
                tx.publish_site(
                    "app",
                    1,
                    false,
                    [("index.html", b"ok".as_slice())].into_iter(),
                )?;
                tx.add_file("file", "doc.txt", b"doc", 1)?;
                page(tx, None, 1, 1)
            })
            .await
            .unwrap();
        assert_eq!(first.catalog.shares[0].id, "b");
        assert!(first.more);
        db.run(|tx| {
            tx.put_share(chat("a", false))?;
            tx.revoke_share("b", false, "owner", 2, 20)?;
            tx.revoke_share("secret", true, "owner", 2, 20)?;
            Ok(())
        })
        .await
        .unwrap();
        db.run(move |tx| {
            let site = page(tx, Some(&first), 1, 2)?;
            assert!(site.more && site.catalog.shares.is_empty());
            assert_eq!(site.catalog.sites[0].releases.len(), 1);
            let file = page(tx, Some(&site), 1, 2)?;
            assert!(file.more);
            assert_eq!(file.catalog.files[0].id, "file");
            let insert = page(tx, Some(&file), 1, 2)?;
            assert!(insert.more);
            assert_eq!(insert.catalog.shares[0].id, "a");
            let remove = page(tx, Some(&insert), 1, 2)?;
            assert!(!remove.more);
            assert_eq!(remove.deleted.shares, ["b"]);
            let idle = page(tx, Some(&remove), 1, 2)?;
            assert_eq!(idle.cursor, remove.cursor);
            assert!(Page::read(tx, "other", Cursor::parse(&remove.cursor), 1, 2)?.is_none());
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn expiry_is_delivered_once_without_background_cleanup() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        db.run(|tx| {
            tx.put_share(chat("public", false))?;
            tx.add_file("file", "report", b"report", 1)?;
            tx.set_file_link("file", Some("key"), Some(10))?;
            let first = page(tx, None, 10, 9)?;
            tx.put_share(chat("private", true))?;
            let before = page(tx, Some(&first), 10, 9)?;
            assert_eq!(before.cursor, first.cursor);
            let after = page(tx, Some(&before), 10, 10)?;
            assert_eq!(after.deleted.shares, ["public"]);
            assert!(after.deleted.files.is_empty());
            assert_eq!(after.catalog.files[0].id, "file");
            assert!(after.catalog.files[0].link.is_none());
            assert_eq!(after.cursor, page(tx, Some(&after), 10, 11)?.cursor);
            let log = tx.audit_entries(None, None, 10)?;
            assert_eq!(
                log.iter()
                    .filter(|e| e.action.ends_with(".expire") && e.actor == "system")
                    .count(),
                3
            );
            assert!(!log.iter().any(|e| e.target.as_deref() == Some("private")));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn rolled_back_transactions_and_diverged_histories_never_replay() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let failed = db
            .run(|tx| {
                tx.add_file("x", "test", b"1", 1)?;
                tx.add_file("x", "test", b"2", 2)
            })
            .await;
        assert!(failed.is_err());
        let initial = db
            .run(|tx| {
                assert!(tx.audit_entries(None, None, 5)?.is_empty());
                assert_eq!(tx.latest_position()?.seq, 0);
                page(tx, None, 50, 3)
            })
            .await
            .unwrap();
        let other = Db::open(std::path::Path::new(":memory:")).unwrap();
        assert!(
            Page::load(&other, "local".into(), Cursor::parse(&initial.cursor), 50)
                .await
                .unwrap()
                .is_none()
        );
    }
}
