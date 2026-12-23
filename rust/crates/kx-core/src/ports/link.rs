//! [`PrinterLink`]: everything kx-core needs from the printer. kx-proto
//! implements it over MQTT 3.1.1 + mutual TLS and HTTP port 18910.
//!
//! The split of responsibilities:
//! - **kx-proto** owns the wire: TLS, the connection supervisor and its
//!   backoff, topics and envelopes, msgid correlation and rejection
//!   attribution (protocol.md §8.6), the poll loop, JSON decoding into the
//!   typed reports below, the `print/start` JSON layout, HTTP uploads and the
//!   paged storage listing.
//! - **kx-core** owns the meaning: raw state -> `PrinterPhase`, units (minutes
//!   -> seconds, percent -> fraction), the job state machine, events, slot
//!   mapping and which command to send.
//!
//! Report structs therefore carry raw values (raw state strings, minutes,
//! percents) and every field is optional: the printer omits fields freely.

use std::path::PathBuf;
use std::time::Duration;

use kx_types::{ColorHex, Link, SpeedMode, Timestamp};
use tokio::sync::{broadcast, watch};

use super::BoxFuture;

/// The printer boundary. One instance per bridge; cheap to share (`Arc`).
///
/// Contract references: docs/rewrite/protocol.md §4-§8, scope items 1-11.
pub trait PrinterLink: Send + Sync + 'static {
    /// The supervisor's link state (protocol.md §5). The receiver wakes on
    /// every transition. kx-core derives `PrinterState.link` and the
    /// debounced `connection_lost` error from it.
    fn link(&self) -> watch::Receiver<Link>;

    /// Every inbound message, decoded, in arrival order. Each MQTT message is
    /// delivered once, also when it answers a poll (api/events.md §4: upstream
    /// applies polled replies twice).
    ///
    /// The channel holds at least 256 messages. On `RecvError::Lagged` the
    /// consumer logs and continues; the next poll tick restores the state.
    fn reports(&self) -> broadcast::Receiver<Inbound>;

    /// Publishes `command` on its topic (protocol.md §8.3).
    ///
    /// - Offline: fails at once with [`LinkError::Offline`] and never waits
    ///   for the backoff (scope item 11).
    /// - Commands without a reply to wait for return
    ///   [`CommandOutcome::Published`] right after the publish.
    /// - Commands with a timeout in §8.3 wait for it. A success reply with the
    ///   same msgid gives [`CommandOutcome::Confirmed`]; no attributable reply
    ///   gives [`CommandOutcome::Unconfirmed`], which is not an error (replies
    ///   are informative, §8.6). An attributable failure gives
    ///   [`LinkError::Rejected`].
    ///
    /// Every attributable rejection, including one that arrives after this
    /// future returned (for example `multiColorBox/report state=failed` within
    /// 10 s of a `setInfo`), is also delivered on [`PrinterLink::reports`] as
    /// [`Report::Rejection`]. That stream is the only source of
    /// `printer.error command_rejected`.
    fn send(&self, command: Command) -> BoxFuture<'_, Result<CommandOutcome, LinkError>>;

    /// Lists printer storage with `file/listLocal`, paging until a short page
    /// (scope item 28). Concurrent callers each get their answer (item 6).
    /// Times out after 8 s per page with [`LinkError::Timeout`].
    fn list_storage(&self) -> BoxFuture<'_, Result<Vec<StorageEntry>, LinkError>>;

    /// Deletes one file with `file/deleteBatch` and waits for the
    /// `file/report` (8 s).
    fn delete_from_storage(&self, printer_filename: String) -> BoxFuture<'_, Result<(), LinkError>>;

    /// Uploads a G-code to printer storage over HTTP 18910 (protocol.md §8.5,
    /// scope item 27): streamed from disk, never buffered, read timeout 180 s.
    /// The upload URL comes from the latest `info/report`.
    fn upload(&self, request: UploadRequest) -> BoxFuture<'_, Result<(), UploadError>>;

    /// Turns the `print/query` poll on while a job is active, including while
    /// paused (protocol.md §8.1). `info/query` and `multiColorBox/getInfo`
    /// are always polled while online.
    fn set_print_polling(&self, active: bool);
}

/// The msgid (uuid4) of a request the bridge sent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RequestId(pub String);

/// A command kx-core asks the printer to run. kx-proto picks the topic and
/// the JSON form from protocol.md §8.3; the wire form is never decided here.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// `light/control` type 3.
    LightControl { on: bool, brightness_percent: u8 },
    /// `fan/setSpeed`.
    SetFanSpeed { percent: u8 },
    /// `tempature/set` on the web topic, while idle. Type 0/1/2 follows from
    /// which targets are set (at least one).
    SetTemperatureIdle { nozzle_target: Option<u16>, bed_target: Option<u16> },
    /// `print/update` on the web topic, one setting per message, while printing.
    UpdatePrintSetting(PrintSetting),
    /// `multiColorBox/setInfo` on the web topic. Printer idle, slot loaded.
    SetSlotInfo { box_id: i32, slot_index: u8, material: String, color: ColorHex },
    /// `multiColorBox/feedFilament`.
    FeedFilament { box_id: i32, slot_index: u8, feed: FeedKind },
    /// `print/start`, from the single builder (protocol.md §8.4).
    PrintStart(PrintStart),
    /// `print/pause` with the job's taskid.
    PrintPause { task_id: String },
    /// `print/resume` with the job's taskid.
    PrintResume { task_id: String },
    /// `print/stop` with the job's taskid.
    PrintStop { task_id: String },
    /// `video/startCapture`.
    StartCapture,
    /// `video/stopCapture`.
    StopCapture,
}

impl Command {
    /// The MQTT `type/action`, as reported in `CommandAccepted.command` and
    /// `printer.error detail.command`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::LightControl { .. } => "light/control",
            Self::SetFanSpeed { .. } => "fan/setSpeed",
            Self::SetTemperatureIdle { .. } => "tempature/set",
            Self::UpdatePrintSetting(_) => "print/update",
            Self::SetSlotInfo { .. } => "multiColorBox/setInfo",
            Self::FeedFilament { .. } => "multiColorBox/feedFilament",
            Self::PrintStart(_) => "print/start",
            Self::PrintPause { .. } => "print/pause",
            Self::PrintResume { .. } => "print/resume",
            Self::PrintStop { .. } => "print/stop",
            Self::StartCapture => "video/startCapture",
            Self::StopCapture => "video/stopCapture",
        }
    }
}

/// One `print/update` setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrintSetting {
    SpeedMode { task_id: String, mode: SpeedMode },
    NozzleTarget(u16),
    BedTarget(u16),
}

/// `feed_status.type`: 1 load, 2 unload, 3 tip-form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedKind {
    Load,
    Unload,
    TipForm,
}

/// The variable part of `print/start` (protocol.md §8.4). kx-core decides
/// every value here (mapping rules 3-6, preferences); kx-proto writes the
/// fixed fields (`taskid "-1"`, `md5 ""`, `filetype 1`, the zeroed
/// `task_settings` blocks) and owns the payload golden test.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintStart {
    pub printer_filename: String,
    pub file_size_bytes: u64,
    /// Rule 7: `http://localhost:<port>/serve/<printer_filename>` until a
    /// capture shows the printer fetches it.
    pub url: String,
    /// Positional: entry N is tool TN (rule 3).
    pub ams_box_mapping: Vec<AmsBoxMapping>,
    pub auto_leveling: bool,
    pub vibration_compensation: bool,
}

/// One `ams_settings.ams_box_mapping[]` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmsBoxMapping {
    pub paint_index: u32,
    pub ams_index: u32,
    /// RGBA.
    pub paint_color: [u8; 4],
    /// RGBA of the live slot (rule 6).
    pub ams_color: [u8; 4],
    /// Material of the live slot (rule 6).
    pub material_type: String,
}

/// A published request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentCommand {
    pub request_id: RequestId,
    /// `type/action`, from [`Command::name`].
    pub command: &'static str,
    pub sent_at: Timestamp,
}

/// Result of [`PrinterLink::send`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    /// Fire-and-forget command; published.
    Published(SentCommand),
    /// A success reply with the request's msgid arrived in time.
    Confirmed(SentCommand),
    /// Waited for the command's timeout; nothing attributable arrived.
    Unconfirmed(SentCommand),
}

impl CommandOutcome {
    pub fn sent(&self) -> &SentCommand {
        match self {
            Self::Published(sent) | Self::Confirmed(sent) | Self::Unconfirmed(sent) => sent,
        }
    }
}

/// A printer refusal attributed to one request (protocol.md §8.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRejection {
    pub request_id: RequestId,
    pub command: &'static str,
    /// For example 10501 (refused `setInfo`) or 10112 (file actions).
    pub printer_code: Option<i64>,
    pub message: Option<String>,
    /// The slot of a refused `multiColorBox/setInfo`.
    pub slot_index: Option<u8>,
}

/// Errors of [`PrinterLink::send`], [`PrinterLink::list_storage`] and
/// [`PrinterLink::delete_from_storage`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("printer offline")]
    Offline,
    #[error("printer rejected {}", .0.command)]
    Rejected(CommandRejection),
    #[error("no printer answer to {command} within {timeout:?}")]
    Timeout { command: &'static str, timeout: Duration },
    #[error("printer link transport error: {0}")]
    Transport(String),
}

/// One file on printer storage (`file/listLocal` record; timestamps are
/// milliseconds on the wire).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageEntry {
    pub filename: String,
    pub size_bytes: u64,
    pub modified_at: Timestamp,
}

/// Input of [`PrinterLink::upload`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadRequest {
    /// The stored file on disk; streamed as the `gcode` multipart field.
    pub path: PathBuf,
    /// The `filename` multipart field (decision D3 naming is kx-core's).
    pub printer_filename: String,
    pub size_bytes: u64,
}

/// Errors of [`PrinterLink::upload`]. Each one becomes `printer.error
/// upload_failed` in kx-core.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UploadError {
    #[error("printer offline")]
    Offline,
    #[error("no upload URL known yet (no info/report with fileUploadurl)")]
    NoUploadUrl,
    #[error("printer answered HTTP {status}")]
    Http { status: u16 },
    #[error("printer refused the upload: {message}")]
    Rejected { printer_code: Option<i64>, message: String },
    #[error("upload I/O error: {0}")]
    Io(String),
}

/// One decoded inbound message.
#[derive(Debug, Clone, PartialEq)]
pub struct Inbound {
    /// When kx-proto received it (from the injected `Clock`).
    pub received_at: Timestamp,
    /// The message's msgid, when it had one.
    pub msgid: Option<RequestId>,
    pub report: Report,
}

/// Inbound message kinds (protocol.md §8.1-§8.2), routed by the last two
/// topic segments.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    /// `info/report`.
    Info(InfoReport),
    /// `print/report`.
    Print(PrintReport),
    /// `tempature/report` (sic).
    Temperature(TemperatureReport),
    /// `multiColorBox/report` with slot data. A `state: failed` report with a
    /// list `data` is never delivered here: kx-proto turns it into a
    /// [`Report::Rejection`] of the last `setInfo` (or logs it when none is
    /// in flight, scope item 19).
    MultiColorBox(MultiColorBoxReport),
    /// `light/report`.
    Light(LightReport),
    /// `buried/report` with `action: PrintStart` (once per print start).
    PrintStarted(PrintStartedReport),
    /// A failure attributed to one request the bridge sent.
    Rejection(CommandRejection),
    /// Anything else, kept for logging (`skip/report`, `file/report` pushes).
    Other { topic_suffix: String, payload: serde_json::Value },
}

/// `info/report` (protocol.md §8.1).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InfoReport {
    pub printer_name: Option<String>,
    pub firmware_version: Option<String>,
    /// `data.state` (`busy`/`free`). Used only when `project.state` is absent.
    pub device_state: Option<String>,
    pub project: Option<ProjectReport>,
    pub temperatures: TemperatureReport,
    /// `data.urls.rtspUrl`, verbatim. May be empty; the camera keeps its URL then.
    pub camera_url: Option<String>,
    pub fan_speed_pct: Option<i64>,
    /// Wire value 1/2/3.
    pub print_speed_mode: Option<i64>,
}

/// `info/report data.project`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectReport {
    /// Raw state, preferred over `data.state` (scope item 16).
    pub state: Option<String>,
    pub filename: Option<String>,
    /// Percent 0..100 on the wire.
    pub progress_percent: Option<f64>,
    /// Minutes on the wire.
    pub print_time_min: Option<i64>,
    /// Minutes on the wire.
    pub remain_time_min: Option<i64>,
    pub curr_layer: Option<i64>,
    pub total_layers: Option<i64>,
    pub task_id: Option<String>,
}

/// `print/report` (protocol.md §8.2).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrintReport {
    /// Top-level `state`. `None` means an ACK-shaped report, which changes no
    /// phase (scope item 14).
    pub state: Option<String>,
    /// Top-level `code` (200 success, 0 generic ACK, others failure).
    pub code: Option<i64>,
    /// Top-level `msg`, for example the pause reason. Untrusted text.
    pub msg: Option<String>,
    pub filename: Option<String>,
    pub progress_percent: Option<f64>,
    pub print_time_min: Option<i64>,
    pub remain_time_min: Option<i64>,
    pub curr_layer: Option<i64>,
    pub total_layers: Option<i64>,
    pub task_id: Option<String>,
    /// `data.settings.print_speed_mode`.
    pub print_speed_mode: Option<i64>,
}

/// Temperatures from `tempature/report` or `info/report data.temp`, in °C.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TemperatureReport {
    pub nozzle_current: Option<f64>,
    pub nozzle_target: Option<f64>,
    pub bed_current: Option<f64>,
    pub bed_target: Option<f64>,
}

/// `multiColorBox/report data.multi_color_box[]`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MultiColorBoxReport {
    pub boxes: Vec<BoxReport>,
}

/// One box. Box id -1 is the toolhead unit (`FilamentMode::Toolhead`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoxReport {
    pub id: i64,
    pub loaded_slot: Option<i64>,
    pub feed: Option<FeedStatus>,
    pub slots: Vec<SlotReport>,
}

/// `feed_status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FeedStatus {
    /// 10 load done, 11 unload done.
    pub current_status: Option<i64>,
    pub slot_index: Option<i64>,
    /// 1 load, 2 unload, 3 tip-form.
    pub feed_type: Option<i64>,
}

/// One slot as sent (`api/fixtures/live-0.9.29/api_state.json`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SlotReport {
    pub index: i64,
    /// `type`, verbatim (may be a combined RFID string).
    pub material: Option<String>,
    /// `color` `[r, g, b]`.
    pub color: Option<[u8; 3]>,
    /// 5 means loaded; other values are unverified.
    pub status: Option<i64>,
    pub sku: Option<String>,
    pub consumables_percent: Option<i64>,
    pub weight_g: Option<i64>,
}

/// `light/report`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LightReport {
    pub on: Option<bool>,
    pub brightness_percent: Option<i64>,
}

/// `buried/report` `PrintStart`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrintStartedReport {
    /// Printer file name; a match confirms a `starting` job (api/events.md §6 rule 3).
    pub task_name: Option<String>,
    pub gcode_size: Option<u64>,
    /// Seconds.
    pub estimate_duration_s: Option<u64>,
    pub total_layers: Option<u32>,
    /// MB on the wire.
    pub storage_total_mb: Option<u64>,
    /// MB on the wire.
    pub storage_used_mb: Option<u64>,
}
