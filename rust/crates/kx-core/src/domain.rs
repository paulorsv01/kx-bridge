//! The domain: every rule about jobs, printer errors and events, applied to
//! one state under one lock.
//!
//! Synchronous on purpose. A call changes the state and the database, and
//! leaves what must happen outside (commands, broadcasts) in [`Domain::take`]
//! for the async side to carry out. Time comes in as an argument, so tests
//! drive it.

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use kx_types::{
    Confirmation, ConfirmedVia, ErrorId, ErrorState, FieldError, FileId, FileMetadata, Job, JobCreate, JobError, JobId,
    JobOrigin, JobProgress, JobStatus, Link, LinkReason, LinkStatus, MaterialRequest, Paint, PauseReason, Preferences,
    PrintRequest, PrinterErrorEvent, PrinterErrorKind, PrinterFilenameStyle, PrinterPhase, PrinterState, ProblemCode,
    SliceResult, SlotMappingStatus, SlotResolution, StoredFile, Timestamp, anycubic_help_url, error_detail,
    job_error_code,
};
use kx_types::{PartKind, Scene, ScenePart, SettingScope, Settings, SettingsCatalog};
use serde_json::{Map, Value, json};

use crate::api::{CoreError, CoreResult, Surface};
use crate::live::{Live, PrintContext, Sighting};
use crate::ports::{
    Command, CommandRejection, Inbound, PrintStart, PrintStartedReport, Report, SentCommand, SliceFilament,
};
use crate::profiles::Library;
use crate::store::{JobInternal, PendingPrint, StartBaseline, Store, StoreError, StoreResult};
use crate::{mapping, phase};

/// A start without evidence fails after this long (jobs.md §2).
const START_WINDOW: Duration = Duration::from_secs(90);
/// A shorter link loss is not an error (api/events.md §5 rule 1).
const LINK_LOSS_GRACE: Duration = Duration::from_secs(15);
/// An idle printer this long means the end of the print was missed.
const IDLE_GRACE: Duration = Duration::from_secs(30);
/// Reports that still show the print that just ended are ignored this long.
const ENDED_ECHO: Duration = Duration::from_secs(15);
/// The Kobra X has four slots.
const SLOTS: u8 = 4;
/// Far more than fits the plate.
const MAX_SCENE_OBJECTS: usize = 256;
/// Process settings that name a filament, counted from 1.
const FILAMENT_SETTINGS: [&str; 9] = [
    "support_filament",
    "support_interface_filament",
    "outer_wall_filament_id",
    "inner_wall_filament_id",
    "sparse_infill_filament_id",
    "internal_solid_filament_id",
    "top_surface_filament_id",
    "bottom_surface_filament_id",
    "wipe_tower_filament",
];

const CONNECTION_LOST: &str = "connection_lost";
const CREDENTIALS_REJECTED: &str = "credentials_rejected";

/// Work for the async side.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// The tip-forming retract two seconds after a feed ends.
    FormTip {
        box_id: i32,
        slot_index: u8,
    },
    StartCapture,
    DeletePrinterFile(String),
}

/// What a call changed.
#[derive(Debug, Default)]
pub struct Changes {
    pub effects: Vec<Effect>,
    pub jobs: Vec<Job>,
    pub log_grew: bool,
}

/// A print request that passed every check, holding the only start slot.
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedPrint {
    pub job_id: JobId,
    pub gcode: StoredFile,
    pub printer_filename: String,
    origin: JobOrigin,
    confirmation: Confirmation,
    pub auto_leveling: bool,
}

/// A slice to run for a job in `slicing`.
#[derive(Debug, Clone, PartialEq)]
pub struct SliceTask {
    pub job_id: JobId,
    pub model: StoredFile,
    pub plate: u32,
    /// A plate laid out by hand, and the files its parts come from.
    pub scene: Option<(Scene, Vec<StoredFile>)>,
    pub process_preset: String,
    pub process_settings: Settings,
    pub filaments: Vec<SliceFilament>,
    pub warnings: Vec<String>,
}

/// An upload to run for a job in `sending`.
#[derive(Debug, Clone, PartialEq)]
pub struct UploadTask {
    pub job_id: JobId,
    pub gcode: StoredFile,
    pub printer_filename: String,
}

/// How the caller asks for a print (jobs.md §3).
#[derive(Debug, Clone, Copy)]
pub enum StartRequest<'a> {
    /// The UI or the MCP, with a confirmation in the body.
    Confirmed(Surface, &'a PrintRequest),
    /// An OrcaSlicer Print click, which is the confirmation (docs/design.md D6).
    OrcaClick,
}

struct EndedPrint {
    filename: Option<String>,
    task_id: Option<String>,
    at: Timestamp,
    /// Set when the job was given up on before the printer showed anything.
    unconfirmed: Option<JobId>,
}

struct ActiveJob {
    job: Job,
    internal: JobInternal,
}

pub struct Domain {
    pub store: Store,
    pub live: Live,
    pub library: Library,
    pub preferences: Preferences,
    chosen_profiles: Vec<(u8, String)>,
    active: Option<ActiveJob>,
    context: PrintContext,
    /// The link just returned: the next report decides what became of the job.
    reconcile: bool,
    offline_since: Option<Timestamp>,
    idle_since: Option<Timestamp>,
    ended: Option<EndedPrint>,
    /// A print request between its checks and its `print/start`.
    reserved: Option<(JobId, String)>,
    rejections: VecDeque<CommandRejection>,
    changes: Changes,
}

fn problem(code: ProblemCode, message: impl Into<String>) -> CoreError {
    CoreError::new(code, message)
}

fn invalid(pointer: &str, message: impl Into<String>) -> CoreError {
    CoreError::validation(vec![FieldError::new(pointer, message)])
}

fn not_found(id: &JobId) -> CoreError {
    problem(ProblemCode::NotFound, format!("job {id} not found"))
}

pub fn new_job_id() -> JobId {
    JobId::new(format!("job_{}", ulid::Ulid::generate())).expect("a ULID is 26 upper-case characters")
}

/// The display name without its extension.
pub fn stem(filename: &str) -> &str {
    let lower = filename.to_ascii_lowercase();
    let cut = [".gcode", ".3mf", ".stl"].iter().find(|e| lower.ends_with(**e)).map_or(0, |e| e.len());
    let stem = &filename[..filename.len() - cut];
    if stem.is_empty() { filename } else { stem }
}

/// The file's name on printer storage. The hash keeps two different files
/// with the same name apart (docs/design.md D3).
pub fn printer_filename(file: &StoredFile, style: PrinterFilenameStyle) -> String {
    let clean = |text: &str| -> String {
        let text: String =
            text.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
        text.trim().trim_start_matches('.').chars().take(100).collect()
    };
    match style {
        PrinterFilenameStyle::HashSuffix => format!("{}-{}.gcode", clean(stem(&file.filename)), &file.id.as_str()[..8]),
        PrinterFilenameStyle::Original => format!("{}.gcode", clean(stem(&file.filename))),
    }
}

impl Domain {
    /// Opens on what the last run left behind. Uploads and slices died with
    /// it; prints are decided by the first reports (jobs.md §6).
    pub fn new(store: Store, link: Link, now: Timestamp) -> StoreResult<Self> {
        let preferences = store.preferences()?;
        let library = Library::new(store.user_profiles()?);
        let mut domain = Self {
            live: Live::new(link),
            library,
            preferences,
            chosen_profiles: Vec::new(),
            active: None,
            context: PrintContext::default(),
            reconcile: true,
            offline_since: None,
            idle_since: None,
            ended: None,
            reserved: None,
            rejections: VecDeque::new(),
            changes: Changes::default(),
            store,
        };
        domain.reload_chosen_profiles()?;
        for (job, internal) in domain.store.jobs_with_status(&[JobStatus::Sending])? {
            let error = job_error(job_error_code::UPLOAD_INTERRUPTED, "the bridge restarted during the upload");
            domain.back_to_ready(job, internal, error, now)?;
        }
        for (mut job, internal) in domain.store.jobs_with_status(&[JobStatus::Slicing])? {
            job.status = JobStatus::SliceFailed;
            job.error = Some(job_error(job_error_code::SLICER_FAILED, "the bridge restarted while slicing"));
            job.ended_at = Some(now);
            domain.save(job, internal, JobStatus::Slicing, now)?;
        }
        domain.reload_active()?;
        Ok(domain)
    }

    /// The changes since the last call, for the async side to publish.
    pub fn take(&mut self) -> Changes {
        std::mem::take(&mut self.changes)
    }

    pub fn snapshot(&self) -> PrinterState {
        self.live.snapshot(&self.library, &self.chosen_profiles, &self.context)
    }

    pub fn slots(&self) -> Vec<kx_types::FilamentSlot> {
        self.live.slots(&self.library, &self.chosen_profiles)
    }

    pub fn filament(&self) -> kx_types::FilamentSlots {
        self.live.filament(&self.library, &self.chosen_profiles)
    }

    pub fn reload_chosen_profiles(&mut self) -> StoreResult<()> {
        self.chosen_profiles = self.store.slot_profiles()?.into_iter().map(|(slot, id, _)| (slot, id)).collect();
        Ok(())
    }

    pub fn active_job(&self) -> Option<&Job> {
        self.active.as_ref().map(|a| &a.job)
    }

    /// What names a job's print in a command. A print started over the network
    /// can lack an id of its own. The printer then gets back the placeholder it
    /// reported, or the one of `print/start`.
    pub fn wire_task_id(&self, job: Option<&Job>) -> String {
        let id = job.and_then(|job| job.printer_task_id.as_ref()).or(self.live.placeholder_task.as_ref());
        id.cloned().unwrap_or_else(|| "-1".to_owned())
    }

    pub fn job(&self, id: &JobId) -> CoreResult<(Job, JobInternal)> {
        self.store.get_job(id)?.ok_or_else(|| not_found(id))
    }

    pub fn file(&self, id: &FileId) -> CoreResult<StoredFile> {
        let row = self.store.get_file(id)?;
        row.map(|r| r.file).ok_or_else(|| problem(ProblemCode::NotFound, format!("file {id} not found")))
    }

    // ----- writing jobs ---------------------------------------------------

    fn save(&mut self, job: Job, internal: JobInternal, from: JobStatus, now: Timestamp) -> StoreResult<()> {
        self.changes.log_grew |= self.store.update_job(&job, &internal, from, now)?.is_some();
        self.changes.jobs.push(job);
        self.reload_active()
    }

    fn insert(&mut self, job: Job, internal: &JobInternal, now: Timestamp) -> StoreResult<()> {
        self.store.insert_job(&job, internal, true, now)?;
        self.changes.log_grew = true;
        self.changes.jobs.push(job);
        self.reload_active()
    }

    fn reload_active(&mut self) -> StoreResult<()> {
        let previous = self.active.take().map(|a| a.job.id);
        self.active = self.store.active_job()?.map(|(job, internal)| ActiveJob { job, internal });
        let job = self.active.as_ref().map(|a| &a.job);
        if job.map(|j| &j.id) == previous.as_ref() {
            return Ok(());
        }
        let file = job.and_then(gcode_id).map(|id| self.store.get_file(id)).transpose()?.flatten();
        let metadata = file.and_then(|row| match row.file.metadata {
            FileMetadata::Gcode(metadata) => Some(metadata),
            FileMetadata::Model(_) => None,
        });
        self.context = PrintContext {
            job_id: job.map(|j| j.id.clone()),
            slicer_estimate_s: metadata.as_ref().and_then(|m| m.estimated_duration_s),
            layer_height_mm: metadata.as_ref().and_then(|m| m.layer_height_mm),
            first_layer_height_mm: metadata.as_ref().and_then(|m| m.first_layer_height_mm),
            pause: None,
        };
        self.reload_pause()
    }

    /// The pause reason is the raised error of the active job, so it survives
    /// a restart.
    fn reload_pause(&mut self) -> StoreResult<()> {
        let Some(id) = &self.context.job_id else { return Ok(()) };
        let raised = self.store.raised_errors(&pause_errors(id))?;
        self.context.pause = raised.into_iter().map(|(_, e)| e).max_by_key(|e| e.raised_at).map(|error| PauseReason {
            printer_code: error.printer_code,
            message: error.message,
            help_url: error.help_url,
            error_id: error.error_id,
        });
        Ok(())
    }

    fn back_to_ready(
        &mut self,
        mut job: Job,
        mut internal: JobInternal,
        error: JobError,
        now: Timestamp,
    ) -> StoreResult<()> {
        job.status = JobStatus::Ready;
        job.last_error = Some(error);
        job.confirmation = None;
        internal.pending_print = None;
        self.save(job, internal, JobStatus::Sending, now)
    }

    // ----- creating jobs --------------------------------------------------

    /// `createJob`. Returns the slice to run for a model.
    pub fn create_job(
        &mut self,
        surface: Surface,
        request: &JobCreate,
        catalog: &kx_types::PresetCatalog,
        settings: &SettingsCatalog,
        now: Timestamp,
    ) -> CoreResult<(Job, Option<SliceTask>)> {
        let file = self.file(&request.file_id)?;
        let name = request.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(stem(&file.filename));
        let mut job = blank_job(surface.origin(), JobStatus::Ready, name, now);
        job.file_id = Some(file.id.clone());
        let materials = request.materials.as_deref().unwrap_or_default();
        if let Some(slot) = materials.iter().filter_map(|m| m.slot_index).find(|s| *s >= SLOTS) {
            return Err(invalid("/materials", format!("slot {slot} does not exist")));
        }
        let mut internal = JobInternal::default();

        let task = match &file.metadata {
            FileMetadata::Gcode(metadata) => {
                internal.paints = used_paints(&metadata.paints);
                let requests: Vec<MaterialRequest> = internal
                    .paints
                    .iter()
                    .map(|paint| {
                        let named = materials.iter().find(|m| m.paint_index.unwrap_or(0) == paint.paint_index);
                        let mut request = named.cloned().unwrap_or_else(|| mapping::request_for(paint));
                        request.paint_index = Some(paint.paint_index);
                        request
                    })
                    .collect();
                job.process_preset = metadata.process_preset.clone();
                job.slot_mapping = Some(mapping::resolve(&requests, &self.slots(), self.live.slots_observed_at));
                None
            }
            FileMetadata::Model(metadata) => {
                let plate = request.plate();
                if plate == 0 || plate > metadata.plates {
                    return Err(invalid("/plate", format!("the model has {} plate(s)", metadata.plates)));
                }
                let preset =
                    request.process_preset.clone().unwrap_or_else(|| self.preferences.default_process_preset.clone());
                if !catalog.process.iter().any(|p| p.id == preset) {
                    return Err(invalid("/process_preset", format!("unknown preset {preset:?}")));
                }
                let check = |pointer: &str, scope, changes: &Settings| {
                    settings.check(scope, changes).map_err(|why| invalid(pointer, why))
                };
                check("/process_settings", SettingScope::Process, &request.process_settings)?;
                for (index, changes) in request.filament_settings.iter().enumerate() {
                    check(&format!("/filament_settings/{index}"), SettingScope::Filament, changes)?;
                }
                for key in FILAMENT_SETTINGS {
                    let number = request.process_settings.get(key).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
                    if number > materials.len() {
                        return Err(invalid("/process_settings", format!("{key}: there is no filament {number}")));
                    }
                }
                let scene = match &request.scene {
                    Some(scene) => Some((scene.clone(), self.scene_files(scene, materials.len(), &check)?)),
                    None => None,
                };
                let why = match materials.len() {
                    0 => Some("name the material to print with"),
                    1 => None,
                    _ if scene.is_none() => Some("several materials need a scene that says what prints with each"),
                    count if count > usize::from(SLOTS) => Some("the printer holds four materials"),
                    _ => None,
                };
                if let Some(why) = why {
                    return Err(invalid("/materials", why));
                }
                let requests: Vec<MaterialRequest> = (0..)
                    .zip(materials)
                    .map(|(index, material)| MaterialRequest { paint_index: Some(index), ..material.clone() })
                    .collect();
                let mapping = mapping::resolve(&requests, &self.slots(), self.live.slots_observed_at);
                let mut warnings = Vec::new();
                let mut filaments = Vec::new();
                for (index, (material, entry)) in materials.iter().zip(&mapping.entries).enumerate() {
                    let slot = self.slots().into_iter().find(|s| Some(s.index) == entry.slot_index);
                    let family = crate::material::family(&material.material);
                    let profile = slot.as_ref().and_then(|s| s.profile.as_ref()).map(|p| p.name.clone());
                    let filament = catalog
                        .filament
                        .iter()
                        .find(|p| Some(&p.id) == profile.as_ref())
                        .or_else(|| catalog.filament.iter().find(|p| p.material_family == family))
                        .ok_or_else(|| {
                            let pointer = format!("/materials/{index}/material");
                            invalid(&pointer, format!("the server has no slicing preset for {family}"))
                        })?;
                    if slot.is_none() {
                        warnings.push(format!("no slot was chosen yet; sliced with {:?}", filament.id));
                    }
                    filaments.push(SliceFilament {
                        preset: filament.id.clone(),
                        color: material.color.or_else(|| slot.and_then(|s| s.color)),
                        settings: request.filament_settings.get(index).cloned().unwrap_or_default(),
                    });
                }
                if scene.is_none() && metadata.paints.iter().filter(|p| p.used).count() > 1 {
                    warnings.push("the model uses several filaments; it was sliced with one".to_owned());
                }
                internal.request = Some(request.clone());
                job.status = JobStatus::Slicing;
                job.process_preset = Some(preset.clone());
                job.slot_mapping = Some(mapping);
                Some(SliceTask {
                    job_id: job.id.clone(),
                    model: file.clone(),
                    plate,
                    scene,
                    process_preset: preset,
                    process_settings: request.process_settings.clone(),
                    filaments,
                    warnings,
                })
            }
        };
        self.insert(job.clone(), &internal, now)?;
        Ok((job, task))
    }

    /// Checks a scene and finds the files of its parts.
    fn scene_files(
        &self,
        scene: &Scene,
        materials: usize,
        check: &dyn Fn(&str, SettingScope, &Settings) -> CoreResult<()>,
    ) -> CoreResult<Vec<StoredFile>> {
        if scene.objects.is_empty() || scene.objects.len() > MAX_SCENE_OBJECTS {
            return Err(invalid("/scene/objects", format!("a plate holds 1 to {MAX_SCENE_OBJECTS} objects")));
        }
        let mut files: Vec<StoredFile> = Vec::new();
        for (index, object) in scene.objects.iter().enumerate() {
            let at = format!("/scene/objects/{index}");
            let is_known = |paint: Option<u32>| paint.is_none_or(|p| (p as usize) < materials);
            if !is_known(Some(object.paint_index)) || !object.parts.iter().all(|p| is_known(p.paint_index)) {
                return Err(invalid(&at, "it prints with a material that is not in the list"));
            }
            let has_known_paint = |part: &ScenePart| {
                let Some(painting) = &part.painting else { return true };
                [(&painting.supports, 2), (&painting.seam, 2), (&painting.color, materials)]
                    .into_iter()
                    .all(|(runs, states)| runs.iter().flatten().all(|[_, _, state]| *state as usize <= states))
            };
            if !object.parts.iter().all(has_known_paint) {
                return Err(invalid(&at, "it is painted with something that is not in the list"));
            }
            if !object.matrix.is_solid() || !object.parts.iter().all(|p| p.matrix.is_solid()) {
                return Err(invalid(&at, "its matrix flattens it"));
            }
            if !object.parts.iter().any(|p| p.kind == PartKind::Normal) {
                return Err(invalid(&at, "nothing in it prints"));
            }
            check(&at, SettingScope::Object, &object.settings)?;
            for part in &object.parts {
                check(&at, SettingScope::Object, &part.settings)?;
                if !files.iter().any(|f| f.id == part.file_id) {
                    let file = self.file(&part.file_id)?;
                    if !file.kind.is_model() {
                        return Err(invalid(&at, format!("{} is not a model", file.filename)));
                    }
                    files.push(file);
                }
            }
        }
        Ok(files)
    }

    /// What a job was created from.
    pub fn job_request(&self, id: &JobId) -> CoreResult<JobCreate> {
        let (_, internal) = self.job(id)?;
        internal.request.ok_or_else(|| problem(ProblemCode::NotFound, "the job was not sliced here"))
    }

    /// A job for a file OrcaSlicer put on the printer (moonraker-compat §2.5).
    pub fn create_orca_job(
        &mut self,
        file: &StoredFile,
        printer_filename: Option<&str>,
        now: Timestamp,
    ) -> CoreResult<Job> {
        let FileMetadata::Gcode(metadata) = &file.metadata else {
            return Err(problem(ProblemCode::UnsupportedFileType, "only G-code can be printed"));
        };
        let status = if printer_filename.is_some() { JobStatus::Sent } else { JobStatus::Ready };
        let mut job = blank_job(JobOrigin::Orca, status, stem(&file.filename), now);
        let internal = JobInternal { paints: used_paints(&metadata.paints), ..JobInternal::default() };
        job.file_id = Some(file.id.clone());
        job.printer_filename = printer_filename.map(str::to_owned);
        job.process_preset = metadata.process_preset.clone();
        job.slot_mapping =
            Some(mapping::resolve_positional(&internal.paints, &self.slots(), self.live.slots_observed_at));
        self.insert(job.clone(), &internal, now)?;
        Ok(job)
    }

    /// The job OrcaSlicer means by a filename: the newest one still waiting to
    /// print under that name, as uploaded or as stored on the printer.
    pub fn orca_job(&mut self, filename: &str, now: Timestamp) -> CoreResult<JobId> {
        let waiting = self.store.jobs_with_status(&[JobStatus::Ready, JobStatus::Sent])?;
        let mut named: Vec<Job> = Vec::new();
        for (job, _) in waiting {
            let stored = job.file_id.as_ref().map(|id| self.store.get_file(id)).transpose()?.flatten();
            let is_named = job.printer_filename.as_deref() == Some(filename)
                || stored.is_some_and(|row| row.file.filename == filename);
            if is_named && job.slice.is_none() {
                named.push(job);
            }
        }
        if let Some(job) = named.into_iter().max_by_key(|j| j.created_at) {
            return Ok(job.id);
        }
        // Printed before, and still in the store.
        let known = match self.store.file_by_printer_filename(filename)? {
            Some(id) => Some(self.file(&id)?),
            None => {
                let (files, _) =
                    self.store.list_files(Some(kx_types::FileKind::Gcode), Some(filename), Some(200), None)?;
                files.into_iter().find(|f| f.filename == filename)
            }
        };
        let file = known.ok_or_else(|| problem(ProblemCode::NotFound, format!("no uploaded file named {filename}")))?;
        Ok(self.create_orca_job(&file, None, now)?.id)
    }

    // ----- slicing --------------------------------------------------------

    pub fn slice_done(
        &mut self,
        id: &JobId,
        result: Result<(SliceResult, Vec<Paint>), JobError>,
        now: Timestamp,
    ) -> CoreResult<()> {
        let (mut job, mut internal) = self.job(id)?;
        if job.status != JobStatus::Slicing {
            return Ok(());
        }
        match result {
            Ok((slice, paints)) => {
                internal.paints = used_paints(&paints);
                // The spools may have changed while it sliced.
                let requests: Vec<_> = job
                    .slot_mapping
                    .iter()
                    .flat_map(|m| &m.entries)
                    .filter(|entry| internal.paints.iter().any(|p| p.paint_index == entry.paint_index))
                    .map(|entry| entry.requested.clone())
                    .collect();
                job.slot_mapping = Some(mapping::resolve(&requests, &self.slots(), self.live.slots_observed_at));
                job.slice = Some(slice);
                job.status = JobStatus::Ready;
            }
            Err(error) => {
                job.error = Some(error);
                job.ended_at = Some(now);
                job.status = JobStatus::SliceFailed;
            }
        }
        Ok(self.save(job, internal, JobStatus::Slicing, now)?)
    }

    /// `discardJob`. The caller stops a running slice.
    pub fn discard(&mut self, id: &JobId, delete_from_printer: bool, now: Timestamp) -> CoreResult<Job> {
        let (mut job, internal) = self.job(id)?;
        self.not_starting(id)?;
        let from = job.status;
        if !matches!(from, JobStatus::Slicing | JobStatus::Ready | JobStatus::Sent) {
            return Err(wrong_status(&job, "discarded"));
        }
        job.status = JobStatus::Discarded;
        job.ended_at = Some(now);
        if let Some(name) = job.printer_filename.clone().filter(|_| delete_from_printer && from == JobStatus::Sent) {
            self.changes.effects.push(Effect::DeletePrinterFile(name));
        }
        self.save(job.clone(), internal, from, now)?;
        Ok(job)
    }

    // ----- sending and starting -------------------------------------------

    fn require_online(&self) -> CoreResult<()> {
        if self.live.is_online() { Ok(()) } else { Err(problem(ProblemCode::PrinterOffline, "the printer is offline")) }
    }

    fn not_starting(&self, id: &JobId) -> CoreResult<()> {
        match &self.reserved {
            Some((reserved, _)) if reserved == id => {
                Err(problem(ProblemCode::JobConflict, "the job is being started right now"))
            }
            _ => Ok(()),
        }
    }

    fn gcode_of(&self, job: &Job) -> CoreResult<StoredFile> {
        let id = gcode_id(job).ok_or_else(|| problem(ProblemCode::NotFound, "the job has no stored G-code"))?;
        self.file(id)
    }

    /// The name on printer storage, chosen once per file.
    fn name_on_printer(&mut self, job: &Job, gcode: &StoredFile) -> CoreResult<String> {
        match &job.printer_filename {
            Some(name) => Ok(name.clone()),
            None => self.storage_name(gcode),
        }
    }

    pub fn storage_name(&mut self, gcode: &StoredFile) -> CoreResult<String> {
        if let Some(name) = self.store.get_file(&gcode.id)?.and_then(|row| row.printer_filename) {
            return Ok(name);
        }
        let name = printer_filename(gcode, self.preferences.printer_filename_style);
        self.store.set_file_printer_filename(&gcode.id, &name)?;
        Ok(name)
    }

    /// `sendJob`: upload only.
    pub fn send(&mut self, id: &JobId, now: Timestamp) -> CoreResult<(Job, UploadTask)> {
        let (mut job, internal) = self.job(id)?;
        if job.status != JobStatus::Ready {
            return Err(wrong_status(&job, "sent"));
        }
        self.not_starting(id)?;
        self.require_online()?;
        let gcode = self.gcode_of(&job)?;
        let printer_filename = self.name_on_printer(&job, &gcode)?;
        job.status = JobStatus::Sending;
        job.printer_filename = Some(printer_filename.clone());
        job.last_error = None;
        self.save(job.clone(), internal, JobStatus::Ready, now)?;
        Ok((job, UploadTask { job_id: id.clone(), gcode, printer_filename }))
    }

    /// Every check of jobs.md §3. On success the job holds the only start
    /// slot until [`Domain::commit_start`], [`Domain::commit_upload_first`]
    /// or [`Domain::release_start`].
    pub fn accept_print(&mut self, id: &JobId, request: StartRequest<'_>, now: Timestamp) -> CoreResult<AcceptedPrint> {
        let (mut job, internal) = self.job(id)?;
        let (origin, confirmed_via) = match request {
            StartRequest::OrcaClick => (JobOrigin::Orca, ConfirmedVia::OrcaClick),
            StartRequest::Confirmed(surface, body) => (surface.origin(), check_confirmation(surface, body, &job)?),
        };
        if !matches!(job.status, JobStatus::Ready | JobStatus::Sent) {
            return Err(wrong_status(&job, "printed"));
        }
        self.require_idle_printer()?;
        if let Some(other) = self.active_job().map(|j| j.id.clone()).or(self.reserved.as_ref().map(|r| r.0.clone())) {
            return Err(problem(ProblemCode::JobConflict, format!("{other} is already printing or starting")));
        }

        let mapping = match request {
            StartRequest::OrcaClick => {
                let mapping = mapping::resolve_positional(&internal.paints, &self.slots(), self.live.slots_observed_at);
                if let Some(entry) = mapping.entries.iter().find(|e| e.slot_index.is_none()) {
                    return Err(problem(
                        ProblemCode::SlotsChanged,
                        format!("slot {} has no {} loaded", entry.paint_index + 1, entry.requested.material),
                    ));
                }
                mapping
            }
            StartRequest::Confirmed(_, body) => {
                let mut mapping = job.slot_mapping.clone().unwrap_or_else(|| mapping::resolve(&[], &[], None));
                if let Some(explicit) = &body.slot_mapping {
                    for (position, choice) in explicit.iter().enumerate() {
                        let entry = mapping.entries.iter_mut().find(|e| e.paint_index == choice.paint_index);
                        let entry = entry
                            .filter(|_| choice.slot_index < SLOTS)
                            .ok_or_else(|| invalid(&format!("/slot_mapping/{position}"), "no such paint or slot"))?;
                        entry.slot_index = Some(choice.slot_index);
                        entry.resolution = Some(SlotResolution::Explicit);
                    }
                }
                if let Some(open) = mapping.entries.iter().find(|e| e.slot_index.is_none()) {
                    return Err(problem(
                        ProblemCode::MappingUnresolved,
                        format!("choose a slot for paint {} ({})", open.paint_index, open.requested.material),
                    ));
                }
                mapping.status = SlotMappingStatus::Resolved;
                mapping.resolved_against = self.live.slots_observed_at;
                mapping
            }
        };
        job.slot_mapping = Some(mapping);
        self.check_slots(&job)?;

        let gcode = self.gcode_of(&job)?;
        let printer_filename = self.name_on_printer(&job, &gcode)?;
        job.printer_filename = Some(printer_filename.clone());
        let status = job.status;
        self.save(job, internal, status, now)?;
        let auto_leveling = match request {
            StartRequest::Confirmed(_, body) => body.auto_leveling,
            StartRequest::OrcaClick => None,
        };
        self.reserved = Some((id.clone(), printer_filename.clone()));
        Ok(AcceptedPrint {
            job_id: id.clone(),
            gcode,
            printer_filename,
            origin,
            confirmation: Confirmation { bed_clear: true, plate_in_place: true, confirmed_via, confirmed_at: now },
            auto_leveling: auto_leveling.unwrap_or(self.preferences.auto_leveling),
        })
    }

    fn require_idle_printer(&self) -> CoreResult<()> {
        self.require_online()?;
        let phase = self.live.phase();
        if phase.accepts_print_start() {
            Ok(())
        } else {
            Err(problem(ProblemCode::PrinterBusy, format!("the printer is {phase}")))
        }
    }

    /// Every mapped slot still holds its material.
    fn check_slots(&self, job: &Job) -> CoreResult<()> {
        let slots = self.slots();
        for entry in job.slot_mapping.iter().flat_map(|m| &m.entries) {
            let slot = slots.iter().find(|s| Some(s.index) == entry.slot_index);
            if !slot.is_some_and(|s| mapping::fits(s, Some(&entry.requested.material))) {
                return Err(problem(
                    ProblemCode::SlotsChanged,
                    format!(
                        "slot {} has no {} loaded",
                        entry.slot_index.map_or(0, |s| s + 1),
                        entry.requested.material
                    ),
                ));
            }
        }
        Ok(())
    }

    /// The `print/start` for a job, from the live slots (the single builder
    /// of protocol.md §8.4), and the baseline its evidence must differ from.
    pub fn build_start(
        &self,
        id: &JobId,
        auto_leveling: bool,
        url_base: &str,
    ) -> CoreResult<(PrintStart, StartBaseline)> {
        self.require_idle_printer()?;
        let (job, internal) = self.job(id)?;
        self.check_slots(&job)?;
        let gcode = self.gcode_of(&job)?;
        let printer_filename =
            job.printer_filename.clone().ok_or_else(|| problem(ProblemCode::InternalError, "no printer filename"))?;
        let assigned: BTreeMap<u32, u8> = job
            .slot_mapping
            .iter()
            .flat_map(|m| m.entries.iter().filter_map(|e| Some((e.paint_index, e.slot_index?))))
            .collect();
        let start = PrintStart {
            url: format!("{url_base}{printer_filename}"),
            file_size_bytes: gcode.size_bytes,
            ams_box_mapping: mapping::ams_box_mapping(&assigned, &internal.paints, &self.slots()),
            auto_leveling,
            vibration_compensation: self.preferences.vibration_compensation,
            printer_filename,
        };
        let baseline = StartBaseline {
            phase: self.live.phase(),
            filename: self.live.filename.clone(),
            task_id: self.live.task_id.clone(),
        };
        Ok((start, baseline))
    }

    /// `print/start` was published: the job is `starting` and its 90 s begin.
    pub fn commit_start(
        &mut self,
        accepted: &AcceptedPrint,
        baseline: StartBaseline,
        sent: &SentCommand,
        now: Timestamp,
    ) -> CoreResult<Job> {
        let (mut job, internal) = self.job(&accepted.job_id)?;
        job.origin = accepted.origin;
        job.confirmation = Some(accepted.confirmation.clone());
        self.started(job, internal, baseline, sent, now)
    }

    fn started(
        &mut self,
        mut job: Job,
        mut internal: JobInternal,
        baseline: StartBaseline,
        sent: &SentCommand,
        now: Timestamp,
    ) -> CoreResult<Job> {
        let from = job.status;
        self.reserved = None;
        job.status = JobStatus::Starting;
        job.last_error = None;
        internal.pending_print = None;
        internal.start_requested_at = Some(sent.sent_at);
        internal.start_request_id = Some(sent.request_id.0.clone());
        internal.baseline = Some(baseline);
        let id = job.id.clone();
        self.save(job, internal, from, now)?;
        // The refusal may have come before this write.
        if let Some(at) = self.rejections.iter().position(|r| r.request_id == sent.request_id)
            && let Some(rejection) = self.rejections.remove(at)
        {
            self.start_rejected(&rejection, now)?;
        }
        Ok(self.job(&id)?.0)
    }

    /// The file is not on the printer yet: upload it, then start.
    pub fn commit_upload_first(&mut self, accepted: &AcceptedPrint, now: Timestamp) -> CoreResult<(Job, UploadTask)> {
        self.reserved = None;
        let (mut job, mut internal) = self.job(&accepted.job_id)?;
        let from = job.status;
        job.status = JobStatus::Sending;
        job.origin = accepted.origin;
        job.confirmation = Some(accepted.confirmation.clone());
        job.last_error = None;
        internal.pending_print = Some(PendingPrint { auto_leveling: accepted.auto_leveling });
        self.save(job.clone(), internal, from, now)?;
        let task = UploadTask {
            job_id: accepted.job_id.clone(),
            gcode: accepted.gcode.clone(),
            printer_filename: accepted.printer_filename.clone(),
        };
        Ok((job, task))
    }

    pub fn release_start(&mut self, id: &JobId) {
        self.reserved.take_if(|(reserved, _)| reserved == id);
    }

    /// The upload of a `sending` job ended. Returns the print still to start.
    pub fn upload_done(
        &mut self,
        id: &JobId,
        result: Result<(), String>,
        now: Timestamp,
    ) -> CoreResult<Option<PendingPrint>> {
        let (mut job, internal) = self.job(id)?;
        if job.status != JobStatus::Sending {
            return Ok(None);
        }
        let file_id = gcode_id(&job).cloned();
        self.upload_result(file_id.as_ref(), Some(&job), result.as_ref().err().map(String::as_str), now)?;
        if let Err(message) = result {
            self.back_to_ready(job, internal, job_error(job_error_code::UPLOAD_FAILED, message), now)?;
            return Ok(None);
        }
        if let Some(pending) = internal.pending_print.clone() {
            return Ok(Some(pending));
        }
        job.status = JobStatus::Sent;
        self.save(job, internal, JobStatus::Sending, now)?;
        Ok(None)
    }

    /// `print/start` after an upload was published.
    pub fn commit_start_after_upload(
        &mut self,
        id: &JobId,
        baseline: StartBaseline,
        sent: &SentCommand,
        now: Timestamp,
    ) -> CoreResult<()> {
        let (job, internal) = self.job(id)?;
        self.started(job, internal, baseline, sent, now).map(|_| ())
    }

    /// A check failed after the upload: the confirmation is spent.
    pub fn start_after_upload_failed(&mut self, id: &JobId, error: &CoreError, now: Timestamp) -> CoreResult<()> {
        let (job, internal) = self.job(id)?;
        if job.status == JobStatus::Sending {
            self.back_to_ready(job, internal, job_error(error.code.as_str(), &error.message), now)?;
        }
        Ok(())
    }

    /// Raises or clears `upload_failed` for a file.
    pub fn upload_result(
        &mut self,
        file_id: Option<&FileId>,
        job: Option<&Job>,
        error: Option<&str>,
        now: Timestamp,
    ) -> CoreResult<()> {
        let Some(file_id) = file_id else { return Ok(()) };
        let identity = format!("upload:{file_id}");
        match error {
            Some(message) => {
                self.raise(&identity, false, PrinterErrorKind::UploadFailed, message, None, job, Map::new(), now)?;
            }
            None => self.clear(&identity, now)?,
        }
        Ok(())
    }

    // ----- controls ---------------------------------------------------------

    /// The command that pauses, resumes or stops a job's print. The status
    /// moves only when the printer reports it (jobs.md §2 rule 1).
    pub fn control(&self, id: &JobId, action: Control) -> CoreResult<(Job, Command)> {
        let (job, _) = self.job(id)?;
        let allowed = match action {
            Control::Pause => matches!(job.status, JobStatus::Preparing | JobStatus::Printing),
            Control::Resume => job.status == JobStatus::Paused,
            Control::Cancel => job.status.is_on_printer(),
        };
        if !allowed {
            return Err(wrong_status(&job, action.done()));
        }
        self.require_online()?;
        if job.status == JobStatus::Starting && job.printer_task_id.is_none() {
            return Err(problem(ProblemCode::PrinterBusy, "the printer has not confirmed the print yet"));
        }
        let task_id = self.wire_task_id(Some(&job));
        let command = match action {
            Control::Pause => Command::PrintPause { task_id },
            Control::Resume => Command::PrintResume { task_id },
            Control::Cancel => Command::PrintStop { task_id },
        };
        Ok((job, command))
    }

    // ----- printer reports --------------------------------------------------

    pub fn on_link(&mut self, link: Link, now: Timestamp) -> StoreResult<()> {
        // A drop and return between two looks shows only in `since`.
        let was_online =
            self.live.is_online() && (link.status != LinkStatus::Online || link.since == self.live.link.since);
        self.live.set_link(link, now);
        if self.live.is_online() {
            self.offline_since = None;
            self.reconcile |= !was_online;
            self.clear(CONNECTION_LOST, now)?;
            self.clear(CREDENTIALS_REJECTED, now)?;
            return Ok(());
        }
        self.idle_since = None;
        if was_online {
            self.offline_since = Some(now);
        }
        let link = &self.live.link;
        if link.status == LinkStatus::Offline && link.reason == Some(LinkReason::CredentialsRejected) {
            let message = link.message.clone().unwrap_or_else(|| "the printer refused the credentials".to_owned());
            let kind = PrinterErrorKind::CredentialsRejected;
            self.raise(CREDENTIALS_REJECTED, false, kind, &message, None, None, Map::new(), now)?;
        }
        Ok(())
    }

    pub fn on_report(&mut self, inbound: &Inbound, now: Timestamp) -> StoreResult<()> {
        let at = inbound.received_at;
        match &inbound.report {
            Report::Info(report) => {
                if let Some(sighting) = self.live.info(report, at) {
                    self.sight(&sighting, now)?;
                }
            }
            Report::Print(report) => {
                if let Some(sighting) = self.live.print(report, at) {
                    self.sight(&sighting, now)?;
                }
            }
            Report::Temperature(report) => self.live.temperature(report, at),
            Report::Light(report) => self.live.light(report, at),
            Report::MultiColorBox(report) => {
                let ended = self.live.boxes(report, at);
                // During a print the firmware runs the filament changes.
                if self.preferences.tip_forming_after_feed && self.active.is_none() {
                    let tips = ended.iter().map(|f| Effect::FormTip { box_id: f.box_id, slot_index: f.slot_index });
                    self.changes.effects.extend(tips);
                }
            }
            Report::PrintStarted(report) => {
                self.live.print_started(report, at);
                self.print_started(report, at, now)?;
            }
            Report::Rejection(rejection) => self.rejected(rejection, now)?,
            Report::Other { topic_suffix, .. } => tracing::debug!(topic = topic_suffix, "unhandled printer message"),
        }
        Ok(())
    }

    /// `buried/report` names the task once a print starts.
    fn print_started(&mut self, report: &PrintStartedReport, at: Timestamp, now: Timestamp) -> StoreResult<()> {
        let Some(ActiveJob { job, internal }) = &self.active else { return Ok(()) };
        let names_it = report
            .task_name
            .as_deref()
            .is_some_and(|task| job.printer_filename.as_deref().is_some_and(|name| task == name || task == stem(name)));
        let is_new = internal.start_requested_at.is_some_and(|requested| at > requested);
        if job.status == JobStatus::Starting && job.started_at.is_none() && names_it && is_new {
            let (job, internal) = (job.clone(), internal.clone());
            self.confirm(job, internal, JobStatus::Preparing, None, at, now)?;
        }
        Ok(())
    }

    fn sight(&mut self, seen: &Sighting, now: Timestamp) -> StoreResult<()> {
        if matches!(seen.phase, PrinterPhase::Busy | PrinterPhase::Unknown) {
            return Ok(());
        }
        let reconciling = std::mem::take(&mut self.reconcile);
        if seen.phase != PrinterPhase::Idle {
            self.idle_since = None;
        }
        match &self.active {
            Some(ActiveJob { job, internal }) if job.status == JobStatus::Starting && job.started_at.is_none() => {
                if is_evidence(job, internal, seen) {
                    let (job, internal) = (job.clone(), internal.clone());
                    let status = phase::job_status(seen.phase, JobStatus::Starting).unwrap_or(JobStatus::Starting);
                    self.confirm(job, internal, status, Some(seen), seen.at, now)?;
                }
                Ok(())
            }
            Some(ActiveJob { job, internal }) if job.status.is_on_printer() => {
                let (job, internal) = (job.clone(), internal.clone());
                self.follow(job, internal, seen, reconciling, now)
            }
            _ => self.observe(seen, None, now),
        }
    }

    /// The first evidence of a start: the job has begun, whatever its phase.
    fn confirm(
        &mut self,
        mut job: Job,
        internal: JobInternal,
        status: JobStatus,
        seen: Option<&Sighting>,
        at: Timestamp,
        now: Timestamp,
    ) -> StoreResult<()> {
        job.started_at = Some(at);
        if self.preferences.camera_on_print {
            self.changes.effects.push(Effect::StartCapture);
        }
        self.advance(job, internal, status, seen, now)
    }

    /// A report while a print of ours (or an observed one) runs.
    fn follow(
        &mut self,
        mut job: Job,
        mut internal: JobInternal,
        seen: &Sighting,
        reconciling: bool,
        now: Timestamp,
    ) -> StoreResult<()> {
        let same = match (&job.printer_task_id, &seen.task_id) {
            (Some(ours), Some(theirs)) => ours == theirs,
            _ => seen.filename.is_none() || seen.filename == job.printer_filename,
        };
        if seen.phase == PrinterPhase::Idle {
            let since = *self.idle_since.get_or_insert(seen.at);
            if reconciling || seen.at.saturating_duration_since(since) >= IDLE_GRACE {
                return self.lose(job, internal, None, now);
            }
            return Ok(());
        }
        if !same {
            if phase::is_printing(seen.phase) && seen.phase != PrinterPhase::Stopping {
                let successor = new_job_id();
                self.lose(job, internal, Some(successor.clone()), now)?;
                return self.observe(seen, Some(successor), now);
            }
            // The previous print's leftovers, unless the link was down and
            // this is all that remains.
            return if reconciling { self.lose(job, internal, None, now) } else { Ok(()) };
        }
        if seen.task_id.is_none() {
            // `info/report` may repeat the last print of this same file for a
            // moment after the new one began.
            if internal.baseline.as_ref().is_some_and(|b| repeats(b, seen)) {
                return Ok(());
            }
            internal.baseline = None;
        }
        if job.printer_task_id.is_none() {
            job.printer_task_id.clone_from(&seen.task_id);
        }
        let status = phase::job_status(seen.phase, job.status).unwrap_or(job.status);
        self.advance(job, internal, status, Some(seen), now)
    }

    /// Moves a job that is on the printer to `status` with everything that
    /// goes with it: times, progress, errors and follow-up work.
    fn advance(
        &mut self,
        mut job: Job,
        mut internal: JobInternal,
        status: JobStatus,
        seen: Option<&Sighting>,
        now: Timestamp,
    ) -> StoreResult<()> {
        let before = job.clone();
        let internal_before = internal.clone();
        let from = job.status;
        job.status = status;
        if let Some(seen) = seen
            && job.printer_task_id.is_none()
        {
            job.printer_task_id.clone_from(&seen.task_id);
        }
        internal.has_printed |= status == JobStatus::Printing;

        let reason = seen.filter(|s| status == JobStatus::Paused && s.code != Some(200)).and_then(|s| {
            s.message.as_ref().map(|message| JobError {
                printer_code: s.code.filter(|c| *c != 0),
                help_url: s.code.and_then(anycubic_help_url),
                ..job_error(job_error_code::PRINTER_PAUSED, message)
            })
        });
        match status {
            JobStatus::Paused => job.error = reason.clone().or(job.error),
            JobStatus::Failed => {
                let code = seen.and_then(|s| s.code).filter(|c| !matches!(c, 0 | 200));
                job.error = Some(JobError {
                    printer_code: code,
                    help_url: code.and_then(anycubic_help_url),
                    ..job_error(
                        job_error_code::PRINTER_FAILED,
                        seen.and_then(|s| s.message.as_deref()).unwrap_or("the printer reported that the print failed"),
                    )
                });
            }
            _ => job.error = None,
        }
        if matches!(status, JobStatus::Printing | JobStatus::Paused)
            && let Some(progress) = self.live.progress()
        {
            job.progress = Some(JobProgress {
                fraction: progress.fraction,
                layer: progress.layer,
                total_layers: progress.total_layers,
                remaining_s: progress.remaining_s,
            });
        }
        if status == JobStatus::Completed {
            let progress = job.progress.get_or_insert(JobProgress {
                fraction: 1.0,
                layer: None,
                total_layers: None,
                remaining_s: None,
            });
            progress.fraction = 1.0;
            progress.remaining_s = Some(0);
        }
        if status.is_terminal() {
            job.ended_at = Some(now);
            self.ended = Some(EndedPrint {
                filename: job.printer_filename.clone(),
                task_id: job.printer_task_id.clone(),
                at: now,
                unconfirmed: None,
            });
            self.idle_since = None;
        }
        if job == before && internal == internal_before {
            return Ok(());
        }
        self.save(job.clone(), internal, from, now)?;

        if let Some(reason) = reason {
            let identity = format!("{}{}:{}", pause_errors(&job.id), reason.printer_code.unwrap_or(0), reason.message);
            let kind = PrinterErrorKind::PrintPausedByPrinter;
            self.raise(&identity, false, kind, &reason.message, reason.printer_code, Some(&job), Map::new(), now)?;
            self.reload_pause()?;
        }
        if from == JobStatus::Paused && status != JobStatus::Paused {
            self.clear_pause(&job.id, now)?;
        }
        if status == JobStatus::Failed {
            let error = job.error.clone().expect("set above for a failed job");
            let raw = seen.map(|s| s.raw_state.clone()).unwrap_or_default();
            let detail = Map::from_iter([(error_detail::RAW_STATE.to_owned(), Value::from(raw))]);
            let kind = PrinterErrorKind::PrintFailed;
            let identity = format!("print_failed:{}", job.id);
            self.raise(&identity, true, kind, &error.message, error.printer_code, Some(&job), detail, now)?;
        }
        // Only a file the bridge can upload again, and only after a clean end.
        if status == JobStatus::Completed
            && self.preferences.delete_printer_file_after_print
            && gcode_id(&job).is_some()
            && let Some(name) = job.printer_filename
        {
            self.changes.effects.push(Effect::DeletePrinterFile(name));
        }
        Ok(())
    }

    fn lose(
        &mut self,
        mut job: Job,
        internal: JobInternal,
        successor: Option<JobId>,
        now: Timestamp,
    ) -> StoreResult<()> {
        let from = job.status;
        let id = job.id.clone();
        self.idle_since = None;
        job.status = JobStatus::Lost;
        job.ended_at = Some(now);
        job.error = Some(job_error(job_error_code::LOST_TRACK, "the bridge does not know how this print ended"));
        job.related_job_id = successor.or(job.related_job_id);
        self.save(job, internal, from, now)?;
        self.clear_pause(&id, now)
    }

    fn clear_pause(&mut self, id: &JobId, now: Timestamp) -> StoreResult<()> {
        for (identity, _) in self.store.raised_errors(&pause_errors(id))? {
            self.clear(&identity, now)?;
        }
        self.reload_pause()
    }

    /// A print no job owns gets one (api/events.md §6 rule 4).
    fn observe(&mut self, seen: &Sighting, id: Option<JobId>, now: Timestamp) -> StoreResult<()> {
        let Some(filename) = seen.filename.clone() else { return Ok(()) };
        if !phase::is_printing(seen.phase) || seen.phase == PrinterPhase::Stopping {
            return Ok(());
        }
        if self.reserved.as_ref().is_some_and(|(_, name)| *name == filename) {
            return Ok(());
        }
        let mut related = None;
        if let Some(ended) = &self.ended {
            let same_file = ended.filename.as_ref() == Some(&filename);
            if ended.unconfirmed.is_some() {
                related = ended.unconfirmed.clone().filter(|_| same_file);
            } else if id.is_none() {
                let echo = match (&ended.task_id, &seen.task_id) {
                    (Some(ours), Some(theirs)) => ours == theirs,
                    _ => same_file && now.saturating_duration_since(ended.at) < ENDED_ECHO,
                };
                if echo {
                    return Ok(());
                }
            }
        }
        // `Paused` is a possible first phase; a sending job may hold the slot.
        let status = phase::job_status(seen.phase, JobStatus::Starting).unwrap_or(JobStatus::Printing);
        let mut job = blank_job(JobOrigin::Printer, status, stem(&filename), now);
        if let Some(id) = id {
            job.id = id;
        }
        job.file_id = self.store.file_by_printer_filename(&filename)?;
        job.printer_filename = Some(filename);
        job.printer_task_id.clone_from(&seen.task_id);
        job.started_at = Some(seen.at);
        job.related_job_id = related;
        let internal = JobInternal { has_printed: status == JobStatus::Printing, ..JobInternal::default() };
        match self.insert(job.clone(), &internal, now) {
            Err(StoreError::ActiveJobConflict(_)) => return Ok(()),
            other => other?,
        }
        if self.preferences.camera_on_print {
            self.changes.effects.push(Effect::StartCapture);
        }
        // Raises the pause reason a first `paused` report may carry.
        self.advance(job, internal, status, Some(seen), now)
    }

    fn rejected(&mut self, rejection: &CommandRejection, now: Timestamp) -> StoreResult<()> {
        let message = rejection.message.clone().unwrap_or_else(|| format!("the printer refused {}", rejection.command));
        let mut detail = Map::from_iter([
            (error_detail::COMMAND.to_owned(), json!(rejection.command)),
            (error_detail::REQUEST_ID.to_owned(), json!(rejection.request_id.0)),
        ]);
        if let Some(slot) = rejection.slot_index {
            detail.insert(error_detail::SLOT_INDEX.to_owned(), json!(slot));
        }
        let is_print = rejection.command.starts_with("print/");
        let job = self.active_job().filter(|_| is_print).cloned();
        self.raise(
            &format!("rejected:{}", rejection.request_id.0),
            true,
            PrinterErrorKind::CommandRejected,
            &message,
            rejection.printer_code,
            job.as_ref(),
            detail,
            now,
        )?;
        self.start_rejected(rejection, now)
    }

    fn start_rejected(&mut self, rejection: &CommandRejection, now: Timestamp) -> StoreResult<()> {
        let is_ours = |a: &&ActiveJob| {
            a.job.status == JobStatus::Starting && a.internal.start_request_id.as_ref() == Some(&rejection.request_id.0)
        };
        let Some(ActiveJob { job, internal }) = self.active.as_ref().filter(is_ours) else {
            self.rejections.push_back(rejection.clone());
            if self.rejections.len() > 16 {
                self.rejections.pop_front();
            }
            return Ok(());
        };
        let (mut job, internal) = (job.clone(), internal.clone());
        job.status = JobStatus::Failed;
        job.ended_at = Some(now);
        job.error = Some(JobError {
            printer_code: rejection.printer_code,
            help_url: rejection.printer_code.and_then(anycubic_help_url),
            ..job_error(
                job_error_code::PRINTER_REJECTED,
                rejection.message.as_deref().unwrap_or("the printer refused to start the print"),
            )
        });
        self.save(job, internal, JobStatus::Starting, now)
    }

    /// Runs the timeouts. Call it about once a second.
    pub fn tick(&mut self, now: Timestamp) -> StoreResult<()> {
        if let Some(since) = self.offline_since
            && now.saturating_duration_since(since) >= LINK_LOSS_GRACE
        {
            self.offline_since = None;
            let reason = self.live.link.reason.unwrap_or(LinkReason::SessionDropped);
            if reason != LinkReason::CredentialsRejected {
                let job = self.active_job().cloned();
                let detail = Map::from_iter([(error_detail::REASON.to_owned(), json!(reason))]);
                let kind = PrinterErrorKind::ConnectionLost;
                let message = "the bridge lost the connection to the printer";
                self.raise(CONNECTION_LOST, false, kind, message, None, job.as_ref(), detail, now)?;
            }
        }
        // Offline or not yet reconciled, nobody knows what the printer did.
        if !self.live.is_online() || self.reconcile {
            return Ok(());
        }
        if let Some(ActiveJob { job, internal }) = &self.active
            && job.status == JobStatus::Starting
            && job.started_at.is_none()
            && internal.start_requested_at.is_none_or(|at| now.saturating_duration_since(at) >= START_WINDOW)
        {
            let (mut job, internal) = (job.clone(), internal.clone());
            let message = "the printer did not start the print within 90 s";
            job.status = JobStatus::Failed;
            job.ended_at = Some(now);
            job.error = Some(job_error(job_error_code::PRINT_START_UNCONFIRMED, message));
            self.save(job.clone(), internal, JobStatus::Starting, now)?;
            let identity = format!("start:{}", job.id);
            let kind = PrinterErrorKind::PrintStartUnconfirmed;
            self.raise(&identity, true, kind, message, None, Some(&job), Map::new(), now)?;
            self.ended =
                Some(EndedPrint { filename: job.printer_filename, task_id: None, at: now, unconfirmed: Some(job.id) });
        }
        Ok(())
    }

    // ----- printer errors -----------------------------------------------------

    /// Raises an error once per identity (api/events.md §5).
    #[expect(clippy::too_many_arguments, reason = "the fields of one event, at private call sites")]
    fn raise(
        &mut self,
        identity: &str,
        is_point: bool,
        kind: PrinterErrorKind,
        message: &str,
        printer_code: Option<i64>,
        job: Option<&Job>,
        detail: Map<String, Value>,
        now: Timestamp,
    ) -> StoreResult<PrinterErrorEvent> {
        if let Some(raised) = self.store.error(identity)? {
            return Ok(raised);
        }
        let event = PrinterErrorEvent {
            error_id: ErrorId(format!("err_{}", ulid::Ulid::generate())),
            kind,
            state: ErrorState::Raised,
            message: message.to_owned(),
            printer_code,
            help_url: printer_code.and_then(anycubic_help_url),
            job_id: job.map(|j| j.id.clone()),
            job_origin: job.map(|j| j.origin),
            raised_at: now,
            cleared_at: None,
            detail,
        };
        tracing::warn!(kind = %kind, message, code = printer_code, "printer error");
        self.store.raise_error(identity, is_point, &event, now)?;
        self.changes.log_grew = true;
        Ok(event)
    }

    fn clear(&mut self, identity: &str, now: Timestamp) -> StoreResult<()> {
        let Some(raised) = self.store.error(identity)? else { return Ok(()) };
        let cleared = PrinterErrorEvent { state: ErrorState::Cleared, cleared_at: Some(now), ..raised };
        self.store.clear_error(identity, &cleared, now)?;
        self.changes.log_grew = true;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Pause,
    Resume,
    Cancel,
}

impl Control {
    fn done(self) -> &'static str {
        match self {
            Self::Pause => "paused",
            Self::Resume => "resumed",
            Self::Cancel => "cancelled",
        }
    }
}

/// Identity prefix of a job's `print_paused_by_printer` errors.
fn pause_errors(id: &JobId) -> String {
    format!("pause:{id}:")
}

fn wrong_status(job: &Job, action: &str) -> CoreError {
    problem(ProblemCode::InvalidTransition, format!("a job that is {} cannot be {action}", job.status))
}

fn job_error(code: &str, message: impl Into<String>) -> JobError {
    JobError { code: code.to_owned(), message: message.into(), printer_code: None, help_url: None }
}

/// The G-code a job prints: what was sliced, or the file itself.
pub fn gcode_id(job: &Job) -> Option<&FileId> {
    job.slice.as_ref().map(|s| &s.gcode_file_id).or(job.file_id.as_ref())
}

/// The paints to map. A G-code that declares none still prints with one.
fn used_paints(paints: &[Paint]) -> Vec<Paint> {
    let used: Vec<Paint> = paints.iter().filter(|p| p.used).cloned().collect();
    if used.is_empty() {
        return vec![Paint { paint_index: 0, material: None, color: None, used: true, grams: None }];
    }
    used
}

pub fn blank_job(origin: JobOrigin, status: JobStatus, name: &str, now: Timestamp) -> Job {
    Job {
        id: new_job_id(),
        origin,
        status,
        name: name.to_owned(),
        file_id: None,
        printer_filename: None,
        process_preset: None,
        slot_mapping: None,
        slice: None,
        confirmation: None,
        printer_task_id: None,
        progress: None,
        created_at: now,
        started_at: None,
        ended_at: None,
        error: None,
        last_error: None,
        related_job_id: None,
    }
}

/// Rules 1-3 of `printJob`.
fn check_confirmation(surface: Surface, body: &PrintRequest, job: &Job) -> CoreResult<ConfirmedVia> {
    let confirmation = body.confirmation.as_ref().filter(|c| c.is_confirmed()).ok_or_else(|| {
        problem(
            ProblemCode::ConfirmationRequired,
            "a person must confirm that the bed is clear and the plate is in place",
        )
    })?;
    let via = confirmation.channel().map(ConfirmedVia::from).filter(|via| match surface {
        Surface::Ui => *via == ConfirmedVia::UiDialog,
        Surface::Mcp => matches!(via, ConfirmedVia::McpElicitation | ConfirmedVia::McpReview),
        Surface::Orca => false,
    });
    let via = via.ok_or_else(|| invalid("/confirmation/confirmed_via", "not a confirmation this caller can give"))?;
    if body.skip_objects.as_ref().is_some_and(|objects| !objects.is_empty()) {
        return Err(invalid("/skip_objects", "skipping objects is not supported yet"));
    }
    match (&job.slice, &body.slice_id) {
        (Some(_), None) => Err(invalid("/slice_id", "send the slice_id the user reviewed")),
        (Some(slice), Some(id)) if slice.slice_id != *id => {
            Err(problem(ProblemCode::SliceMismatch, "the job was sliced again since; review it and confirm again"))
        }
        (None, Some(_)) => Err(invalid("/slice_id", "this job has no slice")),
        _ => Ok(via),
    }
}

/// The report repeats what the printer showed before the start.
fn repeats(baseline: &StartBaseline, seen: &Sighting) -> bool {
    baseline.phase == seen.phase && baseline.filename == seen.filename
}

/// api/events.md §6 rule 2.
fn is_evidence(job: &Job, internal: &JobInternal, seen: &Sighting) -> bool {
    let is_new = internal.start_requested_at.is_some_and(|requested| seen.at > requested);
    let differs = internal.baseline.as_ref().is_none_or(|baseline| {
        let new_task = match (&seen.task_id, &baseline.task_id) {
            (Some(theirs), Some(before)) => theirs != before,
            (Some(_), None) => !phase::is_terminal(seen.phase),
            (None, _) => false,
        };
        !repeats(baseline, seen) || new_task
    });
    is_new && differs && seen.phase != PrinterPhase::Idle && seen.filename == job.printer_filename
}

impl From<StoreError> for CoreError {
    fn from(error: StoreError) -> Self {
        let code = match &error {
            StoreError::InvalidCursor => ProblemCode::InvalidCursor,
            StoreError::JobNotFound(_) => ProblemCode::NotFound,
            StoreError::ActiveJobConflict(_) => ProblemCode::JobConflict,
            StoreError::StatusConflict { .. } => ProblemCode::InvalidTransition,
            StoreError::Database(_) | StoreError::Json(_) => {
                tracing::error!(%error, "storage failure");
                return problem(ProblemCode::InternalError, "the bridge could not read or write its database");
            }
        };
        problem(code, error.to_string())
    }
}

#[cfg(test)]
mod tests;
