//! Bound the rows read for a list or a batch of changed keys. Values are
//! always bound parameters. Only fixed SQL fragments are interpolated.
use crate::{Result, Tx};
use rusqlite::{OptionalExtension, params, types::Value};

#[derive(Clone, Copy)]
pub enum Selection<'a> {
    All,
    Page { limit: u32, offset: u32 },
    Keys(&'a [String]),
}

impl Selection<'_> {
    pub(super) fn query(
        self,
        base: &str,
        key: &str,
        order: &str,
        mut args: Vec<Value>,
    ) -> (String, Vec<Value>) {
        let mut sql = base.to_owned();
        if let Self::Keys(keys) = self {
            sql.push_str(&format!(
                " AND {key} IN ({})",
                vec!["?"; keys.len()].join(",")
            ));
            args.extend(keys.iter().cloned().map(Value::Text));
        }
        sql.push_str(" ORDER BY ");
        sql.push_str(order);
        if let Self::Page { limit, offset } = self {
            sql.push_str(" LIMIT ? OFFSET ?");
            args.extend([Value::from(limit), Value::from(offset)]);
        }
        (sql, args)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Collection {
    Shares,
    Sites,
    Files,
}
impl Collection {
    pub const ALL: [Self; 3] = [Self::Shares, Self::Sites, Self::Files];
    pub fn name(self) -> &'static str {
        match self {
            Self::Shares => "shares",
            Self::Sites => "sites",
            Self::Files => "files",
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Clone)]
pub struct Position {
    pub seq: i64,
    pub stamp: String,
}

pub struct Change {
    pub position: Position,
    pub collection: Collection,
    pub key: String,
}

impl Tx<'_> {
    /// Materialize time-based transitions in the journal before taking a cursor.
    pub fn sync_expiry(&self, time: i64) -> Result<()> {
        if self
            .conn
            .prepare("SELECT 1 FROM shares WHERE expires<=?1 AND private=0")?
            .exists([time])?
        {
            self.expire_shares(time)?;
        }
        if self
            .conn
            .prepare("SELECT 1 FROM files WHERE expires<=?1")?
            .exists([time])?
        {
            self.expire_file_links(time)?;
        }
        Ok(())
    }

    pub fn latest_position(&self) -> Result<Position> {
        Ok(self.conn.query_row(
            "SELECT seq,stamp FROM change_log ORDER BY seq DESC LIMIT 1",
            [],
            |r| {
                Ok(Position {
                    seq: r.get(0)?,
                    stamp: r.get(1)?,
                })
            },
        )?)
    }

    pub fn change_position(&self, seq: i64) -> Result<Option<Position>> {
        Ok(self
            .conn
            .query_row("SELECT stamp FROM change_log WHERE seq=?1", [seq], |r| {
                Ok(Position {
                    seq,
                    stamp: r.get(0)?,
                })
            })
            .optional()?)
    }

    pub fn changes_after(&self, seq: i64, limit: u32) -> Result<Vec<Change>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq,stamp,collection,object_key FROM change_log WHERE seq>?1 ORDER BY seq LIMIT ?2")?;
        Ok(stmt
            .query_map(params![seq, limit], |r| {
                let name: String = r.get(2)?;
                let collection = Collection::parse(&name).ok_or(rusqlite::Error::InvalidQuery)?;
                Ok(Change {
                    position: Position {
                        seq: r.get(0)?,
                        stamp: r.get(1)?,
                    },
                    collection,
                    key: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    // Stable primary keys let bootstrap continue while other clients write.
    pub fn catalog_keys(
        &self,
        collection: Collection,
        after: &str,
        limit: u32,
    ) -> Result<Vec<String>> {
        let sql = match collection {
            Collection::Shares => {
                "SELECT id FROM shares WHERE id>?1 AND private=0 AND version IS NOT NULL ORDER BY id LIMIT ?2"
            }
            Collection::Sites => "SELECT name FROM sites WHERE name>?1 ORDER BY name LIMIT ?2",
            Collection::Files => "SELECT id FROM files WHERE id>?1 ORDER BY id LIMIT ?2",
        };
        let mut stmt = self.conn.prepare(sql)?;
        Ok(stmt
            .query_map(params![after, limit], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
