//! How the bridge runs the slicer binary, with a shell script in its place.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kx_core::ports::{SliceError, SliceFilament, SliceOutput, SliceRequest, SliceSource, Slicer};
use kx_slicer::{OrcaSlicer, SlicerConfig};
use kx_types::{ColorHex, DEFAULT_PROCESS_PRESET, FileKind, Settings};
use pretty_assertions::assert_eq;

struct Bench {
    dir: tempfile::TempDir,
    slicer: OrcaSlicer,
}

impl Bench {
    /// `script` finds the output directory in `$out`.
    fn new(script: &str, timeout: Duration) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("orca");
        let find_out = r#"while [ $# -gt 1 ]; do [ "$1" = --outputdir ] && out=$2; shift; done; input=$1"#;
        std::fs::write(&binary, format!("#!/bin/sh\necho \"$@\" > \"$HOME/args\"\n{find_out}\n{script}\n")).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir(dir.path().join("work")).unwrap();
        std::fs::write(dir.path().join("cube.stl"), "solid").unwrap();
        let slicer = OrcaSlicer::new(SlicerConfig { binary, presets_dir: presets(), timeout }).unwrap();
        Self { dir, slicer }
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn request(&self) -> SliceRequest {
        SliceRequest {
            source: SliceSource::File { path: self.dir.path().join("cube.stl"), kind: FileKind::ModelStl, plate: 1 },
            process_preset: DEFAULT_PROCESS_PRESET.into(),
            process_settings: Settings::from([("wall_loops".into(), "7".into())]),
            filaments: vec![SliceFilament {
                preset: "Anycubic PLA KX".into(),
                color: ColorHex::parse("#212721").ok(),
                settings: Settings::from([("nozzle_temperature".into(), "231".into())]),
            }],
            work_dir: self.work(),
        }
    }

    async fn slice(&self) -> Result<SliceOutput, SliceError> {
        self.slicer.slice(self.request()).await
    }
}

fn presets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../presets")
}

const LONG: Duration = Duration::from_secs(20);

#[tokio::test]
async fn an_stl_is_oriented_and_sliced_with_the_flat_presets() {
    let result = r#"{"error_string":"Success.","sliced_plates":[{"warning_message":"floating regions"}]}"#;
    let bench = Bench::new(&format!("echo G1 > \"$out/plate_1.gcode\"; echo '{result}' > \"$out/result.json\""), LONG);
    let output = bench.slice().await.unwrap();
    assert_eq!(std::fs::read_to_string(&output.gcode_path).unwrap(), "G1\n");
    assert_eq!(output.warnings, ["floating regions"]);
    assert_eq!(output.slicer_version.as_deref(), Some("2.4.2-kx1"));
    let arguments = std::fs::read_to_string(bench.work().join("args")).unwrap();
    for expected in
        ["--curr-bed-type=Textured PEI Plate", "--filament-colour=#212721", "--orient 1 --arrange 1 --slice 1"]
    {
        assert!(arguments.contains(expected), "{expected} in {arguments}");
    }
    let machine = std::fs::read_to_string(bench.work().join("machine.json")).unwrap();
    assert!(machine.contains("G9111"));
    let process = std::fs::read_to_string(bench.work().join("process.json")).unwrap();
    assert!(process.contains(r#""wall_loops":"7""#), "the job's change");
    let filament = std::fs::read_to_string(bench.work().join("filament.json")).unwrap();
    assert!(filament.contains(r#""nozzle_temperature":["231"]"#));
}

#[tokio::test]
async fn failures_say_whose_fault_they_are() {
    let bench = Bench::new(r#"echo '{"error_string":"off the plate"}' > "$out/result.json"; exit 204"#, LONG);
    assert_eq!(bench.slice().await.unwrap_err(), SliceError::ModelInvalid("off the plate".into()));

    let bench = Bench::new("echo 'layer_gcode is wrong' >&2; exit 205", LONG);
    let Err(SliceError::Failed { exit_code, stderr_tail }) = bench.slice().await else { panic!("fails") };
    assert_eq!((exit_code, stderr_tail.as_str()), (Some(205), "layer_gcode is wrong\n"));

    let bench = Bench::new("exit 0", LONG);
    assert!(matches!(bench.slice().await, Err(SliceError::Failed { exit_code: Some(0), .. })), "no G-code");

    let mut request = bench.request();
    request.process_preset = "nope".into();
    assert_eq!(bench.slicer.slice(request).await.unwrap_err(), SliceError::UnknownPreset("nope".into()));

    std::fs::remove_file(bench.dir.path().join("orca")).unwrap();
    assert!(!bench.slicer.info().available);
    assert!(matches!(bench.slice().await, Err(SliceError::Unavailable(_))));
}

/// The binary may be a wrapper: its children must go too.
const HANGS: &str = "sleep 60 & echo $! > \"$HOME/pid\"; wait";

async fn is_gone(pid_file: &Path) -> bool {
    let pid = std::fs::read_to_string(pid_file).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let alive = std::process::Command::new("kill").args(["-0", pid.trim()]).output().unwrap().status.success();
        if !alive {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test]
async fn a_slice_that_hangs_is_killed() {
    let bench = Bench::new(HANGS, Duration::from_secs(1));
    assert!(matches!(bench.slice().await, Err(SliceError::Timeout(_))));
    assert!(is_gone(&bench.work().join("pid")).await);
}

/// How a discarded job stops its slicer.
#[tokio::test]
async fn dropping_the_slice_kills_the_slicer() {
    let bench = Bench::new(HANGS, LONG);
    let pid = bench.work().join("pid");
    tokio::select! {
        _ = bench.slice() => panic!("it hangs"),
        () = async {
            while !std::fs::read_to_string(&pid).is_ok_and(|p| p.ends_with('\n')) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        } => {}
    }
    assert!(is_gone(&pid).await);
}
