//! kx-types against the v2 contract in `api/`.
//!
//! These tests catch drift between the hand-written types and the contract:
//! a renamed or dropped field, a nullable field serialized as absent, a wrong
//! enum spelling, a timestamp or colour in the wrong format.

mod support;

use std::str::FromStr;

use kx_types::*;
use pretty_assertions::assert_eq;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use support::{enum_at, openapi_errors, schema_file_errors};

fn ts(s: &str) -> Timestamp {
    Timestamp::parse(s).unwrap()
}

fn file_id() -> FileId {
    FileId::new("9f2c1d0e8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d").unwrap()
}

fn job_id() -> JobId {
    JobId::new("job_01JFZ8Q4M2X7T3").unwrap()
}

/// Regression: a field rename, a dropped field or a null/absent mismatch
/// changes the JSON the Worker and the UI receive for the published examples.
#[test]
fn v2_fixtures_round_trip_unchanged() {
    for name in ["events-page.mcp-print.json", "events-page.empty-from-now.json", "events-page.truncated.json"] {
        let original: Value = serde_json::from_str(&support::read(&format!("fixtures/v2/{name}"))).unwrap();
        let page: EventsPage =
            serde_json::from_value(original.clone()).unwrap_or_else(|e| panic!("{name} deserializes: {e}"));
        let reserialized = serde_json::to_value(&page).unwrap();
        assert_eq!(reserialized, original, "{name} changed on a round trip");
        assert_eq!(schema_file_errors("events-page.json", &reserialized), Vec::<String>::new());
    }
}

/// Regression: an event whose `type` and `data` disagree must not be accepted
/// (the Worker uses the payload schema per type).
#[test]
fn event_entry_rejects_data_of_the_other_type() {
    let page: Value = serde_json::from_str(&support::read("fixtures/v2/events-page.mcp-print.json")).unwrap();
    let mut entry = page["events"][0].clone();
    entry["type"] = json!("printer.error");
    assert!(serde_json::from_value::<EventEntry>(entry).is_err());
}

fn check_openapi<T: Serialize>(pointer: &str, label: &str, value: &T) {
    let json = serde_json::to_value(value).unwrap();
    let errors = openapi_errors(pointer, &json);
    assert!(errors.is_empty(), "{label} does not match openapi.yaml#{pointer}:\n{}\n{json:#}", errors.join("\n"));
}

fn check_schema<T: Serialize>(name: &str, label: &str, value: &T) {
    let json = serde_json::to_value(value).unwrap();
    let errors = schema_file_errors(name, &json);
    assert!(errors.is_empty(), "{label} does not match {name}:\n{}\n{json:#}", errors.join("\n"));
}

fn round_trips<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
    let json = serde_json::to_value(value).unwrap();
    let back: T = serde_json::from_value(json).unwrap();
    assert_eq!(&back, value);
}

fn camera_status() -> CameraStatus {
    CameraStatus {
        source_known: true,
        capture: CaptureState::Confirmed,
        pipeline: PipelineState::Backoff,
        frame_age_ms: Some(1200),
        last_error: Some("ffmpeg exited with 1".into()),
        retry_at: Some(ts("2026-12-23T18:00:05.000Z")),
    }
}

fn slot(index: u8, loaded: bool) -> FilamentSlot {
    FilamentSlot {
        index,
        status: if loaded { SlotStatus::Loaded } else { SlotStatus::Empty },
        raw_status: Some(if loaded { 5 } else { 0 }),
        material: loaded.then(|| "PLA".into()),
        material_family: loaded.then(|| "PLA".into()),
        color: loaded.then_some(ColorHex::from_rgb(0x75, 0x78, 0x7B)),
        sku: loaded.then(|| "AHPLBK-107".into()),
        remaining_percent: loaded.then_some(80),
        spool_weight_g: loaded.then_some(1000),
        profile: loaded.then(|| SlotProfile {
            id: "PKXPLA01".into(),
            name: "Anycubic PLA KX".into(),
            vendor: "Anycubic".into(),
            source: SlotProfileSource::RfidMatch,
        }),
        activity: SlotActivity::Idle,
        is_active: index == 0,
    }
}

fn printer_state_full() -> PrinterState {
    PrinterState {
        link: Link { status: LinkStatus::Online, reason: None, since: ts("2026-12-23T08:00:00.000Z"), message: None },
        printer: PrinterInfo {
            name: "Anycubic Kobra X".into(),
            model: PRINTER_MODEL.into(),
            firmware_version: Some("1.2.0.6".into()),
            phase: PrinterPhase::Paused,
            raw_state: Some("paused".into()),
            preparation_step: None,
        },
        active_job_id: Some(job_id()),
        progress: Some(PrintProgress {
            fraction: 0.41,
            layer: Some(80),
            total_layers: Some(200),
            elapsed_s: Some(4800),
            remaining_s: Some(7560),
            slicer_estimate_s: Some(12900),
            z_mm_estimated: Some(16.0),
        }),
        temperatures: Temperatures {
            nozzle: Heater { current: Some(215.3), target: Some(220.0) },
            bed: Heater { current: Some(59.8), target: Some(60.0) },
        },
        fan: Fan { part_cooling_percent: Some(50) },
        light: Light {
            on: Some(true),
            brightness_percent: Some(80),
            requested: Some(LightRequested { on: false, brightness_percent: 80, at: ts("2026-12-23T18:00:00.000Z") }),
        },
        speed_mode: SpeedModeState { mode: Some(SpeedMode::Normal), raw: Some(2) },
        filament: FilamentState {
            mode: FilamentMode::Toolhead,
            active_slot: Some(0),
            slots: vec![slot(0, true), slot(1, false)],
        },
        storage: Some(StorageUsage { total_bytes: 8_589_934_592, used_bytes: 47_023_682 }),
        pause: Some(PauseReason {
            printer_code: Some(10203),
            message: "Filament runout".into(),
            help_url: anycubic_help_url(10203),
            error_id: ErrorId("err_01JFZ9A0K1C2".into()),
        }),
        updated_at: ts("2026-12-23T20:02:44.871Z"),
    }
}

fn printer_state_offline() -> PrinterState {
    PrinterState {
        link: Link {
            status: LinkStatus::Offline,
            reason: Some(LinkReason::Unreachable),
            since: ts("2026-12-23T08:00:00.000Z"),
            message: Some("no route to host".into()),
        },
        printer: PrinterInfo {
            name: "Anycubic Kobra X".into(),
            model: PRINTER_MODEL.into(),
            firmware_version: None,
            phase: PrinterPhase::Unknown,
            raw_state: None,
            preparation_step: None,
        },
        active_job_id: None,
        progress: None,
        temperatures: Temperatures {
            nozzle: Heater { current: None, target: None },
            bed: Heater { current: None, target: None },
        },
        fan: Fan { part_cooling_percent: None },
        light: Light { on: None, brightness_percent: None, requested: None },
        speed_mode: SpeedModeState { mode: None, raw: None },
        filament: FilamentState { mode: FilamentMode::Toolhead, active_slot: None, slots: vec![] },
        storage: None,
        pause: None,
        updated_at: ts("2026-12-23T08:00:00.000Z"),
    }
}

fn paint(index: u32) -> Paint {
    Paint {
        paint_index: index,
        material: Some("PLA".into()),
        color: Some(ColorHex::from_rgb(0x21, 0x27, 0x21)),
        used: true,
        grams: Some(12.5),
    }
}

fn material_request() -> MaterialRequest {
    MaterialRequest {
        paint_index: Some(0),
        material: "PLA".into(),
        color: Some(ColorHex::from_rgb(0, 0, 0)),
        slot_index: None,
    }
}

fn job_full() -> Job {
    Job {
        id: job_id(),
        origin: JobOrigin::Mcp,
        status: JobStatus::Printing,
        name: "razor-stand".into(),
        file_id: Some(file_id()),
        printer_filename: Some("razor-stand-9f2c1d0e.gcode".into()),
        process_preset: Some(DEFAULT_PROCESS_PRESET.into()),
        slot_mapping: Some(SlotMapping {
            status: SlotMappingStatus::Resolved,
            entries: vec![SlotMappingEntry {
                paint_index: 0,
                requested: material_request(),
                slot_index: Some(3),
                resolution: Some(SlotResolution::BestColor),
                delta_e: Some(10.9),
                candidates: vec![3, 0],
            }],
            resolved_against: Some(ts("2026-12-23T18:39:00.000Z")),
        }),
        slice: Some(SliceResult {
            slice_id: "slc_01JFZ8Q4M2".into(),
            gcode_file_id: file_id(),
            process_preset: Some(DEFAULT_PROCESS_PRESET.into()),
            filament_presets: vec!["Anycubic PLA KX".into()],
            presets_revision: Some("abc1234".into()),
            slicer_version: Some("2.5.4".into()),
            estimated_duration_s: Some(12900),
            total_grams: Some(42.1),
            paints: vec![paint(0)],
            layer_count: Some(200),
            layer_height_mm: Some(0.2),
            sliced_at: ts("2026-12-23T18:39:30.000Z"),
            warnings: vec![],
        }),
        confirmation: Some(Confirmation {
            bed_clear: true,
            plate_in_place: true,
            confirmed_via: ConfirmedVia::McpElicitation,
            confirmed_at: ts("2026-12-23T18:40:11.000Z"),
        }),
        printer_task_id: Some("123456".into()),
        progress: Some(JobProgress {
            fraction: 0.41,
            layer: Some(80),
            total_layers: Some(200),
            remaining_s: Some(7560),
        }),
        created_at: ts("2026-12-23T18:39:00.000Z"),
        started_at: Some(ts("2026-12-23T18:40:19.512Z")),
        ended_at: None,
        error: Some(JobError {
            code: job_error_code::PRINTER_PAUSED.into(),
            message: "Filament runout".into(),
            printer_code: Some(10203),
            help_url: anycubic_help_url(10203),
        }),
        last_error: None,
        related_job_id: None,
    }
}

fn job_minimal() -> Job {
    Job {
        id: JobId::new("job_01JFZ8Q4M2X7T4").unwrap(),
        origin: JobOrigin::Printer,
        status: JobStatus::Lost,
        name: "unknown.gcode".into(),
        file_id: None,
        printer_filename: None,
        process_preset: None,
        slot_mapping: None,
        slice: None,
        confirmation: None,
        printer_task_id: None,
        progress: None,
        created_at: ts("2026-12-23T18:39:00.000Z"),
        started_at: None,
        ended_at: None,
        error: Some(JobError {
            code: job_error_code::LOST_TRACK.into(),
            message: "lost".into(),
            printer_code: None,
            help_url: None,
        }),
        last_error: None,
        related_job_id: Some(job_id()),
    }
}

fn gcode_file() -> StoredFile {
    StoredFile {
        id: file_id(),
        kind: FileKind::Gcode,
        filename: "razor-stand.gcode".into(),
        size_bytes: 47_023_682,
        uploaded_at: ts("2026-12-23T18:00:00.000Z"),
        has_thumbnail: true,
        metadata: FileMetadata::Gcode(GcodeMetadata {
            printer_model: Some(PRINTER_MODEL.into()),
            process_preset: Some(DEFAULT_PROCESS_PRESET.into()),
            estimated_duration_s: Some(12900),
            layer_height_mm: Some(0.2),
            first_layer_height_mm: Some(0.2),
            layer_count: Some(200),
            paints: vec![paint(0), Paint { used: false, grams: None, color: None, material: None, ..paint(1) }],
            total_grams: Some(42.1),
            objects: vec!["razor-stand.stl id:0".into()],
        }),
    }
}

fn model_file() -> StoredFile {
    StoredFile {
        kind: FileKind::ModelStl,
        has_thumbnail: false,
        metadata: FileMetadata::Model(ModelMetadata { plates: 1, paints: vec![] }),
        ..gcode_file()
    }
}

fn update_status() -> UpdateStatus {
    UpdateStatus {
        current_version: "2.0.0".into(),
        install_mode: InstallMode::Nix,
        latest: Some(ReleaseInfo {
            version: "2.1.0".into(),
            tag: "v2.1.0".into(),
            published_at: ts("2026-12-20T12:00:00.000Z"),
            notes_markdown: "- fixes".into(),
            html_url: "https://github.com/paulorsv01/kx-bridge/releases/tag/v2.1.0".into(),
        }),
        update_available: true,
        checked_at: Some(ts("2026-12-23T12:00:00.000Z")),
        check_error: None,
        apply: UpdateApply {
            mode: ApplyMode::from(InstallMode::Nix),
            instructions: "Merge the server-config bump PR with a signed commit.".into(),
            pipeline_pr_url: None,
        },
    }
}

fn print_job_event() -> PrintJobEvent {
    PrintJobEvent {
        job_id: job_id(),
        origin: JobOrigin::Ui,
        status: JobStatus::Failed,
        previous_status: Some(JobStatus::Starting),
        name: "razor-stand".into(),
        file_id: Some(file_id()),
        printer_filename: Some("razor-stand-9f2c1d0e.gcode".into()),
        process_preset: None,
        progress: None,
        estimated_remaining_s: None,
        started_at: None,
        ended_at: Some(ts("2026-12-23T18:41:42.000Z")),
        error: Some(JobError {
            code: job_error_code::PRINT_START_UNCONFIRMED.into(),
            message: "no evidence within 90 s".into(),
            printer_code: None,
            help_url: None,
        }),
    }
}

fn printer_error_event() -> PrinterErrorEvent {
    let mut detail = serde_json::Map::new();
    detail.insert(error_detail::COMMAND.into(), json!("multiColorBox/setInfo"));
    detail.insert(error_detail::REQUEST_ID.into(), json!("0b6f6c1e-0000-4000-8000-000000000000"));
    detail.insert(error_detail::SLOT_INDEX.into(), json!(2));
    PrinterErrorEvent {
        error_id: ErrorId("err_01JFZ9A0K1C3".into()),
        kind: PrinterErrorKind::CommandRejected,
        state: ErrorState::Raised,
        message: "设置失败".into(),
        printer_code: Some(10501),
        help_url: anycubic_help_url(10501),
        job_id: None,
        job_origin: None,
        raised_at: ts("2026-12-23T17:00:00.000Z"),
        cleared_at: None,
        detail,
    }
}

/// Regression: a type that no longer matches its OpenAPI component or JSON
/// Schema (renamed field, missing required field, unknown field, wrong enum
/// spelling, bad timestamp or colour format). Each DTO is checked fully
/// populated and, where it matters, with its nullable fields null.
#[test]
fn serialized_dtos_match_contract_schemas() {
    check_openapi("/components/schemas/PrinterState", "PrinterState (full)", &printer_state_full());
    check_openapi("/components/schemas/PrinterState", "PrinterState (offline)", &printer_state_offline());
    check_openapi("/components/schemas/Job", "Job (full)", &job_full());
    check_openapi("/components/schemas/Job", "Job (minimal)", &job_minimal());
    check_openapi("/components/schemas/StoredFile", "StoredFile (gcode)", &gcode_file());
    check_openapi("/components/schemas/StoredFile", "StoredFile (model)", &model_file());
    check_openapi("/components/schemas/CameraStatus", "CameraStatus", &camera_status());
    check_openapi("/components/schemas/UpdateStatus", "UpdateStatus", &update_status());
    check_openapi(
        "/components/schemas/UpdateStatus",
        "UpdateStatus (no token)",
        &UpdateStatus {
            install_mode: InstallMode::Dev,
            latest: None,
            update_available: false,
            checked_at: None,
            check_error: Some(UpdateCheckError {
                code: UpdateCheckErrorCode::NoToken,
                message: "not configured".into(),
            }),
            apply: UpdateApply { mode: ApplyMode::Disabled, instructions: String::new(), pipeline_pr_url: None },
            ..update_status()
        },
    );
    check_openapi("/components/schemas/Preferences", "Preferences", &Preferences::default());
    check_openapi(
        "/components/schemas/PreferencesPatch",
        "PreferencesPatch",
        &PreferencesPatch { camera_on_print: Some(true), ..Default::default() },
    );
    check_openapi(
        "/components/schemas/SystemInfo",
        "SystemInfo",
        &SystemInfo {
            version: "2.0.0".into(),
            install_mode: InstallMode::Nix,
            started_at: ts("2026-12-23T08:00:00.000Z"),
            printer: SystemPrinter {
                host: "192.168.1.50".into(),
                mqtt_port: 9883,
                model_id: "20030".into(),
                device_id_suffix: "a1b2".into(),
                settings_source: SettingsSource::Nix,
            },
            data_dir_bytes_free: 1 << 30,
            slicer: SlicerInfo { name: SLICER_NAME.into(), version: None, available: false },
        },
    );
    check_openapi(
        "/components/schemas/PresetCatalog",
        "PresetCatalog",
        &PresetCatalog {
            revision: "abc1234".into(),
            printer: "Anycubic Kobra X 0.4 nozzle".into(),
            default_process: DEFAULT_PROCESS_PRESET.into(),
            process: vec![ProcessPreset { id: DEFAULT_PROCESS_PRESET.into(), layer_height_mm: 0.2, is_default: true }],
            filament: vec![FilamentPreset { id: "Anycubic PLA KX".into(), material_family: "PLA".into() }],
        },
    );
    check_openapi(
        "/components/schemas/FilamentProfile",
        "FilamentProfile",
        &FilamentProfile {
            id: "PKXPLA01".into(),
            name: "Anycubic PLA KX".into(),
            vendor: "Anycubic".into(),
            material_family: "PLA".into(),
            source: ProfileSource::System,
            nozzle_temp: Some(210),
            bed_temp: None,
        },
    );
    check_openapi(
        "/components/schemas/PrinterStorageFile",
        "PrinterStorageFile",
        &PrinterStorageFile {
            filename: "razor-stand-9f2c1d0e.gcode".into(),
            size_bytes: 47_023_682,
            modified_at: ts("2026-12-23T18:00:00.000Z"),
            file_id: None,
        },
    );
    check_openapi(
        "/components/schemas/PrintRequest",
        "PrintRequest",
        &PrintRequest {
            slice_id: Some("slc_01JFZ8Q4M2".into()),
            confirmation: Some(PrintConfirmation {
                bed_clear: Some(true),
                plate_in_place: Some(true),
                confirmed_via: Some(ConfirmationChannel::UiDialog.to_string()),
            }),
            slot_mapping: Some(vec![PaintSlot { paint_index: 0, slot_index: 3 }]),
            auto_leveling: Some(true),
            skip_objects: Some(vec![]),
        },
    );
    check_openapi(
        "/components/schemas/JobCreate",
        "JobCreate",
        &JobCreate {
            file_id: file_id(),
            name: Some("razor-stand".into()),
            process_preset: None,
            plate: Some(1),
            materials: Some(vec![material_request()]),
            process_settings: Settings::from([("wall_loops".into(), "4".into())]),
            filament_settings: vec![Settings::from([("nozzle_temperature".into(), "215".into())])],
            scene: Some(Scene {
                objects: vec![SceneObject {
                    name: "Razor stand".into(),
                    matrix: Matrix::default(),
                    paint_index: 0,
                    settings: Settings::from([("brim_type".into(), "outer_only".into())]),
                    parts: vec![ScenePart {
                        name: Some("Body".into()),
                        file_id: file_id(),
                        mesh: 0,
                        matrix: Matrix::default(),
                        kind: PartKind::Modifier,
                        paint_index: Some(1),
                        settings: Settings::from([("sparse_infill_density".into(), "40%".into())]),
                        painting: Some(Painting {
                            supports: Some(vec![[0, 12, 1]]),
                            seam: Some(vec![]),
                            color: Some(vec![[3, 1, 2]]),
                        }),
                    }],
                }],
                prime_tower: Some([65.0, 55.0]),
            }),
        },
    );
    let setting = SettingDefinition {
        key: "sparse_infill_pattern".into(),
        label: "Pattern".into(),
        full_label: Some("Sparse infill pattern".into()),
        kind: SettingKind::Choice,
        help: "Line pattern for the infill.".into(),
        unit: Some("mm".into()),
        min: Some(0.0),
        max: Some(100.0),
        level: SettingLevel::Simple,
        choices: vec![SettingChoice { value: "gyroid".into(), label: "Gyroid".into() }],
        per_object: true,
    };
    let page = |setting| SettingsPage {
        title: "Strength".into(),
        groups: vec![SettingsGroup { title: "Infill".into(), settings: vec![setting] }],
    };
    let values = std::collections::BTreeMap::from([("Balanced".into(), Settings::new())]);
    check_openapi(
        "/components/schemas/SettingsCatalog",
        "SettingsCatalog",
        &SettingsCatalog {
            process: vec![page(setting.clone())],
            filament: vec![page(setting)],
            presets: PresetValues { process: values.clone(), filament: values },
        },
    );
    let mut problem = Problem::new(ProblemCode::CameraUnavailable, "no frame within 5 s");
    problem.camera = Some(camera_status());
    problem.errors = vec![FieldError::new("/max_age_ms", "too small")];
    problem.printer_code = Some(10112);
    check_openapi("/components/schemas/Problem", "Problem", &problem);

    // Inline response and request bodies, addressed by their path in openapi.yaml.
    let ok = "/responses/200/content/application~1json/schema";
    check_openapi(
        &format!("/paths/~1api~1v2~1health/get{ok}"),
        "Health",
        &Health { status: HealthStatus::Ok, version: "2.0.0".into(), link: LinkStatus::Connecting },
    );
    check_openapi(
        &format!("/paths/~1api~1v2~1filament~1slots/get{ok}"),
        "FilamentSlots",
        &FilamentSlots {
            mode: FilamentMode::Toolhead,
            active_slot: None,
            slots: vec![slot(0, true), slot(1, false)],
            observed_at: ts("2026-12-23T18:00:00.000Z"),
        },
    );
    check_openapi(
        &format!("/paths/~1api~1v2~1printer~1storage/get{ok}"),
        "PrinterStorage",
        &PrinterStorage { files: vec![], total_bytes: None, used_bytes: None },
    );
    check_openapi(
        &format!("/paths/~1api~1v2~1jobs/get{ok}"),
        "JobsPage",
        &JobsPage { jobs: vec![job_full(), job_minimal()], next_page_token: Some("t".into()) },
    );
    check_openapi(
        &format!("/paths/~1api~1v2~1files/get{ok}"),
        "FilesPage",
        &FilesPage { files: vec![gcode_file(), model_file()], next_page_token: None },
    );
    check_openapi(
        "/paths/~1api~1v2~1camera~1stream-token/post/responses/201/content/application~1json/schema",
        "StreamToken",
        &StreamToken { token: "abc".into(), expires_at: ts("2026-12-23T18:05:00.000Z") },
    );
    check_openapi(
        "/paths/~1api~1v2~1filament~1profiles/post/responses/201/content/application~1json/schema",
        "ProfileImport",
        &ProfileImport { imported: vec![], warnings: vec!["duplicate filament_id".into()] },
    );
    check_openapi(
        "/components/responses/CommandAccepted/content/application~1json/schema",
        "CommandAccepted",
        &CommandAccepted { command: "light/control".into(), sent_at: ts("2026-12-23T18:00:00.000Z") },
    );
    let body = "/requestBody/content/application~1json/schema";
    let merge = "/requestBody/content/application~1merge-patch+json/schema";
    let bodies: [(String, &str, Value); 8] = [
        (
            format!("/paths/~1api~1v2~1printer~1light/post{body}"),
            "LightRequest",
            to_json(&LightRequest { on: true, brightness_percent: Some(100) }),
        ),
        (format!("/paths/~1api~1v2~1printer~1fan/post{body}"), "FanRequest", to_json(&FanRequest { percent: 100 })),
        (
            format!("/paths/~1api~1v2~1printer~1speed-mode/post{body}"),
            "SpeedModeRequest",
            to_json(&SpeedModeRequest { mode: SpeedMode::Sport }),
        ),
        (
            format!("/paths/~1api~1v2~1printer~1temperatures/post{body}"),
            "TemperaturesRequest",
            to_json(&TemperaturesRequest { nozzle_target: Some(300), bed_target: Some(120) }),
        ),
        (
            format!("/paths/~1api~1v2~1camera~1capture/post{body}"),
            "CameraCaptureRequest",
            to_json(&CameraCaptureRequest { enabled: true }),
        ),
        (
            format!("/paths/~1api~1v2~1camera~1stream-token/post{body}"),
            "StreamTokenRequest",
            to_json(&StreamTokenRequest::default()),
        ),
        (
            format!("/paths/~1api~1v2~1filament~1slots~1{{slot_index}}/patch{merge}"),
            "SlotUpdate",
            to_json(&SlotUpdate { material: Some("PETG".into()), color: None, profile_id: Patch::Clear }),
        ),
        (
            format!("/paths/~1api~1v2~1filament~1slots~1{{slot_index}}~1feed/post{body}"),
            "FeedRequest",
            to_json(&FeedRequest { direction: FeedDirection::Unload }),
        ),
    ];
    for (pointer, label, value) in bodies {
        let errors = openapi_errors(&pointer, &value);
        assert!(errors.is_empty(), "{label}: {}", errors.join("\n"));
    }
    check_openapi(
        "/paths/~1api~1v2~1jobs~1{job_id}~1cancel/post/requestBody/content/application~1json/schema",
        "CancelRequest",
        &CancelRequest { confirm: true },
    );
    check_openapi(
        "/paths/~1api~1v2~1jobs~1{job_id}~1discard/post/requestBody/content/application~1json/schema",
        "DiscardRequest",
        &DiscardRequest { delete_from_printer: true },
    );

    // Event payloads not covered by the fixtures (failed start, command rejection).
    check_schema("print-job-event.json", "PrintJobEvent", &print_job_event());
    check_schema("printer-error-event.json", "PrinterErrorEvent", &printer_error_event());
    let entry = EventEntry {
        event_id: EventId("k7f3q9:000000000099".into()),
        occurred_at: ts("2026-12-23T17:00:00.000Z"),
        payload: EventPayload::PrinterError(printer_error_event()),
    };
    check_schema("event.json", "EventEntry", &entry);

    // Guard against a vacuous check: each mutation must be caught, through
    // the cross-file $refs into common.json and with formats enforced.
    let state = to_json(&printer_state_full());
    type Mutation = (&'static str, fn(&mut Value));
    let mutations: [Mutation; 5] = [
        ("unknown field", |v| v["printer"]["state"] = json!("printing")),
        ("missing required field", |v| drop(v.as_object_mut().unwrap().remove("updated_at"))),
        ("enum spelling", |v| v["printer"]["phase"] = json!("Printing")),
        ("lower-case colour", |v| v["filament"]["slots"][0]["color"] = json!("#75787b")),
        ("timestamp format", |v| v["updated_at"] = json!("yesterday")),
    ];
    for (label, mutate) in mutations {
        let mut broken = state.clone();
        mutate(&mut broken);
        assert!(!openapi_errors("/components/schemas/PrinterState", &broken).is_empty(), "{label} not detected");
    }

    round_trips(&printer_state_full());
    round_trips(&job_full());
    round_trips(&gcode_file());
    round_trips(&entry);
}

fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

/// Regression: an enum variant added, removed or misspelled on one side only.
/// Every Rust variant must be in the contract list and every contract value
/// must parse.
#[test]
fn enum_variants_match_contract_lists() {
    let openapi = support::openapi();
    let common = support::common_schema();
    let schema_props = "/components/schemas";
    let cases: Vec<(&Value, String, Vec<&str>)> = vec![
        (&common, "/$defs/JobOrigin/enum".into(), JobOrigin::ALL.iter().map(|v| v.as_str()).collect()),
        (&common, "/$defs/JobStatus/enum".into(), JobStatus::ALL.iter().map(|v| v.as_str()).collect()),
        (
            &common,
            "/$defs/TerminalJobStatus/enum".into(),
            JobStatus::ALL.iter().filter(|s| s.is_terminal()).map(|v| v.as_str()).collect(),
        ),
        (&common, "/$defs/PrinterPhase/enum".into(), PrinterPhase::ALL.iter().map(|v| v.as_str()).collect()),
        (&common, "/$defs/LinkStatus/enum".into(), LinkStatus::ALL.iter().map(|v| v.as_str()).collect()),
        (&common, "/$defs/LinkReason/enum".into(), LinkReason::ALL.iter().map(|v| v.as_str()).collect()),
        (&common, "/$defs/PrinterErrorKind/enum".into(), PrinterErrorKind::ALL.iter().map(|v| v.as_str()).collect()),
        (&common, "/$defs/ErrorState/enum".into(), ErrorState::ALL.iter().map(|v| v.as_str()).collect()),
        (openapi, format!("{schema_props}/Problem/properties/code/enum"), ProblemCode::ALL.iter().map(|v| v.as_str()).collect()),
        (openapi, format!("{schema_props}/InstallMode/enum"), InstallMode::ALL.iter().map(|v| v.as_str()).collect()),
        (openapi, format!("{schema_props}/SpeedMode/enum"), SpeedMode::ALL.iter().map(|v| v.as_str()).collect()),
        (openapi, format!("{schema_props}/FilamentMode/enum"), FilamentMode::ALL.iter().map(|v| v.as_str()).collect()),
        (openapi, format!("{schema_props}/FileKind/enum"), FileKind::ALL.iter().map(|v| v.as_str()).collect()),
        (
            openapi,
            format!("{schema_props}/FilamentSlot/properties/status/enum"),
            SlotStatus::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/FilamentSlot/properties/activity/enum"),
            SlotActivity::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/FilamentSlot/properties/profile/properties/source/enum"),
            SlotProfileSource::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/FilamentProfile/properties/source/enum"),
            ProfileSource::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/CameraStatus/properties/capture/enum"),
            CaptureState::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/CameraStatus/properties/pipeline/enum"),
            PipelineState::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/UpdateStatus/properties/check_error/properties/code/enum"),
            UpdateCheckErrorCode::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/UpdateStatus/properties/apply/properties/mode/enum"),
            ApplyMode::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/Preferences/properties/printer_filename_style/enum"),
            PrinterFilenameStyle::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/Job/properties/confirmation/properties/confirmed_via/enum"),
            ConfirmedVia::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/PrintRequest/properties/confirmation/properties/confirmed_via/enum"),
            ConfirmationChannel::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/SlotMapping/properties/status/enum"),
            SlotMappingStatus::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            format!("{schema_props}/SlotMapping/properties/entries/items/properties/resolution/enum"),
            SlotResolution::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            "/paths/~1api~1v2~1camera~1stream-token/post/requestBody/content/application~1json/schema/properties/scope/enum"
                .into(),
            StreamTokenScope::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            "/paths/~1api~1v2~1filament~1slots~1{slot_index}~1feed/post/requestBody/content/application~1json/schema/properties/direction/enum"
                .into(),
            FeedDirection::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            "/paths/~1api~1v2~1jobs/get/parameters/0/schema/enum".into(),
            JobListState::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            "/paths/~1api~1v2~1events/get/parameters/1/schema/enum".into(),
            EventsStart::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            "/paths/~1api~1v2~1events/get/parameters/3/schema/items/enum".into(),
            EventType::ALL.iter().map(|v| v.as_str()).collect(),
        ),
        (
            openapi,
            "/paths/~1api~1v2~1events/get/parameters/4/schema/enum".into(),
            OriginFilter::ALL.iter().map(|v| v.as_str()).collect(),
        ),
    ];
    for (document, pointer, rust) in cases {
        let mut contract = enum_at(document, &pointer);
        let mut rust: Vec<String> = rust.into_iter().map(str::to_owned).collect();
        contract.sort();
        rust.sort();
        assert_eq!(rust, contract, "enum at {pointer}");
    }
}

/// Regression: `ProblemCode::http_status` disagreeing with the status the
/// contract writes next to each code in openapi.yaml (`- code  # 409`).
#[test]
fn problem_codes_map_to_contract_statuses() {
    let mut seen = 0;
    let mut in_code_enum = false;
    for line in support::openapi_text().lines() {
        let trimmed = line.trim();
        if trimmed == "code:" {
            in_code_enum = true;
            continue;
        }
        if !in_code_enum {
            continue;
        }
        let Some(item) = trimmed.strip_prefix("- ") else {
            if trimmed.starts_with("printer_code:") {
                break;
            }
            continue;
        };
        let (name, comment) = item.split_once('#').expect("each Problem code carries a status comment");
        let status: u16 = comment.trim()[..3].parse().unwrap();
        let code = ProblemCode::from_str(name.trim()).unwrap();
        assert_eq!(code.http_status(), status, "{name}");
        seen += 1;
    }
    assert_eq!(seen, ProblemCode::ALL.len());
}

/// Regression for printJob rule 1: a missing confirmation, a missing or false
/// flag, or an unknown channel must deserialize so the handler can answer
/// `422 confirmation_required` instead of a schema error.
#[test]
fn print_request_is_loose_on_confirmation() {
    for body in [
        json!({}),
        json!({"confirmation": {}}),
        json!({"confirmation": {"bed_clear": false, "plate_in_place": true}}),
        json!({"confirmation": {"bed_clear": true, "confirmed_via": "orca_click"}}),
    ] {
        let request: PrintRequest = serde_json::from_value(body.clone()).unwrap_or_else(|e| panic!("{body}: {e}"));
        assert!(!request.confirmation.as_ref().is_some_and(PrintConfirmation::is_confirmed), "{body}");
    }
    let orca: PrintRequest = serde_json::from_value(json!({"confirmation": {"confirmed_via": "orca_click"}})).unwrap();
    assert_eq!(orca.confirmation.unwrap().channel(), None, "orca_click is never a request channel");
}

/// Regression: request bodies are `additionalProperties: false`; a typo such
/// as `bed_cleared` must fail instead of being ignored.
#[test]
fn request_bodies_reject_unknown_fields() {
    assert!(serde_json::from_value::<PrintRequest>(json!({"confirmation": {"bed_cleared": true}})).is_err());
    assert!(serde_json::from_value::<LightRequest>(json!({"on": true, "brightness": 50})).is_err());
    assert!(serde_json::from_value::<CancelRequest>(json!({"confirm": true, "force": true})).is_err());
    assert!(serde_json::from_value::<PreferencesPatch>(json!({"printer_name": "x"})).is_err());
}

/// Regression: the slot PATCH must tell "remove the profile override"
/// (`null`) apart from "leave it" (field absent).
#[test]
fn slot_update_distinguishes_null_from_missing_profile() {
    let cleared: SlotUpdate = serde_json::from_value(json!({"profile_id": null})).unwrap();
    let untouched: SlotUpdate = serde_json::from_value(json!({"material": "PLA"})).unwrap();
    let set: SlotUpdate = serde_json::from_value(json!({"profile_id": "PKXPLA01"})).unwrap();
    assert_eq!(cleared.profile_id, Patch::Clear);
    assert_eq!(untouched.profile_id, Patch::Unchanged);
    assert_eq!(set.profile_id, Patch::Set("PKXPLA01".to_owned()));
    assert_eq!(to_json(&untouched), json!({"material": "PLA"}));
    assert_eq!(to_json(&cleared), json!({"profile_id": null}));
}

/// Regression for README decision C10: a partial preferences save must not
/// reset the fields it does not name (upstream wiped `printer_name`).
#[test]
fn preferences_patch_changes_only_named_fields() {
    let current = Preferences { vibration_compensation: true, ..Preferences::default() };
    let patch: PreferencesPatch = serde_json::from_value(json!({"camera_on_print": true})).unwrap();
    let next = patch.apply_to(&current);
    assert_eq!(next, Preferences { camera_on_print: true, ..current });
    assert!(PreferencesPatch::default().validate().is_err(), "minProperties: 1");
}

/// Scope item 22 and decision D7: upload kinds come from the extension,
/// case-insensitively; `.gcode.3mf` and `.bgcode` are rejected.
#[test]
fn file_kind_follows_the_extension() {
    let cases = [
        ("benchy.gcode", Some(FileKind::Gcode)),
        ("BENCHY.GCODE", Some(FileKind::Gcode)),
        ("plate.3MF", Some(FileKind::Model3mf)),
        ("part.stl", Some(FileKind::ModelStl)),
        ("plate.gcode.3mf", None),
        ("fast.bgcode", None),
        ("notes.txt", None),
        ("gcode", None),
    ];
    for (name, kind) in cases {
        assert_eq!(FileKind::from_filename(name), kind, "{name}");
    }
}

/// Regression: colours are `^#[0-9A-F]{6}$` and timestamps are UTC with
/// milliseconds and `Z`; other spellings must not leak into responses.
#[test]
fn value_formats_follow_the_contract() {
    assert!(ColorHex::parse("#ffa500").is_err());
    assert!(ColorHex::parse("FFA500").is_err());
    assert_eq!(ColorHex::parse("#FFA500").unwrap().rgb(), [0xFF, 0xA5, 0x00]);
    assert_eq!(ColorHex::from_rgb(0x21, 0x27, 0x21).to_string(), "#212721");
    assert_eq!(ts("2026-12-23T19:40:12.031789+01:00").to_string(), "2026-12-23T18:40:12.031Z");
    assert_eq!(ts("2026-12-23T18:40:12Z").to_string(), "2026-12-23T18:40:12.000Z");
    assert!(JobId::new("job_01jfz8q4m2x7t3").is_err());
    assert!(FileId::new(file_id().as_str().to_uppercase()).is_err());
    assert_eq!(FileId::from_sha256([0xab; 32]).as_str(), "ab".repeat(32));
}
