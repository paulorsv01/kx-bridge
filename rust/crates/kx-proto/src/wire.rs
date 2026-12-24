//! Wire forms (protocol.md §6, §8): topics, the outbound envelope, the JSON
//! of every command, and inbound decoding into [`kx_core::ports::Report`].
//!
//! Pure functions only; the session and correlation code call them.

use std::time::Duration;

use kx_core::ports::{
    AmsBoxMapping, BoxReport, Command, FeedKind, FeedStatus, InfoReport, LightReport, MultiColorBoxReport, PrintReport,
    PrintSetting, PrintStart, PrintStartedReport, ProjectReport, Report, SlotReport, StorageEntry, TemperatureReport,
};
use kx_types::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};

/// Topic family of an outbound message (protocol.md §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// `anycubic/anycubicCloud/v1/slicer/printer/...`: queries and most commands.
    Slicer,
    /// `anycubic/anycubicCloud/v1/web/printer/...`: the state changes the
    /// printer accepts only here (`tempature/set`, `multiColorBox/setInfo`,
    /// `print/update`).
    Web,
}

/// Topic names for one printer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topics {
    mode_id: String,
    device_id: String,
}

impl Topics {
    pub fn new(mode_id: impl Into<String>, device_id: impl Into<String>) -> Self {
        Self { mode_id: mode_id.into(), device_id: device_id.into() }
    }

    /// Where a request of `msg_type` is published.
    pub fn publish(&self, family: Family, msg_type: &str) -> String {
        let family = match family {
            Family::Slicer => "slicer",
            Family::Web => "web",
        };
        format!("anycubic/anycubicCloud/v1/{family}/printer/{}/{}/{msg_type}", self.mode_id, self.device_id)
    }

    /// The one subscription, covering every inbound message.
    pub fn subscription(&self) -> String {
        format!("anycubic/anycubicCloud/v1/printer/public/{}/{}/#", self.mode_id, self.device_id)
    }
}

/// The routing key of an inbound topic: its last two segments
/// (`info/report`). `None` when the topic has fewer than two.
pub fn topic_suffix(topic: &str) -> Option<&str> {
    let mut cut = topic.len();
    for _ in 0..2 {
        cut = topic[..cut].rfind('/')?;
    }
    Some(&topic[cut + 1..])
}

/// The outbound envelope (protocol.md §6): compact JSON, `data` null when empty.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Envelope<'a> {
    #[serde(rename = "type")]
    pub msg_type: &'a str,
    pub action: &'a str,
    pub msgid: &'a str,
    /// Epoch milliseconds.
    pub timestamp: i64,
    pub data: &'a Value,
}

impl Envelope<'_> {
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("envelope serializes")
    }
}

/// An outbound request, before it gets a msgid.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub family: Family,
    /// `type/action`, as in [`Command::name`].
    pub name: &'static str,
    pub data: Value,
    pub policy: ReplyPolicy,
}

impl Request {
    /// The envelope `type` (topic's last segment).
    pub fn msg_type(&self) -> &'static str {
        self.name.split_once('/').map_or(self.name, |(t, _)| t)
    }

    /// The envelope `action`.
    pub fn action(&self) -> &'static str {
        self.name.split_once('/').map_or("", |(_, a)| a)
    }
}

/// How the bridge treats replies to a request (protocol.md §8.3, §8.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplyPolicy {
    /// How long [`kx_core::ports::PrinterLink::send`] waits for a reply.
    /// `None`: return `Published` right after the publish.
    pub wait: Option<Duration>,
    /// How long a reply can still be attributed to this request. A reply with
    /// the request's msgid is attributed within this window; a non-success
    /// reply without msgid only when `attribute_without_msgid` is set and this
    /// is the only request of its `type/action` in flight.
    pub window: Duration,
    pub attribute_without_msgid: bool,
}

/// `print/pause|resume|stop` and `feedFilament`: 5 s, reply informative only.
const WAIT_5S: ReplyPolicy =
    ReplyPolicy { wait: Some(Duration::from_secs(5)), window: Duration::from_secs(5), attribute_without_msgid: true };
/// Fire-and-forget commands. A failure that echoes the msgid is still
/// attributed for a while; a msgid-less one is not (no timeout in §8.3).
const FIRE_AND_FORGET: ReplyPolicy =
    ReplyPolicy { wait: None, window: Duration::from_secs(10), attribute_without_msgid: false };
/// Poll queries: nothing waits and nothing is attributed. Their replies are
/// ordinary reports.
pub const POLL: ReplyPolicy = ReplyPolicy { wait: None, window: Duration::ZERO, attribute_without_msgid: false };
/// File actions (`listLocal`, `deleteBatch`, `fileDetails`): an empty ACK,
/// then `file/report` matched by action within 8 s.
pub const FILE_ACTION_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a `multiColorBox/report state=failed` may follow a `setInfo`
/// and still be attributed to it (protocol.md §8.6).
pub const SET_INFO_WINDOW: Duration = Duration::from_secs(10);

/// Topic, JSON and reply policy of `command` (protocol.md §8.3).
pub fn encode_command(command: &Command) -> Request {
    let (family, data, policy) = match command {
        Command::LightControl { on, brightness_percent } => (
            Family::Slicer,
            json!({"type": 3, "status": u8::from(*on), "brightness": brightness_percent.min(&100)}),
            FIRE_AND_FORGET,
        ),
        Command::SetFanSpeed { percent } => {
            (Family::Slicer, json!({"fan_speed_pct": percent.min(&100)}), FIRE_AND_FORGET)
        }
        Command::SetTemperatureIdle { nozzle_target, bed_target } => {
            // `type` 0 nozzle, 1 bed, 2 both; both targets always present, as
            // captured from Anycubic Slicer Next.
            let kind = match (nozzle_target, bed_target) {
                (Some(_), Some(_)) => 2,
                (None, Some(_)) => 1,
                _ => 0,
            };
            let data = json!({
                "type": kind,
                "target_nozzle_temp": nozzle_target.unwrap_or(0),
                "target_hotbed_temp": bed_target.unwrap_or(0),
            });
            (Family::Web, data, FIRE_AND_FORGET)
        }
        Command::UpdatePrintSetting { task_id, setting } => {
            let settings = match setting {
                PrintSetting::SpeedMode(mode) => json!({"print_speed_mode": mode.wire_value()}),
                PrintSetting::NozzleTarget(t) => json!({"target_nozzle_temp": t}),
                PrintSetting::BedTarget(t) => json!({"target_hotbed_temp": t}),
            };
            (Family::Web, json!({"taskid": task_id, "settings": settings}), FIRE_AND_FORGET)
        }
        Command::SetSlotInfo { box_id, slot_index, material, color } => {
            let data = json!({"multi_color_box": [{
                "id": box_id,
                "slots": [{"index": slot_index, "type": material, "color": color.rgb()}],
            }]});
            let policy = ReplyPolicy { wait: None, window: SET_INFO_WINDOW, attribute_without_msgid: false };
            (Family::Web, data, policy)
        }
        Command::FeedFilament { box_id, slot_index, feed } => {
            let kind = match feed {
                FeedKind::Load => 1,
                FeedKind::Unload => 2,
                FeedKind::TipForm => 3,
            };
            let data =
                json!({"multi_color_box": [{"id": box_id, "feed_status": {"slot_index": slot_index, "type": kind}}]});
            (Family::Slicer, data, WAIT_5S)
        }
        Command::PrintStart(start) => {
            // Confirmed by state transition (api/events.md §6), never by a
            // reply; a refusal within 15 s is still attributed.
            let policy = ReplyPolicy { wait: None, window: Duration::from_secs(15), attribute_without_msgid: true };
            (Family::Slicer, print_start_payload(start), policy)
        }
        Command::PrintPause { task_id } => (Family::Slicer, json!({"taskid": task_id}), WAIT_5S),
        Command::PrintResume { task_id } => (Family::Slicer, json!({"taskid": task_id}), WAIT_5S),
        Command::PrintStop { task_id } => (Family::Slicer, json!({"taskid": task_id}), WAIT_5S),
        Command::StartCapture => {
            let policy = ReplyPolicy {
                wait: Some(Duration::from_secs(8)),
                window: Duration::from_secs(8),
                attribute_without_msgid: true,
            };
            (Family::Slicer, Value::Null, policy)
        }
        Command::StopCapture => (Family::Slicer, Value::Null, FIRE_AND_FORGET),
    };
    Request { family, name: command.name(), data, policy }
}

/// A poll query (protocol.md §8.1).
pub fn query(name: &'static str) -> Request {
    Request { family: Family::Slicer, name, data: Value::Null, policy: POLL }
}

/// `file/listLocal`, one page of 200 (1-based `page_num`).
pub fn list_local(page_num: u32) -> Request {
    file_action("file/listLocal", json!({"page_num": page_num, "page_size": LIST_PAGE_SIZE, "path": "/"}))
}

/// `file/deleteBatch` of one file in the storage root.
pub fn delete_batch(filename: &str) -> Request {
    file_action("file/deleteBatch", json!({"root": "local", "files": [{"path": "/", "filename": filename}]}))
}

/// Page size of `file/listLocal`.
pub const LIST_PAGE_SIZE: usize = 200;

fn file_action(name: &'static str, data: Value) -> Request {
    Request { family: Family::Slicer, name, data, policy: POLL }
}

/// The single `print/start` builder (protocol.md §8.4). kx-core decides the
/// variable values; the fixed fields are written here.
pub fn print_start_payload(start: &PrintStart) -> Value {
    let mapping: Vec<Value> = start.ams_box_mapping.iter().map(ams_entry).collect();
    json!({
        "taskid": "-1",
        "url": start.url,
        "filename": start.printer_filename,
        "md5": "",
        "filepath": null,
        "filetype": 1,
        "project_type": 1,
        "filesize": start.file_size_bytes,
        "ams_settings": {"use_ams": true, "ams_box_mapping": mapping},
        "task_settings": {
            "auto_leveling": u8::from(start.auto_leveling),
            "vibration_compensation": u8::from(start.vibration_compensation),
            "flow_calibration": 0,
            "dry_mode": 0,
            "ai_settings": {"status": 0, "count": 0, "type": 1},
            "timelapse": {"status": 0, "count": 0, "type": 64},
            "drying_settings": {"status": 0, "target_temp": 0, "duration": 0, "remain_time": 0},
            "model_objects_skip_parts": [],
        },
    })
}

fn ams_entry(entry: &AmsBoxMapping) -> Value {
    json!({
        "paint_index": entry.paint_index,
        "ams_index": entry.ams_index,
        "paint_color": entry.paint_color,
        "ams_color": entry.ams_color,
        "material_type": entry.material_type,
    })
}

// ---------------------------------------------------------------------------
// Inbound
// ---------------------------------------------------------------------------

/// One inbound message: the envelope fields correlation needs, and the payload.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// Last two topic segments, for example `print/report`.
    pub suffix: String,
    /// `type` from the payload, else the first segment of the suffix.
    pub msg_type: String,
    pub action: Option<String>,
    pub msgid: Option<String>,
    pub code: Option<i64>,
    pub state: Option<String>,
    pub msg: Option<String>,
    pub payload: Value,
}

/// Why an inbound message was dropped.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("topic {0:?} has no type/report suffix")]
    Topic(String),
    #[error("payload is not JSON")]
    NotJson,
    #[error("payload is JSON but not an object")]
    NotObject,
}

/// Parses an inbound publish. Non-JSON and non-object payloads are dropped
/// (protocol.md §6).
pub fn decode_message(topic: &str, payload: &[u8]) -> Result<Message, DecodeError> {
    let suffix = topic_suffix(topic).ok_or_else(|| DecodeError::Topic(topic.to_owned()))?;
    let value: Value = serde_json::from_slice(payload).map_err(|_| DecodeError::NotJson)?;
    let Value::Object(object) = &value else {
        return Err(DecodeError::NotObject);
    };
    let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_owned);
    let msg_type = text("type").unwrap_or_else(|| suffix.split('/').next().unwrap_or_default().to_owned());
    Ok(Message {
        suffix: suffix.to_owned(),
        msg_type,
        action: text("action"),
        msgid: text("msgid").filter(|m| !m.is_empty()),
        code: object.get("code").and_then(as_i64),
        state: text("state"),
        msg: text("msg").filter(|m| !m.is_empty()),
        payload: value,
    })
}

impl Message {
    /// A non-success reply: `state: failed`, or a `code` other than 0 (generic
    /// ACK) and 200 (success) (protocol.md §6).
    pub fn is_failure(&self) -> bool {
        self.state.as_deref() == Some("failed") || self.code.is_some_and(|c| c != 0 && c != 200)
    }

    /// The printer's error code, when it sent one that is not 0 or 200.
    pub fn failure_code(&self) -> Option<i64> {
        self.code.filter(|c| *c != 0 && *c != 200)
    }

    /// `multiColorBox/report` with `state: failed` and a list `data`: the
    /// printer refusing a `setInfo`, not a unit fault.
    pub fn is_set_info_refusal(&self) -> bool {
        self.suffix == "multiColorBox/report"
            && self.state.as_deref() == Some("failed")
            && self.payload.get("data").is_some_and(Value::is_array)
    }

    fn data(&self) -> &Value {
        self.payload.get("data").unwrap_or(&Value::Null)
    }
}

/// Decodes a message into its typed report (protocol.md §8.1-§8.2).
/// Correlation decides beforehand whether it is a [`Report::Rejection`].
pub fn decode_report(message: &Message) -> Report {
    let data = message.data();
    match message.suffix.as_str() {
        "info/report" => Report::Info(info_report(data)),
        "print/report" => Report::Print(print_report(message, data)),
        "tempature/report" => Report::Temperature(temperatures(data)),
        "multiColorBox/report" if data.is_object() => Report::MultiColorBox(multi_color_box(data)),
        "light/report" => Report::Light(LightReport {
            on: field::<i64>(data, "status").map(|s| s != 0),
            brightness_percent: field(data, "brightness"),
        }),
        "buried/report" if message.action.as_deref() == Some("PrintStart") => {
            Report::PrintStarted(PrintStartedReport {
                task_name: field(data, "task_name"),
                gcode_size: field(data, "gcode_size"),
                estimate_duration_s: field(data, "estimate_duration"),
                total_layers: field(data, "total_layers"),
                storage_total_mb: field(data, "storage_total"),
                storage_used_mb: field(data, "storage_used"),
            })
        }
        _ => Report::Other { topic_suffix: message.suffix.clone(), payload: message.payload.clone() },
    }
}

/// `data.urls.fileUploadurl` of an `info/report`, kept by the link for uploads.
pub fn upload_url(message: &Message) -> Option<String> {
    if message.suffix != "info/report" {
        return None;
    }
    message.data().pointer("/urls/fileUploadurl").and_then(Value::as_str).filter(|u| !u.is_empty()).map(str::to_owned)
}

/// The records of a successful `file/report listLocal`, directories skipped.
/// Returns the page's raw record count too, for the short-page rule.
pub fn storage_page(data: &Value) -> (Vec<StorageEntry>, usize) {
    let records = data.get("records").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let entries = records
        .iter()
        .filter(|r| !r.get("is_dir").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|r| {
            Some(StorageEntry {
                filename: r.get("filename")?.as_str()?.to_owned(),
                size_bytes: field(r, "size").unwrap_or(0),
                modified_at: field::<i64>(r, "timestamp")
                    .and_then(Timestamp::from_unix_millis)
                    .unwrap_or_else(|| Timestamp::from_unix_millis(0).expect("epoch")),
            })
        })
        .collect();
    (entries, records.len())
}

fn info_report(data: &Value) -> InfoReport {
    let project = data.get("project").filter(|p| p.is_object()).map(|p| ProjectReport {
        state: field(p, "state"),
        filename: field(p, "filename"),
        progress_percent: field(p, "progress"),
        print_time_min: field(p, "print_time"),
        remain_time_min: field(p, "remain_time"),
        curr_layer: field(p, "curr_layer"),
        total_layers: field(p, "total_layers"),
        task_id: text_or_number(p, "taskid"),
    });
    InfoReport {
        printer_name: field(data, "printerName"),
        firmware_version: field(data, "version"),
        device_state: field(data, "state"),
        project,
        temperatures: data.get("temp").map(temperatures).unwrap_or_default(),
        camera_url: data.pointer("/urls/rtspUrl").and_then(Value::as_str).map(str::to_owned),
        fan_speed_pct: field(data, "fan_speed_pct"),
        print_speed_mode: field(data, "print_speed_mode"),
    }
}

fn print_report(message: &Message, data: &Value) -> PrintReport {
    PrintReport {
        state: message.state.clone(),
        code: message.code,
        msg: message.msg.clone(),
        filename: field(data, "filename"),
        progress_percent: field(data, "progress"),
        print_time_min: field(data, "print_time"),
        remain_time_min: field(data, "remain_time"),
        curr_layer: field(data, "curr_layer"),
        total_layers: field(data, "total_layers"),
        task_id: text_or_number(data, "taskid"),
        print_speed_mode: data.pointer("/settings/print_speed_mode").and_then(as_i64),
    }
}

fn temperatures(data: &Value) -> TemperatureReport {
    TemperatureReport {
        nozzle_current: field(data, "curr_nozzle_temp"),
        nozzle_target: field(data, "target_nozzle_temp"),
        bed_current: field(data, "curr_hotbed_temp"),
        bed_target: field(data, "target_hotbed_temp"),
    }
}

fn multi_color_box(data: &Value) -> MultiColorBoxReport {
    let boxes = data.get("multi_color_box").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    MultiColorBoxReport {
        boxes: boxes
            .iter()
            .filter_map(|b| {
                Some(BoxReport {
                    id: field(b, "id")?,
                    loaded_slot: field(b, "loaded_slot"),
                    feed: b.get("feed_status").filter(|f| f.is_object()).map(|f| FeedStatus {
                        current_status: field(f, "current_status"),
                        slot_index: field(f, "slot_index"),
                        feed_type: field(f, "type"),
                    }),
                    slots: b
                        .get("slots")
                        .and_then(Value::as_array)
                        .map(|slots| slots.iter().filter_map(slot).collect())
                        .unwrap_or_default(),
                })
            })
            .collect(),
    }
}

fn slot(value: &Value) -> Option<SlotReport> {
    Some(SlotReport {
        index: field(value, "index")?,
        material: field::<String>(value, "type").filter(|t| !t.is_empty()),
        color: value.get("color").and_then(Value::as_array).and_then(|c| match c.as_slice() {
            [r, g, b, ..] => Some([channel(r)?, channel(g)?, channel(b)?]),
            _ => None,
        }),
        status: field(value, "status"),
        sku: field::<String>(value, "sku").filter(|s| !s.is_empty()),
        consumables_percent: field(value, "consumables_percent"),
        weight_g: field(value, "weight"),
    })
}

fn channel(value: &Value) -> Option<u8> {
    as_i64(value).and_then(|v| u8::try_from(v).ok())
}

/// Reads one field leniently: a missing, null or mistyped value is `None`
/// (the printer omits and retypes fields freely).
fn field<T: FieldValue>(value: &Value, key: &str) -> Option<T> {
    value.get(key).and_then(T::from_value)
}

/// `taskid` arrives as a string or a number.
fn text_or_number(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Integers sometimes arrive as floats (`60.0`) or numeric strings.
fn as_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

trait FieldValue: Sized {
    fn from_value(value: &Value) -> Option<Self>;
}

impl FieldValue for i64 {
    fn from_value(value: &Value) -> Option<Self> {
        as_i64(value)
    }
}

impl FieldValue for u64 {
    fn from_value(value: &Value) -> Option<Self> {
        as_i64(value).and_then(|v| u64::try_from(v).ok())
    }
}

impl FieldValue for u32 {
    fn from_value(value: &Value) -> Option<Self> {
        as_i64(value).and_then(|v| u32::try_from(v).ok())
    }
}

impl FieldValue for f64 {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
}

impl FieldValue for String {
    fn from_value(value: &Value) -> Option<Self> {
        value.as_str().map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn report(suffix: &str, payload: Value) -> Report {
        let topic = format!("anycubic/anycubicCloud/v1/printer/public/20030/dev/{suffix}");
        decode_report(&decode_message(&topic, payload.to_string().as_bytes()).unwrap())
    }

    /// The payload of protocol.md §8.4, the one known to print. A changed or
    /// missing field is refused by the firmware.
    #[test]
    fn print_start_payload_matches_the_golden() {
        let start = PrintStart {
            printer_filename: "x.gcode".into(),
            file_size_bytes: 12345,
            url: "http://localhost:7125/serve/x.gcode".into(),
            ams_box_mapping: vec![AmsBoxMapping {
                paint_index: 0,
                ams_index: 2,
                paint_color: [239, 240, 241, 255],
                ams_color: [158, 166, 180, 255],
                material_type: "PLA".into(),
            }],
            auto_leveling: true,
            vibration_compensation: false,
        };
        let golden = json!({"taskid":"-1","url":"http://localhost:7125/serve/x.gcode","filename":"x.gcode","md5":"",
            "filepath":null,"filetype":1,"project_type":1,"filesize":12345,
            "ams_settings":{"use_ams":true,"ams_box_mapping":[
                {"paint_index":0,"ams_index":2,"paint_color":[239,240,241,255],"ams_color":[158,166,180,255],"material_type":"PLA"}]},
            "task_settings":{"auto_leveling":1,"vibration_compensation":0,"flow_calibration":0,"dry_mode":0,
                "ai_settings":{"status":0,"count":0,"type":1},"timelapse":{"status":0,"count":0,"type":64},
                "drying_settings":{"status":0,"target_temp":0,"duration":0,"remain_time":0},
                "model_objects_skip_parts":[]}});
        assert_eq!(print_start_payload(&start), golden);
    }

    #[test]
    fn every_print_setting_names_the_task() {
        let data = |setting| {
            let request = encode_command(&Command::UpdatePrintSetting { task_id: "77".into(), setting });
            request.data
        };
        assert_eq!(data(PrintSetting::NozzleTarget(215)), json!({"taskid":"77","settings":{"target_nozzle_temp":215}}));
        assert_eq!(data(PrintSetting::BedTarget(65)), json!({"taskid":"77","settings":{"target_hotbed_temp":65}}));
    }

    /// Units and retyped fields as the printer sends them.
    #[test]
    fn reports_tolerate_missing_and_retyped_fields() {
        let Report::Info(info) = report(
            "info/report",
            json!({"data": {"state": "busy", "temp": {"curr_nozzle_temp": "215.5"},
            "project": {"state": "paused", "progress": 42, "print_time": 10.0, "taskid": 77}, "urls": {"rtspUrl": ""}}}),
        ) else {
            panic!("info/report")
        };
        let project = info.project.unwrap();
        assert_eq!((project.state.as_deref(), project.task_id.as_deref()), (Some("paused"), Some("77")));
        assert_eq!(
            (project.progress_percent, project.print_time_min, project.remain_time_min),
            (Some(42.0), Some(10), None)
        );
        assert_eq!(info.temperatures.nozzle_current, Some(215.5));
        assert_eq!(info.camera_url.as_deref(), Some(""), "the camera decides what an empty URL means");
    }

    /// An ACK-shaped report carries no state to act on.
    #[test]
    fn an_ack_shaped_print_report_has_no_state() {
        let Report::Print(ack) = report("print/report", json!({"type": "print", "code": 0, "data": null})) else {
            panic!()
        };
        assert_eq!(ack.state, None);
    }

    #[test]
    fn unusable_payloads_are_errors_not_panics() {
        let topic = "a/b/print/report";
        assert_eq!(decode_message(topic, b"not json"), Err(DecodeError::NotJson));
        assert_eq!(decode_message(topic, b"[1]"), Err(DecodeError::NotObject));
        assert_eq!(decode_message("report", b"{}"), Err(DecodeError::Topic("report".into())));
    }
}
