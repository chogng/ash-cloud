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
        let files: Vec<_> = files.collect();
        let bytes: usize = files.iter().map(|(_, data)| data.len()).sum();
        self.write_payload(bytes, || {
            let version: i64 = self.conn.query_row(
                "UPDATE sites SET last_version=last_version+1 WHERE name=?1 RETURNING last_version",
                [name],
                |r| r.get(0),
            )?;
            self.conn.execute(
                "INSERT INTO releases(site,version,created,spa,file_count,byte_count) VALUES(?1,?2,?3,?4,?5,?6)",
                params![name, version, created, spa, files.len() as i64, bytes as i64],
            )?;
            let mut added = 0;
            let mut stmt = self.conn.prepare(
                "INSERT INTO assets(site,version,path,hash) VALUES(?1,?2,?3,?4)",
            )?;
            for (path, data) in files {
                let (hash, size) = self.put_blob(data)?;
                added += size;
                stmt.execute(params![name, version, path, hash])?;
            }
            self.set_active(name, Some(version), created)?;
            self.audit("site.publish", Some(name), Some(version))?;
            self.prune_releases(Some(name), created)?;
            Ok((version, added))
        })
    }

    pub fn delete_release(&self, name: &str, version: i64, time: i64) -> Result<()> {
        let (_, active) = self.site_head(name)?.ok_or(crate::Error::Missing)?;
        if active == Some(version) {
            return Err(crate::Error::ActiveRelease);
        }
        require_changed(self.conn.execute(
            "DELETE FROM releases WHERE site=?1 AND version=?2",
            params![name, version],
        )?)?;
        self.conn.execute(
            "UPDATE sites SET modified=?1 WHERE name=?2",
            params![time, name],
        )?;
        self.audit("release.delete", Some(name), Some(version))
    }

    // Keep the active version even after rollback, plus the newest version
    // even when offline. A zero count or age disables that rule.
    pub(super) fn prune_releases(&self, site: Option<&str>, time: i64) -> Result<()> {
        let policy = self.policy()?;
        if policy.keep_versions == 0 && policy.max_age_days == 0 {
            return Ok(());
        }
        let cutoff = time.saturating_sub(i64::from(policy.max_age_days) * 86_400_000);
        let scope = if site.is_some() {
            "site=?1"
        } else {
            "?1 IS NULL"
        };
        let sql = format!(
            "WITH ranked AS (
            SELECT site,version,created,row_number() OVER (PARTITION BY site ORDER BY version DESC) AS position
            FROM releases WHERE {scope}
        ) DELETE FROM releases WHERE (site,version) IN (
            SELECT site,version FROM ranked JOIN sites ON name=site
            WHERE version IS NOT active AND position>1
            AND ((?2>0 AND position>?2) OR (?3>0 AND ranked.created<=?4))
        ) RETURNING site,version"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(params![
            site,
            policy.keep_versions,
            policy.max_age_days,
            cutoff
        ])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            self.audit_as(
                &crate::Actor::System,
                "release.prune",
                Some(&name),
                Some(row.get(1)?),
            )?;
        }
        Ok(())
    }

    pub fn activate_site(&self, name: &str, version: Option<i64>, time: i64) -> Result<u16> {
        let port = self.set_active(name, version, time)?;
        self.audit(
            if version.is_some() {
                "site.rollback"
            } else {
                "site.unpublish"
            },
            Some(name),
            version,
        )?;
        Ok(port)
    }

    fn set_active(&self, name: &str, version: Option<i64>, time: i64) -> Result<u16> {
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
        self.audit("site.delete", Some(name), None)?;
        Ok(port)
    }

    pub fn sites(&self) -> Result<Vec<Site>> {
        self.select_sites(crate::Selection::All)
    }

    pub fn site(&self, name: &str) -> Result<Site> {
        self.select_sites(crate::Selection::Keys(&[name.to_owned()]))?
            .pop()
            .ok_or(crate::Error::Missing)
    }

    pub fn select_sites(&self, selection: crate::Selection<'_>) -> Result<Vec<Site>> {
        // Page sites before joining their versions, so a page never truncates history.
        let (sql, args) = selection.query(
            "SELECT name,port,active,modified FROM sites WHERE 1",
            "name",
            "modified DESC,name",
            vec![],
        );
        let mut stmt = self.conn.prepare(&format!(
            "SELECT s.name,s.port,s.active,s.modified,r.version,r.created,r.spa,r.file_count,r.byte_count
             FROM ({sql}) s LEFT JOIN releases r ON r.site=s.name
             ORDER BY s.modified DESC,s.name,r.version DESC"))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
        let mut sites: Vec<Site> = Vec::new();
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            if sites.last().is_none_or(|s| s.name != name) {
                sites.push(Site {
                    name,
                    port: row.get(1)?,
                    active: row.get(2)?,
                    modified: row.get(3)?,
                    releases: Vec::new(),
                });
            }
            if let Some(version) = row.get(4)? {
                sites.last_mut().unwrap().releases.push(Release {
                    version,
                    created: row.get(5)?,
                    spa: row.get(6)?,
                    files: row.get(7)?,
                    bytes: row.get(8)?,
                });
            }
        }
        Ok(sites)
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
