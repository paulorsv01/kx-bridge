//! The printer state owner: folds reports into one state and projects the
//! `PrinterState` snapshot from it (docs/protocol.md §7-§8.2).
//!
//! Nothing here is written optimistically. What a command asked for stays in
//! `light_requested`, apart from what the printer reported.

use kx_types::{
    ColorHex, Fan, FilamentMode, FilamentSlot, FilamentSlots, FilamentState, Heater, JobId, Light, LightRequested,
    Link, LinkStatus, PRINTER_MODEL, PauseReason, PrintProgress, PrinterInfo, PrinterPhase, PrinterState, SlotActivity,
    SlotStatus, SpeedMode, SpeedModeState, StorageUsage, Temperatures, Timestamp,
};

use crate::phase;
use crate::ports::{
    BoxReport, InfoReport, LightReport, MultiColorBoxReport, PrintReport, PrintStartedReport, SlotReport,
    TemperatureReport,
};
use crate::profiles::Library;

/// Raw slot statuses. 5 was seen on loaded slots. Any value but these two
/// reads as `unknown`.
const SLOT_LOADED: i64 = 5;
const SLOT_EMPTY: i64 = 4;
/// The toolhead unit's box id. The Kobra X reports its four slots there.
const TOOLHEAD_BOX: i64 = -1;
const FEED_LOADED: i64 = 10;
const FEED_UNLOADED: i64 = 11;

/// What a report says about a print, for matching it to a job (api/events.md §6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sighting {
    pub at: Timestamp,
    pub phase: PrinterPhase,
    pub raw_state: String,
    pub filename: Option<String>,
    /// Only `print/report` carries one.
    pub task_id: Option<String>,
    pub message: Option<String>,
    pub code: Option<i64>,
}

/// Print fields both `info/report` and `print/report` carry.
#[derive(Debug, Clone, Copy, Default)]
struct Measures {
    percent: Option<f64>,
    print_time_min: Option<i64>,
    remain_time_min: Option<i64>,
    layer: Option<i64>,
    total_layers: Option<i64>,
}

/// What the snapshot says that the printer does not report: the job's.
#[derive(Debug, Clone, Default)]
pub struct PrintContext {
    pub job_id: Option<JobId>,
    pub slicer_estimate_s: Option<u64>,
    pub layer_height_mm: Option<f64>,
    pub first_layer_height_mm: Option<f64>,
    pub pause: Option<PauseReason>,
}

/// A slot that finished loading or unloading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedDone {
    pub box_id: i32,
    pub slot_index: u8,
}

#[derive(Debug)]
pub struct Live {
    pub link: Link,
    name: Option<String>,
    firmware: Option<String>,
    phase: PrinterPhase,
    raw_state: Option<String>,
    pub filename: Option<String>,
    pub task_id: Option<String>,
    /// What the printer last reported in place of an id: `0` or `-1`.
    pub placeholder_task: Option<String>,
    progress: Option<PrintProgress>,
    temperatures: TemperatureReport,
    fan_percent: Option<u8>,
    light: LightReport,
    light_requested: Option<LightRequested>,
    speed_raw: Option<i64>,
    boxes: Vec<BoxReport>,
    pub slots_observed_at: Option<Timestamp>,
    storage: Option<StorageUsage>,
    updated_at: Timestamp,
    unknown_states: std::collections::HashSet<String>,
}

impl Live {
    pub fn new(link: Link) -> Self {
        Self {
            updated_at: link.since,
            link,
            name: None,
            firmware: None,
            phase: PrinterPhase::Unknown,
            raw_state: None,
            filename: None,
            task_id: None,
            placeholder_task: None,
            progress: None,
            temperatures: TemperatureReport::default(),
            fan_percent: None,
            light: LightReport::default(),
            light_requested: None,
            speed_raw: None,
            boxes: Vec::new(),
            slots_observed_at: None,
            storage: None,
            unknown_states: std::collections::HashSet::new(),
        }
    }

    /// The phase, or `unknown` while the link is down: whatever the printer
    /// last said may no longer hold.
    pub fn phase(&self) -> PrinterPhase {
        if self.is_online() { self.phase } else { PrinterPhase::Unknown }
    }

    pub fn is_online(&self) -> bool {
        self.link.status == LinkStatus::Online
    }

    pub fn set_link(&mut self, link: Link, now: Timestamp) {
        if link.status != LinkStatus::Online {
            self.phase = PrinterPhase::Unknown;
        }
        self.link = link;
        self.updated_at = now;
    }

    pub fn info(&mut self, report: &InfoReport, at: Timestamp) -> Option<Sighting> {
        self.updated_at = at;
        keep(&mut self.name, &report.printer_name);
        keep(&mut self.firmware, &report.firmware_version);
        self.merge_temperatures(&report.temperatures);
        self.fan_percent = report.fan_speed_pct.map(percent).or(self.fan_percent);
        self.speed_raw = report.print_speed_mode.or(self.speed_raw);

        // The device flag (`busy`/`free`) would hide `paused`, so it only
        // counts when the project says nothing.
        let project = report.project.clone().unwrap_or_default();
        let (raw, from_project) = match (&project.state, &report.device_state) {
            (Some(state), _) => (state, true),
            (None, Some(device)) => (device, false),
            (None, None) => return None,
        };
        let phase = self.known_phase(raw)?;
        if !from_project && phase == PrinterPhase::Busy && phase::is_printing(self.phase) {
            return None;
        }
        let filename = project.filename.filter(|f| !f.is_empty());
        let measures = Measures {
            percent: project.progress_percent,
            print_time_min: project.print_time_min,
            remain_time_min: project.remain_time_min,
            layer: project.curr_layer,
            total_layers: project.total_layers,
        };
        let task_id = self.named_task(project.task_id);
        Some(self.observe(phase, raw, filename, task_id, measures, (None, None), at))
    }

    /// `None` for an ACK-shaped report: no state, no change.
    pub fn print(&mut self, report: &PrintReport, at: Timestamp) -> Option<Sighting> {
        self.updated_at = at;
        self.speed_raw = report.print_speed_mode.or(self.speed_raw);
        let raw = report.state.as_deref()?;
        let phase = self.known_phase(raw)?;
        let measures = Measures {
            percent: report.progress_percent,
            print_time_min: report.print_time_min,
            remain_time_min: report.remain_time_min,
            layer: report.curr_layer,
            total_layers: report.total_layers,
        };
        let filename = report.filename.clone().filter(|f| !f.is_empty());
        let reason = (report.msg.clone().filter(|m| !m.trim().is_empty()), report.code);
        let task_id = self.named_task(report.task_id.clone());
        Some(self.observe(phase, raw, filename, task_id, measures, reason, at))
    }

    /// The id of the task, if the printer gave it one. It fills the field with
    /// `0` or `-1` when no task runs, and for prints started over the network.
    fn named_task(&mut self, raw: Option<String>) -> Option<String> {
        let id = raw.filter(|id| !id.is_empty())?;
        if id == "0" || id == "-1" {
            self.placeholder_task = Some(id);
            return None;
        }
        Some(id)
    }

    /// An unknown state keeps the phase and is logged once.
    fn known_phase(&mut self, raw: &str) -> Option<PrinterPhase> {
        // Sent when a target temperature or another setting changes, in any phase.
        if raw == "updated" && phase::is_printing(self.phase) {
            return Some(self.phase);
        }
        let phase = phase::from_raw(raw);
        if phase.is_none() && self.unknown_states.len() < 100 && self.unknown_states.insert(raw.to_owned()) {
            tracing::warn!(state = raw, "unknown printer state; keeping the current phase");
        }
        phase
    }

    #[expect(clippy::too_many_arguments, reason = "one call per report kind, all fields of one report")]
    fn observe(
        &mut self,
        phase: PrinterPhase,
        raw: &str,
        filename: Option<String>,
        task_id: Option<String>,
        measures: Measures,
        (message, code): (Option<String>, Option<i64>),
        at: Timestamp,
    ) -> Sighting {
        let changes_task = task_id.is_some() && self.task_id.is_some() && task_id != self.task_id;
        let changes_file = filename.is_some() && filename != self.filename;
        let is_new_print = !phase::is_printing(self.phase) || changes_task || changes_file;
        if !phase::is_printing(phase) {
            // A finished print's leftovers do not come back.
            self.progress = None;
        } else {
            if is_new_print && self.progress.is_some() && (changes_task || changes_file) {
                self.progress = None;
            }
            self.measure(phase, measures);
        }
        self.phase = phase;
        self.raw_state = Some(raw.to_owned());
        keep(&mut self.filename, &filename);
        if is_new_print && phase::is_printing(phase) {
            self.task_id = task_id.clone();
        } else {
            keep(&mut self.task_id, &task_id);
        }
        Sighting { at, phase, raw_state: raw.to_owned(), filename, task_id, message, code }
    }

    fn measure(&mut self, phase: PrinterPhase, measures: Measures) {
        let progress = self.progress.get_or_insert(PrintProgress {
            fraction: 0.0,
            layer: None,
            total_layers: None,
            elapsed_s: None,
            remaining_s: None,
            slicer_estimate_s: None,
            z_mm_estimated: None,
        });
        let count = |value: Option<i64>| value.and_then(|v| u32::try_from(v).ok());
        let seconds = |minutes: Option<i64>| minutes.and_then(|m| u64::try_from(m).ok()).map(|m| m * 60);
        progress.elapsed_s = seconds(measures.print_time_min).or(progress.elapsed_s);
        progress.remaining_s = seconds(measures.remain_time_min).or(progress.remaining_s);
        progress.total_layers = count(measures.total_layers).filter(|n| *n > 0).or(progress.total_layers);
        // Preparation steps report their own progress, which would make the
        // print's jump back and forth.
        if phase != PrinterPhase::Preparing {
            if let Some(percent) = measures.percent.filter(|p| p.is_finite()) {
                progress.fraction = (percent / 100.0).clamp(0.0, 1.0);
            }
            progress.layer = count(measures.layer).or(progress.layer);
        }
    }

    pub fn temperature(&mut self, report: &TemperatureReport, at: Timestamp) {
        self.updated_at = at;
        self.merge_temperatures(report);
    }

    fn merge_temperatures(&mut self, report: &TemperatureReport) {
        let current = &mut self.temperatures;
        current.nozzle_current = report.nozzle_current.or(current.nozzle_current);
        current.nozzle_target = report.nozzle_target.or(current.nozzle_target);
        current.bed_current = report.bed_current.or(current.bed_current);
        current.bed_target = report.bed_target.or(current.bed_target);
    }

    pub fn light(&mut self, report: &LightReport, at: Timestamp) {
        self.updated_at = at;
        self.light.on = report.on.or(self.light.on);
        self.light.brightness_percent = report.brightness_percent.or(self.light.brightness_percent);
        self.light_requested = None;
    }

    pub fn request_light(&mut self, request: LightRequested) {
        self.light_requested = Some(request);
    }

    pub fn withdraw_light_request(&mut self) {
        self.light_requested = None;
    }

    /// The brightness a light command without one keeps.
    pub fn brightness(&self) -> u8 {
        self.light.brightness_percent.map_or(100, percent)
    }

    pub fn print_started(&mut self, report: &PrintStartedReport, at: Timestamp) {
        const MB: u64 = 1024 * 1024;
        self.updated_at = at;
        if let (Some(total), Some(used)) = (report.storage_total_mb, report.storage_used_mb) {
            self.storage = Some(StorageUsage { total_bytes: total * MB, used_bytes: used * MB });
        }
    }

    /// Folds the slots in and returns the feeds that just ended.
    pub fn boxes(&mut self, report: &MultiColorBoxReport, at: Timestamp) -> Vec<FeedDone> {
        self.updated_at = at;
        let ended = |unit: &BoxReport| {
            let feed = unit.feed?;
            matches!(feed.current_status, Some(FEED_LOADED | FEED_UNLOADED)).then_some(())?;
            Some(FeedDone { box_id: i32::try_from(unit.id).ok()?, slot_index: u8::try_from(feed.slot_index?).ok()? })
        };
        let known = !self.boxes.is_empty();
        let done = report
            .boxes
            .iter()
            .filter(|unit| {
                // Only the change to "done" counts: the poll repeats it.
                let before = self.boxes.iter().find(|b| b.id == unit.id).and_then(|b| b.feed?.current_status);
                known && before != unit.feed.and_then(|f| f.current_status)
            })
            .filter_map(ended)
            .collect();
        for unit in &report.boxes {
            match self.boxes.iter_mut().find(|b| b.id == unit.id) {
                Some(known) => {
                    let slots =
                        if unit.slots.is_empty() { std::mem::take(&mut known.slots) } else { unit.slots.clone() };
                    *known = BoxReport { slots, ..unit.clone() };
                }
                None => self.boxes.push(unit.clone()),
            }
        }
        if report.boxes.iter().any(|b| !b.slots.is_empty()) {
            self.slots_observed_at = Some(at);
        }
        done
    }

    /// The unit that feeds the toolhead. ACE units beside it are ignored;
    /// without a toolhead unit, the one with the lowest id takes its place.
    fn unit(&self) -> Option<&BoxReport> {
        self.boxes.iter().find(|b| b.id == TOOLHEAD_BOX).or_else(|| self.boxes.iter().min_by_key(|b| b.id))
    }

    pub fn box_id(&self) -> i32 {
        self.unit().and_then(|b| i32::try_from(b.id).ok()).unwrap_or(TOOLHEAD_BOX as i32)
    }

    fn mode(&self) -> FilamentMode {
        let toolhead = self.boxes.iter().any(|b| b.id == TOOLHEAD_BOX);
        match (toolhead, self.boxes.iter().any(|b| b.id >= 0)) {
            (true, true) => FilamentMode::AceHub,
            (false, true) => FilamentMode::AceDirect,
            _ => FilamentMode::Toolhead,
        }
    }

    /// The slots with their profiles. `chosen` gives the user's profile per slot.
    pub fn slots(&self, library: &Library, chosen: &[(u8, String)]) -> Vec<FilamentSlot> {
        let Some(unit) = self.unit() else { return Vec::new() };
        let active = self.active_slot();
        let mut slots: Vec<FilamentSlot> = unit
            .slots
            .iter()
            .filter_map(|raw| {
                let index = u8::try_from(raw.index).ok()?;
                let chosen = chosen.iter().find(|(slot, _)| *slot == index).map(|(_, id)| id.as_str());
                Some(project_slot(raw, index, unit, active, library, chosen))
            })
            .collect();
        slots.sort_by_key(|s| s.index);
        slots
    }

    fn active_slot(&self) -> Option<u8> {
        self.unit()?.loaded_slot.and_then(|slot| u8::try_from(slot).ok())
    }

    pub fn filament(&self, library: &Library, chosen: &[(u8, String)]) -> FilamentSlots {
        FilamentSlots {
            mode: self.mode(),
            active_slot: self.active_slot(),
            slots: self.slots(library, chosen),
            observed_at: self.slots_observed_at.unwrap_or(self.updated_at),
        }
    }

    pub fn snapshot(&self, library: &Library, chosen: &[(u8, String)], print: &PrintContext) -> PrinterState {
        let phase = self.phase();
        let progress = self.progress.clone().map(|progress| PrintProgress {
            slicer_estimate_s: print.slicer_estimate_s,
            z_mm_estimated: progress.layer.filter(|n| *n > 0).and_then(|layer| {
                let height = print.layer_height_mm?;
                let z = print.first_layer_height_mm.unwrap_or(height) + f64::from(layer - 1) * height;
                Some((z * 1000.0).round() / 1000.0)
            }),
            ..progress
        });
        let heater = |current, target| Heater { current, target };
        PrinterState {
            link: self.link.clone(),
            printer: PrinterInfo {
                name: self.name.clone().unwrap_or_else(|| PRINTER_MODEL.to_owned()),
                model: PRINTER_MODEL.to_owned(),
                firmware_version: self.firmware.clone(),
                phase,
                raw_state: self.raw_state.clone(),
                preparation_step: self.raw_state.clone().filter(|_| phase == PrinterPhase::Preparing),
            },
            active_job_id: print.job_id.clone(),
            progress,
            temperatures: Temperatures {
                nozzle: heater(self.temperatures.nozzle_current, self.temperatures.nozzle_target),
                bed: heater(self.temperatures.bed_current, self.temperatures.bed_target),
            },
            fan: Fan { part_cooling_percent: self.fan_percent },
            light: Light {
                on: self.light.on,
                brightness_percent: self.light.brightness_percent.map(percent),
                requested: self.light_requested.clone(),
            },
            speed_mode: SpeedModeState {
                mode: self.speed_raw.and_then(SpeedMode::from_wire_value),
                raw: self.speed_raw,
            },
            filament: FilamentState {
                mode: self.mode(),
                active_slot: self.active_slot(),
                slots: self.slots(library, chosen),
            },
            storage: self.storage,
            pause: print.pause.clone(),
            updated_at: self.updated_at,
        }
    }

    pub fn storage(&self) -> Option<StorageUsage> {
        self.storage
    }

    /// The print's progress, for its job row.
    pub fn progress(&self) -> Option<&PrintProgress> {
        self.progress.as_ref()
    }
}

fn project_slot(
    raw: &SlotReport,
    index: u8,
    unit: &BoxReport,
    active: Option<u8>,
    library: &Library,
    chosen: Option<&str>,
) -> FilamentSlot {
    let status = match raw.status {
        Some(SLOT_LOADED) => SlotStatus::Loaded,
        Some(SLOT_EMPTY) => SlotStatus::Empty,
        _ => SlotStatus::Unknown,
    };
    let is_loaded = status == SlotStatus::Loaded;
    let material = raw.material.clone().filter(|m| !m.trim().is_empty());
    let feed = unit.feed.unwrap_or_default();
    let is_feeding = !matches!(feed.current_status, None | Some(-1 | FEED_LOADED | FEED_UNLOADED));
    let activity = match feed.feed_type {
        _ if !is_feeding || !is_loaded => SlotActivity::Idle,
        Some(1) if feed.slot_index == Some(i64::from(index)) => SlotActivity::Loading,
        // During a swap the target is reported at once, while the slot in the
        // toolhead is still being pulled back.
        Some(1) if active == Some(index) => SlotActivity::Unloading,
        Some(2) if feed.slot_index == Some(i64::from(index)) => SlotActivity::Unloading,
        _ => SlotActivity::Idle,
    };
    FilamentSlot {
        index,
        status,
        raw_status: raw.status,
        material_family: material.as_deref().map(|m| library.slot_family(m)),
        color: raw.color.map(|[r, g, b]| ColorHex::from_rgb(r, g, b)),
        sku: raw.sku.clone().filter(|s| !s.is_empty()),
        remaining_percent: raw.consumables_percent,
        spool_weight_g: raw.weight_g,
        profile: material.as_deref().filter(|_| is_loaded).map(|m| library.for_slot(m, chosen)),
        material,
        activity,
        is_active: active == Some(index),
    }
}

fn keep(field: &mut Option<String>, reported: &Option<String>) {
    if let Some(value) = reported.as_ref().filter(|v| !v.is_empty()) {
        *field = Some(value.clone());
    }
}

fn percent(value: i64) -> u8 {
    value.clamp(0, 100) as u8
}

#[cfg(test)]
mod tests {
    use kx_types::LinkReason;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ports::{FeedStatus, ProjectReport};

    fn at(ms: i64) -> Timestamp {
        Timestamp::from_unix_millis(ms).unwrap()
    }

    fn online() -> Live {
        Live::new(Link { status: LinkStatus::Online, reason: None, since: at(0), message: None })
    }

    fn snapshot(live: &Live) -> PrinterState {
        live.snapshot(&Library::default(), &[], &PrintContext::default())
    }

    fn print(state: &str, percent: f64) -> PrintReport {
        PrintReport {
            state: Some(state.into()),
            filename: Some("x.gcode".into()),
            progress_percent: Some(percent),
            print_time_min: Some(10),
            remain_time_min: Some(5),
            curr_layer: Some(20),
            total_layers: Some(100),
            task_id: Some("77".into()),
            ..PrintReport::default()
        }
    }

    fn info(project: &str, device: &str, percent: f64) -> InfoReport {
        InfoReport {
            device_state: Some(device.into()),
            project: Some(ProjectReport {
                state: Some(project.into()),
                filename: Some("x.gcode".into()),
                progress_percent: Some(percent),
                ..ProjectReport::default()
            }),
            ..InfoReport::default()
        }
    }

    /// Neither a raw state nobody knows nor a bare ACK moves the phase.
    #[test]
    fn unknown_states_and_acks_change_no_phase() {
        let mut live = online();
        live.print(&print("printing", 10.0), at(1));
        assert_eq!(live.print(&print("weird", 10.0), at(2)), None);
        assert_eq!(live.print(&PrintReport { code: Some(0), ..PrintReport::default() }, at(3)), None);
        assert_eq!(live.phase(), PrinterPhase::Printing);
    }

    /// Minutes become seconds and percent a fraction; a preparation step's
    /// own progress is not the print's.
    #[test]
    fn units_convert_and_progress_freezes_while_preparing() {
        let mut live = online();
        live.print(&print("printing", 42.0), at(1));
        let progress = snapshot(&live).progress.unwrap();
        assert_eq!((progress.fraction, progress.elapsed_s, progress.remaining_s), (0.42, Some(600), Some(300)));
        live.print(&print("nozzle_heating", 95.0), at(2));
        let state = snapshot(&live);
        assert_eq!(state.progress.unwrap().fraction, 0.42);
        assert_eq!(state.printer.preparation_step.as_deref(), Some("nozzle_heating"));
    }

    /// The project's state wins over the device flag, and the reports that
    /// still name a finished print bring no progress back.
    #[test]
    fn the_project_state_wins_and_a_finished_print_leaves_no_progress() {
        let mut live = online();
        live.info(&info("paused", "busy", 40.0), at(1));
        assert_eq!(live.phase(), PrinterPhase::Paused);
        live.info(&InfoReport { device_state: Some("busy".into()), ..InfoReport::default() }, at(2));
        assert_eq!(live.phase(), PrinterPhase::Paused, "the device flag does not hide a pause");
        live.print(&print("finished", 100.0), at(3));
        live.info(&info("finished", "free", 100.0), at(4));
        assert_eq!(snapshot(&live).progress, None);
    }

    #[test]
    fn a_changed_setting_keeps_the_phase() {
        let mut live = online();
        for state in ["printing", "paused"] {
            live.print(&print(state, 10.0), at(1));
            let before = live.phase();
            live.print(&print("updated", 10.0), at(2));
            assert_eq!(live.phase(), before);
        }
    }

    #[test]
    fn a_new_print_starts_from_zero() {
        let mut live = online();
        live.print(&print("printing", 90.0), at(1));
        let next = PrintReport { task_id: Some("78".into()), ..print("preheating", 50.0) };
        live.print(&next, at(2));
        assert_eq!(snapshot(&live).progress.unwrap().fraction, 0.0);
    }

    #[test]
    fn the_phase_is_unknown_while_the_link_is_down() {
        let mut live = online();
        live.print(&print("printing", 10.0), at(1));
        let down =
            Link { status: LinkStatus::Offline, reason: Some(LinkReason::Unreachable), since: at(2), message: None };
        live.set_link(down, at(2));
        assert_eq!(snapshot(&live).printer.phase, PrinterPhase::Unknown);
    }

    /// A command is a request until the printer reports.
    #[test]
    fn a_light_command_does_not_change_the_light() {
        let mut live = online();
        live.request_light(LightRequested { on: true, brightness_percent: 80, at: at(1) });
        let light = snapshot(&live).light;
        assert_eq!((light.on, light.requested.is_some()), (None, true));
        live.light(&LightReport { on: Some(true), brightness_percent: Some(80) }, at(2));
        let light = snapshot(&live).light;
        assert_eq!((light.on, light.brightness_percent, light.requested), (Some(true), Some(80), None));
    }

    fn slot_report(index: i64, status: i64) -> SlotReport {
        SlotReport {
            index,
            material: Some("PLA".into()),
            color: Some([117, 120, 123]),
            status: Some(status),
            ..SlotReport::default()
        }
    }

    fn unit(feed: Option<(i64, i64, i64)>) -> MultiColorBoxReport {
        MultiColorBoxReport {
            boxes: vec![BoxReport {
                id: -1,
                loaded_slot: Some(1),
                feed: feed.map(|(current_status, slot_index, feed_type)| FeedStatus {
                    current_status: Some(current_status),
                    slot_index: Some(slot_index),
                    feed_type: Some(feed_type),
                }),
                slots: vec![slot_report(0, 5), slot_report(1, 5), slot_report(2, 4), slot_report(3, 7)],
            }],
        }
    }

    /// Four slots under box id -1, as the Kobra X reports them.
    #[test]
    fn slots_project_from_the_toolhead_unit() {
        let mut live = online();
        live.boxes(&unit(None), at(1));
        let filament = snapshot(&live).filament;
        assert_eq!((filament.mode, filament.active_slot), (FilamentMode::Toolhead, Some(1)));
        let statuses: Vec<_> = filament.slots.iter().map(|s| s.status).collect();
        assert_eq!(statuses, [SlotStatus::Loaded, SlotStatus::Loaded, SlotStatus::Empty, SlotStatus::Unknown]);
        let first = &filament.slots[0];
        assert_eq!(first.color.unwrap().to_string(), "#75787B");
        assert_eq!(first.profile.as_ref().unwrap().name, "Generic PLA");
        assert!(filament.slots[2].profile.is_none() && filament.slots[1].is_active);
    }

    #[test]
    fn a_feed_reports_its_end_once() {
        let mut live = online();
        assert_eq!(live.boxes(&unit(Some((10, 0, 1))), at(1)), [], "a feed that ended before the bridge started");
        live.boxes(&unit(Some((3, 0, 1))), at(2));
        let slots = snapshot(&live).filament.slots;
        assert_eq!((slots[0].activity, slots[1].activity), (SlotActivity::Loading, SlotActivity::Unloading));
        assert_eq!(live.boxes(&unit(Some((10, 0, 1))), at(3)), [FeedDone { box_id: -1, slot_index: 0 }]);
        assert_eq!(live.boxes(&unit(Some((10, 0, 1))), at(4)), [], "the poll repeats the last status");
    }
}
