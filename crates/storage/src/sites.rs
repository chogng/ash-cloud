use crate::{Result, Tx, require_changed};
use rusqlite::{OptionalExtension, params};
use std::collections::HashSet;

pub struct Site {
    pub name: String,
    pub port: u16,
    pub active: Option<i64>,
    pub modified: i64,
    pub releases: Vec<Release>,
}

pub struct Release {
    pub version: i64,
    pub created: i64,
    pub spa: bool,
    pub files: i64,
    pub bytes: i64,
}

impl Tx<'_> {
    pub fn reserved_ports(&self) -> Result<HashSet<u16>> {
        let mut stmt = self
            .conn
            .prepare("SELECT port FROM sites UNION ALL SELECT port FROM retired_ports")?;
        Ok(stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn active_sites(&self) -> Result<Vec<(String, u16)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT name,port FROM sites WHERE active IS NOT NULL")?;
        Ok(stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn site_head(&self, name: &str) -> Result<Option<(u16, Option<i64>)>> {
        Ok(self
            .conn
            .query_row("SELECT port,active FROM sites WHERE name=?1", [name], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    pub fn create_site(&self, name: &str, port: u16, created: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sites(name,port,created,modified) VALUES(?1,?2,?3,?3)",
            params![name, port, created],
        )?;
        Ok(())
    }

    pub fn publish_site<'a>(
        &self,
        name: &str,
        created: i64,
        spa: bool,
        files: impl Iterator<Item = (&'a str, &'a [u8])>,
    ) -> Result<(i64, usize)> {
        let version: i64 = self.conn.query_row(
            "SELECT coalesce(max(version),0)+1 FROM releases WHERE site=?1",
            [name],
            |r| r.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO releases(site,version,created,spa) VALUES(?1,?2,?3,?4)",
            params![name, version, created, spa],
        )?;
        let mut added = 0;
        let mut stmt = self
            .conn
            .prepare("INSERT INTO assets(site,version,path,hash) VALUES(?1,?2,?3,?4)")?;
        for (path, bytes) in files {
            let (hash, size) = self.put_blob(bytes)?;
            added += size;
            stmt.execute(params![name, version, path, hash])?;
        }
        self.activate_site(name, Some(version), created)?;
        Ok((version, added))
    }

    pub fn activate_site(&self, name: &str, version: Option<i64>, time: i64) -> Result<u16> {
        Ok(self.conn.query_row(
            "UPDATE sites SET active=?1,modified=?2 WHERE name=?3
            AND (?1 IS NULL OR EXISTS(SELECT 1 FROM releases WHERE site=?3 AND version=?1))
            RETURNING port",
            params![version, time, name],
            |r| r.get(0),
        )?)
    }

    pub fn delete_site(&self, name: &str) -> Result<u16> {
        let port = self.conn.query_row(
            "DELETE FROM sites WHERE name=?1 RETURNING port",
            [name],
            |r| r.get::<_, u16>(0),
        )?;
        require_changed(
            self.conn
                .execute("INSERT INTO retired_ports VALUES(?1)", [port])?,
        )?;
        self.collect_blobs()?;
        Ok(port)
    }

    pub fn sites(&self) -> Result<Vec<Site>> {
        let mut stmt = self
            .conn
            .prepare("SELECT name FROM sites ORDER BY modified DESC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|name| self.site(&name?)).collect()
    }

    pub fn site(&self, name: &str) -> Result<Site> {
        let (port, active, modified) = self.conn.query_row(
            "SELECT port,active,modified FROM sites WHERE name=?1",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut stmt = self.conn.prepare(
            "SELECT r.version,r.created,r.spa,count(*),sum(length(b.bytes))
            FROM releases r JOIN assets a USING(site,version) JOIN blobs b USING(hash)
            WHERE r.site=?1 GROUP BY r.version ORDER BY r.version DESC",
        )?;
        let releases = stmt
            .query_map([name], |r| {
                Ok(Release {
                    version: r.get(0)?,
                    created: r.get(1)?,
                    spa: r.get(2)?,
                    files: r.get(3)?,
                    bytes: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Site {
            name: name.into(),
            port,
            active,
            modified,
            releases,
        })
    }

    pub fn active_release(&self, site: &str) -> Result<(i64, bool)> {
        Ok(self.conn.query_row(
            "SELECT active,spa FROM sites JOIN releases ON name=site AND active=version
            WHERE name=?1",
            [site],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn asset(&self, site: &str, version: i64, path: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row(
                "SELECT bytes FROM assets JOIN blobs USING(hash)
            WHERE site=?1 AND version=?2 AND path=?3",
                params![site, version, path],
                |r| r.get(0),
            )
            .optional()?)
    }
}
