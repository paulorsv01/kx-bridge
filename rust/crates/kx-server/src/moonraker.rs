//! The Moonraker subset OrcaSlicer uses (`api/moonraker-compat.md`).

use std::collections::BTreeSet;
use std::time::Duration;

use axum::extract::multipart::Multipart;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, RawQuery, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use kx_core::{CoreError, Surface};
use kx_types::{
    CancelRequest, FilamentProfilesQuery, FilamentSlot, Heater, Job, LinkStatus, PrinterPhase, PrinterState,
    ProblemCode, SlotStatus, TemperaturesRequest,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use crate::AppState;
use crate::auth::Access;
use crate::error::{ApiError, OrcaError};
use crate::extract::{Body, Form, Query};
use crate::v2::{UPLOAD_LIMIT, protect};

type Reply = Result<Json<Value>, OrcaError>;

/// Everything `/printer/objects/query` can answer.
const OBJECTS: [&str; 7] = ["print_stats", "virtual_sdcard", "extruder", "heater_bed", "fan", "toolhead", "mmu"];
/// Reported while the printer's storage is unknown: without a positive number
/// OrcaSlicer says "No SD card".
const NOMINAL_STORAGE: u64 = 8 << 30;
const PUSH_INTERVAL: Duration = Duration::from_secs(1);

pub(crate) fn routes(state: &AppState) -> Router<AppState> {
    let routes = Router::new()
        .route("/server/info", get(server_info))
        .route("/printer/objects/list", get(objects_list))
        .route("/printer/objects/query", get(objects_query))
        .route("/server/files/directory", get(files_directory))
        .route("/server/files/upload", post(files_upload).layer(DefaultBodyLimit::disable()))
        .route("/printer/print/start", post(print_start))
        .route("/printer/gcode/script", post(gcode_script))
        .route("/server/database/item", get(database_item))
        .route("/websocket", get(websocket));
    protect(routes, state, Access::Moonraker)
}

fn result(value: Value) -> Reply {
    Ok(Json(json!({ "result": value })))
}

/// `ready` even while the printer is offline: `print_stats` tells that.
async fn server_info() -> Reply {
    result(json!({
        "klippy_connected": true,
        "klippy_state": "ready",
        "moonraker_version": "v0.9.3-1",
        "hostname": "kx-bridge",
    }))
}

async fn objects_list() -> Reply {
    result(json!({ "objects": OBJECTS }))
}

/// The objects are bare query keys: `?print_stats&extruder`.
async fn objects_query(State(app): State<AppState>, RawQuery(query): RawQuery) -> Reply {
    let query = query.unwrap_or_default();
    let wanted = supported(query.split('&').filter_map(|pair| pair.split('=').next()));
    result(json!({ "eventtime": app.eventtime(), "status": app.status(&wanted).await? }))
}

fn supported<'a>(names: impl Iterator<Item = &'a str>) -> BTreeSet<&'static str> {
    let names: BTreeSet<&str> = names.collect();
    OBJECTS.into_iter().filter(|object| names.contains(object)).collect()
}

async fn files_directory(State(app): State<AppState>) -> Reply {
    // An offline printer has no listing, and Orca still needs the free space.
    let storage = app.core.printer_storage().await.ok();
    let total = storage.as_ref().and_then(|s| s.total_bytes).filter(|total| *total > 0);
    let used = storage.as_ref().and_then(|s| s.used_bytes).filter(|_| total.is_some()).unwrap_or(0);
    let total = total.unwrap_or(NOMINAL_STORAGE);
    let files = storage.into_iter().flat_map(|s| s.files).map(|file| {
        json!({
            "path": file.filename,
            "modified": file.modified_at.unix_millis() as f64 / 1000.0,
            "size": file.size_bytes,
            "permissions": "rw",
        })
    });
    result(json!({
        "dirs": [],
        "files": files.collect::<Vec<_>>(),
        "disk_usage": { "total": total, "used": used, "free": total.saturating_sub(used) },
        "root_info": { "name": "gcodes", "permissions": "rw" },
    }))
}

/// Never starts a print, even with `print=true`: Orca reads `print_started`
/// and then calls `/printer/print/start` itself.
async fn files_upload(State(app): State<AppState>, form: Multipart) -> Result<(StatusCode, Json<Value>), OrcaError> {
    let upload = Form::receive(form, &app.core.staging_dir(), UPLOAD_LIMIT).await?.upload()?;
    let file = app.core.orca_upload(upload).await?.file;
    let item = json!({ "path": file.filename, "root": "gcodes" });
    let body = json!({ "item": item, "action": "create_file", "print_started": false, "print_queued": false });
    Ok((StatusCode::CREATED, Json(body)))
}

#[derive(Deserialize)]
struct PrintStart {
    filename: String,
}

async fn print_start(State(app): State<AppState>, body: Result<Body<PrintStart>, ApiError>) -> Reply {
    app.core.orca_print_start(body?.0.filename).await?;
    result(json!("ok"))
}

#[derive(Deserialize)]
struct Script {
    script: String,
}

async fn gcode_script(State(app): State<AppState>, body: Result<Body<Script>, ApiError>) -> Reply {
    let line = body?.0.script;
    let command = ScriptCommand::parse(&line)
        .ok_or_else(|| OrcaError::new(StatusCode::BAD_REQUEST, format!("{line:?} is not supported")))?;
    if let ScriptCommand::Heat(request) = command {
        app.core.set_temperatures(request).await?;
        return result(json!("ok"));
    }
    let no_print = || CoreError::new(ProblemCode::NoActivePrint, "nothing is printing");
    let job = app.core.active_job().await?.ok_or_else(no_print)?.id;
    match command {
        ScriptCommand::Pause => app.core.pause_job(Surface::Orca, job).await?,
        ScriptCommand::Resume => app.core.resume_job(Surface::Orca, job).await?,
        _ => app.core.cancel_job(Surface::Orca, job, CancelRequest { confirm: true }).await?,
    };
    result(json!("ok"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptCommand {
    Pause,
    Resume,
    Cancel,
    Heat(TemperaturesRequest),
}

impl ScriptCommand {
    fn parse(line: &str) -> Option<Self> {
        let line = line.trim().to_ascii_uppercase();
        let mut words = line.split_ascii_whitespace();
        let name = words.next()?;
        let arguments: Vec<&str> = words.collect();
        let argument = |prefix: &str| arguments.iter().find_map(|word| word.strip_prefix(prefix));
        let degrees = |text: &str| text.parse::<f64>().ok().filter(|t| (0.0..1000.0).contains(t)).map(|t| t as u16);
        let nozzle = |target| Self::Heat(TemperaturesRequest { nozzle_target: Some(target), bed_target: None });
        let bed = |target| Self::Heat(TemperaturesRequest { nozzle_target: None, bed_target: Some(target) });
        match name {
            "PAUSE" | "M25" => Some(Self::Pause),
            "RESUME" | "M24" => Some(Self::Resume),
            "CANCEL_PRINT" | "M524" => Some(Self::Cancel),
            "M104" => degrees(argument("S")?).map(nozzle),
            "M140" => degrees(argument("S")?).map(bed),
            "SET_HEATER_TEMPERATURE" => {
                let target = degrees(argument("TARGET=")?)?;
                match argument("HEATER=")? {
                    "EXTRUDER" => Some(nozzle(target)),
                    "HEATER_BED" => Some(bed(target)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct DatabaseItem {
    namespace: Option<String>,
}

/// The loaded filament, for "Sync filament".
async fn database_item(State(app): State<AppState>, query: Result<Query<DatabaseItem>, ApiError>) -> Reply {
    if query?.0.namespace.as_deref() != Some("lane_data") {
        return Err(OrcaError::not_found());
    }
    let library = app.core.filament_profiles(FilamentProfilesQuery::default()).await?.profiles;
    // Orca takes the id as its preset, so a shared one would pick a wrong preset.
    let is_unique = |id: &str| library.iter().filter(|profile| profile.id == id).count() == 1;
    let lanes: Map<String, Value> = app
        .core
        .filament_slots()
        .slots
        .iter()
        .map(|slot| (format!("lane{}", slot.index), lane(slot, is_unique)))
        .collect();
    result(json!({ "namespace": "lane_data", "key": "lanes", "value": lanes }))
}

/// An empty slot keeps its lane, so the others do not move in Orca. `lane` is
/// a string: Orca drops a lane with a number.
fn lane(slot: &FilamentSlot, is_unique: impl Fn(&str) -> bool) -> Value {
    let mut lane = json!({ "lane": slot.index.to_string() });
    let Some(material) = loaded_material(slot) else {
        for key in ["material", "color", "bed_temp", "nozzle_temp", "name", "vendor_name"] {
            lane[key] = Value::Null;
        }
        return lane;
    };
    let (nozzle, bed) = nominal_temperatures(slot);
    lane["material"] = json!(material);
    lane["color"] = json!(rgb(slot));
    lane["bed_temp"] = json!(bed);
    lane["nozzle_temp"] = json!(nozzle);
    lane["name"] = json!(slot.profile.as_ref().map(|p| &p.name));
    lane["vendor_name"] = json!(slot.profile.as_ref().map(|p| &p.vendor));
    if let Some(profile) = slot.profile.as_ref().filter(|p| is_unique(&p.id)) {
        lane["filament_id"] = json!(profile.id);
    }
    lane
}

fn loaded_material(slot: &FilamentSlot) -> Option<&str> {
    slot.material.as_deref().filter(|_| slot.status == SlotStatus::Loaded)
}

fn rgb(slot: &FilamentSlot) -> String {
    slot.color.map_or_else(|| "FFFFFF".to_owned(), |color| color.to_string()[1..].to_owned())
}

/// Nozzle and bed temperature of the material family. The printer reports none.
fn nominal_temperatures(slot: &FilamentSlot) -> (u16, u16) {
    match slot.material_family.as_deref().unwrap_or_default() {
        "PETG" => (230, 70),
        "ABS" => (240, 100),
        "ASA" => (250, 100),
        "TPU" => (220, 50),
        "PA" => (260, 90),
        "PC" => (270, 110),
        "HIPS" => (220, 100),
        "PVA" => (200, 60),
        _ => (210, 60),
    }
}

impl AppState {
    fn eventtime(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    async fn status(&self, wanted: &BTreeSet<&'static str>) -> Result<Map<String, Value>, CoreError> {
        let job = self.core.active_job().await?;
        let state = self.core.printer_state();
        Ok(wanted.iter().map(|name| ((*name).to_owned(), object(name, &state, job.as_ref()))).collect())
    }
}

fn object(name: &str, state: &PrinterState, job: Option<&Job>) -> Value {
    let filename = job.map(|job| job.printer_filename.as_deref().unwrap_or(&job.name)).unwrap_or_default();
    let progress = state.progress.as_ref();
    let print_state = print_state(state);
    let heater = |heater: &Heater| json!({ "temperature": heater.current.unwrap_or(0.0), "target": heater.target.unwrap_or(0.0) });
    match name {
        "print_stats" => {
            let elapsed = progress.and_then(|p| p.elapsed_s).unwrap_or(0);
            // Orca shows `total_duration - print_duration` as the time left.
            let total = elapsed + progress.and_then(|p| p.remaining_s).unwrap_or(0);
            json!({ "state": print_state, "filename": filename, "print_duration": elapsed, "total_duration": total })
        }
        "virtual_sdcard" => json!({
            "progress": progress.map_or(0.0, |p| p.fraction),
            "is_active": print_state == "printing",
            "file_path": filename,
        }),
        "extruder" => heater(&state.temperatures.nozzle),
        "heater_bed" => heater(&state.temperatures.bed),
        "fan" => json!({ "speed": f64::from(state.fan.part_cooling_percent.unwrap_or(0)) / 100.0 }),
        // The printer does not say whether it is homed.
        "toolhead" => json!({ "homed_axes": "" }),
        _ => mmu(&state.filament.slots),
    }
}

fn print_state(state: &PrinterState) -> &'static str {
    if state.link.status == LinkStatus::Offline {
        return "error";
    }
    match state.printer.phase {
        PrinterPhase::Preparing | PrinterPhase::Printing | PrinterPhase::Resuming | PrinterPhase::Stopping => {
            "printing"
        }
        PrinterPhase::Pausing | PrinterPhase::Paused => "paused",
        PrinterPhase::Finished => "complete",
        PrinterPhase::Failed => "error",
        // Orca shows `cancelled` as a failure.
        PrinterPhase::Idle | PrinterPhase::Busy | PrinterPhase::Unknown | PrinterPhase::Cancelled => "standby",
    }
}

/// The filament sync fallback, read by OrcaSlicer-KX first.
fn mmu(slots: &[FilamentSlot]) -> Value {
    let gates = |value: fn(&FilamentSlot) -> Value| slots.iter().map(value).collect::<Vec<_>>();
    fn name(slot: &FilamentSlot) -> &str {
        slot.profile.as_ref().map_or("", |p| &p.name)
    }
    fn vendor(slot: &FilamentSlot) -> &str {
        slot.profile.as_ref().map_or("", |p| &p.vendor)
    }
    let active = slots.iter().find(|slot| slot.is_active && slot.profile.is_some()).map(|slot| {
        json!({
            "filament_name": name(slot),
            "vendor": vendor(slot),
            "material": loaded_material(slot),
            "color": rgb(slot),
            "temperature": nominal_temperatures(slot).0,
        })
    });
    json!({
        "num_gates": slots.len(),
        "gate_status": gates(|slot| json!(u8::from(loaded_material(slot).is_some()))),
        "gate_material": gates(|slot| json!(loaded_material(slot).unwrap_or(""))),
        "gate_color": gates(|slot| json!(loaded_material(slot).map(|_| rgb(slot)).unwrap_or_default())),
        "gate_temperature": gates(|slot| json!(loaded_material(slot).map_or(0, |_| nominal_temperatures(slot).0))),
        "gate_filament_name": gates(|slot| json!(name(slot))),
        "gate_vendor": gates(|slot| json!(vendor(slot))),
        "active_filament": active.unwrap_or_else(|| json!({})),
    })
}

// ----- WebSocket ------------------------------------------------------------

async fn websocket(State(app): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.max_message_size(64 << 10).on_upgrade(move |socket| async move {
        if let Err(error) = converse(&app, socket).await {
            tracing::debug!(%error, "websocket closed");
        }
    })
}

/// One client: answers its requests and pushes what changed in the objects it
/// subscribed to, at most once per second. Pings are answered by the socket.
async fn converse(app: &AppState, mut socket: WebSocket) -> anyhow::Result<()> {
    let mut state = app.core.subscribe_state();
    let mut wanted: BTreeSet<&'static str> = BTreeSet::new();
    let mut sent = Map::new();
    let mut push_due = Instant::now();
    loop {
        tokio::select! {
            message = socket.recv() => {
                let Some(message) = message.transpose()? else { return Ok(()) };
                let Message::Text(text) = message else { continue };
                let Ok(request) = serde_json::from_str::<Value>(&text) else { continue };
                let mut reply = json!({ "jsonrpc": "2.0", "id": request["id"] });
                match request["method"].as_str() {
                    Some("server.connection.identify") => reply["result"] = json!({ "connection_id": 1 }),
                    Some("printer.objects.subscribe") => {
                        let objects = request["params"]["objects"].as_object();
                        wanted = supported(objects.into_iter().flat_map(|o| o.keys()).map(String::as_str));
                        state.mark_unchanged();
                        sent = app.status(&wanted).await?;
                        reply["result"] = json!({ "status": sent, "eventtime": app.eventtime() });
                    }
                    _ => reply["error"] = json!({ "code": -32601, "message": "Method not found" }),
                }
                socket.send(Message::text(reply.to_string())).await?;
            }
            changed = async { tokio::time::sleep_until(push_due).await; state.changed().await }, if !wanted.is_empty() => {
                changed?;
                let now = app.status(&wanted).await?;
                let changes = changes(&sent, &now);
                if changes.is_empty() {
                    continue;
                }
                sent = now;
                push_due = Instant::now() + PUSH_INTERVAL;
                let push = json!({
                    "jsonrpc": "2.0",
                    "method": "notify_status_update",
                    "params": [changes, app.eventtime()],
                });
                socket.send(Message::text(push.to_string())).await?;
            }
        }
    }
}

/// The fields of `new` that differ from `old`, per object.
fn changes(old: &Map<String, Value>, new: &Map<String, Value>) -> Map<String, Value> {
    let changed_fields = |name: &str, object: &Value| -> Map<String, Value> {
        let fields = object.as_object().into_iter().flatten();
        fields.filter(|(key, value)| old[name].get(key) != Some(value)).map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    new.iter()
        .map(|(name, object)| (name.clone(), changed_fields(name, object)))
        .filter(|(_, fields)| !fields.is_empty())
        .map(|(name, fields)| (name, Value::Object(fields)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_map_to_the_commands_orca_sends() {
        let heat =
            |nozzle_target, bed_target| Some(ScriptCommand::Heat(TemperaturesRequest { nozzle_target, bed_target }));
        for (line, expected) in [
            ("PAUSE", Some(ScriptCommand::Pause)),
            ("M24", Some(ScriptCommand::Resume)),
            ("CANCEL_PRINT", Some(ScriptCommand::Cancel)),
            ("SET_HEATER_TEMPERATURE HEATER=extruder TARGET=215", heat(Some(215), None)),
            ("SET_HEATER_TEMPERATURE HEATER=heater_bed TARGET=60", heat(None, Some(60))),
            ("M104 S0", heat(Some(0), None)),
            ("M140 S60\n", heat(None, Some(60))),
            ("M104", None),
            ("SET_HEATER_TEMPERATURE HEATER=chamber TARGET=40", None),
            ("G28", None),
        ] {
            assert_eq!(ScriptCommand::parse(line), expected, "{line}");
        }
    }
}
