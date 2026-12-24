//! Server-side slicing with the pinned OrcaSlicer CLI (docs/rewrite/jobs.md
//! §5, scope items 30-32): a model file as it comes with one filament, or a
//! plate laid out by hand with several.
//!
//! The CLI only ever writes G-code here. Its 3MF export needs OpenGL and
//! crashes without a display, so the preview is added by [`thumbnail`].

mod presets;
mod project;
mod purge;
mod scene;
mod thumbnail;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use kx_core::picture;
use kx_core::ports::{BoxFuture, SliceError, SliceOutput, SliceRequest, SliceSource, Slicer};
use kx_types::{ColorHex, FileKind, PresetCatalog, SLICER_NAME, SettingsCatalog, SlicerInfo};
use rustix::process::{Pid, Signal, kill_process_group};
use serde::Deserialize;
use tokio::process::Command;

pub use presets::PresetError;
use presets::{Filament, Preset, Presets};

/// Settings of [`OrcaSlicer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlicerConfig {
    /// The pinned OrcaSlicer CLI (from Nix).
    pub binary: PathBuf,
    /// `presets/` of the repository.
    pub presets_dir: PathBuf,
    /// 10 min (jobs.md §5).
    pub timeout: Duration,
}

/// The OrcaSlicer CLI behind [`Slicer`].
pub struct OrcaSlicer {
    config: SlicerConfig,
    presets: Arc<Presets>,
}

/// `result.json`, which the CLI writes next to the G-code.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CliResult {
    error_string: String,
    sliced_plates: Vec<SlicedPlate>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SlicedPlate {
    warning_message: String,
}

/// Exit codes that blame the model (OrcaSlicer's `CLI_*` codes modulo 256):
/// objects partly outside the plate, and nothing on the plate.
const MODEL_EXIT_CODES: [i32; 2] = [204, 206];
/// Where the prime tower stands unless the scene says: behind, on the right.
const PRIME_TOWER: [f64; 2] = [65.0, 55.0];
const LOG: &str = "orca.log";
const LOG_TAIL: usize = 2048;

impl OrcaSlicer {
    /// Reads the presets. A missing CLI is not an error here:
    /// [`Slicer::info`] reports it as unavailable.
    pub fn new(config: SlicerConfig) -> Result<Self, PresetError> {
        let presets = Arc::new(Presets::load(&config.presets_dir)?);
        Ok(Self { config, presets })
    }

    async fn run(&self, request: SliceRequest) -> Result<SliceOutput, SliceError> {
        if !self.config.binary.is_file() {
            return Err(SliceError::Unavailable(format!("{} does not exist", self.config.binary.display())));
        }
        let (presets, prepared) = (self.presets.clone(), request.clone());
        let arguments = blocking(move || prepare(&presets, &prepared)).await?;
        let output_dir = request.work_dir.join("out");
        let status = self.call(&request.work_dir, arguments).await?;
        let result = std::fs::read(output_dir.join("result.json")).ok();
        let result: CliResult = result.and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default();
        if status.code().is_some_and(|code| MODEL_EXIT_CODES.contains(&code)) {
            return Err(SliceError::ModelInvalid(result.error_string));
        }
        let gcode = output_dir.join(format!("plate_{}.gcode", plate(&request.source)));
        if !status.success() || !gcode.is_file() {
            let mut stderr_tail = log_tail(&request.work_dir.join(LOG));
            if !result.error_string.is_empty() {
                stderr_tail = format!("{}\n{stderr_tail}", result.error_string);
            }
            return Err(SliceError::Failed { exit_code: status.code(), stderr_tail });
        }
        let (gcode_path, preview) = blocking(move || Ok(add_preview(&request, gcode))).await?;
        Ok(SliceOutput {
            gcode_path,
            preview,
            slicer_version: Some(self.presets.orca_version.clone()),
            presets_revision: Some(self.presets.catalog.revision.clone()),
            warnings: result.sliced_plates.into_iter().map(|p| p.warning_message).filter(|w| !w.is_empty()).collect(),
        })
    }

    async fn call(&self, work_dir: &Path, arguments: Vec<OsString>) -> Result<std::process::ExitStatus, SliceError> {
        let broken = |e: std::io::Error| SliceError::Unavailable(e.to_string());
        let log = std::fs::File::create(work_dir.join(LOG)).map_err(broken)?;
        let mut child = Command::new(&self.config.binary)
            .args(arguments)
            .current_dir(work_dir)
            // Its settings and caches go away with the job.
            .env("HOME", work_dir)
            .env("LC_ALL", "C.UTF-8")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(broken)?)
            .stderr(log)
            .process_group(0)
            .spawn()
            .map_err(broken)?;
        let mut group = Group(child.id().and_then(|id| Pid::from_raw(id.cast_signed())));
        match tokio::time::timeout(self.config.timeout, child.wait()).await {
            Ok(status) => {
                group.0 = None;
                status.map_err(broken)
            }
            Err(_) => Err(SliceError::Timeout(self.config.timeout)),
        }
    }
}

/// Kills the slicer when the slice is dropped or times out. The binary may be
/// a wrapper script, so its whole process group goes.
struct Group(Option<Pid>);

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(group) = self.0 {
            let _ = kill_process_group(group, Signal::KILL);
        }
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, SliceError> + Send + 'static,
) -> Result<T, SliceError> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|e| Err(SliceError::Failed { exit_code: None, stderr_tail: e.to_string() }))
}

/// A plate laid out by hand is the only one in its file.
fn plate(source: &SliceSource) -> u32 {
    if let SliceSource::File { plate, .. } = source { *plate } else { 1 }
}

/// Writes the slicer's inputs into the work directory and returns its
/// arguments. Every path is absolute: the CLI mishandles relative ones.
fn prepare(presets: &Presets, request: &SliceRequest) -> Result<Vec<OsString>, SliceError> {
    let io = |e: std::io::Error| SliceError::Failed { exit_code: None, stderr_tail: e.to_string() };
    let unknown = |name: &String| SliceError::UnknownPreset(name.clone());
    let process = presets.process(&request.process_preset).ok_or_else(|| unknown(&request.process_preset))?;
    let process = presets::changed(process, &request.process_settings);
    let filaments = request.filaments.iter().map(|filament| {
        let preset = presets.filament(&filament.preset).ok_or_else(|| unknown(&filament.preset))?;
        Ok(Filament { preset: presets::changed(preset, &filament.settings), color: filament.color })
    });
    let filaments = filaments.collect::<Result<Vec<_>, SliceError>>()?;
    let bed = presets.bed_size().unwrap_or((260.0, 260.0));
    let work = &request.work_dir;
    for dir in ["out", "datadir"] {
        std::fs::create_dir_all(work.join(dir)).map_err(io)?;
    }
    let mut arguments: Vec<OsString> = ["--datadir".into(), work.join("datadir").into()].into();
    arguments.extend(["--debug", "2"].map(OsString::from));

    let invalid = |e: project::ProjectError| SliceError::ModelInvalid(e.to_string());
    let in_place = ["--orient", "0", "--arrange", "0"].map(OsString::from);
    let input = match &request.source {
        SliceSource::Scene { scene, files } => {
            arguments.extend(in_place);
            let mut settings = presets.project_settings(&process, &filaments);
            let [x, y] = scene.prime_tower.unwrap_or(PRIME_TOWER);
            for (key, place) in [("wipe_tower_x", x + bed.0 / 2.0), ("wipe_tower_y", y + bed.1 / 2.0)] {
                settings.insert(key.to_owned(), serde_json::json!([place.to_string()]));
            }
            let target = work.join("scene.3mf");
            scene::write(scene, files, &settings, bed, &target).map_err(|e| SliceError::ModelInvalid(e.to_string()))?;
            target
        }
        SliceSource::File { path, kind: FileKind::Model3mf, .. } if project::is_project(path).map_err(invalid)? => {
            // The designer chose how the parts stand and where they are.
            arguments.extend(in_place);
            let target = work.join("project.3mf");
            project::prepare(path, &target, &presets.project_settings(&process, &filaments), bed).map_err(invalid)?;
            target
        }
        SliceSource::File { path, kind, .. } => {
            let write = |name: &str, preset: &Preset| -> Result<PathBuf, SliceError> {
                let path = work.join(name);
                std::fs::write(&path, serde_json::to_vec(preset).unwrap_or_default()).map_err(io)?;
                Ok(path)
            };
            let mut settings = OsString::from(write("machine.json", &presets.machine)?);
            settings.push(";");
            settings.push(write("process.json", &process)?);
            arguments.extend(["--load-settings".into(), settings]);
            arguments.push(format!("--curr-bed-type={}", presets.bed_type).into());
            if let Some(filament) = filaments.first() {
                arguments.extend(["--load-filaments".into(), write("filament.json", &filament.preset)?.into()]);
                arguments.extend(filament.color.map(|color| format!("--filament-colour={color}").into()));
            }
            // A 3MF still says which side is up; an STL does not.
            let orient = if *kind == FileKind::ModelStl { "1" } else { "0" };
            arguments.extend(["--orient", orient, "--arrange", "1"].map(OsString::from));
            // The slicer goes by the extension, which the store's name has.
            path.clone()
        }
    };
    arguments.extend(["--slice".into(), plate(&request.source).to_string().into()]);
    arguments.extend(["--outputdir".into(), work.join("out").into()]);
    arguments.push(std::path::absolute(input).map_err(io)?.into());
    Ok(arguments)
}

/// Adds a picture of the plate to the G-code. A slice without one is still good.
fn add_preview(request: &SliceRequest, gcode: PathBuf) -> (PathBuf, Option<Vec<u8>>) {
    let colors: Vec<Option<ColorHex>> = request.filaments.iter().map(|f| f.color).collect();
    let picture = picture::render(&gcode, &colors).unwrap_or_else(|error| {
        tracing::warn!(%error, "could not draw the part");
        None
    });
    let Some((picture, screen)) = picture.and_then(|p| thumbnail::for_screen(&p).map(|s| (p, s))) else {
        return (gcode, None);
    };
    let target = request.work_dir.join("with-preview.gcode");
    match thumbnail::insert(&gcode, &screen, &target) {
        Ok(()) => (target, Some(picture)),
        Err(error) => {
            tracing::warn!(%error, "could not add the preview to the G-code");
            (gcode, Some(picture))
        }
    }
}

fn log_tail(path: &Path) -> String {
    let log = std::fs::read(path).unwrap_or_default();
    String::from_utf8_lossy(&log[log.len().saturating_sub(LOG_TAIL)..]).into_owned()
}

impl Slicer for OrcaSlicer {
    fn info(&self) -> SlicerInfo {
        let available = self.config.binary.is_file();
        SlicerInfo {
            name: SLICER_NAME.to_owned(),
            version: available.then(|| self.presets.orca_version.clone()),
            available,
        }
    }

    fn presets(&self) -> PresetCatalog {
        self.presets.catalog.clone()
    }

    fn settings(&self) -> Arc<SettingsCatalog> {
        self.presets.settings.clone()
    }

    fn slice(&self, request: SliceRequest) -> BoxFuture<'_, Result<SliceOutput, SliceError>> {
        Box::pin(self.run(request))
    }
}
