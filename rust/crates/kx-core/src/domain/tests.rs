//! Jobs, errors and events against printer reports, with time passed in.

use kx_types::{
    EventPayload, EventsPage, EventsQuery, EventsStart, FilamentPreset, FileKind, GcodeMetadata, JobListState,
    JobsQuery, OriginFilter, PaintSlot, PresetCatalog, PrintConfirmation, ProcessPreset,
};
use pretty_assertions::assert_eq;

use super::*;
use crate::ports::{BoxReport, InfoReport, MultiColorBoxReport, PrintReport, ProjectReport, RequestId, SlotReport};
use crate::store::FileRow;

#[allow(dead_code)]
#[path = "../../../kx-types/tests/support/mod.rs"]
mod contract;

struct Bench {
    domain: Domain,
    now: Timestamp,
    requests: u32,
}

fn link(status: LinkStatus, reason: Option<LinkReason>, since: Timestamp) -> Link {
    Link { status, reason, since, message: None }
}

fn gcode_file(seed: u8, filename: &str, paints: Vec<Paint>) -> StoredFile {
    StoredFile {
        id: FileId::from_sha256([seed; 32]),
        kind: FileKind::Gcode,
        filename: filename.to_owned(),
        size_bytes: 1234,
        uploaded_at: Timestamp::from_unix_millis(0).unwrap(),
        has_thumbnail: false,
        metadata: FileMetadata::Gcode(GcodeMetadata {
            printer_model: None,
            process_preset: Some("Balanced Fast 0.20 @Kobra X".into()),
            estimated_duration_s: Some(12_900),
            layer_height_mm: Some(0.2),
            first_layer_height_mm: Some(0.2),
            layer_count: Some(100),
            paints,
            total_grams: None,
            objects: Vec::new(),
        }),
    }
}

fn paint(paint_index: u32, color: &str) -> Paint {
    let color = kx_types::ColorHex::parse(color).ok();
    Paint { paint_index, material: Some("PLA".into()), color, used: true, grams: None }
}

impl Bench {
    /// Online and idle, with PLA in all four slots.
    fn new() -> Self {
        let now = Timestamp::parse("2026-12-23T18:00:00Z").unwrap();
        let store = Store::open_in_memory().unwrap();
        let domain = Domain::new(store, link(LinkStatus::Connecting, None, now), now).unwrap();
        let mut bench = Self { domain, now, requests: 0 };
        bench.online();
        bench.slots(&[("PLA", 5), ("PLA", 5), ("PLA", 5), ("PLA", 5)]);
        bench.info("free", None);
        bench
    }

    fn advance(&mut self, seconds: u64) {
        self.now = self.now.saturating_add(Duration::from_secs(seconds));
        self.domain.tick(self.now).unwrap();
    }

    fn online(&mut self) {
        self.domain.on_link(link(LinkStatus::Online, None, self.now), self.now).unwrap();
    }

    fn offline(&mut self) {
        let down = link(LinkStatus::Connecting, Some(LinkReason::SessionDropped), self.now);
        self.domain.on_link(down, self.now).unwrap();
    }

    fn report(&mut self, report: Report) {
        self.now = self.now.saturating_add(Duration::from_millis(10));
        self.domain.on_report(&Inbound { received_at: self.now, msgid: None, report }, self.now).unwrap();
    }

    fn slots(&mut self, slots: &[(&str, i64)]) {
        const COLORS: [[u8; 3]; 4] = [[117, 120, 123], [255, 127, 50], [158, 166, 180], [33, 39, 33]];
        let slots = slots.iter().zip(COLORS).enumerate().map(|(i, ((material, status), color))| SlotReport {
            index: i as i64,
            material: Some((*material).to_owned()),
            color: Some(color),
            status: Some(*status),
            ..SlotReport::default()
        });
        let boxes = vec![BoxReport { id: -1, slots: slots.collect(), ..BoxReport::default() }];
        self.report(Report::MultiColorBox(MultiColorBoxReport { boxes }));
    }

    fn info(&mut self, state: &str, filename: Option<&str>) {
        let project = ProjectReport {
            state: Some(state.into()),
            filename: filename.map(str::to_owned),
            ..ProjectReport::default()
        };
        self.report(Report::Info(InfoReport { project: Some(project), ..InfoReport::default() }));
    }

    fn print_report(&self, state: &str, filename: &str, task: &str) -> PrintReport {
        PrintReport {
            state: Some(state.into()),
            filename: Some(filename.into()),
            task_id: Some(task.into()),
            progress_percent: Some(41.0),
            remain_time_min: Some(126),
            ..PrintReport::default()
        }
    }

    fn print(&mut self, state: &str, filename: &str, task: &str) {
        self.report(Report::Print(self.print_report(state, filename, task)));
    }

    fn add_file(&mut self, file: &StoredFile) {
        self.domain.store.put_file(&FileRow { file: file.clone(), printer_filename: None }, None).unwrap();
    }

    fn create(&mut self, surface: Surface, file: &StoredFile) -> Job {
        self.add_file(file);
        let request = JobCreate::new(file.id.clone());
        self.domain.create_job(surface, &request, &catalog(), &settings(), self.now).unwrap().0
    }

    fn accept(&mut self, surface: Surface, id: &JobId, body: &PrintRequest) -> CoreResult<AcceptedPrint> {
        self.domain.accept_print(id, StartRequest::Confirmed(surface, body), self.now)
    }

    /// Prints a job whose file is already on the printer.
    fn start(&mut self, surface: Surface, id: &JobId) -> (Job, String) {
        let accepted = self.accept(surface, id, &confirmed(surface)).unwrap();
        self.publish(&accepted)
    }

    fn publish(&mut self, accepted: &AcceptedPrint) -> (Job, String) {
        let (_, baseline) = self.domain.build_start(&accepted.job_id, true, "").unwrap();
        self.requests += 1;
        let sent = self.sent();
        let job = self.domain.commit_start(accepted, baseline, &sent, self.now).unwrap();
        (job, accepted.printer_filename.clone())
    }

    fn sent(&self) -> SentCommand {
        SentCommand {
            request_id: RequestId(format!("req-{}", self.requests)),
            command: "print/start",
            sent_at: self.now,
        }
    }

    /// A job of ours that is printing, its printer filename and task `T1`.
    fn printing(&mut self) -> (JobId, String) {
        let job = self.create(Surface::Mcp, &gcode_file(1, "x.gcode", vec![paint(0, "#75787B")]));
        let (job, name) = self.start(Surface::Mcp, &job.id);
        self.print("printing", &name, "T1");
        assert_eq!(self.status(&job.id), JobStatus::Printing);
        (job.id, name)
    }

    fn job(&self, id: &JobId) -> Job {
        self.domain.job(id).unwrap().0
    }

    fn status(&self, id: &JobId) -> JobStatus {
        self.job(id).status
    }

    fn jobs(&self) -> Vec<Job> {
        self.domain.store.list_jobs(&JobsQuery::default()).unwrap().jobs
    }

    fn page(&self, query: &EventsQuery) -> EventsPage {
        self.domain.store.events_page(query, self.now, false).unwrap()
    }

    /// Every event since the beginning, checked against the contract's
    /// schema.
    fn log(&self) -> Vec<String> {
        let page = self.page(&EventsQuery { start: EventsStart::Oldest, limit: 1000, ..EventsQuery::default() });
        page.events
            .iter()
            .map(|entry| {
                let errors = contract::schema_file_errors("event.json", &serde_json::to_value(entry).unwrap());
                assert_eq!(errors, Vec::<String>::new());
                match &entry.payload {
                    EventPayload::PrintJob(e) => format!("{} {}", e.origin, e.status),
                    EventPayload::PrinterError(e) => format!("{} {}", e.kind, e.state),
                }
            })
            .collect()
    }
}

fn settings() -> kx_types::SettingsCatalog {
    kx_types::SettingsCatalog { process: Vec::new(), filament: Vec::new(), presets: kx_types::PresetValues::default() }
}

fn catalog() -> PresetCatalog {
    let process = |id: &str, is_default| ProcessPreset { id: id.into(), layer_height_mm: 0.2, is_default };
    PresetCatalog {
        revision: "test".into(),
        printer: "Kobra X".into(),
        default_process: kx_types::DEFAULT_PROCESS_PRESET.into(),
        process: vec![process(kx_types::DEFAULT_PROCESS_PRESET, true), process("Quality 0.12 @Kobra X", false)],
        filament: vec![FilamentPreset { id: "Anycubic PLA KX".into(), material_family: "PLA".into() }],
    }
}

fn confirmed(surface: Surface) -> PrintRequest {
    let via = if surface == Surface::Ui { "ui_dialog" } else { "mcp_elicitation" };
    PrintRequest {
        confirmation: Some(PrintConfirmation {
            bed_clear: Some(true),
            plate_in_place: Some(true),
            confirmed_via: Some(via.into()),
        }),
        ..PrintRequest::default()
    }
}

fn grey_job(bench: &mut Bench, seed: u8) -> Job {
    bench.create(Surface::Ui, &gcode_file(seed, "x.gcode", vec![paint(0, "#75787B")]))
}

/// The refusals of jobs.md §3, one case each.
#[test]
fn a_print_needs_a_confirmation_from_its_own_surface() {
    let mut bench = Bench::new();
    let job = grey_job(&mut bench, 1);
    let code = |bench: &mut Bench, surface, body: &PrintRequest| bench.accept(surface, &job.id, body).unwrap_err().code;

    let mut body = PrintRequest::default();
    assert_eq!(code(&mut bench, Surface::Ui, &body), ProblemCode::ConfirmationRequired);
    body.confirmation =
        Some(PrintConfirmation { plate_in_place: None, ..confirmed(Surface::Ui).confirmation.unwrap() });
    assert_eq!(code(&mut bench, Surface::Ui, &body), ProblemCode::ConfirmationRequired);
    assert_eq!(code(&mut bench, Surface::Mcp, &confirmed(Surface::Ui)), ProblemCode::ValidationFailed);
    let forged =
        PrintConfirmation { confirmed_via: Some("orca_click".into()), ..confirmed(Surface::Ui).confirmation.unwrap() };
    body.confirmation = Some(forged);
    assert_eq!(code(&mut bench, Surface::Ui, &body), ProblemCode::ValidationFailed);
    let with_slice = PrintRequest { slice_id: Some("s1".into()), ..confirmed(Surface::Ui) };
    assert_eq!(code(&mut bench, Surface::Ui, &with_slice), ProblemCode::ValidationFailed, "a G-code job has no slice");
    let skips = PrintRequest { skip_objects: Some(vec!["a".into()]), ..confirmed(Surface::Ui) };
    assert_eq!(code(&mut bench, Surface::Ui, &skips), ProblemCode::ValidationFailed);

    bench.offline();
    assert_eq!(code(&mut bench, Surface::Ui, &confirmed(Surface::Ui)), ProblemCode::PrinterOffline);
    bench.online();
    bench.info("auto_leveling", Some("other.gcode"));
    assert_eq!(code(&mut bench, Surface::Ui, &confirmed(Surface::Ui)), ProblemCode::PrinterBusy);
    assert_eq!(bench.status(&job.id), JobStatus::Ready);
}

/// A second request while the first is still talking to the printer.
#[test]
fn only_one_print_starts_at_a_time() {
    let mut bench = Bench::new();
    let (first, second) = (grey_job(&mut bench, 1), grey_job(&mut bench, 2));
    let accepted = bench.accept(Surface::Ui, &first.id, &confirmed(Surface::Ui)).unwrap();
    let refused = bench.accept(Surface::Ui, &second.id, &confirmed(Surface::Ui)).unwrap_err();
    assert_eq!(refused.code, ProblemCode::JobConflict);
    assert_eq!(bench.domain.discard(&first.id, false, bench.now).unwrap_err().code, ProblemCode::JobConflict);
    bench.publish(&accepted);
    let refused = bench.accept(Surface::Ui, &second.id, &confirmed(Surface::Ui)).unwrap_err();
    assert_eq!(refused.code, ProblemCode::JobConflict);
}

#[test]
fn the_slice_the_user_reviewed_must_be_the_current_one() {
    let mut bench = Bench::new();
    let gcode = gcode_file(9, "cube.gcode", vec![paint(0, "#75787B")]);
    bench.add_file(&gcode);
    let model = StoredFile {
        kind: FileKind::ModelStl,
        filename: "cube.stl".into(),
        metadata: FileMetadata::Model(kx_types::ModelMetadata { plates: 1, paints: Vec::new() }),
        ..gcode_file(3, "", Vec::new())
    };
    bench.add_file(&model);
    let grey = MaterialRequest {
        paint_index: None,
        material: "PLA".into(),
        color: kx_types::ColorHex::parse("#808080").ok(),
        slot_index: None,
    };
    let mut request = JobCreate::new(model.id.clone());
    let refused = bench.domain.create_job(Surface::Mcp, &request, &catalog(), &settings(), bench.now).unwrap_err();
    assert_eq!(refused.field_errors[0].pointer, "/materials");
    request.materials = Some(vec![grey]);
    let (job, task) = bench.domain.create_job(Surface::Mcp, &request, &catalog(), &settings(), bench.now).unwrap();
    let task = task.unwrap();
    // The default preset, and the filament the mapping chose.
    assert_eq!(task.process_preset, "Balanced Fast 0.20 @Kobra X");
    assert_eq!((task.filaments[0].preset.as_str(), task.warnings.len()), ("Anycubic PLA KX", 0));
    assert_eq!((job.status, job.name.as_str()), (JobStatus::Slicing, "cube"));

    let slice = SliceResult {
        slice_id: "s1".into(),
        gcode_file_id: gcode.id.clone(),
        process_preset: None,
        filament_presets: Vec::new(),
        presets_revision: None,
        slicer_version: None,
        estimated_duration_s: Some(60),
        total_grams: None,
        paints: Vec::new(),
        layer_count: None,
        layer_height_mm: None,
        sliced_at: bench.now,
        warnings: Vec::new(),
    };
    bench.domain.slice_done(&job.id, Ok((slice, vec![paint(0, "#808080")])), bench.now).unwrap();
    let mut body = confirmed(Surface::Mcp);
    assert_eq!(bench.accept(Surface::Mcp, &job.id, &body).unwrap_err().code, ProblemCode::ValidationFailed);
    body.slice_id = Some("s0".into());
    assert_eq!(bench.accept(Surface::Mcp, &job.id, &body).unwrap_err().code, ProblemCode::SliceMismatch);
    body.slice_id = Some("s1".into());
    assert_eq!(bench.accept(Surface::Mcp, &job.id, &body).unwrap().gcode.id, gcode.id);
}

#[test]
fn an_open_mapping_needs_a_slot_and_a_changed_slot_is_refused() {
    let mut bench = Bench::new();
    let job = bench.create(Surface::Ui, &gcode_file(1, "x.gcode", vec![paint(0, "#FFFFFF")]));
    let mut body = confirmed(Surface::Ui);
    assert_eq!(bench.accept(Surface::Ui, &job.id, &body).unwrap_err().code, ProblemCode::MappingUnresolved);
    body.slot_mapping = Some(vec![PaintSlot { paint_index: 0, slot_index: 9 }]);
    assert_eq!(bench.accept(Surface::Ui, &job.id, &body).unwrap_err().code, ProblemCode::ValidationFailed);
    body.slot_mapping = Some(vec![PaintSlot { paint_index: 0, slot_index: 2 }]);
    bench.slots(&[("PLA", 5), ("PLA", 5), ("PETG", 5), ("PLA", 5)]);
    assert_eq!(bench.accept(Surface::Ui, &job.id, &body).unwrap_err().code, ProblemCode::SlotsChanged);
    bench.slots(&[("PLA", 5), ("PLA", 5), ("PLA", 5), ("PLA", 5)]);
    bench.accept(Surface::Ui, &job.id, &body).unwrap();
    let (start, _) = bench.domain.build_start(&job.id, true, "http://localhost:7125/serve/").unwrap();
    assert_eq!(start.ams_box_mapping[0].ams_index, 2);
    assert_eq!(start.printer_filename, "x-01010101.gcode");
    assert_eq!(start.url, "http://localhost:7125/serve/x-01010101.gcode");
}

/// A whole print, created in the UI and ordered through the MCP.
#[test]
fn a_print_follows_the_printer_and_carries_the_origin_of_who_ordered_it() {
    let mut bench = Bench::new();
    let job = grey_job(&mut bench, 1);
    let (_, name) = bench.start(Surface::Mcp, &job.id);
    bench.advance(30);
    bench.print("preheating", &name, "T1");
    bench.print("nozzle_heating", &name, "T1");
    bench.print("printing", &name, "T1");
    let (_, pause) = bench.domain.control(&job.id, Control::Pause).unwrap();
    assert_eq!(pause, Command::PrintPause { task_id: "T1".into() });
    assert_eq!(bench.status(&job.id), JobStatus::Printing, "only the printer moves the status");
    bench.print("paused", &name, "T1");
    bench.print("auto_leveling", &name, "T1");
    bench.print("finished", &name, "T1");
    bench.info("finished", Some(&name));
    assert_eq!(
        bench.log(),
        ["ui ready", "mcp starting", "mcp preparing", "mcp printing", "mcp paused", "mcp printing", "mcp completed"]
    );
    let done = bench.job(&job.id);
    assert_eq!((done.started_at.is_some(), done.ended_at.is_some()), (true, true));
    assert_eq!(done.confirmation.unwrap().confirmed_via, ConfirmedVia::McpElicitation);
    let query = EventsQuery { start: EventsStart::Oldest, origin: OriginFilter::Mcp, ..EventsQuery::default() };
    assert_eq!(bench.page(&query).events.len(), 6);
    assert_eq!(bench.jobs().len(), 1);
}

/// The same state arrives again and again, by poll and by push.
#[test]
fn repeated_reports_write_no_events() {
    let mut bench = Bench::new();
    let (_, name) = bench.printing();
    let before = bench.log().len();
    for _ in 0..3 {
        bench.print("printing", &name, "T1");
        bench.info("printing", Some(&name));
    }
    let paused =
        PrintReport { msg: Some("Runout".into()), code: Some(10203), ..bench.print_report("paused", &name, "T1") };
    bench.report(Report::Print(paused.clone()));
    bench.report(Report::Print(paused));
    assert_eq!(bench.log()[before..], ["mcp paused", "print_paused_by_printer raised"]);
}

/// No evidence within 90 s.
#[test]
fn a_start_nobody_confirms_fails_and_the_late_print_is_linked() {
    let mut bench = Bench::new();
    let job = grey_job(&mut bench, 1);
    let (_, name) = bench.start(Surface::Ui, &job.id);
    bench.advance(89);
    assert_eq!(bench.status(&job.id), JobStatus::Starting);
    bench.advance(1);
    let failed = bench.job(&job.id);
    assert_eq!((failed.status, failed.error.unwrap().code), (JobStatus::Failed, "print_start_unconfirmed".into()));
    assert_eq!(bench.log().last().unwrap(), "print_start_unconfirmed raised");
    bench.print("printing", &name, "T1");
    let late = &bench.jobs()[0];
    assert_eq!((late.origin, late.related_job_id.as_ref()), (JobOrigin::Printer, Some(&job.id)));
}

/// The previous print of the same file keeps being reported.
#[test]
fn a_reprint_is_not_closed_by_the_print_before_it() {
    let mut bench = Bench::new();
    let (first, name) = bench.printing();
    bench.print("finished", &name, "T1");
    bench.info("finished", Some(&name));
    assert_eq!(bench.status(&first), JobStatus::Completed);

    let again = grey_job(&mut bench, 1);
    bench.start(Surface::Ui, &again.id);
    bench.info("finished", Some(&name));
    bench.print("finished", &name, "T1");
    assert_eq!(bench.status(&again.id), JobStatus::Starting);
    bench.print("preheating", &name, "T2");
    bench.info("finished", Some(&name));
    assert_eq!(bench.status(&again.id), JobStatus::Preparing, "info/report lags behind print/report");
    bench.info("printing", Some(&name));
    bench.info("finished", Some(&name));
    assert_eq!(bench.status(&again.id), JobStatus::Completed);
    assert_eq!(bench.jobs().len(), 2);
}

/// The baseline has no task id right after a restart, so an old print that
/// names itself for the first time is not evidence.
#[test]
fn an_old_task_id_seen_late_is_not_evidence() {
    let mut bench = Bench::new();
    bench.info("finished", Some("x-01010101.gcode"));
    let job = grey_job(&mut bench, 1);
    let (_, name) = bench.start(Surface::Ui, &job.id);
    bench.print("finished", &name, "T0");
    assert_eq!(bench.status(&job.id), JobStatus::Starting);
}

/// The first evidence may already be a pause or the end. The job keeps its
/// origin, and no second job appears.
#[test]
fn a_start_can_be_seen_first_as_paused_or_cancelled() {
    for (state, status) in
        [("paused", JobStatus::Paused), ("stoped", JobStatus::Cancelled), ("failed", JobStatus::Failed)]
    {
        let mut bench = Bench::new();
        let job = grey_job(&mut bench, 1);
        let (_, name) = bench.start(Surface::Mcp, &job.id);
        let first =
            PrintReport { msg: Some("Runout".into()), code: Some(10203), ..bench.print_report(state, &name, "T1") };
        bench.report(Report::Print(first));
        let job = bench.job(&job.id);
        assert_eq!((job.status, job.origin), (status, JobOrigin::Mcp), "{state}");
        assert_eq!(bench.jobs().len(), 1);
    }
}

/// `buried/report` can be the first sign of a start.
#[test]
fn the_print_start_telemetry_confirms_a_start() {
    let mut bench = Bench::new();
    let job = grey_job(&mut bench, 1);
    let (_, name) = bench.start(Surface::Ui, &job.id);
    let started = |task: &str| {
        Report::PrintStarted(PrintStartedReport { task_name: Some(task.into()), ..PrintStartedReport::default() })
    };
    bench.report(started("other.gcode"));
    assert_eq!(bench.status(&job.id), JobStatus::Starting);
    bench.report(started(&name));
    assert_eq!(bench.status(&job.id), JobStatus::Preparing);
}

/// A print from the touchscreen is observed with origin `printer`.
#[test]
fn a_print_started_elsewhere_gets_a_job() {
    let mut bench = Bench::new();
    bench.print("printing", "touchscreen.gcode", "T9");
    let job = bench.jobs().remove(0);
    assert_eq!((job.origin, job.status, job.name.as_str()), (JobOrigin::Printer, JobStatus::Printing, "touchscreen"));
    assert_eq!(bench.domain.snapshot().active_job_id, Some(job.id.clone()));
    bench.print("stoped", "touchscreen.gcode", "T9");
    bench.info("printing", Some("touchscreen.gcode"));
    assert_eq!(bench.status(&job.id), JobStatus::Cancelled);
    assert_eq!(bench.jobs().len(), 1, "a lagging report does not start it again");
}

/// A lingering `failed` neither blocks nor closes the next print.
#[test]
fn a_failed_print_does_not_block_the_next() {
    let mut bench = Bench::new();
    let (first, name) = bench.printing();
    bench.print("failed", &name, "T1");
    assert_eq!(bench.job(&first).error.unwrap().code, "printer_failed");
    let next = grey_job(&mut bench, 1);
    bench.start(Surface::Ui, &next.id);
    bench.print("failed", &name, "T1");
    bench.info("failed", Some(&name));
    assert_eq!(bench.status(&next.id), JobStatus::Starting);
    bench.print("printing", &name, "T2");
    assert_eq!(bench.status(&next.id), JobStatus::Printing);
}

/// api/events.md §6 rule 5.
#[test]
fn another_task_replaces_the_job() {
    let mut bench = Bench::new();
    let (job, _) = bench.printing();
    bench.print("printing", "other.gcode", "T2");
    let lost = bench.job(&job);
    let successor = &bench.jobs()[0];
    assert_eq!((lost.status, lost.related_job_id.as_ref()), (JobStatus::Lost, Some(&successor.id)));
    assert_eq!((successor.origin, successor.status), (JobOrigin::Printer, JobStatus::Printing));
}

impl Bench {
    /// The bridge process dies and comes back on the same database.
    fn restart(mut self) -> Self {
        let empty = Store::open_in_memory().unwrap();
        let store = std::mem::replace(&mut self.domain.store, empty);
        self.domain = Domain::new(store, link(LinkStatus::Connecting, None, self.now), self.now).unwrap();
        self.online();
        self.slots(&[("PLA", 5), ("PLA", 5), ("PLA", 5), ("PLA", 5)]);
        self
    }
}

/// jobs.md §6, row by row.
#[test]
fn a_restart_reconciles_the_running_job() {
    for (state, same_file, expected) in [
        ("printing", true, JobStatus::Printing),
        ("paused", true, JobStatus::Paused),
        ("finished", true, JobStatus::Completed),
        ("stoped", true, JobStatus::Cancelled),
        ("failed", true, JobStatus::Failed),
        ("free", true, JobStatus::Lost),
        ("finished", false, JobStatus::Lost),
        ("printing", false, JobStatus::Lost),
    ] {
        let mut bench = Bench::new();
        let (job, name) = bench.printing();
        let mut bench = bench.restart();
        assert_eq!(bench.status(&job), JobStatus::Printing);
        bench.info(state, Some(if same_file { &name } else { "other.gcode" }));
        assert_eq!(bench.status(&job), expected, "{state} {same_file}");
    }
}

#[test]
fn a_restart_ends_uploads_and_slices_and_keeps_the_start_window() {
    let mut bench = Bench::new();
    let (upload, start) = (grey_job(&mut bench, 1), grey_job(&mut bench, 2));
    let accepted = bench.accept(Surface::Ui, &upload.id, &confirmed(Surface::Ui)).unwrap();
    bench.domain.commit_upload_first(&accepted, bench.now).unwrap();
    let mut bench = bench.restart();
    let job = bench.job(&upload.id);
    assert_eq!((job.status, job.confirmation), (JobStatus::Ready, None));
    assert_eq!(job.last_error.unwrap().code, "upload_interrupted");

    bench.info("free", None);
    bench.start(Surface::Ui, &start.id);
    bench.advance(60);
    let mut bench = bench.restart();
    bench.advance(100);
    assert_eq!(bench.status(&start.id), JobStatus::Starting, "nothing was heard since the restart");
    bench.info("free", None);
    bench.advance(1);
    assert_eq!(bench.status(&start.id), JobStatus::Failed);
}

/// The terminal report was missed while the link stayed up.
#[test]
fn a_printer_that_stays_idle_releases_the_job() {
    let mut bench = Bench::new();
    let (job, _) = bench.printing();
    bench.info("free", None);
    bench.advance(20);
    bench.info("free", None);
    assert_eq!(bench.status(&job), JobStatus::Printing);
    bench.advance(20);
    bench.info("free", None);
    assert_eq!(bench.status(&job), JobStatus::Lost);
}

/// The 90 s begin at the publish, and a failed upload spends the
/// confirmation.
#[test]
fn a_print_that_uploads_first_starts_after_the_upload() {
    let mut bench = Bench::new();
    let job = grey_job(&mut bench, 1);
    let accepted = bench.accept(Surface::Mcp, &job.id, &confirmed(Surface::Mcp)).unwrap();
    let (sending, _) = bench.domain.commit_upload_first(&accepted, bench.now).unwrap();
    assert_eq!((sending.status, sending.is_active()), (JobStatus::Sending, true));
    bench.advance(120);
    assert_eq!(bench.status(&job.id), JobStatus::Sending);
    let pending = bench.domain.upload_done(&job.id, Ok(()), bench.now).unwrap().unwrap();
    let (_, baseline) = bench.domain.build_start(&job.id, pending.auto_leveling, "").unwrap();
    bench.domain.commit_start_after_upload(&job.id, baseline, &bench.sent(), bench.now).unwrap();
    bench.advance(60);
    assert_eq!(bench.status(&job.id), JobStatus::Starting);

    let mut bench = Bench::new();
    let job = grey_job(&mut bench, 1);
    let accepted = bench.accept(Surface::Mcp, &job.id, &confirmed(Surface::Mcp)).unwrap();
    bench.domain.commit_upload_first(&accepted, bench.now).unwrap();
    assert_eq!(bench.domain.upload_done(&job.id, Err("HTTP 500".into()), bench.now).unwrap(), None);
    let job = bench.job(&job.id);
    assert_eq!((job.status, job.confirmation), (JobStatus::Ready, None));
    assert_eq!(job.last_error.unwrap().code, "upload_failed");
    assert_eq!(bench.log(), ["ui ready", "mcp sending", "upload_failed raised", "mcp ready"]);
}

/// A sent file stays unprinted, and the next good upload clears the error.
#[test]
fn sending_only_uploads() {
    let mut bench = Bench::new();
    let job = grey_job(&mut bench, 1);
    bench.domain.send(&job.id, bench.now).unwrap();
    bench.domain.upload_done(&job.id, Err("reset".into()), bench.now).unwrap();
    bench.domain.send(&job.id, bench.now).unwrap();
    assert_eq!(bench.domain.upload_done(&job.id, Ok(()), bench.now).unwrap(), None);
    assert_eq!(
        bench.log(),
        [
            "ui ready",
            "ui sending",
            "upload_failed raised",
            "ui ready",
            "ui sending",
            "upload_failed cleared",
            "ui sent"
        ]
    );
}

fn rejection(request: &str, command: &'static str) -> CommandRejection {
    CommandRejection {
        request_id: RequestId(request.into()),
        command,
        printer_code: Some(10501),
        message: None,
        slot_index: Some(2),
    }
}

/// Two refusals of one command are two errors; the same one again is not.
#[test]
fn every_refused_request_is_its_own_error() {
    let mut bench = Bench::new();
    for request in ["a", "b", "b"] {
        bench.report(Report::Rejection(rejection(request, "multiColorBox/setInfo")));
    }
    assert_eq!(bench.log(), ["command_rejected raised", "command_rejected raised"]);
}

/// The refusal can overtake the write that marks the job as starting.
#[test]
fn a_refused_start_fails_the_job_in_either_order() {
    for refused_first in [false, true] {
        let mut bench = Bench::new();
        let job = grey_job(&mut bench, 1);
        let refuse = |bench: &mut Bench| bench.report(Report::Rejection(rejection("req-1", "print/start")));
        let accepted = bench.accept(Surface::Ui, &job.id, &confirmed(Surface::Ui)).unwrap();
        if refused_first {
            refuse(&mut bench);
        }
        bench.publish(&accepted);
        if !refused_first {
            refuse(&mut bench);
        }
        let job = bench.job(&job.id);
        let error = job.error.unwrap();
        assert_eq!(
            (job.status, error.code.as_str(), error.printer_code),
            (JobStatus::Failed, "printer_rejected", Some(10501))
        );
    }
}

/// The pause survives a restart, and resuming clears it.
#[test]
fn a_printer_pause_is_an_error_until_it_resumes() {
    let mut bench = Bench::new();
    let (job, name) = bench.printing();
    let paused = PrintReport {
        msg: Some("Filament runout".into()),
        code: Some(10203),
        ..bench.print_report("paused", &name, "T1")
    };
    bench.report(Report::Print(paused));
    let pause = bench.domain.snapshot().pause.unwrap();
    assert_eq!((pause.message.as_str(), pause.printer_code), ("Filament runout", Some(10203)));
    assert_eq!(bench.job(&job).error.unwrap().code, "printer_paused");
    let mut bench = bench.restart();
    assert_eq!(bench.domain.snapshot().pause.unwrap().error_id, pause.error_id);
    bench.print("resumed", &name, "T1");
    assert_eq!(bench.domain.snapshot().pause, None);
    assert_eq!(bench.job(&job).error, None);
    let log = bench.log();
    assert_eq!(
        log[log.len() - 4..],
        ["mcp paused", "print_paused_by_printer raised", "mcp printing", "print_paused_by_printer cleared"]
    );
}

/// A blip is nothing, a loss is one raised and one cleared, and the job waits.
#[test]
fn a_lost_link_is_debounced() {
    let mut bench = Bench::new();
    let (job, name) = bench.printing();
    let before = bench.log().len();
    bench.offline();
    bench.advance(14);
    bench.online();
    bench.print("printing", &name, "T1");
    assert_eq!(bench.log().len(), before);
    bench.offline();
    bench.advance(15);
    bench.offline();
    bench.advance(300);
    assert_eq!(bench.status(&job), JobStatus::Printing);
    bench.online();
    bench.print("printing", &name, "T1");
    assert_eq!(bench.log()[before..], ["connection_lost raised", "connection_lost cleared"]);
}

#[test]
fn refused_credentials_are_one_error() {
    let mut bench = Bench::new();
    for _ in 0..2 {
        let refused = link(LinkStatus::Offline, Some(LinkReason::CredentialsRejected), bench.now);
        bench.domain.on_link(refused, bench.now).unwrap();
        bench.advance(30);
    }
    bench.online();
    assert_eq!(bench.log(), ["credentials_rejected raised", "credentials_rejected cleared"]);
}

/// After a cancelled or failed print the file stays.
#[test]
fn the_printer_copy_is_deleted_only_after_a_clean_end() {
    for (state, deletes) in [("finished", true), ("stoped", false), ("failed", false)] {
        let mut bench = Bench::new();
        bench.domain.preferences.delete_printer_file_after_print = true;
        let (_, name) = bench.printing();
        bench.domain.take();
        bench.print(state, &name, "T1");
        let expected = if deletes { vec![Effect::DeletePrinterFile(name)] } else { Vec::new() };
        assert_eq!(bench.domain.take().effects, expected, "{state}");
    }
}

/// The Orca checks of jobs.md §3, by either name of the file.
#[test]
fn an_orca_click_prints_by_position() {
    let mut bench = Bench::new();
    let file = gcode_file(4, "plate.gcode", vec![Paint { used: false, ..paint(0, "#75787B") }, paint(1, "#7A7D80")]);
    bench.add_file(&file);
    bench.domain.store.set_file_printer_filename(&file.id, "plate-04040404.gcode").unwrap();
    let job = bench.domain.create_orca_job(&file, Some("plate-04040404.gcode"), bench.now).unwrap();
    assert_eq!((job.status, job.origin), (JobStatus::Sent, JobOrigin::Orca));
    for name in ["plate.gcode", "plate-04040404.gcode"] {
        assert_eq!(bench.domain.orca_job(name, bench.now).unwrap(), job.id);
    }
    assert_eq!(bench.domain.orca_job("nope.gcode", bench.now).unwrap_err().code, ProblemCode::NotFound);

    bench.slots(&[("PLA", 5), ("PLA", 4), ("PLA", 5), ("PLA", 5)]);
    let refused = bench.domain.accept_print(&job.id, StartRequest::OrcaClick, bench.now).unwrap_err();
    assert_eq!((refused.code, refused.message.as_str()), (ProblemCode::SlotsChanged, "slot 2 has no PLA loaded"));
    bench.slots(&[("PLA", 5), ("PLA", 5), ("PLA", 5), ("PLA", 5)]);
    let accepted = bench.domain.accept_print(&job.id, StartRequest::OrcaClick, bench.now).unwrap();
    let (start, _) = bench.domain.build_start(&job.id, true, "").unwrap();
    assert_eq!(
        start.ams_box_mapping.iter().map(|m| (m.paint_index, m.ams_index)).collect::<Vec<_>>(),
        [(0, 1), (1, 1)]
    );
    let (job, _) = bench.publish(&accepted);
    assert_eq!(job.confirmation.unwrap().confirmed_via, ConfirmedVia::OrcaClick);
}

/// Tip forming follows a feed, never one the firmware does while printing.
#[test]
fn a_finished_feed_forms_the_tip_only_outside_a_print() {
    let feed = |status| {
        let feed = crate::ports::FeedStatus { current_status: Some(status), slot_index: Some(1), feed_type: Some(1) };
        Report::MultiColorBox(MultiColorBoxReport {
            boxes: vec![BoxReport { id: -1, feed: Some(feed), ..BoxReport::default() }],
        })
    };
    let mut bench = Bench::new();
    bench.report(feed(3));
    bench.report(feed(10));
    assert_eq!(bench.domain.take().effects, [Effect::FormTip { box_id: -1, slot_index: 1 }]);
    bench.printing();
    bench.domain.take();
    bench.report(feed(3));
    bench.report(feed(11));
    assert_eq!(bench.domain.take().effects, []);
}

#[test]
fn history_lists_only_ended_jobs() {
    let mut bench = Bench::new();
    let (_, name) = bench.printing();
    bench.print("finished", &name, "T1");
    grey_job(&mut bench, 2);
    let ended = JobsQuery { state: Some(JobListState::Ended), ..JobsQuery::default() };
    assert_eq!(bench.domain.store.list_jobs(&ended).unwrap().jobs.len(), 1);
}
