//! Shared enums and value objects from `api/schemas/common.json`.

use serde::{Deserialize, Serialize};

string_enum! {
    /// `common.json#/$defs/JobOrigin`: who ordered the print. Derived from
    /// the calling surface, never from a request body (docs/rewrite/jobs.md §3a).
    pub enum JobOrigin {
        Mcp = "mcp",
        Ui = "ui",
        Orca = "orca",
        Printer = "printer",
    }
}

string_enum! {
    /// `common.json#/$defs/JobStatus`. Transitions: docs/rewrite/jobs.md §2.
    pub enum JobStatus {
        Slicing = "slicing",
        SliceFailed = "slice_failed",
        Ready = "ready",
        Sending = "sending",
        Sent = "sent",
        Starting = "starting",
        Preparing = "preparing",
        Printing = "printing",
        Paused = "paused",
        Completed = "completed",
        Cancelled = "cancelled",
        Failed = "failed",
        Lost = "lost",
        Discarded = "discarded",
    }
}

impl JobStatus {
    /// `common.json#/$defs/TerminalJobStatus`.
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::SliceFailed | Self::Completed | Self::Cancelled | Self::Failed | Self::Lost | Self::Discarded
        )
    }

    /// The printer owns the job's progress: `starting`, `preparing`,
    /// `printing` or `paused`. A job in `sending` is also active when it
    /// carries a confirmation (jobs.md §2 rule 2); see [`crate::Job::is_active`].
    pub const fn is_on_printer(self) -> bool {
        matches!(self, Self::Starting | Self::Preparing | Self::Printing | Self::Paused)
    }
}

string_enum! {
    /// `common.json#/$defs/PrinterPhase`: stable projection of the raw MQTT
    /// state. Mapping table: docs/rewrite/protocol.md §7.
    pub enum PrinterPhase {
        Idle = "idle",
        Busy = "busy",
        Preparing = "preparing",
        Printing = "printing",
        Pausing = "pausing",
        Paused = "paused",
        Resuming = "resuming",
        Stopping = "stopping",
        Finished = "finished",
        Cancelled = "cancelled",
        Failed = "failed",
        Unknown = "unknown",
    }
}

impl PrinterPhase {
    /// Phases from which a print may start (openapi `printJob` rule 4). A
    /// terminal phase may be the previous print's lingering report.
    pub const fn accepts_print_start(self) -> bool {
        matches!(self, Self::Idle | Self::Finished | Self::Cancelled | Self::Failed)
    }
}

string_enum! {
    /// `common.json#/$defs/LinkStatus`: state of the single MQTT connection
    /// supervisor (protocol.md §5).
    pub enum LinkStatus {
        Online = "online",
        Connecting = "connecting",
        Offline = "offline",
    }
}

string_enum! {
    /// `common.json#/$defs/LinkReason`: why the link is not online. The
    /// schema's `null` (online) is `Option::None`.
    pub enum LinkReason {
        CredentialsRejected = "credentials_rejected",
        Unreachable = "unreachable",
        SessionDropped = "session_dropped",
        TlsFailed = "tls_failed",
    }
}

string_enum! {
    /// `common.json#/$defs/PrinterErrorKind`. Sources per kind: api/events.md §5.
    pub enum PrinterErrorKind {
        PrintPausedByPrinter = "print_paused_by_printer",
        PrintFailed = "print_failed",
        PrintStartUnconfirmed = "print_start_unconfirmed",
        CommandRejected = "command_rejected",
        UploadFailed = "upload_failed",
        ConnectionLost = "connection_lost",
        CredentialsRejected = "credentials_rejected",
    }
}

string_enum! {
    /// `common.json#/$defs/ErrorState`.
    pub enum ErrorState {
        Raised = "raised",
        Cleared = "cleared",
    }
}

/// `common.json#/$defs/JobError` (non-null branch). The schema's `null` is
/// `Option::None` on the owning field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobError {
    /// Stable bridge error code; see [`job_error_code`].
    pub code: String,
    pub message: String,
    /// Anycubic error code from the printer, when one was reported.
    #[serde(default)]
    pub printer_code: Option<i64>,
    /// See [`anycubic_help_url`].
    #[serde(default)]
    pub help_url: Option<String>,
}

/// The stable `JobError.code` values the contract names (common.json, jobs.md
/// §5-§7). One place for the spelling.
pub mod job_error_code {
    pub const SLICER_FAILED: &str = "slicer_failed";
    pub const SLICER_TIMEOUT: &str = "slicer_timeout";
    pub const MODEL_INVALID: &str = "model_invalid";
    pub const PRINT_START_UNCONFIRMED: &str = "print_start_unconfirmed";
    pub const PRINTER_FAILED: &str = "printer_failed";
    pub const PRINTER_REJECTED: &str = "printer_rejected";
    pub const PRINTER_PAUSED: &str = "printer_paused";
    pub const UPLOAD_FAILED: &str = "upload_failed";
    pub const UPLOAD_INTERRUPTED: &str = "upload_interrupted";
    pub const LOST_TRACK: &str = "lost_track";
}

/// `https://wiki.anycubic.com/en/error-codes/<code>-code` for a non-zero
/// printer code, else `None` (common.json `JobError.help_url`; the 1.0.0-rc2 UI
/// builds the same link, `web/themes/default/app.js:1580-1583`).
pub fn anycubic_help_url(printer_code: i64) -> Option<String> {
    (printer_code != 0).then(|| format!("https://wiki.anycubic.com/en/error-codes/{printer_code}-code"))
}
