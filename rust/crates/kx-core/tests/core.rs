//! The running core through its public API, with the ports faked.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use kx_core::api::StagedUpload;
use kx_core::ports::Clock as _;
use kx_core::ports::{
    BoxFuture, BoxReport, Camera, CameraUnavailable, Command, CommandOutcome, CommandRejection, FeedKind, Inbound,
    InfoReport, LinkError, MultiColorBoxReport, PrintReport, PrintSetting, PrinterLink, ProjectReport, Report,
    RequestId, SentCommand, SliceError, SliceOutput, SliceRequest, SliceSource, Slicer, SlotReport, Snapshot,
    StorageEntry, SystemClock, UploadError, UploadRequest,
};
use kx_core::store::{FileRow, Store};
use kx_core::{CoreConfig, CoreDeps, CoreHandle, Surface};
use kx_types::{
    CameraStatus, CancelRequest, CaptureState, ColorHex, DiscardRequest, EventsQuery, EventsStart, FeedDirection,
    FilamentPreset, FileKind, InstallMode, Job, JobCreate, JobStatus, LightRequest, Link, LinkStatus, MaterialRequest,
    Patch, PipelineState, PreferencesPatch, PresetCatalog, PresetValues, PrintConfirmation, PrintRequest, ProblemCode,
    ProcessPreset, SettingsCatalog, SettingsSource, SlicerInfo, SlotUpdate, StoredFile, TemperaturesRequest, Timestamp,
};
use pretty_assertions::assert_eq;
use tokio::sync::{broadcast, watch};

fn now() -> Timestamp {
    SystemClock.now()
}

// ----- fakes ------------------------------------------------------------

struct FakeLink {
    link: watch::Sender<Link>,
    reports: broadcast::Sender<Inbound>,
    sent: Mutex<Vec<Command>>,
    storage: Mutex<Vec<StorageEntry>>,
    uploads: Mutex<Vec<UploadRequest>>,
    refuse_uploads: Mutex<bool>,
    refuse_commands: Mutex<bool>,
    polling: Mutex<Vec<bool>>,
}

impl FakeLink {
    fn report(&self, report: Report) {
        // A report from the same millisecond as a command is no answer to it.
        let received_at = now().saturating_add(Duration::from_millis(1));
        self.reports.send(Inbound { received_at, msgid: None, report }).unwrap();
    }

    fn info(&self, state: &str) {
        let project = ProjectReport { state: Some(state.into()), ..ProjectReport::default() };
        self.report(Report::Info(InfoReport { project: Some(project), ..InfoReport::default() }));
    }

    fn print(&self, state: &str, filename: &str) {
        self.report(Report::Print(PrintReport {
            state: Some(state.into()),
            filename: Some(filename.into()),
            task_id: Some("T1".into()),
            ..PrintReport::default()
        }));
    }

    fn sent(&self) -> Vec<Command> {
        std::mem::take(&mut self.sent.lock().unwrap())
    }
}

impl PrinterLink for FakeLink {
    fn link(&self) -> watch::Receiver<Link> {
        self.link.subscribe()
    }

    fn reports(&self) -> broadcast::Receiver<Inbound> {
        self.reports.subscribe()
    }

    fn send(&self, command: Command) -> BoxFuture<'_, Result<CommandOutcome, LinkError>> {
        let name = command.name();
        self.sent.lock().unwrap().push(command);
        let request_id = RequestId("r1".into());
        let result = if *self.refuse_commands.lock().unwrap() {
            let rejection = CommandRejection {
                request_id,
                command: name,
                printer_code: Some(10501),
                message: Some("no".into()),
                slot_index: None,
            };
            self.report(Report::Rejection(rejection.clone()));
            Err(LinkError::Rejected(rejection))
        } else {
            Ok(CommandOutcome::Published(SentCommand { request_id, command: name, sent_at: now() }))
        };
        Box::pin(async { result })
    }

    fn list_storage(&self) -> BoxFuture<'_, Result<Vec<StorageEntry>, LinkError>> {
        Box::pin(async { Ok(self.storage.lock().unwrap().clone()) })
    }

    fn delete_from_storage(&self, name: String) -> BoxFuture<'_, Result<(), LinkError>> {
        self.storage.lock().unwrap().retain(|f| f.filename != name);
        Box::pin(async { Ok(()) })
    }

    fn upload(&self, request: UploadRequest) -> BoxFuture<'_, Result<(), UploadError>> {
        assert_eq!(std::fs::metadata(&request.path).unwrap().len(), request.size_bytes);
        let refused = *self.refuse_uploads.lock().unwrap();
        if !refused {
            let entry = StorageEntry {
                filename: request.printer_filename.clone(),
                size_bytes: request.size_bytes,
                modified_at: now(),
            };
            self.storage.lock().unwrap().push(entry);
        }
        self.uploads.lock().unwrap().push(request);
        Box::pin(async move { if refused { Err(UploadError::Http { status: 500 }) } else { Ok(()) } })
    }

    fn set_print_polling(&self, active: bool) {
        self.polling.lock().unwrap().push(active);
    }
}

struct FakeCamera {
    capture: Mutex<CaptureState>,
    frames: watch::Sender<u64>,
}

impl Camera for FakeCamera {
    fn set_source(&self, _url: &str) {}

    fn set_capture_state(&self, state: CaptureState) {
        *self.capture.lock().unwrap() = state;
    }

    fn status(&self) -> CameraStatus {
        CameraStatus {
            source_known: true,
            capture: *self.capture.lock().unwrap(),
            pipeline: PipelineState::Idle,
            frame_age_ms: None,
            last_error: None,
            retry_at: None,
        }
    }

    fn snapshot(&self, _max_age: Duration) -> BoxFuture<'_, Result<Snapshot, CameraUnavailable>> {
        Box::pin(async { Err(CameraUnavailable { reason: "no frame".into(), status: self.status() }) })
    }

    fn stream(&self) -> BoxFuture<'_, Result<broadcast::Receiver<Bytes>, CameraUnavailable>> {
        Box::pin(async { Err(CameraUnavailable { reason: "no frame".into(), status: self.status() }) })
    }

    fn reset(&self) -> CameraStatus {
        self.status()
    }

    fn frames(&self) -> watch::Receiver<u64> {
        self.frames.subscribe()
    }
}

struct FakeSlicer {
    requests: Mutex<Vec<SliceRequest>>,
    /// Never finishes, like a slice that is cancelled.
    hangs: bool,
}

impl Slicer for FakeSlicer {
    fn info(&self) -> SlicerInfo {
        SlicerInfo { name: "OrcaSlicer".into(), version: Some("2.4.2".into()), available: true }
    }

    fn presets(&self) -> PresetCatalog {
        PresetCatalog {
            revision: "r".into(),
            printer: "Kobra X".into(),
            default_process: kx_types::DEFAULT_PROCESS_PRESET.into(),
            process: vec![ProcessPreset {
                id: kx_types::DEFAULT_PROCESS_PRESET.into(),
                layer_height_mm: 0.2,
                is_default: true,
            }],
            filament: vec![FilamentPreset { id: "Anycubic PLA KX".into(), material_family: "PLA".into() }],
        }
    }

    fn settings(&self) -> Arc<SettingsCatalog> {
        Arc::new(SettingsCatalog { process: Vec::new(), filament: Vec::new(), presets: PresetValues::default() })
    }

    fn slice(&self, request: SliceRequest) -> BoxFuture<'_, Result<SliceOutput, SliceError>> {
        self.requests.lock().unwrap().push(request.clone());
        Box::pin(async move {
            if self.hangs {
                std::future::pending::<()>().await;
            }
            let gcode_path = request.work_dir.join("plate_1.gcode");
            std::fs::write(&gcode_path, gcode("#212721")).unwrap();
            Ok(SliceOutput {
                gcode_path,
                preview: None,
                slicer_version: None,
                presets_revision: None,
                warnings: Vec::new(),
            })
        })
    }
}

fn gcode(color: &str) -> String {
    format!(
        "; HEADER_BLOCK_START\n; generated by OrcaSlicer 2.4.2\n; total layer number: 10\n; filament: 1\n; HEADER_BLOCK_END\nT0\nG1 X1\n\
         ; estimated printing time (normal mode) = 1h 2m 3s\n; total filament used [g] = 9.5\n\
         ; filament_colour = {color}\n; filament_type = PLA\n; printer_model = Anycubic Kobra X\n"
    )
}

// ----- bench ------------------------------------------------------------

struct Bench {
    core: CoreHandle,
    link: Arc<FakeLink>,
    camera: Arc<FakeCamera>,
    slicer: Arc<FakeSlicer>,
    dir: tempfile::TempDir,
}

fn config(dir: &Path) -> CoreConfig {
    CoreConfig {
        data_dir: dir.to_owned(),
        version: "2.0.0".into(),
        install_mode: InstallMode::Dev,
        settings_source: SettingsSource::Nix,
        printer_host: "printer.invalid".into(),
        mqtt_port: 9883,
        model_id: "20030".into(),
        device_id: "abcdef123456".into(),
        ui_port: 7125,
        deploy_repository: None,
        github_token: None,
    }
}

impl Bench {
    async fn new() -> Self {
        Self::with_slicer(false).await
    }

    async fn with_slicer(hangs: bool) -> Self {
        let link = Link { status: LinkStatus::Online, reason: None, since: now(), message: None };
        let link = Arc::new(FakeLink {
            link: watch::Sender::new(link),
            reports: broadcast::Sender::new(256),
            sent: Mutex::default(),
            storage: Mutex::default(),
            uploads: Mutex::default(),
            refuse_uploads: Mutex::default(),
            refuse_commands: Mutex::default(),
            polling: Mutex::default(),
        });
        let camera = Arc::new(FakeCamera { capture: Mutex::new(CaptureState::Unknown), frames: watch::Sender::new(0) });
        let slicer = Arc::new(FakeSlicer { requests: Mutex::default(), hangs });
        let dir = tempfile::tempdir().unwrap();
        let deps = CoreDeps {
            link: link.clone(),
            camera: camera.clone(),
            slicer: slicer.clone(),
            clock: Arc::new(SystemClock),
        };
        let core = kx_core::start(config(dir.path()), deps).await.unwrap();
        let bench = Self { core, link, camera, slicer, dir };
        let slot = |index, color, material: &str| SlotReport {
            index,
            material: Some(material.into()),
            color: Some(color),
            status: Some(5),
            ..SlotReport::default()
        };
        let slots = vec![slot(0, [117, 120, 123], "PLA"), slot(3, [33, 39, 33], "PLA")];
        let boxes = vec![BoxReport { id: -1, slots, ..BoxReport::default() }];
        bench.link.report(Report::MultiColorBox(MultiColorBoxReport { boxes }));
        bench.link.info("free");
        bench.until(|b| b.core.printer_state().printer.phase == kx_types::PrinterPhase::Idle).await;
        bench
    }

    async fn until(&self, condition: impl Fn(&Self) -> bool) {
        let wait = async {
            while !condition(self) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait).await.expect("the condition holds eventually");
    }

    async fn status(&self, job: &Job, status: JobStatus) -> Job {
        let wait = async {
            loop {
                let job = self.core.get_job(job.id.clone()).await.unwrap();
                if job.status == status {
                    return job;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let reached = tokio::time::timeout(Duration::from_secs(20), wait).await;
        match reached {
            Ok(job) => job,
            Err(_) => panic!("{status} not reached: {:?}", self.core.get_job(job.id.clone()).await),
        }
    }

    fn stage(&self, filename: &str, content: &[u8]) -> StagedUpload {
        let path = self.core.staging_dir().join("incoming");
        std::fs::write(&path, content).unwrap();
        StagedUpload { path, filename: filename.into(), size_bytes: content.len() as u64 }
    }

    async fn upload(&self, filename: &str, content: &[u8]) -> StoredFile {
        self.core.upload_file(self.stage(filename, content)).await.unwrap().file
    }

    async fn drawn(&self, file: &StoredFile) {
        let wait = async {
            while !self.core.get_file(file.id.clone()).await.unwrap().has_thumbnail {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait).await.expect("the model is drawn");
    }

    async fn gcode_job(&self) -> Job {
        let file = self.upload("cube.gcode", gcode("#212721").as_bytes()).await;
        self.core.create_job(Surface::Ui, job_for(&file)).await.unwrap()
    }

    fn staged_files(&self) -> usize {
        std::fs::read_dir(self.core.staging_dir()).unwrap().count()
    }
}

fn job_for(file: &kx_types::StoredFile) -> JobCreate {
    JobCreate::new(file.id.clone())
}

fn confirmed(slice_id: Option<String>) -> PrintRequest {
    PrintRequest {
        confirmation: Some(PrintConfirmation {
            bed_clear: Some(true),
            plate_in_place: Some(true),
            confirmed_via: Some("ui_dialog".into()),
        }),
        slice_id,
        ..PrintRequest::default()
    }
}

/// A one-triangle binary STL.
fn stl() -> Vec<u8> {
    let mut bytes = vec![0u8; 84 + 50];
    bytes[80] = 1;
    bytes
}

fn print_starts(sent: &[Command]) -> Vec<&kx_core::ports::PrintStart> {
    sent.iter().filter_map(|c| if let Command::PrintStart(start) = c { Some(start) } else { None }).collect()
}

// ----- files --------------------------------------------------------------

/// The same bytes are one file. `paint_info` goes in before hashing, and what
/// is not a G-code or a model is refused.
#[tokio::test(start_paused = true)]
async fn files_are_content_addressed_and_keep_the_newest_name() {
    let bench = Bench::new().await;
    let source = gcode("#212721");
    let first = bench.core.upload_file(bench.stage("/tmp/a.gcode", source.as_bytes())).await.unwrap();
    let second = bench.core.upload_file(bench.stage("b.GCODE", source.as_bytes())).await.unwrap();
    assert_eq!((first.created, second.created), (true, false));
    assert_eq!((first.file.id.clone(), first.file.filename.as_str()), (second.file.id.clone(), "a.gcode"));
    assert_eq!(bench.core.get_file(first.file.id.clone()).await.unwrap().filename, "b.GCODE");

    let content = bench.core.file_content(first.file.id.clone()).await.unwrap();
    let stored = std::fs::read_to_string(&content.path).unwrap();
    assert!(stored.contains("; paint_info = ["));
    assert_eq!(stored.len() as u64, content.size_bytes);
    let again = bench.core.upload_file(bench.stage("c.gcode", stored.as_bytes())).await.unwrap();
    assert_eq!((again.created, again.file.id), (false, first.file.id.clone()), "a re-upload changes nothing");

    let cases: [(&str, &[u8], ProblemCode); 4] = [
        ("x.gcode.3mf", b"", ProblemCode::UnsupportedFileType),
        ("x.gcode", b"GCDE\x01", ProblemCode::UnsupportedFileType),
        ("x.txt", b"", ProblemCode::UnsupportedFileType),
        ("x.stl", b"not a model", ProblemCode::ValidationFailed),
    ];
    for (name, content, code) in cases {
        assert_eq!(bench.core.upload_file(bench.stage(name, content)).await.unwrap_err().code, code, "{name}");
    }
    assert_eq!(bench.staged_files(), 0);

    bench.core.delete_file(first.file.id.clone()).await.unwrap();
    assert!(!content.path.exists());
    assert_eq!(bench.core.get_file(first.file.id).await.unwrap_err().code, ProblemCode::NotFound);
}

fn pyramid() -> Vec<u8> {
    let mut text = String::from("solid pyramid\n");
    for [a, b] in [["0 0 0", "9 0 0"], ["9 0 0", "9 9 0"], ["9 9 0", "0 9 0"], ["0 9 0", "0 0 0"]] {
        text += &format!("facet normal 0 0 0\nouter loop\nvertex {a}\nvertex {b}\nvertex 4 4 9\nendloop\nendfacet\n");
    }
    text.into_bytes()
}

/// The library draws what came without a picture, after the upload.
#[tokio::test(start_paused = true)]
async fn a_model_gets_a_picture_and_a_broken_one_is_stored_without() {
    let bench = Bench::new().await;
    let broken = bench.upload("broken.stl", &stl()).await;
    let model = bench.upload("pyramid.stl", &pyramid()).await;
    bench.drawn(&model).await;
    let png = bench.core.file_thumbnail(model.id).await.unwrap();
    let picture = image::load_from_memory(&png).unwrap().into_rgba8();
    let solid = picture.pixels().filter(|p| p.0[3] == 255).count();
    assert!(solid > 100_000, "only {solid} pixels show the model");
    assert!(!bench.core.get_file(broken.id.clone()).await.unwrap().has_thumbnail);
    assert_eq!(bench.core.file_thumbnail(broken.id).await.unwrap_err().code, ProblemCode::NotFound);
}

#[tokio::test(start_paused = true)]
async fn a_model_from_before_gets_its_picture_after_a_restart() {
    let bench = Bench::new().await;
    let file = bench.upload("pyramid.stl", &pyramid()).await;
    bench.drawn(&file).await;
    let Bench { core, link, camera, slicer, dir } = bench;
    drop(core);
    let mut store = Store::open(&dir.path().join("kx-core.db")).unwrap();
    store.delete_file(&file.id).unwrap();
    store.put_file(&FileRow { file: file.clone(), printer_filename: None }, None).unwrap();

    let deps =
        CoreDeps { link: link.clone(), camera: camera.clone(), slicer: slicer.clone(), clock: Arc::new(SystemClock) };
    let core = kx_core::start(config(dir.path()), deps).await.unwrap();
    Bench { core, link, camera, slicer, dir }.drawn(&file).await;
}

#[tokio::test(start_paused = true)]
async fn a_file_an_open_job_uses_cannot_be_deleted() {
    let bench = Bench::new().await;
    let job = bench.gcode_job().await;
    let file = job.file_id.clone().unwrap();
    assert_eq!(bench.core.delete_file(file.clone()).await.unwrap_err().code, ProblemCode::JobConflict);
    bench.core.discard_job(Surface::Ui, job.id, DiscardRequest { delete_from_printer: false }).await.unwrap();
    bench.core.delete_file(file).await.unwrap();
}

// ----- printing -------------------------------------------------------------

/// The goal of the project: a model in, a print out.
#[tokio::test(start_paused = true)]
async fn a_model_is_sliced_uploaded_and_printed() {
    let bench = Bench::new().await;
    let mut jobs = bench.core.subscribe_jobs();
    let model = bench.upload("cube.stl", &stl()).await;
    let black = MaterialRequest {
        paint_index: None,
        material: "PLA".into(),
        color: ColorHex::parse("#202020").ok(),
        slot_index: None,
    };
    let request = JobCreate { materials: Some(vec![black]), ..job_for(&model) };
    let job = bench.core.create_job(Surface::Ui, request).await.unwrap();
    assert_eq!(job.status, JobStatus::Slicing);
    let job = bench.status(&job, JobStatus::Ready).await;
    let slice = job.slice.clone().unwrap();
    assert_eq!((slice.estimated_duration_s, slice.total_grams), (Some(3723), Some(9.5)));
    let request = bench.slicer.requests.lock().unwrap()[0].clone();
    assert!(matches!(request.source, SliceSource::File { kind: FileKind::ModelStl, plate: 1, .. }));
    assert_eq!(request.process_preset, "Balanced Fast 0.20 @Kobra X");
    assert!(!request.work_dir.exists(), "the work directory is gone");

    let body = confirmed(Some(slice.slice_id));
    let sending = bench.core.print_job(Surface::Ui, job.id.clone(), body).await.unwrap();
    assert_eq!(sending.status, JobStatus::Sending, "answers before the upload");
    let starting = bench.status(&job, JobStatus::Starting).await;
    let name = starting.printer_filename.unwrap();
    assert_eq!(bench.link.uploads.lock().unwrap()[0].printer_filename, name);
    let sent = bench.link.sent();
    let starts = print_starts(&sent);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].url, format!("http://localhost:7125/serve/{name}"));
    assert_eq!((starts[0].ams_box_mapping[0].ams_index, starts[0].auto_leveling), (3, true));

    bench.link.print("printing", &name);
    bench.status(&job, JobStatus::Printing).await;
    assert_eq!(bench.core.active_job().await.unwrap().map(|j| j.id), Some(job.id.clone()));
    bench.link.print("finished", &name);
    bench.status(&job, JobStatus::Completed).await;
    assert_eq!(*bench.link.polling.lock().unwrap(), [true, false]);

    let mut statuses = Vec::new();
    while let Ok(job) = jobs.try_recv() {
        if statuses.last() != Some(&job.status) {
            statuses.push(job.status);
        }
    }
    use JobStatus::*;
    assert_eq!(statuses, [Slicing, Ready, Sending, Starting, Printing, Completed]);
}

/// The printer already has the file.
#[tokio::test(start_paused = true)]
async fn a_file_on_the_printer_is_not_uploaded_again() {
    let bench = Bench::new().await;
    let job = bench.gcode_job().await;
    bench.core.send_job(Surface::Ui, job.id.clone()).await.unwrap();
    bench.status(&job, JobStatus::Sent).await;
    assert_eq!(print_starts(&bench.link.sent()).len(), 0, "sending never prints");
    let started = bench.core.print_job(Surface::Ui, job.id.clone(), confirmed(None)).await.unwrap();
    assert_eq!(started.status, JobStatus::Starting);
    assert_eq!(bench.link.uploads.lock().unwrap().len(), 1);
}

/// A sent job whose file somebody deleted from the printer.
#[tokio::test(start_paused = true)]
async fn a_file_missing_on_the_printer_is_uploaded_again() {
    let bench = Bench::new().await;
    let job = bench.gcode_job().await;
    bench.core.send_job(Surface::Ui, job.id.clone()).await.unwrap();
    bench.status(&job, JobStatus::Sent).await;
    bench.link.storage.lock().unwrap().clear();
    let sending = bench.core.print_job(Surface::Ui, job.id.clone(), confirmed(None)).await.unwrap();
    assert_eq!(sending.status, JobStatus::Sending);
    bench.status(&job, JobStatus::Starting).await;
    assert_eq!(bench.link.uploads.lock().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_failed_upload_never_starts_a_print() {
    let bench = Bench::new().await;
    *bench.link.refuse_uploads.lock().unwrap() = true;
    let job = bench.gcode_job().await;
    bench.core.print_job(Surface::Ui, job.id.clone(), confirmed(None)).await.unwrap();
    let job = bench.status(&job, JobStatus::Ready).await;
    assert_eq!((job.last_error.unwrap().code.as_str(), job.confirmation), ("upload_failed", None));
    assert_eq!(print_starts(&bench.link.sent()).len(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_refused_start_fails_its_job() {
    let bench = Bench::new().await;
    let job = bench.gcode_job().await;
    bench.core.send_job(Surface::Ui, job.id.clone()).await.unwrap();
    bench.status(&job, JobStatus::Sent).await;
    *bench.link.refuse_commands.lock().unwrap() = true;
    bench.core.print_job(Surface::Ui, job.id.clone(), confirmed(None)).await.unwrap();
    let job = bench.status(&job, JobStatus::Failed).await;
    assert_eq!(job.error.unwrap().printer_code, Some(10501));
}

/// Discarding a slicing job stops the slicer and cleans up.
#[tokio::test(start_paused = true)]
async fn discarding_stops_the_slice() {
    let bench = Bench::with_slicer(true).await;
    let model = bench.upload("cube.stl", &stl()).await;
    let pla = MaterialRequest { paint_index: None, material: "PLA".into(), color: None, slot_index: Some(3) };
    let request = JobCreate { materials: Some(vec![pla]), ..job_for(&model) };
    let job = bench.core.create_job(Surface::Mcp, request).await.unwrap();
    bench.until(|b| !b.slicer.requests.lock().unwrap().is_empty()).await;
    let work = bench.slicer.requests.lock().unwrap()[0].work_dir.clone();
    assert!(work.exists());
    let discard = DiscardRequest { delete_from_printer: false };
    let job = bench.core.discard_job(Surface::Mcp, job.id, discard).await.unwrap();
    assert_eq!(job.status, JobStatus::Discarded);
    bench.until(|_| !work.exists()).await;
}

/// OrcaSlicer uploads first and asks for the print in a second request.
#[tokio::test(start_paused = true)]
async fn an_orca_upload_waits_for_the_print_click() {
    let bench = Bench::new().await;
    let upload = bench.core.orca_upload(bench.stage("plate.gcode", gcode("#75787B").as_bytes())).await.unwrap();
    assert_eq!(upload.job.status, JobStatus::Sent);
    assert_eq!(print_starts(&bench.link.sent()).len(), 0);
    let refused = bench.core.orca_upload(bench.stage("plate.gcode.3mf", b"PK")).await.unwrap_err();
    assert_eq!(refused.code, ProblemCode::UnsupportedFileType);
    let started = bench.core.orca_print_start("plate.gcode".into()).await.unwrap();
    assert_eq!((started.id, started.status), (upload.job.id, JobStatus::Starting));
    assert_eq!(print_starts(&bench.link.sent())[0].ams_box_mapping[0].ams_index, 0, "T0 is slot 1 for OrcaSlicer");
    assert_eq!(bench.staged_files(), 0);
}

// ----- controls -----------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn temperatures_use_the_wire_form_of_the_phase() {
    let bench = Bench::new().await;
    let request = TemperaturesRequest { nozzle_target: Some(210), bed_target: Some(60) };
    bench.core.set_temperatures(request).await.unwrap();
    assert_eq!(bench.link.sent(), [Command::SetTemperatureIdle { nozzle_target: Some(210), bed_target: Some(60) }]);
    bench.link.print("printing", "x.gcode");
    bench.until(|b| b.core.printer_state().active_job_id.is_some()).await;
    bench.core.set_temperatures(request).await.unwrap();
    let settings = [PrintSetting::NozzleTarget(210), PrintSetting::BedTarget(60)];
    let update = |setting| Command::UpdatePrintSetting { task_id: "T1".into(), setting };
    assert_eq!(bench.link.sent(), settings.map(update));
    assert_eq!(bench.core.feed_filament_slot(0, FeedDirection::Load).await.unwrap_err().code, ProblemCode::JobConflict);
}

/// Seen on firmware 1.2.0.6: a print started by the bridge got no id.
#[tokio::test(start_paused = true)]
async fn a_print_without_a_task_id_can_be_cancelled() {
    for (reported, named) in [(Some("0"), "0"), (Some("-1"), "-1"), (Some(""), "-1"), (None, "-1")] {
        let bench = Bench::new().await;
        bench.link.report(Report::Print(PrintReport {
            state: Some("printing".into()),
            filename: Some("x.gcode".into()),
            task_id: reported.map(str::to_owned),
            ..PrintReport::default()
        }));
        bench.until(|b| b.core.printer_state().active_job_id.is_some()).await;
        let job = bench.core.printer_state().active_job_id.clone().unwrap();
        bench.core.cancel_job(Surface::Ui, job, CancelRequest { confirm: true }).await.unwrap();
        assert_eq!(bench.link.sent(), [Command::PrintStop { task_id: named.into() }], "{reported:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_offline_printer_refuses_commands_at_once() {
    let bench = Bench::new().await;
    bench.link.link.send_modify(|link| link.status = LinkStatus::Offline);
    bench.until(|b| b.core.printer_state().link.status == LinkStatus::Offline).await;
    let light = LightRequest { on: true, brightness_percent: None };
    assert_eq!(bench.core.set_light(light).await.unwrap_err().code, ProblemCode::PrinterOffline);
    assert_eq!(bench.core.printer_state().light.requested, None);
    assert_eq!(bench.link.sent(), []);
}

/// The user's profile holds while the material family does.
#[tokio::test(start_paused = true)]
async fn slots_take_a_material_and_a_profile() {
    let bench = Bench::new().await;
    let profiles = bench.core.filament_profiles(Default::default()).await.unwrap().profiles;
    let find = |family: &str| profiles.iter().find(|p| p.material_family == family && p.vendor != "Generic").unwrap();
    let choose = |id: &str| SlotUpdate { profile_id: Patch::Set(id.into()), ..SlotUpdate::default() };
    let slot = bench.core.update_filament_slot(0, choose(&find("PLA").id)).await.unwrap();
    assert_eq!(slot.profile.unwrap().id, find("PLA").id);
    let wrong = bench.core.update_filament_slot(0, choose(&find("PETG").id)).await.unwrap_err();
    assert_eq!(wrong.field_errors[0].pointer, "/profile_id");
    assert_eq!(bench.link.sent(), [], "a profile is the bridge's business");

    let update = SlotUpdate { material: Some(" petg ".into()), ..SlotUpdate::default() };
    let slot = bench.core.update_filament_slot(0, update).await.unwrap();
    assert_eq!(slot.material.as_deref(), Some("PLA"), "unchanged until the printer reports it");
    let expected = Command::SetSlotInfo {
        box_id: -1,
        slot_index: 0,
        material: "PETG".into(),
        color: ColorHex::from_rgb(117, 120, 123),
    };
    assert_eq!(bench.link.sent(), [expected]);
    bench.core.feed_filament_slot(3, FeedDirection::Unload).await.unwrap();
    assert_eq!(bench.link.sent(), [Command::FeedFilament { box_id: -1, slot_index: 3, feed: FeedKind::Unload }]);
}

/// The printer's silence is an error, a frame is the proof.
#[tokio::test(start_paused = true)]
async fn capture_is_confirmed_by_a_frame_or_times_out() {
    let bench = Bench::new().await;
    let refused = bench.core.set_camera_capture(true).await.unwrap_err();
    assert_eq!(refused.code, ProblemCode::PrinterTimeout);
    let frames = bench.camera.frames.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        frames.send_modify(|n| *n += 1);
    });
    assert_eq!(bench.core.set_camera_capture(true).await.unwrap().capture, CaptureState::Confirmed);
}

// ----- the rest -------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn preferences_and_jobs_survive_a_restart() {
    let bench = Bench::new().await;
    let patch = PreferencesPatch { auto_leveling: Some(false), ..PreferencesPatch::default() };
    bench.core.update_preferences(patch).await.unwrap();
    let bad = PreferencesPatch { default_process_preset: Some("nope".into()), ..PreferencesPatch::default() };
    assert_eq!(bench.core.update_preferences(bad).await.unwrap_err().code, ProblemCode::ValidationFailed);
    let job = bench.gcode_job().await;
    let Bench { core, link, camera, slicer, dir } = bench;
    drop(core);
    let deps = CoreDeps { link, camera, slicer, clock: Arc::new(SystemClock) };
    let core = kx_core::start(config(dir.path()), deps).await.unwrap();
    assert!(!core.preferences().await.unwrap().auto_leveling);
    assert_eq!(core.get_job(job.id).await.unwrap().status, JobStatus::Ready);
}

#[tokio::test(start_paused = true)]
async fn system_info_shows_no_credentials() {
    let bench = Bench::new().await;
    let info = bench.core.system_info().await.unwrap();
    assert_eq!(info.printer.device_id_suffix, "3456");
    assert!(info.data_dir_bytes_free > 0);
    let status = bench.core.check_for_update().await.unwrap();
    assert_eq!(status.check_error, None);
    assert_eq!(bench.core.check_for_update().await.unwrap_err().code, ProblemCode::RateLimited);
}

/// Log readers wake up after every append.
#[tokio::test(start_paused = true)]
async fn the_log_wakes_its_readers() {
    let bench = Bench::new().await;
    let mut log = bench.core.subscribe_log();
    log.mark_unchanged();
    bench.link.print("printing", "x.gcode");
    tokio::time::timeout(Duration::from_secs(5), log.changed()).await.unwrap().unwrap();
    let query = EventsQuery { start: EventsStart::Oldest, ..EventsQuery::default() };
    assert_eq!(bench.core.events_page(query).await.unwrap().events.len(), 1);
}
