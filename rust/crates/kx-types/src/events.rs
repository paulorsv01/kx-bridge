//! Event log entries and pages (`GET /api/v2/events`, `api/events.md`,
//! `api/schemas/{event,events-page,print-job-event,printer-error-event}.json`).

use serde::{Deserialize, Serialize};

use crate::{ErrorId, ErrorState, EventId, FileId, JobError, JobId, JobOrigin, JobStatus, PrinterErrorKind, Timestamp};

/// `next_poll_ms` while a job is active (api/events.md §3).
pub const NEXT_POLL_MS_ACTIVE: u64 = 5_000;
/// `next_poll_ms` otherwise.
pub const NEXT_POLL_MS_IDLE: u64 = 30_000;

string_enum! {
    /// `event.json` `type`. There are no other types.
    pub enum EventType {
        PrintJob = "print.job",
        PrinterError = "printer.error",
    }
}

/// `event.json`: one entry of the append-only log. Maps 1:1 to an MCP
/// `EventOccurrence` (SEP-3415).
///
/// On the wire the payload sits in `data` and its type in `type`; here they
/// are one enum, so an entry can never carry a payload of the wrong type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawEventEntry", into = "RawEventEntry")]
pub struct EventEntry {
    pub event_id: EventId,
    /// When the bridge observed the transition (not the MQTT timestamp).
    pub occurred_at: Timestamp,
    pub payload: EventPayload,
}

/// The typed `data` of an [`EventEntry`].
#[derive(Debug, Clone, PartialEq)]
pub enum EventPayload {
    PrintJob(PrintJobEvent),
    PrinterError(PrinterErrorEvent),
}

impl EventPayload {
    pub fn event_type(&self) -> EventType {
        match self {
            Self::PrintJob(_) => EventType::PrintJob,
            Self::PrinterError(_) => EventType::PrinterError,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEventEntry {
    event_id: EventId,
    #[serde(rename = "type")]
    event_type: EventType,
    occurred_at: Timestamp,
    data: serde_json::Value,
}

impl TryFrom<RawEventEntry> for EventEntry {
    type Error = serde_json::Error;

    fn try_from(raw: RawEventEntry) -> Result<Self, Self::Error> {
        let payload = match raw.event_type {
            EventType::PrintJob => EventPayload::PrintJob(serde_json::from_value(raw.data)?),
            EventType::PrinterError => EventPayload::PrinterError(serde_json::from_value(raw.data)?),
        };
        Ok(Self { event_id: raw.event_id, occurred_at: raw.occurred_at, payload })
    }
}

impl From<EventEntry> for RawEventEntry {
    fn from(entry: EventEntry) -> Self {
        let event_type = entry.payload.event_type();
        let data = match entry.payload {
            EventPayload::PrintJob(data) => serde_json::to_value(data),
            EventPayload::PrinterError(data) => serde_json::to_value(data),
        }
        .expect("event payloads serialize to JSON objects");
        Self { event_id: entry.event_id, event_type, occurred_at: entry.occurred_at, data }
    }
}

/// `print-job-event.json`: one job status transition. Never a progress tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrintJobEvent {
    pub job_id: JobId,
    /// The job's origin at the time of the transition.
    pub origin: JobOrigin,
    pub status: JobStatus,
    /// `None` on the job's first event.
    pub previous_status: Option<JobStatus>,
    pub name: String,
    pub file_id: Option<FileId>,
    pub printer_filename: Option<String>,
    pub process_preset: Option<String>,
    /// 0..1 at the time of the transition; `None` before printing starts.
    pub progress: Option<f64>,
    pub estimated_remaining_s: Option<u64>,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub error: Option<JobError>,
}

/// `printer-error-event.json`. One error has one `error_id`, one `raised`
/// event and at most one `cleared` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrinterErrorEvent {
    pub error_id: ErrorId,
    pub kind: PrinterErrorKind,
    pub state: ErrorState,
    /// For `print_paused_by_printer`, the printer's msg verbatim (untrusted).
    pub message: String,
    pub printer_code: Option<i64>,
    pub help_url: Option<String>,
    pub job_id: Option<JobId>,
    pub job_origin: Option<JobOrigin>,
    pub raised_at: Timestamp,
    /// Set only on the cleared event.
    pub cleared_at: Option<Timestamp>,
    /// Kind-specific extras; see [`error_detail`]. Consumers ignore unknown keys.
    pub detail: serde_json::Map<String, serde_json::Value>,
}

/// Known keys of `PrinterErrorEvent.detail` (printer-error-event.json).
pub mod error_detail {
    /// `connection_lost`: `unreachable`, `session_dropped` or `tls_failed`.
    pub const REASON: &str = "reason";
    /// `command_rejected`: MQTT `type/action`, for example `multiColorBox/setInfo`.
    pub const COMMAND: &str = "command";
    /// `command_rejected`: msgid of the rejected request.
    pub const REQUEST_ID: &str = "request_id";
    /// `command_rejected`: slot of a refused `setInfo`.
    pub const SLOT_INDEX: &str = "slot_index";
    /// `print_failed`: the raw printer state.
    pub const RAW_STATE: &str = "raw_state";
}

/// `events-page.json`: one page of the log, mirroring a SEP-3415 poll result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsPage {
    /// Matching entries, oldest first.
    pub events: Vec<EventEntry>,
    /// Opaque; always advanced past every scanned entry.
    pub cursor: String,
    pub has_more: bool,
    pub truncated: bool,
    /// See [`NEXT_POLL_MS_ACTIVE`] and [`NEXT_POLL_MS_IDLE`].
    pub next_poll_ms: u64,
}

string_enum! {
    /// `listEvents` `start`, used only without `after`.
    pub enum EventsStart {
        /// No events, only the head cursor (SEP-3415 `cursor: null`).
        Now = "now",
        /// From the oldest retained entry (UI backfill).
        Oldest = "oldest",
    }
}

string_enum! {
    /// `listEvents` `origin`. Filters `print.job` entries only.
    pub enum OriginFilter {
        Mcp = "mcp",
        Ui = "ui",
        Orca = "orca",
        Printer = "printer",
        Any = "any",
    }
}

impl OriginFilter {
    pub fn matches(self, origin: JobOrigin) -> bool {
        match self {
            Self::Any => true,
            Self::Mcp => origin == JobOrigin::Mcp,
            Self::Ui => origin == JobOrigin::Ui,
            Self::Orca => origin == JobOrigin::Orca,
            Self::Printer => origin == JobOrigin::Printer,
        }
    }
}

/// Parameters of `GET /api/v2/events` (`listEvents`), already parsed. `type`
/// is a repeated query key, so the HTTP layer parses the query string itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventsQuery {
    pub after: Option<String>,
    pub start: EventsStart,
    /// 1..1000, default 100.
    pub limit: u32,
    /// Empty means all types.
    pub types: Vec<EventType>,
    pub origin: OriginFilter,
    pub job_id: Option<JobId>,
    pub include_cleared: bool,
    pub max_age_ms: Option<u64>,
}

impl EventsQuery {
    pub const DEFAULT_LIMIT: u32 = 100;
    pub const MAX_LIMIT: u32 = 1000;
}

impl Default for EventsQuery {
    fn default() -> Self {
        Self {
            after: None,
            start: EventsStart::Now,
            limit: Self::DEFAULT_LIMIT,
            types: Vec::new(),
            origin: OriginFilter::Any,
            job_id: None,
            include_cleared: true,
            max_age_ms: None,
        }
    }
}
