//! Append-only collection log. Each attempt points to the mapping in force at
//! collection. Successful observations share figures across unchanged checks.
use crate::{Bench, Counts, Failure, Group, Row, Snapshot};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::{collections::HashSet, path::Path};
use uuid::Uuid;

pub struct Store(Connection);

const SCHEMA_V1: &str = "
CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE runs(
  id INTEGER PRIMARY KEY, reason TEXT NOT NULL, version INTEGER NOT NULL,
  started_ms INTEGER NOT NULL, source TEXT NOT NULL DEFAULT 'gstat.gov.in'
);
CREATE TABLE benches(id INTEGER PRIMARY KEY, stable_id TEXT NOT NULL UNIQUE);
CREATE TABLE mappings(
  id INTEGER PRIMARY KEY, bench INTEGER NOT NULL REFERENCES benches,
  name TEXT NOT NULL, jurisdiction TEXT NOT NULL, path TEXT NOT NULL,
  UNIQUE(bench,name,jurisdiction,path)
);
CREATE TABLE figures(
  id INTEGER PRIMARY KEY, filed INTEGER NOT NULL, registered INTEGER NOT NULL,
  disposed INTEGER NOT NULL, pending INTEGER NOT NULL
);
CREATE TABLE attempts(
  id INTEGER PRIMARY KEY, observation_id BLOB NOT NULL UNIQUE,
  run INTEGER NOT NULL REFERENCES runs, bench INTEGER NOT NULL REFERENCES benches,
  mapping INTEGER NOT NULL REFERENCES mappings, time_ms INTEGER NOT NULL,
  figures INTEGER REFERENCES figures, code TEXT, message TEXT,
  CHECK ((figures IS NULL AND code IS NOT NULL AND message IS NOT NULL)
      OR (figures IS NOT NULL AND code IS NULL AND message IS NULL))
);
CREATE INDEX timeline ON attempts(bench,time_ms);
CREATE INDEX latest ON attempts(bench);
CREATE INDEX verified ON attempts(bench) WHERE figures IS NOT NULL;
PRAGMA user_version = 1;
";

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.execute_batch("PRAGMA foreign_keys = ON;")?;
        let tx = db.transaction()?;
        match tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? {
            0 => tx.execute_batch(SCHEMA_V1)?,
            1 => (),
            version => anyhow::bail!("Unsupported database version {version}"),
        }
        tx.commit()?;
        Ok(Self(db))
    }

    pub fn backup(&self, path: &Path) -> Result<()> {
        ensure!(!path.exists(), "Backup destination already exists");
        self.0.backup("main", path, None)?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO settings VALUES (?1,?2)",
            [key, value],
        )?;
        Ok(())
    }

    pub fn start(&self, reason: &str, version: u32, time: i64) -> Result<i64> {
        Ok(self
            .0
            .prepare_cached("INSERT INTO runs(reason,version,started_ms) VALUES (?1,?2,?3)")?
            .insert(params![reason, version, time])?)
    }

    pub fn record(
        &mut self,
        run: i64,
        bench: &Bench,
        time: i64,
        result: Result<Counts, &Failure>,
    ) -> Result<()> {
        let tx = self.0.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO benches(stable_id) VALUES (?)",
            [&bench.id],
        )?;
        let id: i64 = tx.query_row(
            "SELECT id FROM benches WHERE stable_id=?",
            [&bench.id],
            |r| r.get(0),
        )?;
        let metadata = params![id, bench.name, bench.jurisdiction, bench.path];
        tx.execute(
            "INSERT OR IGNORE INTO mappings(bench,name,jurisdiction,path) VALUES (?,?,?,?)",
            metadata,
        )?;
        let mapping: i64 = tx.query_row(
            "SELECT id FROM mappings WHERE bench=? AND name=? AND jurisdiction=? AND path=?",
            metadata,
            |r| r.get(0),
        )?;

        let (figures, code, message) = match result {
            Ok(values) => {
                // Compare only to the preceding success. A → B → A is three changes.
                let prev = tx
                    .query_row(
                        "SELECT f.id, filed, registered, disposed, pending
                     FROM attempts a JOIN figures f ON f.id=a.figures
                     WHERE a.bench=? AND a.figures IS NOT NULL ORDER BY a.id DESC LIMIT 1",
                        [id],
                        |r| Ok((r.get::<_, i64>(0)?, counts(r, 1)?)),
                    )
                    .optional()?;
                let key = match prev {
                    Some((key, old)) if old == values => key,
                    _ => tx.prepare("INSERT INTO figures(filed,registered,disposed,pending) VALUES (?,?,?,?)")?.insert(values)?,
                };
                (Some(key), None, None)
            }
            Err(err) => (None, Some(&err.code), Some(&err.message)),
        };
        tx.execute(
            "INSERT INTO attempts(observation_id,run,bench,mapping,time_ms,figures,code,message)
                    VALUES (?,?,?,?,?,?,?,?)",
            params![
                Uuid::new_v4().as_bytes().as_slice(),
                run,
                id,
                mapping,
                time,
                figures,
                code,
                message
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn snapshot(&self, benches: &[Bench]) -> Result<Snapshot> {
        self.snapshot_at(benches, chrono::Utc::now().timestamp_millis())
    }

    pub fn snapshot_at(&self, benches: &[Bench], now: i64) -> Result<Snapshot> {
        let tx = self.0.unchecked_transaction()?;
        let revision = tx.query_row("SELECT IFNULL(MAX(id),0) FROM attempts", [], |r| r.get(0))?;
        // Look up the last successful observation independently of the last
        // attempt. The insertion sequence survives system clock corrections.
        let mut query = tx.prepare_cached(
            "SELECT a.time_ms, f.filed, f.registered, f.disposed, f.pending,
                    a.id < (SELECT MAX(id) FROM attempts WHERE bench=b.id)
             FROM benches b JOIN attempts a ON a.id =
                (SELECT MAX(id) FROM attempts WHERE bench=b.id AND figures IS NOT NULL)
             JOIN figures f ON f.id=a.figures WHERE b.stable_id=?",
        )?;
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        for bench in benches {
            ensure!(seen.insert(&bench.id), "Duplicate bench {}", bench.id);
            let mut row = Row {
                bench: bench.clone(),
                counts: None,
                time: None,
                stale: false,
            };
            if let Some((time, values, failed)) = query
                .query_row([&bench.id], |r| {
                    Ok((r.get::<_, i64>(0)?, counts(r, 1)?, r.get::<_, bool>(5)?))
                })
                .optional()?
            {
                row.time = Some(time);
                row.counts = Some(values);
                row.stale = failed || now.saturating_sub(time) > 70 * 60 * 1000;
            }
            rows.push(row);
        }
        drop(query);
        tx.commit()?;
        let groups = summarize(&rows)?;
        Ok(Snapshot {
            revision,
            rows,
            groups,
        })
    }
}

fn counts(r: &rusqlite::Row<'_>, i: usize) -> rusqlite::Result<Counts> {
    Ok([r.get(i)?, r.get(i + 1)?, r.get(i + 2)?, r.get(i + 3)?])
}

fn summarize(rows: &[Row]) -> Result<Vec<Group>> {
    let mut groups: Vec<Group> = Vec::new();
    for row in rows {
        let bench = &row.bench;
        let name = if bench.id == "principal" {
            "Principal".to_owned()
        } else if bench.jurisdiction.trim().is_empty() {
            format!("Unmapped · {} ({})", bench.name, bench.id)
        } else {
            bench.jurisdiction.clone()
        };
        let group = match groups.iter_mut().find(|g| g.name == name) {
            Some(g) => {
                ensure!(
                    name != "Principal",
                    "Principal must be a separate jurisdiction"
                );
                g
            }
            None => {
                groups.push(Group {
                    name,
                    members: Vec::new(),
                    counts: Some([0; 4]),
                    earliest: None,
                    latest: None,
                    stale: false,
                });
                groups.last_mut().unwrap()
            }
        };
        group.members.push(bench.id.clone());
        group.stale |= row.stale;
        if let Some(time) = row.time {
            group.earliest = Some(group.earliest.unwrap_or(time).min(time));
            group.latest = Some(group.latest.unwrap_or(time).max(time));
        }
        if let (Some(total), Some(values)) = (&mut group.counts, row.counts) {
            for (sum, value) in total.iter_mut().zip(values) {
                *sum = sum
                    .checked_add(value)
                    .ok_or_else(|| anyhow::anyhow!("Subtotal overflow"))?;
            }
        } else {
            group.counts = None;
        }
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn bench(id: &str, jurisdiction: &str) -> Bench {
        Bench {
            id: id.into(),
            name: id.into(),
            jurisdiction: jurisdiction.into(),
            path: format!("/{id}"),
        }
    }

    fn offline() -> Failure {
        Failure {
            code: "network".into(),
            message: "Offline".into(),
            retry_after: None,
        }
    }

    #[test]
    fn history_survives_restart_remap_and_backup() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("history.db");
        let mut db = Store::open(&path)?;
        let original = bench("a", "Old");
        let renamed = Bench {
            name: "Renamed".into(),
            jurisdiction: "New".into(),
            path: "/new".into(),
            ..original.clone()
        };
        // 23:59 IST on 1 Jan 1970
        let t = 66_540_000;
        let run = db.start("startup", 1, t)?;
        db.record(run, &original, t, Ok([0, 2, 3, 4]))?;
        db.set("appearance", "dark")?;
        drop(db);
        let mut db = Store::open(&path)?;
        let run = db.start("manual", 2, t + 60_000)?;
        db.record(run, &renamed, t + 60_000, Ok([0, 2, 3, 4]))?;
        db.record(run, &renamed, t + 70_000, Err(&offline()))?;
        let snapshot = db.snapshot_at(std::slice::from_ref(&renamed), t + 70_000)?;
        assert_eq!(snapshot.revision, 3);
        assert_eq!(snapshot.rows[0].time, Some(t + 60_000));
        assert!(snapshot.rows[0].stale);
        assert_eq!(snapshot.groups[0].name, "New");
        // A failed transaction must roll back both the figures and attempt.
        assert!(db.record(-1, &renamed, t + 75_000, Ok([9; 4])).is_err());
        db.record(run, &renamed, t + 80_000, Ok([0, 2, 3, 5]))?;
        let backup = dir.path().join("backup.db");
        db.backup(&backup)?;
        assert!(db.backup(&backup).is_err());
        drop(db);
        let restored = Store::open(&backup)?;
        assert_eq!(restored.get("appearance")?.as_deref(), Some("dark"));
        let restored_snapshot = restored.snapshot_at(&[renamed], t + 80_000)?;
        assert!(!restored_snapshot.rows[0].stale);
        assert_eq!(restored_snapshot.rows[0].counts, Some([0, 2, 3, 5]));
        let totals=restored.0.query_row(
            "SELECT COUNT(DISTINCT observation_id), COUNT(figures), COUNT(code), (SELECT COUNT(*) FROM figures) FROM attempts",
            [],|r| Ok((r.get::<_,u32>(0)?,r.get::<_,u32>(1)?,r.get::<_,u32>(2)?,r.get::<_,u32>(3)?)))?;
        assert_eq!(totals, (4, 3, 1, 2));
        let mut q=restored.0.prepare(
            "SELECT time_ms, name, jurisdiction, version FROM attempts a JOIN mappings m ON a.mapping=m.id JOIN runs r ON a.run=r.id ORDER BY a.id")?;
        let history = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, u32>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            history,
            vec![
                (t, "a".into(), "Old".into(), 1),
                (t + 60_000, "Renamed".into(), "New".into(), 2),
                (t + 70_000, "Renamed".into(), "New".into(), 2),
                (t + 80_000, "Renamed".into(), "New".into(), 2)
            ]
        );
        Ok(())
    }

    #[test]
    fn subtotal_keeps_verified_values_and_dates() -> Result<()> {
        let mut db = Store::open(Path::new(":memory:"))?;
        let benches = [
            bench("principal", "Delhi"),
            bench("a", "Delhi"),
            bench("b", "Delhi"),
            bench("c", ""),
        ];
        let earlier = 64_800_000; // 23:30 IST
        let later = earlier + 3_600_000;
        let run = db.start("hourly", 1, earlier)?;
        db.record(run, &benches[0], earlier, Ok([10; 4]))?;
        db.record(run, &benches[2], later, Ok([100, 80, 5, 107]))?;
        db.record(run, &benches[1], later, Err(&offline()))?;
        let incomplete = db.snapshot_at(&benches, later)?;
        assert_eq!(incomplete.groups.len(), 3);
        assert_eq!(incomplete.groups[0].counts, Some([10; 4]));
        assert_eq!(incomplete.groups[1].counts, None);
        assert!(incomplete.groups[2].name.contains("Unmapped"));
        assert_eq!(incomplete.rows[1].time, None);
        assert!(!incomplete.rows[1].stale);
        db.record(run, &benches[1], earlier, Ok([200, 140, 60, 234]))?;
        assert!(!db.snapshot_at(&benches, later)?.groups[1].stale);
        assert!(db.snapshot_at(&benches, later + 900_000)?.groups[1].stale);
        db.record(run, &benches[1], later + 1, Err(&offline()))?;
        let group = &db.snapshot_at(&benches, later + 1)?.groups[1];
        assert_eq!(group.counts, Some([300, 220, 65, 341]));
        assert_eq!(group.earliest, Some(earlier));
        assert_eq!(group.latest, Some(later));
        assert!(group.stale);
        assert!(db
            .snapshot(&[benches[1].clone(), benches[1].clone()])
            .is_err());
        Ok(())
    }
}
