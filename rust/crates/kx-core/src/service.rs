//! The running core: carries out what [`Domain`] decides and implements
//! [`CoreApi`] on top of it.
//!
//! Every read and write goes through [`Core::with`], which publishes what
//! changed before it releases the lock, so subscribers see changes in order.
//! Nothing awaits while holding the lock.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use bytes::Bytes;
use kx_types::{
    CameraStatus, CancelRequest, CaptureState, CommandAccepted, DiscardRequest, EventsPage, EventsQuery, FanRequest,
    FeedDirection, FieldError, FilamentProfiles, FilamentProfilesQuery, FilamentSlot, FilamentSlots, FileId, FileKind,
    FileMetadata, FilesPage, FilesQuery, Health, HealthStatus, Job, JobCreate, JobError, JobId, JobsPage, JobsQuery,
    LightRequest, LightRequested, Paint, Patch, Preferences, PreferencesPatch, PresetCatalog, PrintRequest,
    PrinterState, PrinterStorage, PrinterStorageFile, ProblemCode, ProfileImport, ProfileSource, SettingsCatalog,
    SliceResult, SlotStatus, SlotUpdate, SpeedModeRequest, StoredFile, SystemInfo, SystemPrinter, TemperaturesRequest,
    Timestamp, UpdateStatus, job_error_code,
};
use tokio::sync::{Semaphore, broadcast, watch};
use tokio::task::AbortHandle;
use tokio::time::{Instant, MissedTickBehavior};

use crate::api::{
    CameraFrame, CoreApi, CoreError, CoreResult, FileContent, OrcaUpload, StagedUpload, Surface, UploadOutcome,
};
use crate::domain::{AcceptedPrint, Control, Domain, Effect, SliceTask, StartRequest, UploadTask, gcode_id, stem};
use crate::ports::{
    BoxFuture, CameraUnavailable, Command, CommandOutcome, FeedKind, Inbound, LinkError, PrintSetting, Report,
    SentCommand, SliceError, SliceRequest, SliceSource, UploadError, UploadRequest,
};
use crate::store::{FileRow, Store, StoreResult};
use crate::update::{Checker, GITHUB_API};
use crate::{CoreConfig, CoreDeps, StartError, gcode, material, mesh, model, phase, picture, profiles, toolpath};

const TICK: Duration = Duration::from_secs(1);
/// How long the camera may take to show that the printer sends video.
const CAPTURE_WINDOW: Duration = Duration::from_secs(8);
/// The melt settles before the retract that shapes its tip.
const TIP_FORMING_DELAY: Duration = Duration::from_secs(2);
const FIRST_UPDATE_CHECK: Duration = Duration::from_secs(5 * 60);
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const MANUAL_CHECK_INTERVAL: Duration = Duration::from_secs(60);
/// A binary G-code starts with this; the bridge only reads text.
const BGCODE_MAGIC: &[u8] = b"GCDE";

/// The handle's target. The background tasks hold it weakly, so they end
/// with the last handle.
#[derive(Clone)]
pub struct Service(Arc<Core>);

struct Core {
    config: CoreConfig,
    deps: CoreDeps,
    started_at: Timestamp,
    domain: Mutex<Domain>,
    state: watch::Sender<Arc<PrinterState>>,
    jobs: broadcast::Sender<Job>,
    log: watch::Sender<()>,
    model_stored: watch::Sender<()>,
    is_polling_print: AtomicBool,
    slices: Mutex<HashMap<JobId, AbortHandle>>,
    /// One slice at a time: the slicer uses every core.
    slicing: Semaphore,
    /// One upload at a time: the printer's web server handles no more.
    uploading: tokio::sync::Mutex<()>,
    checker: Checker,
    last_manual_check: Mutex<Option<Instant>>,
}

fn problem(code: ProblemCode, message: impl Into<String>) -> CoreError {
    CoreError::new(code, message)
}

fn internal(what: &str, error: impl std::fmt::Display) -> CoreError {
    tracing::error!(%error, "{what}");
    problem(ProblemCode::InternalError, format!("the bridge failed: {what}"))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl From<LinkError> for CoreError {
    fn from(error: LinkError) -> Self {
        let message = error.to_string();
        match error {
            LinkError::Offline => problem(ProblemCode::PrinterOffline, "the printer is offline"),
            LinkError::Transport(_) => problem(ProblemCode::PrinterOffline, message),
            LinkError::Timeout { .. } => problem(ProblemCode::PrinterTimeout, message),
            LinkError::Rejected(rejection) => CoreError {
                printer_code: rejection.printer_code,
                ..problem(ProblemCode::PrinterRejected, rejection.message.unwrap_or(message))
            },
        }
    }
}

impl From<UploadError> for CoreError {
    fn from(error: UploadError) -> Self {
        let message = error.to_string();
        match error {
            UploadError::Offline => problem(ProblemCode::PrinterOffline, message),
            UploadError::Rejected { printer_code, .. } => {
                CoreError { printer_code, ..problem(ProblemCode::PrinterRejected, message) }
            }
            UploadError::NoUploadUrl | UploadError::Http { .. } | UploadError::Io(_) => {
                problem(ProblemCode::PrinterRejected, message)
            }
        }
    }
}

impl From<CameraUnavailable> for CoreError {
    fn from(error: CameraUnavailable) -> Self {
        CoreError { camera: Some(Box::new(error.status)), ..problem(ProblemCode::CameraUnavailable, error.reason) }
    }
}

pub async fn start(config: CoreConfig, deps: CoreDeps) -> Result<Service, StartError> {
    let now = deps.clock.now();
    for directory in ["files", "staging", "work"] {
        let path = config.data_dir.join(directory);
        // What a crash left half-written is of no use to anybody.
        if directory != "files" {
            let _ = std::fs::remove_dir_all(&path);
        }
        std::fs::create_dir_all(&path).map_err(|source| StartError::DataDir { path, source })?;
    }
    let store = Store::open(&config.data_dir.join("kx-core.db"))?;

    // Subscribe first: whatever arrives from here on is not missed.
    let reports = deps.link.reports();
    let mut link = deps.link.link();
    let current = link.borrow_and_update().clone();
    let mut domain = Domain::new(store, current.clone(), now)?;
    domain.on_link(current, now)?;
    let checker = Checker {
        api: GITHUB_API.to_owned(),
        token: config.github_token.clone(),
        deploy_repository: config.deploy_repository.clone(),
        version: config.version.clone(),
        install_mode: config.install_mode,
    };
    let core = Arc::new(Core {
        state: watch::Sender::new(Arc::new(domain.snapshot())),
        jobs: broadcast::Sender::new(256),
        log: watch::Sender::new(()),
        model_stored: watch::Sender::new(()),
        is_polling_print: AtomicBool::new(false),
        slices: Mutex::default(),
        slicing: Semaphore::new(1),
        uploading: tokio::sync::Mutex::new(()),
        last_manual_check: Mutex::new(None),
        started_at: now,
        domain: Mutex::new(domain),
        checker,
        config,
        deps,
    });
    core.with(|_, _| ());
    tokio::spawn(follow_printer(Arc::downgrade(&core), reports, link));
    tokio::spawn(check_updates(Arc::downgrade(&core)));
    tokio::spawn(draw_models(Arc::downgrade(&core), core.model_stored.subscribe()));
    Ok(Service(core))
}

/// Feeds the domain: link changes, reports and the clock.
async fn follow_printer(
    core: Weak<Core>,
    mut reports: broadcast::Receiver<Inbound>,
    mut link: watch::Receiver<kx_types::Link>,
) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        enum Step {
            Link(kx_types::Link),
            Report(Box<Inbound>),
            Tick,
        }
        let step = tokio::select! {
            biased;
            changed = link.changed() => match changed {
                Ok(()) => Step::Link(link.borrow_and_update().clone()),
                Err(_) => return,
            },
            report = reports.recv() => match report {
                Ok(inbound) => Step::Report(Box::new(inbound)),
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "printer reports skipped; the next poll restores the state");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            _ = tick.tick() => Step::Tick,
        };
        let Some(core) = core.upgrade() else { return };
        if let Step::Report(inbound) = &step
            && let Report::Info(info) = &inbound.report
            && let Some(url) = &info.camera_url
        {
            core.deps.camera.set_source(url);
        }
        let result: StoreResult<()> = core.with(|domain, now| match step {
            Step::Link(link) => domain.on_link(link, now),
            Step::Report(inbound) => domain.on_report(&inbound, now),
            Step::Tick => domain.tick(now),
        });
        if let Err(error) = result {
            tracing::error!(%error, "could not store what the printer reported");
        }
    }
}

async fn check_updates(core: Weak<Core>) {
    let mut wait = FIRST_UPDATE_CHECK;
    loop {
        tokio::time::sleep(wait).await;
        let Some(core) = core.upgrade() else { return };
        if let Err(error) = core.check_update().await {
            tracing::warn!(%error, "could not store the update check");
        }
        wait = UPDATE_CHECK_INTERVAL;
    }
}

/// Draws the models that brought no picture, one at a time: at first those
/// already in the store, then each new one. An upload does not wait for it.
async fn draw_models(core: Weak<Core>, mut stored: watch::Receiver<()>) {
    let mut failed = HashSet::new();
    while let Some(running) = core.upgrade() {
        let missing = running.read(|d| d.store.models_without_thumbnail()).unwrap_or_else(|error| {
            tracing::warn!(%error, "could not look for models without a picture");
            Vec::new()
        });
        if let Some(file) = missing.into_iter().find(|file| !failed.contains(&file.id)) {
            if let Err(error) = running.draw_model(&file).await {
                tracing::warn!(file = %file.id, error = error.message, "could not draw a model");
                failed.insert(file.id);
            }
            continue;
        }
        drop(running);
        if stored.changed().await.is_err() {
            return;
        }
    }
}

/// Removes a slice's work directory however the slice ends.
struct WorkDir(PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Removes a staged upload that did not make it into the store.
struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A file read and hashed, ready to be moved into the store.
struct Prepared {
    file: StoredFile,
    thumbnail: Option<Vec<u8>>,
    staged: Staged,
}

/// A client's filename without any directory.
fn base_name(filename: &str) -> &str {
    filename.rsplit(['/', '\\']).next().unwrap_or(filename).trim()
}

fn prepare(source: &Path, filename: &str, staging: &Path, now: Timestamp) -> CoreResult<Prepared> {
    let filename = base_name(filename);
    let kind = FileKind::from_filename(filename)
        .ok_or_else(|| problem(ProblemCode::UnsupportedFileType, "send a .gcode, .3mf or .stl file"))?;
    let read = |e: std::io::Error| internal("could not read the upload", e);
    let staged = Staged(staging.join(format!("{}.ready", ulid::Ulid::generate())));
    let (metadata, thumbnail, id, size_bytes) = if kind == FileKind::Gcode {
        let mut magic = [0u8; 4];
        let mut file = std::fs::File::open(source).map_err(read)?;
        if std::io::Read::read(&mut file, &mut magic).map_err(read)? == 4 && magic == BGCODE_MAGIC {
            return Err(problem(
                ProblemCode::UnsupportedFileType,
                "binary G-code is not supported; export text G-code",
            ));
        }
        let scan = gcode::scan(source).map_err(read)?;
        let (id, size) = gcode::write_stored(source, &scan, &staged.0).map_err(read)?;
        (FileMetadata::Gcode(scan.metadata), scan.thumbnail, id, size)
    } else {
        let model =
            model::read(source, kind).map_err(|why| CoreError::validation(vec![FieldError::new("/file", why)]))?;
        let (id, size) = gcode::copy_hashed(source, &staged.0).map_err(read)?;
        (FileMetadata::Model(model.metadata), model.thumbnail, id, size)
    };
    let file = StoredFile {
        id,
        kind,
        filename: filename.to_owned(),
        size_bytes,
        uploaded_at: now,
        has_thumbnail: thumbnail.is_some(),
        metadata,
    };
    Ok(Prepared { file, thumbnail, staged })
}

/// Runs file work off the async threads.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> CoreResult<T> + Send + 'static) -> CoreResult<T> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| Err(internal("a file task died", e)))
}

/// Runs `work` to its end even when the caller goes away: a dropped HTTP
/// request must not leave a print half started.
async fn detached<T: Send + 'static>(work: impl Future<Output = CoreResult<T>> + Send + 'static) -> CoreResult<T> {
    tokio::spawn(work).await.unwrap_or_else(|e| Err(internal("a task died", e)))
}

fn accepted(sent: &SentCommand) -> CommandAccepted {
    CommandAccepted { command: sent.command.to_owned(), sent_at: sent.sent_at }
}

impl Core {
    /// Runs `f` on the domain and publishes what it changed.
    fn with<T>(self: &Arc<Self>, f: impl FnOnce(&mut Domain, Timestamp) -> T) -> T {
        let mut domain = lock(&self.domain);
        let result = f(&mut domain, self.deps.clock.now());
        let changes = domain.take();
        let snapshot = domain.snapshot();
        self.state.send_if_modified(|current| {
            let is_new = **current != snapshot;
            if is_new {
                *current = Arc::new(snapshot);
            }
            is_new
        });
        for job in changes.jobs {
            let _ = self.jobs.send(job);
        }
        if changes.log_grew {
            self.log.send_replace(());
        }
        let is_printing = domain.active_job().is_some_and(|job| job.status.is_on_printer());
        if self.is_polling_print.swap(is_printing, Ordering::Relaxed) != is_printing {
            self.deps.link.set_print_polling(is_printing);
        }
        drop(domain);
        for effect in changes.effects {
            tokio::spawn(self.clone().carry_out(effect));
        }
        result
    }

    /// A read that changes nothing.
    fn read<T>(&self, f: impl FnOnce(&Domain) -> T) -> T {
        f(&lock(&self.domain))
    }

    async fn carry_out(self: Arc<Self>, effect: Effect) {
        let result = match &effect {
            Effect::StartCapture => {
                self.deps.camera.set_capture_state(CaptureState::Requested);
                self.deps.link.send(Command::StartCapture).await.map(|outcome| {
                    if matches!(outcome, CommandOutcome::Confirmed(_)) {
                        self.deps.camera.set_capture_state(CaptureState::Confirmed);
                    }
                })
            }
            Effect::FormTip { box_id, slot_index } => {
                tokio::time::sleep(TIP_FORMING_DELAY).await;
                if self.read(|d| d.active_job().is_some()) {
                    return;
                }
                let command =
                    Command::FeedFilament { box_id: *box_id, slot_index: *slot_index, feed: FeedKind::TipForm };
                self.deps.link.send(command).await.map(drop)
            }
            Effect::DeletePrinterFile(name) => {
                // Started again meanwhile: the printer needs the file.
                if self.read(|d| d.active_job().is_some_and(|j| j.printer_filename.as_ref() == Some(name))) {
                    return;
                }
                self.deps.link.delete_from_storage(name.clone()).await
            }
        };
        if let Err(error) = result {
            tracing::warn!(%error, ?effect, "follow-up command failed");
        }
    }

    // ----- files ----------------------------------------------------------

    fn staging(&self) -> PathBuf {
        self.config.data_dir.join("staging")
    }

    fn path_of(&self, file: &StoredFile) -> PathBuf {
        let extension = match file.kind {
            FileKind::Gcode => "gcode",
            FileKind::Model3mf => "3mf",
            FileKind::ModelStl => "stl",
        };
        self.config.data_dir.join("files").join(format!("{}.{extension}", file.id))
    }

    async fn store_file(self: &Arc<Self>, source: PathBuf, filename: String) -> CoreResult<UploadOutcome> {
        let (staging, now) = (self.staging(), self.deps.clock.now());
        let prepared = blocking(move || {
            let mut prepared = prepare(&source, &filename, &staging, now)?;
            if let FileMetadata::Gcode(metadata) = &prepared.file.metadata {
                let colors: Vec<_> = metadata.paints.iter().map(|paint| paint.color).collect();
                let picture = picture::render(&source, &colors).unwrap_or_else(|error| {
                    tracing::warn!(%error, "could not draw the part");
                    None
                });
                prepared.file.has_thumbnail |= picture.is_some();
                prepared.thumbnail = picture.or(prepared.thumbnail);
            }
            Ok(prepared)
        })
        .await?;
        self.keep(prepared)
    }

    /// Moves a prepared file into the store.
    fn keep(self: &Arc<Self>, prepared: Prepared) -> CoreResult<UploadOutcome> {
        self.with(|domain, _| {
            let known = domain.store.get_file(&prepared.file.id)?;
            let created = known.is_none();
            // The same bytes are the same file, under its newest name.
            let file = match known {
                Some(row) => StoredFile { filename: prepared.file.filename, ..row.file },
                None => prepared.file,
            };
            std::fs::rename(&prepared.staged.0, self.path_of(&file))
                .map_err(|e| internal("could not store the file", e))?;
            let row = FileRow { file: file.clone(), printer_filename: None };
            domain.store.put_file(&row, prepared.thumbnail.as_deref())?;
            if file.kind.is_model() {
                self.model_stored.send_replace(());
            }
            Ok(UploadOutcome { file, created })
        })
    }

    async fn draw_model(self: &Arc<Self>, file: &StoredFile) -> CoreResult<()> {
        let (path, kind) = (self.path_of(file), file.kind);
        let colors: Vec<_> = match &file.metadata {
            FileMetadata::Model(metadata) => metadata.paints.iter().map(|paint| paint.color).collect(),
            FileMetadata::Gcode(_) => Vec::new(),
        };
        let picture = blocking(move || {
            let geometry = mesh::read(&path, kind, "").map_err(|why| problem(ProblemCode::UnsupportedFileType, why))?;
            picture::render_model(&geometry, &colors)
                .map_err(|e| internal("could not encode a picture", e))?
                .ok_or_else(|| problem(ProblemCode::UnsupportedFileType, "the first plate is empty"))
        })
        .await?;
        self.with(|domain, _| {
            // Deleted meanwhile.
            let Some(mut row) = domain.store.get_file(&file.id)? else { return Ok(()) };
            row.file.has_thumbnail = true;
            Ok(domain.store.put_file(&row, Some(&picture))?)
        })
    }

    async fn store_staged(self: &Arc<Self>, upload: StagedUpload) -> CoreResult<UploadOutcome> {
        let staged = Staged(upload.path);
        self.store_file(staged.0.clone(), upload.filename).await
    }

    // ----- slicing ----------------------------------------------------------

    fn spawn_slice(self: &Arc<Self>, task: SliceTask) {
        let id = task.job_id.clone();
        let core = self.clone();
        let mut slices = lock(&self.slices);
        let handle = tokio::spawn(async move {
            let id = task.job_id.clone();
            let result = core.slice(task).await;
            if let Err(error) = &result {
                tracing::warn!(job = %id, code = error.code, message = error.message, "slicing failed");
            }
            lock(&core.slices).remove(&id);
            if let Err(error) = core.with(|domain, now| domain.slice_done(&id, result, now)) {
                tracing::error!(%error, job = %id, "could not store the slice result");
            }
        });
        slices.insert(id, handle.abort_handle());
    }

    async fn slice(self: &Arc<Self>, task: SliceTask) -> Result<(SliceResult, Vec<Paint>), JobError> {
        let failed = |code: &str, message: String| JobError {
            code: code.to_owned(),
            message,
            printer_code: None,
            help_url: None,
        };
        let _turn = self.slicing.acquire().await;
        let work = WorkDir(self.config.data_dir.join("work").join(task.job_id.as_str()));
        std::fs::create_dir_all(&work.0).map_err(|e| failed(job_error_code::SLICER_FAILED, e.to_string()))?;
        let source = match &task.scene {
            Some((scene, files)) => SliceSource::Scene {
                scene: scene.clone(),
                files: files.iter().map(|f| (f.id.clone(), (self.path_of(f), f.kind))).collect(),
            },
            None => SliceSource::File { path: self.path_of(&task.model), kind: task.model.kind, plate: task.plate },
        };
        let request = SliceRequest {
            source,
            process_preset: task.process_preset.clone(),
            process_settings: task.process_settings.clone(),
            filaments: task.filaments.clone(),
            work_dir: work.0.clone(),
        };
        let output = self.deps.slicer.slice(request).await.map_err(|error| {
            if let SliceError::Failed { stderr_tail, .. } = &error {
                tracing::warn!(job = %task.job_id, stderr_tail, "slicer output");
            }
            failed(error.job_error_code(), error.to_string())
        })?;
        let filename = format!("{}.gcode", stem(&task.model.filename));
        let (staging, now) = (self.staging(), self.deps.clock.now());
        let mut prepared = blocking(move || prepare(&output.gcode_path, &filename, &staging, now))
            .await
            .map_err(|e| failed(job_error_code::SLICER_FAILED, e.message))?;
        let FileMetadata::Gcode(metadata) = prepared.file.metadata.clone() else {
            return Err(failed(job_error_code::SLICER_FAILED, "the slicer wrote no G-code".to_owned()));
        };
        // Painted parts keep their colours whatever the project says.
        if metadata.paints.iter().any(|p| p.used && p.paint_index as usize >= task.filaments.len()) {
            let message = "the model has painted colours; open it on the plate and give each one a filament";
            return Err(failed(job_error_code::MODEL_INVALID, message.to_owned()));
        }
        prepared.file.has_thumbnail |= output.preview.is_some();
        prepared.thumbnail = output.preview.or(prepared.thumbnail);
        let stored = self.keep(prepared).map_err(|e| failed(job_error_code::SLICER_FAILED, e.message))?;
        let slice = SliceResult {
            slice_id: format!("slice_{}", ulid::Ulid::generate()),
            gcode_file_id: stored.file.id,
            process_preset: Some(task.process_preset),
            filament_presets: task.filaments.into_iter().map(|f| f.preset).collect(),
            presets_revision: output.presets_revision,
            slicer_version: output.slicer_version,
            estimated_duration_s: metadata.estimated_duration_s,
            total_grams: metadata.total_grams,
            paints: metadata.paints.clone(),
            layer_count: metadata.layer_count,
            layer_height_mm: metadata.layer_height_mm,
            sliced_at: self.deps.clock.now(),
            warnings: task.warnings.into_iter().chain(output.warnings).collect(),
        };
        Ok((slice, metadata.paints))
    }

    // ----- printing -----------------------------------------------------------

    /// The bytes of `gcode` are on the printer under `name`.
    async fn is_on_printer(&self, gcode: &StoredFile, name: &str) -> CoreResult<bool> {
        // Without the hash in its name, a file of the same name and size may
        // still be another one.
        if !name.contains(&gcode.id.as_str()[..8]) {
            return Ok(false);
        }
        match self.deps.link.list_storage().await {
            Ok(files) => Ok(files.iter().any(|f| f.filename == name && f.size_bytes == gcode.size_bytes)),
            Err(LinkError::Offline) => Err(LinkError::Offline.into()),
            Err(error) => {
                tracing::warn!(%error, "could not list printer storage; uploading again");
                Ok(false)
            }
        }
    }

    async fn upload_to_printer(&self, gcode: &StoredFile, name: &str) -> Result<(), UploadError> {
        let _turn = self.uploading.lock().await;
        let request = UploadRequest {
            path: self.path_of(gcode),
            printer_filename: name.to_owned(),
            size_bytes: gcode.size_bytes,
        };
        self.deps.link.upload(request).await
    }

    /// Starts an accepted print: at once when the file is on the printer,
    /// else after its upload.
    async fn start_print(self: Arc<Self>, accepted: AcceptedPrint) -> CoreResult<Job> {
        let result = self.try_start(&accepted).await;
        if result.is_err() {
            self.with(|domain, _| domain.release_start(&accepted.job_id));
        }
        result
    }

    async fn try_start(self: &Arc<Self>, accepted: &AcceptedPrint) -> CoreResult<Job> {
        if !self.is_on_printer(&accepted.gcode, &accepted.printer_filename).await? {
            let (job, task) = self.with(|domain, now| domain.commit_upload_first(accepted, now))?;
            tokio::spawn(self.clone().run_upload(task));
            return Ok(job);
        }
        let (start, baseline) =
            self.with(|domain, _| domain.build_start(&accepted.job_id, accepted.auto_leveling, &self.serve_url()))?;
        let sent = self.publish_start(Command::PrintStart(start)).await?;
        self.with(|domain, now| domain.commit_start(accepted, baseline, &sent, now))
    }

    /// Publishes `print/start`. A refusal still counts as sent: the report
    /// stream carries it too, and that is what fails the job.
    async fn publish_start(&self, command: Command) -> CoreResult<SentCommand> {
        let sent_at = self.deps.clock.now();
        match self.deps.link.send(command).await {
            Ok(outcome) => Ok(outcome.sent().clone()),
            Err(LinkError::Rejected(rejection)) => {
                Ok(SentCommand { request_id: rejection.request_id, command: rejection.command, sent_at })
            }
            Err(error) => Err(error.into()),
        }
    }

    fn serve_url(&self) -> String {
        format!("http://localhost:{}/serve/", self.config.ui_port)
    }

    /// Uploads a `sending` job's file, then starts it if it was confirmed.
    async fn run_upload(self: Arc<Self>, task: UploadTask) {
        let uploaded = self.upload_to_printer(&task.gcode, &task.printer_filename).await.map_err(|e| e.to_string());
        let pending = match self.with(|domain, now| domain.upload_done(&task.job_id, uploaded, now)) {
            Ok(Some(pending)) => pending,
            Ok(None) => return,
            Err(error) => return tracing::error!(%error, job = %task.job_id, "could not store the upload result"),
        };
        let started = async {
            let (start, baseline) =
                self.with(|domain, _| domain.build_start(&task.job_id, pending.auto_leveling, &self.serve_url()))?;
            let sent = self.publish_start(Command::PrintStart(start)).await?;
            self.with(|domain, now| domain.commit_start_after_upload(&task.job_id, baseline, &sent, now))
        };
        if let Err(error) = started.await {
            tracing::warn!(%error, job = %task.job_id, "the print did not start after its upload");
            if let Err(error) = self.with(|domain, now| domain.start_after_upload_failed(&task.job_id, &error, now)) {
                tracing::error!(%error, job = %task.job_id, "could not store the failed start");
            }
        }
    }

    async fn control(&self, id: &JobId, action: Control) -> CoreResult<Job> {
        let mut jobs = self.jobs.subscribe();
        let (before, command) = self.read(|domain| domain.control(id, action))?;
        // The printer may answer without naming the request. The job moving is
        // an answer too, so nobody waits for the reply to time out.
        let moved = async {
            loop {
                match jobs.recv().await {
                    Ok(job) if job.id == *id && job.status != before.status => break,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
                }
            }
        };
        tokio::select! {
            sent = self.deps.link.send(command) => { sent?; }
            () = moved => {}
        }
        Ok(self.read(|domain| domain.job(id))?.0)
    }

    // ----- printer controls -----------------------------------------------------

    fn require_online(&self) -> CoreResult<()> {
        if self.read(|d| d.live.is_online()) { Ok(()) } else { Err(LinkError::Offline.into()) }
    }

    /// Filament and slot changes would disturb a print.
    fn require_resting(&self) -> CoreResult<()> {
        self.require_online()?;
        self.read(|domain| {
            if let Some(job) = domain.active_job() {
                return Err(problem(ProblemCode::JobConflict, format!("{} is printing", job.id)));
            }
            let phase = domain.live.phase();
            if phase.accepts_print_start() {
                Ok(())
            } else {
                Err(problem(ProblemCode::PrinterBusy, format!("the printer is {phase}")))
            }
        })
    }

    fn slot(&self, index: u8) -> CoreResult<FilamentSlot> {
        let slot = self.read(|d| d.slots().into_iter().find(|s| s.index == index));
        slot.ok_or_else(|| problem(ProblemCode::NotFound, format!("the printer reports no slot {index}")))
    }

    async fn command(&self, command: Command) -> CoreResult<CommandAccepted> {
        self.require_online()?;
        Ok(accepted(self.deps.link.send(command).await?.sent()))
    }

    async fn set_light(self: &Arc<Self>, request: LightRequest) -> CoreResult<CommandAccepted> {
        request.validate().map_err(CoreError::validation)?;
        self.require_online()?;
        // Before the command, so its report is what clears it.
        let brightness_percent = self.with(|domain, at| {
            let brightness_percent = request.brightness_percent.unwrap_or(domain.live.brightness());
            domain.live.request_light(LightRequested { on: request.on, brightness_percent, at });
            brightness_percent
        });
        let sent = self.command(Command::LightControl { on: request.on, brightness_percent }).await;
        if sent.is_err() {
            self.with(|domain, _| domain.live.withdraw_light_request());
        }
        sent
    }

    async fn set_speed_mode(&self, request: SpeedModeRequest) -> CoreResult<CommandAccepted> {
        self.require_online()?;
        let task_id = self.read(|domain| {
            let job = domain.active_job().filter(|job| job.started_at.is_some());
            job.map(|job| domain.wire_task_id(Some(job)))
        });
        let task_id = task_id
            .ok_or_else(|| problem(ProblemCode::NoActivePrint, "the speed mode applies only to a running print"))?;
        self.command(Command::UpdatePrintSetting { task_id, setting: PrintSetting::SpeedMode(request.mode) }).await
    }

    async fn set_temperatures(&self, request: TemperaturesRequest) -> CoreResult<CommandAccepted> {
        request.validate().map_err(CoreError::validation)?;
        self.require_online()?;
        let TemperaturesRequest { nozzle_target, bed_target } = request;
        if !self.read(|d| phase::is_printing(d.live.phase())) {
            return self.command(Command::SetTemperatureIdle { nozzle_target, bed_target }).await;
        }
        let settings = [nozzle_target.map(PrintSetting::NozzleTarget), bed_target.map(PrintSetting::BedTarget)];
        let task_id = self.read(|d| d.wire_task_id(d.active_job()));
        let mut last = None;
        for setting in settings.into_iter().flatten() {
            let task_id = task_id.clone();
            last = Some(self.command(Command::UpdatePrintSetting { task_id, setting }).await?);
        }
        last.ok_or_else(|| CoreError::validation(vec![FieldError::new("", "set a target")]))
    }

    async fn update_slot(self: &Arc<Self>, index: u8, update: SlotUpdate) -> CoreResult<FilamentSlot> {
        update.validate().map_err(CoreError::validation)?;
        let slot = self.slot(index)?;
        let on_printer = update.material.is_some() || update.color.is_some();
        let material = update.material.as_deref().map(|m| m.trim().to_uppercase()).or(slot.material.clone());
        if on_printer {
            self.require_resting()?;
            if slot.status != SlotStatus::Loaded {
                return Err(problem(ProblemCode::PrinterBusy, format!("slot {} has no filament", index + 1)));
            }
        }
        let command = match (&material, update.color.or(slot.color)) {
            _ if !on_printer => None,
            (Some(material), Some(color)) if !material.is_empty() => Some(Command::SetSlotInfo {
                box_id: self.read(|d| d.live.box_id()),
                slot_index: index,
                material: material.clone(),
                color,
            }),
            (_, None) => {
                return Err(CoreError::validation(vec![FieldError::new("/color", "the slot has no colour yet")]));
            }
            _ => return Err(CoreError::validation(vec![FieldError::new("/material", "name the material")])),
        };
        match &update.profile_id {
            Patch::Unchanged => {}
            Patch::Clear => self.with(|domain, _| {
                domain.store.set_slot_profile(index, None)?;
                domain.reload_chosen_profiles()
            })?,
            Patch::Set(id) => self.with(|domain, _| -> CoreResult<()> {
                let invalid = |why: String| CoreError::validation(vec![FieldError::new("/profile_id", why)]);
                let profile = domain.library.get(id).ok_or_else(|| invalid(format!("unknown profile {id:?}")))?;
                let family = profile.material_family.clone();
                let loaded = material.as_deref().map(|m| domain.library.slot_family(m));
                if loaded.as_ref() != Some(&family) {
                    let loaded = loaded.unwrap_or_else(|| "nothing".to_owned());
                    return Err(invalid(format!("the profile is for {family}, the slot has {loaded}")));
                }
                domain.store.set_slot_profile(index, Some((id, &family)))?;
                Ok(domain.reload_chosen_profiles()?)
            })?,
        }
        if let Some(command) = command {
            self.command(command).await?;
        }
        self.slot(index)
    }

    async fn feed(&self, index: u8, direction: FeedDirection) -> CoreResult<CommandAccepted> {
        let slot = self.slot(index)?;
        self.require_resting()?;
        if direction == FeedDirection::Load && slot.status == SlotStatus::Empty {
            return Err(problem(ProblemCode::PrinterBusy, format!("slot {} is empty", index + 1)));
        }
        let feed = match direction {
            FeedDirection::Load => FeedKind::Load,
            FeedDirection::Unload => FeedKind::Unload,
        };
        let box_id = self.read(|d| d.live.box_id());
        self.command(Command::FeedFilament { box_id, slot_index: index, feed }).await
    }

    async fn start_capture(&self) -> CoreResult<CameraStatus> {
        let camera = &self.deps.camera;
        let mut frames = camera.frames();
        frames.mark_unchanged();
        camera.set_capture_state(CaptureState::Requested);
        let confirmed = async {
            // Keeps the pipeline trying while the printer turns its camera on.
            let viewer = async {
                loop {
                    let watching = camera.stream().await;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    drop(watching);
                }
            };
            let answer = async {
                match self.deps.link.send(Command::StartCapture).await {
                    Ok(CommandOutcome::Confirmed(_)) => Ok(()),
                    Ok(_) => std::future::pending().await,
                    Err(error) => Err(CoreError::from(error)),
                }
            };
            tokio::select! {
                answer = answer => answer,
                Ok(()) = frames.changed() => Ok(()),
                () = viewer => Ok(()),
            }
        };
        let result = tokio::time::timeout(CAPTURE_WINDOW, confirmed).await.unwrap_or_else(|_| {
            Err(problem(ProblemCode::PrinterTimeout, "the printer did not start sending video within 8 s"))
        });
        camera.set_capture_state(if result.is_ok() { CaptureState::Confirmed } else { CaptureState::Unknown });
        result.map(|()| camera.status())
    }

    // ----- updates --------------------------------------------------------------

    async fn check_update(self: &Arc<Self>) -> CoreResult<UpdateStatus> {
        let cached = self.read(|d| d.store.update_cache())?;
        let status = self.checker.check(cached, self.deps.clock.now()).await;
        self.with(|domain, _| domain.store.set_update_cache(&status))?;
        Ok(status)
    }
}

/// Answers from memory or SQLite.
fn ready<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

impl CoreApi for Service {
    fn health(&self) -> Health {
        let link = self.0.state.borrow().link.status;
        Health { status: HealthStatus::Ok, version: self.0.config.version.clone(), link }
    }

    fn system_info(&self) -> BoxFuture<'_, CoreResult<SystemInfo>> {
        let config = &self.0.config;
        let free = rustix::fs::statvfs(&config.data_dir).map(|fs| fs.f_bavail * fs.f_frsize);
        let device: Vec<char> = config.device_id.chars().collect();
        ready(free.map_err(|e| internal("could not read the free disk space", e)).map(|data_dir_bytes_free| {
            SystemInfo {
                version: config.version.clone(),
                install_mode: config.install_mode,
                started_at: self.0.started_at,
                printer: SystemPrinter {
                    host: config.printer_host.clone(),
                    mqtt_port: config.mqtt_port,
                    model_id: config.model_id.clone(),
                    device_id_suffix: device[device.len().saturating_sub(4)..].iter().collect(),
                    settings_source: config.settings_source,
                },
                data_dir_bytes_free,
                slicer: self.0.deps.slicer.info(),
            }
        }))
    }

    fn update_status(&self) -> BoxFuture<'_, CoreResult<UpdateStatus>> {
        let cached = self.0.read(|d| d.store.update_cache());
        ready(cached.map(|cached| self.0.checker.status(cached)).map_err(CoreError::from))
    }

    fn check_for_update(&self) -> BoxFuture<'_, CoreResult<UpdateStatus>> {
        Box::pin(async {
            {
                let mut last = lock(&self.0.last_manual_check);
                if last.is_some_and(|at| at.elapsed() < MANUAL_CHECK_INTERVAL) {
                    return Err(problem(ProblemCode::RateLimited, "checked less than a minute ago"));
                }
                *last = Some(Instant::now());
            }
            self.0.check_update().await
        })
    }

    fn preferences(&self) -> BoxFuture<'_, CoreResult<Preferences>> {
        ready(Ok(self.0.read(|d| d.preferences.clone())))
    }

    fn update_preferences(&self, patch: PreferencesPatch) -> BoxFuture<'_, CoreResult<Preferences>> {
        let known = |id: &String| self.presets().process.iter().any(|p| p.id == *id);
        let checked = patch.validate().and_then(|()| match &patch.default_process_preset {
            Some(id) if !known(id) => Err(vec![FieldError::new("/default_process_preset", "unknown preset")]),
            _ => Ok(()),
        });
        ready(checked.map_err(CoreError::validation).and_then(|()| {
            self.0.with(|domain, _| {
                let next = patch.apply_to(&domain.preferences);
                domain.store.set_preferences(&next)?;
                domain.preferences = next.clone();
                Ok(next)
            })
        }))
    }

    fn printer_state(&self) -> Arc<PrinterState> {
        self.0.state.borrow().clone()
    }

    fn subscribe_state(&self) -> watch::Receiver<Arc<PrinterState>> {
        self.0.state.subscribe()
    }

    fn set_light(&self, request: LightRequest) -> BoxFuture<'_, CoreResult<CommandAccepted>> {
        Box::pin(self.0.set_light(request))
    }

    fn set_fan(&self, request: FanRequest) -> BoxFuture<'_, CoreResult<CommandAccepted>> {
        Box::pin(async move {
            request.validate().map_err(CoreError::validation)?;
            self.0.command(Command::SetFanSpeed { percent: request.percent }).await
        })
    }

    fn set_speed_mode(&self, request: SpeedModeRequest) -> BoxFuture<'_, CoreResult<CommandAccepted>> {
        Box::pin(self.0.set_speed_mode(request))
    }

    fn set_temperatures(&self, request: TemperaturesRequest) -> BoxFuture<'_, CoreResult<CommandAccepted>> {
        Box::pin(self.0.set_temperatures(request))
    }

    fn printer_storage(&self) -> BoxFuture<'_, CoreResult<PrinterStorage>> {
        Box::pin(async {
            let entries = self.0.deps.link.list_storage().await?;
            self.0.read(|domain| {
                let usage = domain.live.storage();
                let files = entries
                    .into_iter()
                    .map(|entry| {
                        Ok(PrinterStorageFile {
                            file_id: domain.store.file_by_printer_filename(&entry.filename)?,
                            filename: entry.filename,
                            size_bytes: entry.size_bytes,
                            modified_at: entry.modified_at,
                        })
                    })
                    .collect::<StoreResult<_>>()?;
                Ok(PrinterStorage {
                    files,
                    total_bytes: usage.map(|u| u.total_bytes),
                    used_bytes: usage.map(|u| u.used_bytes),
                })
            })
        })
    }

    fn delete_printer_storage_file(&self, printer_filename: String) -> BoxFuture<'_, CoreResult<()>> {
        Box::pin(async move {
            let is_needed = self.0.read(|domain| -> StoreResult<bool> {
                let sending = domain.store.jobs_with_status(&[kx_types::JobStatus::Sending])?;
                let mut jobs = sending.iter().map(|(job, _)| job).chain(domain.active_job());
                Ok(jobs.any(|job| job.printer_filename.as_ref() == Some(&printer_filename)))
            })?;
            if is_needed {
                return Err(problem(ProblemCode::JobConflict, "a job is using that file"));
            }
            Ok(self.0.deps.link.delete_from_storage(printer_filename).await?)
        })
    }

    fn camera_status(&self) -> CameraStatus {
        self.0.deps.camera.status()
    }

    fn camera_snapshot(&self, max_age: Duration) -> BoxFuture<'_, CoreResult<CameraFrame>> {
        Box::pin(async move {
            let frame = self.0.deps.camera.snapshot(max_age).await?;
            Ok(CameraFrame { jpeg: frame.jpeg, age: frame.age })
        })
    }

    fn camera_stream(&self) -> BoxFuture<'_, CoreResult<broadcast::Receiver<Bytes>>> {
        Box::pin(async { Ok(self.0.deps.camera.stream().await?) })
    }

    fn set_camera_capture(&self, enabled: bool) -> BoxFuture<'_, CoreResult<CameraStatus>> {
        Box::pin(async move {
            self.0.require_online()?;
            if enabled {
                return self.0.start_capture().await;
            }
            self.0.command(Command::StopCapture).await?;
            self.0.deps.camera.set_capture_state(CaptureState::Stopped);
            Ok(self.0.deps.camera.status())
        })
    }

    fn reset_camera(&self) -> CameraStatus {
        self.0.deps.camera.reset()
    }

    fn filament_slots(&self) -> FilamentSlots {
        self.0.read(Domain::filament)
    }

    fn update_filament_slot(&self, slot_index: u8, update: SlotUpdate) -> BoxFuture<'_, CoreResult<FilamentSlot>> {
        Box::pin(self.0.update_slot(slot_index, update))
    }

    fn feed_filament_slot(
        &self,
        slot_index: u8,
        direction: FeedDirection,
    ) -> BoxFuture<'_, CoreResult<CommandAccepted>> {
        Box::pin(self.0.feed(slot_index, direction))
    }

    fn filament_profiles(&self, query: FilamentProfilesQuery) -> BoxFuture<'_, CoreResult<FilamentProfiles>> {
        let family = query.material.as_deref().map(material::family);
        let profiles = self.0.read(|domain| {
            let wanted = domain.library.iter().filter(|p| {
                family.as_ref().is_none_or(|f| p.material_family == *f)
                    && query.vendor.as_ref().is_none_or(|v| p.vendor.eq_ignore_ascii_case(v))
                    && query.source.is_none_or(|s| p.source == s)
            });
            wanted.cloned().collect()
        });
        ready(Ok(FilamentProfiles { profiles }))
    }

    fn import_filament_profiles(&self, upload: StagedUpload) -> BoxFuture<'_, CoreResult<ProfileImport>> {
        Box::pin(async move {
            let staged = Staged(upload.path);
            let library = self.0.read(|d| d.library.clone());
            let (imported, warnings) = blocking(move || {
                profiles::read_import(&staged.0, &upload.filename, &library)
                    .map_err(|why| CoreError::validation(vec![FieldError::new("/file", why)]))
            })
            .await?;
            self.0.with(|domain, _| {
                for profile in &imported {
                    domain.store.put_user_profile(profile)?;
                }
                domain.library = profiles::Library::new(domain.store.user_profiles()?);
                Ok(ProfileImport { imported, warnings })
            })
        })
    }

    fn delete_filament_profile(&self, profile_id: String) -> BoxFuture<'_, CoreResult<()>> {
        ready(self.0.with(|domain, _| {
            let source = domain.library.get(&profile_id).map(|p| p.source);
            match source {
                None => Err(problem(ProblemCode::NotFound, format!("no profile {profile_id:?}"))),
                Some(ProfileSource::System) => {
                    Err(problem(ProblemCode::InvalidTransition, "system profiles cannot be deleted"))
                }
                Some(ProfileSource::User) => {
                    domain.store.delete_user_profile(&profile_id)?;
                    domain.library = profiles::Library::new(domain.store.user_profiles()?);
                    Ok(())
                }
            }
        }))
    }

    fn staging_dir(&self) -> PathBuf {
        self.0.staging()
    }

    fn list_files(&self, query: FilesQuery) -> BoxFuture<'_, CoreResult<FilesPage>> {
        let page = self.0.read(|domain| {
            domain.store.list_files(query.kind, query.q.as_deref(), query.limit, query.page_token.as_deref())
        });
        ready(page.map(|(files, next_page_token)| FilesPage { files, next_page_token }).map_err(CoreError::from))
    }

    fn upload_file(&self, upload: StagedUpload) -> BoxFuture<'_, CoreResult<UploadOutcome>> {
        Box::pin(self.0.store_staged(upload))
    }

    fn get_file(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<StoredFile>> {
        ready(self.0.read(|d| d.file(&file_id)))
    }

    fn delete_file(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<()>> {
        ready(self.0.with(|domain, _| {
            let file = domain.file(&file_id)?;
            if domain.store.file_in_use(&file_id)? {
                return Err(problem(ProblemCode::JobConflict, "an open job uses this file"));
            }
            domain.store.delete_file(&file_id)?;
            match std::fs::remove_file(self.0.path_of(&file)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(internal("could not delete the file", error))
                }
                _ => Ok(()),
            }
        }))
    }

    fn file_thumbnail(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<Bytes>> {
        ready(self.0.read(|domain| {
            let thumbnail = domain.store.file_thumbnail(&file_id)?;
            thumbnail.map(Bytes::from).ok_or_else(|| problem(ProblemCode::NotFound, "the file has no thumbnail"))
        }))
    }

    fn file_content(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<FileContent>> {
        ready(self.0.read(|d| d.file(&file_id)).map(|file| FileContent {
            path: self.0.path_of(&file),
            filename: file.filename,
            size_bytes: file.size_bytes,
        }))
    }

    fn file_geometry(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<Bytes>> {
        Box::pin(async move {
            let file = self.0.read(|d| d.file(&file_id))?;
            if !file.kind.is_model() {
                return Err(problem(ProblemCode::UnsupportedFileType, "only a model has geometry"));
            }
            let path = self.0.path_of(&file);
            blocking(move || {
                let geometry = mesh::read(&path, file.kind, stem(&file.filename))
                    .map_err(|why| problem(ProblemCode::UnsupportedFileType, why))?;
                geometry.encode().map(Bytes::from).map_err(|e| internal("could not encode a model", e))
            })
            .await
        })
    }

    fn file_toolpath(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<Bytes>> {
        Box::pin(async move {
            let file = self.0.read(|d| d.file(&file_id))?;
            if file.kind.is_model() {
                return Err(problem(ProblemCode::UnsupportedFileType, "only G-code has a toolpath"));
            }
            let path = self.0.path_of(&file);
            blocking(move || toolpath::encode(&path).map(Bytes::from).map_err(|e| internal("could not read G-code", e)))
                .await
        })
    }

    fn presets(&self) -> PresetCatalog {
        self.0.deps.slicer.presets()
    }

    fn settings(&self) -> Arc<SettingsCatalog> {
        self.0.deps.slicer.settings()
    }

    fn job_request(&self, job_id: JobId) -> BoxFuture<'_, CoreResult<JobCreate>> {
        ready(self.0.read(|d| d.job_request(&job_id)))
    }

    fn list_jobs(&self, query: JobsQuery) -> BoxFuture<'_, CoreResult<JobsPage>> {
        ready(self.0.read(|d| d.store.list_jobs(&query)).map_err(CoreError::from))
    }

    fn create_job(&self, surface: Surface, request: JobCreate) -> BoxFuture<'_, CoreResult<Job>> {
        let catalog = self.presets();
        let settings = self.0.deps.slicer.settings();
        let slicer = self.0.deps.slicer.info();
        let created = self.0.with(|domain, now| {
            if domain.file(&request.file_id)?.kind.is_model() && !slicer.available {
                return Err(problem(ProblemCode::SlicerUnavailable, "OrcaSlicer is not available on the server"));
            }
            domain.create_job(surface, &request, &catalog, &settings, now)
        });
        ready(created.map(|(job, task)| {
            if let Some(task) = task {
                self.0.spawn_slice(task);
            }
            job
        }))
    }

    fn get_job(&self, job_id: JobId) -> BoxFuture<'_, CoreResult<Job>> {
        ready(self.0.read(|d| d.job(&job_id)).map(|(job, _)| job))
    }

    fn job_preview(&self, job_id: JobId) -> BoxFuture<'_, CoreResult<Bytes>> {
        ready(self.0.read(|domain| {
            let (job, _) = domain.job(&job_id)?;
            for id in [gcode_id(&job), job.file_id.as_ref()].into_iter().flatten() {
                if let Some(thumbnail) = domain.store.file_thumbnail(id)? {
                    return Ok(Bytes::from(thumbnail));
                }
            }
            Err(problem(ProblemCode::NotFound, "the job has no preview"))
        }))
    }

    fn send_job(&self, _surface: Surface, job_id: JobId) -> BoxFuture<'_, CoreResult<Job>> {
        ready(self.0.with(|domain, now| domain.send(&job_id, now)).map(|(job, task)| {
            tokio::spawn(self.0.clone().run_upload(task));
            job
        }))
    }

    fn print_job(&self, surface: Surface, job_id: JobId, request: PrintRequest) -> BoxFuture<'_, CoreResult<Job>> {
        Box::pin(async move {
            let accept = StartRequest::Confirmed(surface, &request);
            let accepted = self.0.with(|domain, now| domain.accept_print(&job_id, accept, now))?;
            detached(self.0.clone().start_print(accepted)).await
        })
    }

    fn pause_job(&self, _surface: Surface, job_id: JobId) -> BoxFuture<'_, CoreResult<Job>> {
        Box::pin(async move { self.0.control(&job_id, Control::Pause).await })
    }

    fn resume_job(&self, _surface: Surface, job_id: JobId) -> BoxFuture<'_, CoreResult<Job>> {
        Box::pin(async move { self.0.control(&job_id, Control::Resume).await })
    }

    fn cancel_job(&self, _surface: Surface, job_id: JobId, request: CancelRequest) -> BoxFuture<'_, CoreResult<Job>> {
        Box::pin(async move {
            if !request.confirm {
                return Err(CoreError::validation(vec![FieldError::new("/confirm", "must be true")]));
            }
            self.0.control(&job_id, Control::Cancel).await
        })
    }

    fn discard_job(&self, _surface: Surface, job_id: JobId, request: DiscardRequest) -> BoxFuture<'_, CoreResult<Job>> {
        let discarded = self.0.with(|domain, now| domain.discard(&job_id, request.delete_from_printer, now));
        if discarded.is_ok()
            && let Some(slice) = lock(&self.0.slices).remove(&job_id)
        {
            slice.abort();
        }
        ready(discarded)
    }

    fn active_job(&self) -> BoxFuture<'_, CoreResult<Option<Job>>> {
        ready(Ok(self.0.read(|d| d.active_job().cloned())))
    }

    fn subscribe_jobs(&self) -> broadcast::Receiver<Job> {
        self.0.jobs.subscribe()
    }

    fn events_page(&self, query: EventsQuery) -> BoxFuture<'_, CoreResult<EventsPage>> {
        let now = self.0.deps.clock.now();
        ready(self.0.read(|d| d.store.events_page(&query, now, d.active_job().is_some())).map_err(CoreError::from))
    }

    fn subscribe_log(&self) -> watch::Receiver<()> {
        self.0.log.subscribe()
    }

    fn orca_upload(&self, upload: StagedUpload) -> BoxFuture<'_, CoreResult<OrcaUpload>> {
        Box::pin(async move {
            let staged = Staged(upload.path);
            if FileKind::from_filename(base_name(&upload.filename)) != Some(FileKind::Gcode) {
                return Err(problem(
                    ProblemCode::UnsupportedFileType,
                    "send plain .gcode; .gcode.3mf is not supported",
                ));
            }
            self.0.require_online()?;
            let core = self.0.clone();
            detached(async move {
                let file = core.store_file(staged.0.clone(), upload.filename).await?.file;
                let name = core.with(|domain, _| domain.storage_name(&file))?;
                if !core.is_on_printer(&file, &name).await? {
                    let uploaded = core.upload_to_printer(&file, &name).await;
                    let error = uploaded.as_ref().err().map(ToString::to_string);
                    core.with(|domain, now| domain.upload_result(Some(&file.id), None, error.as_deref(), now))?;
                    uploaded?;
                }
                let job = core.with(|domain, now| domain.create_orca_job(&file, Some(&name), now))?;
                Ok(OrcaUpload { file, job })
            })
            .await
        })
    }

    fn orca_print_start(&self, printer_filename: String) -> BoxFuture<'_, CoreResult<Job>> {
        Box::pin(async move {
            let accepted = self.0.with(|domain, now| {
                let id = domain.orca_job(base_name(&printer_filename), now)?;
                domain.accept_print(&id, StartRequest::OrcaClick, now)
            })?;
            detached(self.0.clone().start_print(accepted)).await
        })
    }
}
