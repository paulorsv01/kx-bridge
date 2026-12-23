//! One-time import of the upstream bridge's print history (scope item 43a).

use std::path::Path;

use kx_types::{JobOrigin, JobStatus, Timestamp};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use crate::domain::{blank_job, stem};
use crate::store::{Store, StoreResult};

const IMPORTED: &str = "legacy_history_imported";
const DATABASE: &str = "kx-bridge.db";

struct Row {
    id: String,
    filename: Option<String>,
    started_at: String,
    ended_at: Option<String>,
    status: String,
}

/// Imports finished prints as terminal jobs, without events. Rows still
/// `printing` are leftovers of prints whose end upstream missed.
pub fn import(store: &mut Store, legacy_dir: &Path) -> StoreResult<usize> {
    let path = legacy_dir.join(DATABASE);
    if store.flag(IMPORTED)?.is_some() || !path.exists() {
        return Ok(0);
    }
    let rows = read(&path)?;
    let imported = store.with_transaction(|store| {
        let mut imported = 0;
        for row in rows {
            let status = match row.status.as_str() {
                "completed" => JobStatus::Completed,
                "cancelled" => JobStatus::Cancelled,
                _ => continue,
            };
            let Ok(started_at) = Timestamp::parse(&row.started_at) else { continue };
            let ended_at = row.ended_at.and_then(|at| Timestamp::parse(&at).ok()).unwrap_or(started_at);
            let name = row.filename.as_deref().map_or("Imported print", stem);
            let mut job = blank_job(JobOrigin::Printer, status, name, started_at);
            // Derived from the old id, so a repeated import adds nothing.
            let digest = Sha256::digest(row.id.as_bytes());
            let random = u128::from_be_bytes(digest[..16].try_into().expect("16 of 32 bytes"));
            let millis = u64::try_from(started_at.unix_millis()).unwrap_or(0);
            if let Ok(id) = kx_types::JobId::new(format!("job_{}", ulid::Ulid::from_parts(millis, random))) {
                job.id = id;
            }
            job.printer_filename = row.filename;
            job.started_at = Some(started_at);
            job.ended_at = Some(ended_at);
            imported += usize::from(store.import_job(&job)?);
        }
        store.set_flag(IMPORTED, "1")?;
        Ok(imported)
    })?;
    tracing::info!(imported, "imported the previous bridge's print history");
    Ok(imported)
}

fn read(path: &Path) -> rusqlite::Result<Vec<Row>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = conn.prepare(
        "SELECT j.id, f.filename, j.started_at, j.ended_at, j.status
         FROM print_jobs j LEFT JOIN gcode_files f ON j.gcode_file_id = f.id
         ORDER BY j.started_at",
    )?;
    let rows = statement.query_map([], |r| {
        Ok(Row { id: r.get(0)?, filename: r.get(1)?, started_at: r.get(2)?, ended_at: r.get(3)?, status: r.get(4)? })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use kx_types::{EventsQuery, EventsStart, JobListState, JobsQuery};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Scope item 43a, with the live bridge's rows.
    #[test]
    fn finished_prints_are_imported_once_without_events() {
        let dir = tempfile::tempdir().unwrap();
        let conn = Connection::open(dir.path().join(DATABASE)).unwrap();
        conn.execute_batch(
            "CREATE TABLE gcode_files (id TEXT PRIMARY KEY, filename TEXT NOT NULL);
             CREATE TABLE print_jobs (id TEXT PRIMARY KEY, gcode_file_id TEXT NOT NULL, started_at TEXT NOT NULL,
                 ended_at TEXT, status TEXT NOT NULL);
             INSERT INTO gcode_files VALUES ('f1', 'Mesa-Sofa.gcode');
             INSERT INTO print_jobs VALUES
                 ('a', 'f1', '2026-12-17T22:46:45Z', '2026-12-18T07:50:03Z', 'completed'),
                 ('b', 'f1', '2026-12-17T22:07:05Z', NULL, 'printing'),
                 ('c', 'gone', '2026-12-09T15:04:13Z', '2026-12-09T20:02:19Z', 'cancelled');",
        )
        .unwrap();
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(import(&mut store, dir.path()).unwrap(), 2);
        assert_eq!(import(&mut store, dir.path()).unwrap(), 0);

        let ended = JobsQuery { state: Some(JobListState::Ended), ..JobsQuery::default() };
        let jobs = store.list_jobs(&ended).unwrap().jobs;
        let seen: Vec<_> = jobs.iter().map(|j| (j.name.as_str(), j.status, j.origin, j.file_id.is_none())).collect();
        assert_eq!(
            seen,
            [
                ("Mesa-Sofa", JobStatus::Completed, JobOrigin::Printer, true),
                ("Imported print", JobStatus::Cancelled, JobOrigin::Printer, true),
            ]
        );
        assert_eq!(jobs[0].ended_at.unwrap().to_string(), "2026-12-18T07:50:03.000Z");
        let query = EventsQuery { start: EventsStart::Oldest, ..EventsQuery::default() };
        assert!(store.events_page(&query, jobs[0].created_at, false).unwrap().events.is_empty());
    }
}
