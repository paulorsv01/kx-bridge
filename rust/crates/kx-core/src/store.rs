//! SQLite storage: jobs, the event log, printer errors, stored files,
//! preferences, filament profiles and the update cache (rusqlite, bundled).
//!
//! Internal to kx-core. The domain owns one [`Store`] behind its lock, so the
//! methods take `&mut self` and run synchronously. What holds (api/events.md
//! §3 rule 9, jobs.md §2):
//! - A job status change and its `print.job` event commit in **one**
//!   transaction. The event's `seq` comes from a counter row incremented in
//!   that transaction, so committed seqs have no gaps and pruning never
//!   resets the counter.
//! - An unchanged status writes no event (edge-triggered, events.md §4).
//! - The one-active-job rule is checked in the transaction that makes a job
//!   active (jobs.md §2 rule 2).
//! - The log epoch is random and written once, when the database is created.

use std::path::Path;

use kx_types::{
    EventEntry, EventId, EventPayload, EventType, EventsPage, EventsQuery, EventsStart, FilamentProfile, FileId,
    FileKind, Job, JobId, JobListState, JobOrigin, JobStatus, JobsPage, JobsQuery, NEXT_POLL_MS_ACTIVE,
    NEXT_POLL_MS_IDLE, Preferences, PrintJobEvent, PrinterErrorEvent, StoredFile, Timestamp, UpdateStatus,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::events::{Cursor, RETENTION_MAX_AGE, RETENTION_MAX_ENTRIES, SCAN_BUDGET_FACTOR};

/// A storage failure.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Maps to `400 invalid_cursor`.
    #[error("malformed event cursor")]
    InvalidCursor,
    #[error("job {0} not found")]
    JobNotFound(JobId),
    /// Another job is active (jobs.md §2 rule 2).
    #[error("another job is active: {0}")]
    ActiveJobConflict(JobId),
    /// The row changed under the caller.
    #[error("job {job} is {actual}, expected {expected}")]
    StatusConflict { job: JobId, expected: JobStatus, actual: JobStatus },
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("stored JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
}

pub type StoreResult<T> = Result<T, StoreError>;

/// Job columns that are not in the `Job` DTO.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct JobInternal {
    /// When `print/start` was published (api/events.md §6 rule 1).
    #[serde(default)]
    pub start_requested_at: Option<Timestamp>,
    /// The msgid of that `print/start`, to attribute a rejection.
    #[serde(default)]
    pub start_request_id: Option<String>,
    /// What the printer showed when the start was published.
    #[serde(default)]
    pub baseline: Option<StartBaseline>,
    /// The job reached `printing` once (jobs.md §2 rule 3).
    #[serde(default)]
    pub has_printed: bool,
    /// A print request waiting for its upload (`sending` with a confirmation).
    #[serde(default)]
    pub pending_print: Option<PendingPrint>,
    /// The paints the job prints, with materials, for `print/start`.
    #[serde(default)]
    pub paints: Vec<kx_types::Paint>,
    /// What the job was created from, to change it and slice again.
    #[serde(default)]
    pub request: Option<kx_types::JobCreate>,
}

/// The start baseline (api/events.md §6 rule 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartBaseline {
    pub phase: kx_types::PrinterPhase,
    pub filename: Option<String>,
    pub task_id: Option<String>,
}

/// Options of a print request kept while its upload runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPrint {
    pub auto_leveling: bool,
}

/// A stored file row.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRow {
    pub file: StoredFile,
    /// The name the file has (or will have) on printer storage (decision D3).
    pub printer_filename: Option<String>,
}

/// A raised error, kept while raised so repeated observations write nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RaisedError {
    event: PrinterErrorEvent,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS events (
    seq INTEGER PRIMARY KEY,
    type TEXT NOT NULL,
    occurred_at INTEGER NOT NULL,
    origin TEXT,
    job_id TEXT,
    cleared INTEGER NOT NULL DEFAULT 0,
    data TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS events_occurred_at ON events (occurred_at);
CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY,
    status TEXT NOT NULL,
    origin TEXT NOT NULL,
    active INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    ordinal INTEGER NOT NULL,
    printer_filename TEXT,
    body TEXT NOT NULL,
    internal TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS jobs_order ON jobs (created_at DESC, ordinal DESC);
CREATE TABLE IF NOT EXISTS printer_errors (
    identity TEXT PRIMARY KEY,
    point INTEGER NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS files (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    filename TEXT NOT NULL,
    uploaded_at INTEGER NOT NULL,
    printer_filename TEXT,
    body TEXT NOT NULL,
    thumbnail BLOB
);
CREATE TABLE IF NOT EXISTS preferences (id INTEGER PRIMARY KEY CHECK (id = 1), body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS filament_profiles (id TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS slot_profiles (slot_index INTEGER PRIMARY KEY, profile_id TEXT NOT NULL, family TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS update_cache (id INTEGER PRIMARY KEY CHECK (id = 1), body TEXT NOT NULL);
"#;

/// The bridge database.
pub struct Store {
    conn: Connection,
    epoch: String,
}

impl Store {
    /// Opens (or creates) the database at `path`.
    pub fn open(path: &Path) -> StoreResult<Self> {
        Self::init(Connection::open(path)?)
    }

    /// An in-memory database, for tests.
    pub fn open_in_memory() -> StoreResult<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> StoreResult<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        let epoch: Option<String> =
            conn.query_row("SELECT value FROM meta WHERE key = 'epoch'", [], |r| r.get(0)).optional()?;
        let epoch = match epoch {
            Some(epoch) => epoch,
            None => {
                let epoch = new_epoch();
                conn.execute("INSERT INTO meta (key, value) VALUES ('epoch', ?1)", [&epoch])?;
                conn.execute("INSERT OR IGNORE INTO meta (key, value) VALUES ('seq', '0')", [])?;
                epoch
            }
        };
        Ok(Self { conn, epoch })
    }

    /// The log epoch (api/events.md §1).
    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    // ----- meta flags ----------------------------------------------------

    pub fn flag(&self, key: &str) -> StoreResult<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_flag(&mut self, key: &str, value: &str) -> StoreResult<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // ----- jobs ----------------------------------------------------------

    pub fn get_job(&self, id: &JobId) -> StoreResult<Option<(Job, JobInternal)>> {
        self.conn
            .query_row("SELECT body, internal FROM jobs WHERE id = ?1", [id.as_str()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?
            .map(|(body, internal)| Ok((serde_json::from_str(&body)?, serde_json::from_str(&internal)?)))
            .transpose()
    }

    /// The single active job (jobs.md §2 rule 2), if any.
    pub fn active_job(&self) -> StoreResult<Option<(Job, JobInternal)>> {
        self.conn
            .query_row(
                "SELECT body, internal FROM jobs WHERE active = 1 ORDER BY created_at DESC, ordinal DESC LIMIT 1",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .map(|(body, internal)| Ok((serde_json::from_str(&body)?, serde_json::from_str(&internal)?)))
            .transpose()
    }

    /// Jobs in one of `statuses`, oldest first.
    pub fn jobs_with_status(&self, statuses: &[JobStatus]) -> StoreResult<Vec<(Job, JobInternal)>> {
        let mut out = Vec::new();
        let mut stmt = self.conn.prepare("SELECT body, internal FROM jobs WHERE status = ?1 ORDER BY ordinal")?;
        for status in statuses {
            let rows = stmt.query_map([status.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (body, internal) = row?;
                out.push((serde_json::from_str(&body)?, serde_json::from_str(&internal)?));
            }
        }
        Ok(out)
    }

    /// Non-terminal jobs that use `file_id` (as source or sliced G-code).
    pub fn file_in_use(&self, file_id: &FileId) -> StoreResult<bool> {
        let mut stmt = self.conn.prepare("SELECT body FROM jobs WHERE status NOT IN (?1, ?2, ?3, ?4, ?5, ?6)")?;
        let terminal: Vec<&str> = JobStatus::ALL.iter().filter(|s| s.is_terminal()).map(|s| s.as_str()).collect();
        let rows = stmt.query_map(rusqlite::params_from_iter(terminal), |r| r.get::<_, String>(0))?;
        for row in rows {
            let job: Job = serde_json::from_str(&row?)?;
            let sliced = job.slice.as_ref().map(|s| &s.gcode_file_id);
            if job.file_id.as_ref() == Some(file_id) || sliced == Some(file_id) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Inserts a new job and its first `print.job` event (`previous_status`
    /// null) in one transaction. When `check_active` and the job is active,
    /// fails with `ActiveJobConflict` if another job is active.
    pub fn insert_job(
        &mut self,
        job: &Job,
        internal: &JobInternal,
        check_active: bool,
        now: Timestamp,
    ) -> StoreResult<EventEntry> {
        let tx = self.conn.transaction()?;
        if check_active && job.is_active() {
            ensure_no_other_active(&tx, &job.id)?;
        }
        let ordinal: i64 = tx.query_row("SELECT COALESCE(MAX(ordinal), 0) + 1 FROM jobs", [], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO jobs (id, status, origin, active, created_at, ordinal, printer_filename, body, internal)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                job.id.as_str(),
                job.status.as_str(),
                job.origin.as_str(),
                job.is_active(),
                job.created_at.unix_millis(),
                ordinal,
                job.printer_filename,
                serde_json::to_string(job)?,
                serde_json::to_string(internal)?,
            ],
        )?;
        let entry = append_event(&tx, &self.epoch, EventPayload::PrintJob(job_event(job, None)), now)?;
        tx.commit()?;
        Ok(entry)
    }

    /// Writes `job` if the stored status is still `expected`. When the status
    /// changes, appends exactly one `print.job` event in the same transaction
    /// and returns it; otherwise returns `None` (progress-only updates). A job
    /// that becomes active is checked against the one-active-job rule.
    pub fn update_job(
        &mut self,
        job: &Job,
        internal: &JobInternal,
        expected: JobStatus,
        now: Timestamp,
    ) -> StoreResult<Option<EventEntry>> {
        let tx = self.conn.transaction()?;
        let actual: Option<String> =
            tx.query_row("SELECT status FROM jobs WHERE id = ?1", [job.id.as_str()], |r| r.get(0)).optional()?;
        let actual: JobStatus = actual
            .ok_or_else(|| StoreError::JobNotFound(job.id.clone()))?
            .parse()
            .map_err(|_| StoreError::JobNotFound(job.id.clone()))?;
        if actual != expected {
            return Err(StoreError::StatusConflict { job: job.id.clone(), expected, actual });
        }
        if job.is_active() {
            ensure_no_other_active(&tx, &job.id)?;
        }
        tx.execute(
            "UPDATE jobs SET status = ?2, origin = ?3, active = ?4, printer_filename = ?5, body = ?6, internal = ?7
             WHERE id = ?1",
            params![
                job.id.as_str(),
                job.status.as_str(),
                job.origin.as_str(),
                job.is_active(),
                job.printer_filename,
                serde_json::to_string(job)?,
                serde_json::to_string(internal)?,
            ],
        )?;
        let entry = if job.status == expected {
            None
        } else {
            Some(append_event(&tx, &self.epoch, EventPayload::PrintJob(job_event(job, Some(expected))), now)?)
        };
        tx.commit()?;
        Ok(entry)
    }

    /// `listJobs`: newest first, with an offset page token.
    pub fn list_jobs(&self, query: &JobsQuery) -> StoreResult<JobsPage> {
        let limit = query.limit.unwrap_or(50).clamp(1, 200) as usize;
        let offset = query.page_token.as_deref().map(decode_offset).transpose()?.unwrap_or(0);
        let mut stmt = self.conn.prepare("SELECT body FROM jobs ORDER BY created_at DESC, ordinal DESC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut matched = Vec::new();
        let mut skipped = 0usize;
        let mut more = false;
        for row in rows {
            let job: Job = serde_json::from_str(&row?)?;
            let state_ok = match query.state.unwrap_or(JobListState::All) {
                JobListState::All => true,
                JobListState::Active => !job.status.is_terminal(),
                JobListState::Ended => job.status.is_terminal(),
            };
            if !state_ok
                || query.status.is_some_and(|s| s != job.status)
                || query.origin.is_some_and(|o| o != job.origin)
            {
                continue;
            }
            if skipped < offset {
                skipped += 1;
                continue;
            }
            if matched.len() == limit {
                more = true;
                break;
            }
            matched.push(job);
        }
        let next_page_token = more.then(|| encode_offset(offset + limit));
        Ok(JobsPage { jobs: matched, next_page_token })
    }

    // ----- printer errors -------------------------------------------------

    /// The raised (or, for point events, already written) error with this identity.
    pub fn error(&self, identity: &str) -> StoreResult<Option<PrinterErrorEvent>> {
        self.conn
            .query_row("SELECT body FROM printer_errors WHERE identity = ?1", [identity], |r| r.get::<_, String>(0))
            .optional()?
            .map(|body| Ok(serde_json::from_str::<RaisedError>(&body)?.event))
            .transpose()
    }

    /// Records a raised error and appends its event in one transaction.
    /// Point events stay recorded so a duplicate delivery writes nothing.
    pub fn raise_error(
        &mut self,
        identity: &str,
        point: bool,
        event: &PrinterErrorEvent,
        now: Timestamp,
    ) -> StoreResult<EventEntry> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO printer_errors (identity, point, body) VALUES (?1, ?2, ?3)",
            params![identity, point, serde_json::to_string(&RaisedError { event: event.clone() })?],
        )?;
        let entry = append_event(&tx, &self.epoch, EventPayload::PrinterError(event.clone()), now)?;
        tx.commit()?;
        Ok(entry)
    }

    /// Removes a raised error and appends its `cleared` event in one transaction.
    pub fn clear_error(
        &mut self,
        identity: &str,
        cleared: &PrinterErrorEvent,
        now: Timestamp,
    ) -> StoreResult<EventEntry> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM printer_errors WHERE identity = ?1", [identity])?;
        let entry = append_event(&tx, &self.epoch, EventPayload::PrinterError(cleared.clone()), now)?;
        tx.commit()?;
        Ok(entry)
    }

    /// Raised (non-point) errors whose identity starts with `prefix`.
    pub fn raised_errors(&self, prefix: &str) -> StoreResult<Vec<(String, PrinterErrorEvent)>> {
        let mut stmt = self.conn.prepare(
            "SELECT identity, body FROM printer_errors WHERE point = 0 AND identity LIKE ?1 || '%' ESCAPE '\\'",
        )?;
        let pattern = prefix.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let rows = stmt.query_map([pattern], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (identity, body) = row?;
            out.push((identity, serde_json::from_str::<RaisedError>(&body)?.event));
        }
        Ok(out)
    }

    // ----- event log ------------------------------------------------------

    /// The highest committed seq (0 when nothing was ever written).
    pub fn head_seq(&self) -> StoreResult<u64> {
        let seq: String = self.conn.query_row("SELECT value FROM meta WHERE key = 'seq'", [], |r| r.get(0))?;
        Ok(seq.parse().unwrap_or(0))
    }

    fn oldest_seq(&self) -> StoreResult<Option<u64>> {
        let seq: Option<i64> = self.conn.query_row("SELECT MIN(seq) FROM events", [], |r| r.get(0))?;
        Ok(seq.map(|s| s as u64))
    }

    /// Number of retained entries (for tests and diagnostics).
    pub fn event_count(&self) -> StoreResult<u64> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
        Ok(n as u64)
    }

    /// One page per api/events.md §3.
    pub fn events_page(&self, query: &EventsQuery, now: Timestamp, active_job: bool) -> StoreResult<EventsPage> {
        let next_poll_ms = if active_job { NEXT_POLL_MS_ACTIVE } else { NEXT_POLL_MS_IDLE };
        let head = self.head_seq()?;
        let limit = query.limit.clamp(1, EventsQuery::MAX_LIMIT) as usize;
        let mut truncated = false;

        // Rule 2: no cursor and start=now -> the head cursor and nothing else.
        let mut scan_from = match &query.after {
            None => match query.start {
                EventsStart::Now => {
                    return Ok(EventsPage {
                        events: Vec::new(),
                        cursor: Cursor { epoch: self.epoch.clone(), seq: head }.encode(),
                        has_more: false,
                        truncated: false,
                        next_poll_ms,
                    });
                }
                EventsStart::Oldest => self.oldest_seq()?.unwrap_or(head + 1),
            },
            Some(raw) => {
                let cursor = Cursor::decode(raw).ok_or(StoreError::InvalidCursor)?;
                if cursor.epoch != self.epoch {
                    // Rule 6: another epoch resumes from the oldest entry of this one.
                    truncated = true;
                    self.oldest_seq()?.unwrap_or(head + 1)
                } else if cursor.seq > head {
                    // A cursor from the future of this epoch cannot be produced by
                    // this server; resume from the head without inventing entries.
                    head + 1
                } else {
                    match self.oldest_seq()? {
                        // Rule 6: the entry right after the cursor was pruned.
                        Some(oldest) if oldest > cursor.seq + 1 => {
                            truncated = true;
                            oldest
                        }
                        None if head > cursor.seq => {
                            truncated = true;
                            head + 1
                        }
                        _ => cursor.seq + 1,
                    }
                }
            }
        };

        // Rule 6: max_age_ms moves the start past the cursor.
        if let Some(max_age_ms) = query.max_age_ms {
            let min_time = now.unix_millis().saturating_sub(i64::try_from(max_age_ms).unwrap_or(i64::MAX));
            let first_young: Option<i64> = self.conn.query_row(
                "SELECT MIN(seq) FROM events WHERE seq >= ?1 AND occurred_at >= ?2",
                params![scan_from as i64, min_time],
                |r| r.get(0),
            )?;
            let first_young = first_young.map_or(head + 1, |s| s as u64);
            let skipped_any: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM events WHERE seq >= ?1 AND seq < ?2)",
                params![scan_from as i64, first_young as i64],
                |r| r.get(0),
            )?;
            if skipped_any {
                if query.after.is_some() {
                    truncated = true;
                }
                scan_from = first_young;
            }
        }

        // Rules 3-4: scan at most 10 x limit entries, stop at limit matches.
        let budget = limit * SCAN_BUDGET_FACTOR;
        let mut stmt = self.conn.prepare(
            "SELECT seq, type, occurred_at, origin, job_id, cleared, data FROM events
             WHERE seq >= ?1 ORDER BY seq LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![scan_from as i64, budget as i64], |r| {
            Ok(EventRow {
                seq: r.get::<_, i64>(0)? as u64,
                event_type: r.get(1)?,
                occurred_at: r.get(2)?,
                origin: r.get(3)?,
                job_id: r.get(4)?,
                cleared: r.get(5)?,
                data: r.get(6)?,
            })
        })?;
        let mut events = Vec::new();
        let mut last_scanned = scan_from.saturating_sub(1);
        let mut scanned = 0usize;
        for row in rows {
            let row = row?;
            last_scanned = row.seq;
            scanned += 1;
            if row.matches(query) {
                events.push(row.into_entry(&self.epoch)?);
                if events.len() == limit {
                    break;
                }
            }
        }
        let capped = events.len() == limit || scanned == budget;
        let has_more = capped && {
            let exists: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM events WHERE seq > ?1)",
                [last_scanned as i64],
                |r| r.get(0),
            )?;
            exists
        };
        Ok(EventsPage {
            events,
            cursor: Cursor { epoch: self.epoch.clone(), seq: last_scanned }.encode(),
            has_more,
            truncated,
            next_poll_ms,
        })
    }

    /// Appends an entry outside any other write (tests and imports).
    #[cfg(test)]
    pub fn append_for_test(&mut self, payload: EventPayload, now: Timestamp) -> StoreResult<EventEntry> {
        let tx = self.conn.transaction()?;
        let entry = append_event(&tx, &self.epoch, payload, now)?;
        tx.commit()?;
        Ok(entry)
    }

    // ----- files ----------------------------------------------------------

    pub fn get_file(&self, id: &FileId) -> StoreResult<Option<FileRow>> {
        self.conn
            .query_row("SELECT body, printer_filename FROM files WHERE id = ?1", [id.as_str()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .optional()?
            .map(|(body, printer_filename)| Ok(FileRow { file: serde_json::from_str(&body)?, printer_filename }))
            .transpose()
    }

    /// The file known under `printer_filename` on printer storage.
    pub fn file_by_printer_filename(&self, printer_filename: &str) -> StoreResult<Option<FileId>> {
        let id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM files WHERE printer_filename = ?1 ORDER BY uploaded_at DESC LIMIT 1",
                [printer_filename],
                |r| r.get(0),
            )
            .optional()?;
        Ok(id.and_then(|id| FileId::new(id).ok()))
    }

    /// Inserts or replaces a file row.
    pub fn put_file(&mut self, row: &FileRow, thumbnail: Option<&[u8]>) -> StoreResult<()> {
        self.conn.execute(
            "INSERT INTO files (id, kind, filename, uploaded_at, printer_filename, body, thumbnail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET filename = excluded.filename, body = excluded.body,
                 printer_filename = COALESCE(excluded.printer_filename, files.printer_filename),
                 thumbnail = COALESCE(excluded.thumbnail, files.thumbnail)",
            params![
                row.file.id.as_str(),
                row.file.kind.as_str(),
                row.file.filename,
                row.file.uploaded_at.unix_millis(),
                row.printer_filename,
                serde_json::to_string(&row.file)?,
                thumbnail,
            ],
        )?;
        Ok(())
    }

    pub fn set_file_printer_filename(&mut self, id: &FileId, printer_filename: &str) -> StoreResult<()> {
        self.conn
            .execute("UPDATE files SET printer_filename = ?2 WHERE id = ?1", params![id.as_str(), printer_filename])?;
        Ok(())
    }

    pub fn file_thumbnail(&self, id: &FileId) -> StoreResult<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT thumbnail FROM files WHERE id = ?1", [id.as_str()], |r| r.get::<_, Option<Vec<u8>>>(0))
            .optional()?
            .flatten())
    }

    pub fn delete_file(&mut self, id: &FileId) -> StoreResult<bool> {
        Ok(self.conn.execute("DELETE FROM files WHERE id = ?1", [id.as_str()])? > 0)
    }

    /// `listFiles`: newest first, with an offset page token.
    pub fn list_files(
        &self,
        kind: Option<FileKind>,
        q: Option<&str>,
        limit: Option<u32>,
        page_token: Option<&str>,
    ) -> StoreResult<(Vec<StoredFile>, Option<String>)> {
        let limit = limit.unwrap_or(50).clamp(1, 200) as usize;
        let offset = page_token.map(decode_offset).transpose()?.unwrap_or(0);
        let needle = q.map(str::to_lowercase);
        let mut stmt = self.conn.prepare("SELECT body FROM files ORDER BY uploaded_at DESC, id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        let mut skipped = 0usize;
        let mut more = false;
        for row in rows {
            let file: StoredFile = serde_json::from_str(&row?)?;
            if kind.is_some_and(|k| k != file.kind)
                || needle.as_deref().is_some_and(|n| !file.filename.to_lowercase().contains(n))
            {
                continue;
            }
            if skipped < offset {
                skipped += 1;
                continue;
            }
            if out.len() == limit {
                more = true;
                break;
            }
            out.push(file);
        }
        Ok((out, more.then(|| encode_offset(offset + limit))))
    }

    // ----- preferences, profiles, update cache ---------------------------

    pub fn preferences(&self) -> StoreResult<Preferences> {
        let body: Option<String> =
            self.conn.query_row("SELECT body FROM preferences WHERE id = 1", [], |r| r.get(0)).optional()?;
        Ok(body.map(|b| serde_json::from_str(&b)).transpose()?.unwrap_or_default())
    }

    pub fn set_preferences(&mut self, preferences: &Preferences) -> StoreResult<()> {
        self.conn.execute(
            "INSERT INTO preferences (id, body) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET body = excluded.body",
            [serde_json::to_string(preferences)?],
        )?;
        Ok(())
    }

    pub fn user_profiles(&self) -> StoreResult<Vec<FilamentProfile>> {
        let mut stmt = self.conn.prepare("SELECT body FROM filament_profiles ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }

    pub fn put_user_profile(&mut self, profile: &FilamentProfile) -> StoreResult<()> {
        self.conn.execute(
            "INSERT INTO filament_profiles (id, body) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET body = excluded.body",
            params![profile.id, serde_json::to_string(profile)?],
        )?;
        Ok(())
    }

    pub fn delete_user_profile(&mut self, id: &str) -> StoreResult<bool> {
        self.conn.execute("DELETE FROM slot_profiles WHERE profile_id = ?1", [id])?;
        Ok(self.conn.execute("DELETE FROM filament_profiles WHERE id = ?1", [id])? > 0)
    }

    /// Slot -> (profile id, material family it was set for).
    pub fn slot_profiles(&self) -> StoreResult<Vec<(u8, String, String)>> {
        let mut stmt = self.conn.prepare("SELECT slot_index, profile_id, family FROM slot_profiles")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)? as u8, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_slot_profile(&mut self, slot: u8, profile: Option<(&str, &str)>) -> StoreResult<()> {
        match profile {
            Some((id, family)) => self.conn.execute(
                "INSERT INTO slot_profiles (slot_index, profile_id, family) VALUES (?1, ?2, ?3)
                 ON CONFLICT(slot_index) DO UPDATE SET profile_id = excluded.profile_id, family = excluded.family",
                params![i64::from(slot), id, family],
            )?,
            None => self.conn.execute("DELETE FROM slot_profiles WHERE slot_index = ?1", [i64::from(slot)])?,
        };
        Ok(())
    }

    pub fn update_cache(&self) -> StoreResult<Option<UpdateStatus>> {
        let body: Option<String> =
            self.conn.query_row("SELECT body FROM update_cache WHERE id = 1", [], |r| r.get(0)).optional()?;
        Ok(body.map(|b| serde_json::from_str(&b)).transpose()?)
    }

    pub fn set_update_cache(&mut self, status: &UpdateStatus) -> StoreResult<()> {
        self.conn.execute(
            "INSERT INTO update_cache (id, body) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET body = excluded.body",
            [serde_json::to_string(status)?],
        )?;
        Ok(())
    }

    /// Inserts a terminal job without an event (history import, scope item 43a).
    pub fn import_job(&mut self, job: &Job) -> StoreResult<bool> {
        let ordinal: i64 = self.conn.query_row("SELECT COALESCE(MAX(ordinal), 0) + 1 FROM jobs", [], |r| r.get(0))?;
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO jobs (id, status, origin, active, created_at, ordinal, printer_filename, body, internal)
             VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, '{}')",
            params![
                job.id.as_str(),
                job.status.as_str(),
                job.origin.as_str(),
                job.created_at.unix_millis(),
                ordinal,
                job.printer_filename,
                serde_json::to_string(job)?,
            ],
        )?;
        Ok(n > 0)
    }

    /// Runs `f` inside one transaction (history import).
    pub fn with_transaction<T>(&mut self, f: impl FnOnce(&mut Self) -> StoreResult<T>) -> StoreResult<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(self) {
            Ok(value) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(value)
            }
            Err(error) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }
}

struct EventRow {
    seq: u64,
    event_type: String,
    occurred_at: i64,
    origin: Option<String>,
    job_id: Option<String>,
    cleared: bool,
    data: String,
}

impl EventRow {
    fn matches(&self, query: &EventsQuery) -> bool {
        let Ok(event_type) = self.event_type.parse::<EventType>() else { return false };
        if !query.types.is_empty() && !query.types.contains(&event_type) {
            return false;
        }
        if let Some(job_id) = &query.job_id
            && self.job_id.as_deref() != Some(job_id.as_str())
        {
            return false;
        }
        match event_type {
            EventType::PrintJob => {
                let origin = self.origin.as_deref().and_then(|o| o.parse::<JobOrigin>().ok());
                origin.is_some_and(|o| query.origin.matches(o))
            }
            EventType::PrinterError => query.include_cleared || !self.cleared,
        }
    }

    fn into_entry(self, epoch: &str) -> StoreResult<EventEntry> {
        let data: serde_json::Value = serde_json::from_str(&self.data)?;
        let payload = match self.event_type.parse::<EventType>() {
            Ok(EventType::PrintJob) => EventPayload::PrintJob(serde_json::from_value(data)?),
            _ => EventPayload::PrinterError(serde_json::from_value(data)?),
        };
        Ok(EventEntry {
            event_id: event_id(epoch, self.seq),
            occurred_at: Timestamp::from_unix_millis(self.occurred_at)
                .unwrap_or_else(|| Timestamp::from_unix_millis(0).expect("the unix epoch is a valid timestamp")),
            payload,
        })
    }
}

/// `<epoch>:<seq>` with the seq zero-padded to 12 digits (api/events.md §1).
pub fn event_id(epoch: &str, seq: u64) -> EventId {
    EventId(format!("{epoch}:{seq:012}"))
}

/// The `print.job` payload for `job`'s current row.
pub fn job_event(job: &Job, previous_status: Option<JobStatus>) -> PrintJobEvent {
    PrintJobEvent {
        job_id: job.id.clone(),
        origin: job.origin,
        status: job.status,
        previous_status,
        name: job.name.clone(),
        file_id: job.file_id.clone(),
        printer_filename: job.printer_filename.clone(),
        process_preset: job.process_preset.clone(),
        progress: job.progress.as_ref().map(|p| p.fraction),
        estimated_remaining_s: job
            .progress
            .as_ref()
            .and_then(|p| p.remaining_s)
            .or_else(|| job.slice.as_ref().and_then(|s| s.estimated_duration_s)),
        started_at: job.started_at,
        ended_at: job.ended_at,
        error: job.error.clone(),
    }
}

fn ensure_no_other_active(tx: &Transaction<'_>, id: &JobId) -> StoreResult<()> {
    let other: Option<String> = tx
        .query_row("SELECT id FROM jobs WHERE active = 1 AND id != ?1 LIMIT 1", [id.as_str()], |r| r.get(0))
        .optional()?;
    match other.and_then(|o| JobId::new(o).ok()) {
        Some(other) => Err(StoreError::ActiveJobConflict(other)),
        None => Ok(()),
    }
}

/// Appends one entry: bumps the counter row, inserts, prunes (rules 8-9).
fn append_event(tx: &Transaction<'_>, epoch: &str, payload: EventPayload, now: Timestamp) -> StoreResult<EventEntry> {
    let seq: i64 = tx.query_row(
        "UPDATE meta SET value = CAST(value AS INTEGER) + 1 WHERE key = 'seq' RETURNING CAST(value AS INTEGER)",
        [],
        |r| r.get(0),
    )?;
    let (origin, job_id, cleared) = match &payload {
        EventPayload::PrintJob(e) => (Some(e.origin.as_str()), Some(e.job_id.to_string()), false),
        EventPayload::PrinterError(e) => {
            (None, e.job_id.as_ref().map(ToString::to_string), e.state == kx_types::ErrorState::Cleared)
        }
    };
    let data = match &payload {
        EventPayload::PrintJob(e) => serde_json::to_string(e)?,
        EventPayload::PrinterError(e) => serde_json::to_string(e)?,
    };
    tx.execute(
        "INSERT INTO events (seq, type, occurred_at, origin, job_id, cleared, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![seq, payload.event_type().as_str(), now.unix_millis(), origin, job_id, cleared, data],
    )?;
    let max_age_ms = i64::try_from(RETENTION_MAX_AGE.as_millis()).unwrap_or(i64::MAX);
    tx.execute(
        "DELETE FROM events WHERE seq <= ?1 OR occurred_at < ?2",
        params![seq - RETENTION_MAX_ENTRIES as i64, now.unix_millis().saturating_sub(max_age_ms)],
    )?;
    Ok(EventEntry { event_id: event_id(epoch, seq as u64), occurred_at: now, payload })
}

fn new_epoch() -> String {
    use rand::RngExt;
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut rng = rand::rng();
    (0..6).map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char).collect()
}

fn encode_offset(offset: usize) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("o:{offset}"))
}

fn decode_offset(token: &str) -> StoreResult<usize> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(token)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.strip_prefix("o:").and_then(|n| n.parse().ok()))
        .ok_or(StoreError::InvalidCursor)
}
