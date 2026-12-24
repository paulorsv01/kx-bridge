//! The whole bridge over HTTP: the real core, printer link and slicer runner,
//! against a fake printer and a script in place of OrcaSlicer.
//!
//! Every v2 response is checked against `openapi.yaml`.
#![allow(dead_code, reason = "each test file uses its own part")]

#[path = "../../../kx-types/tests/support/mod.rs"]
pub mod contract;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use kx_core::ports::{BoxFuture, Camera, CameraUnavailable, PrinterLink, Snapshot, SystemClock};
use kx_core::{CoreConfig, CoreDeps, CoreHandle};
use kx_fake_printer::{DEVICE_ID, FakePrinter, MODE_ID, PASSWORD, USERNAME};
use kx_proto::{KobraLink, MqttCredentials, ProtoConfig, ServerCertPin};
use kx_server::Tokens;
use kx_slicer::{OrcaSlicer, SlicerConfig};
use kx_types::{CameraStatus, CaptureState, InstallMode, LinkStatus, PipelineState, SettingsSource};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};
use tokio::time::timeout;

pub const UI_TOKEN: &str = "ui-token-0123456789abcdef0123456789";
pub const MCP_TOKEN: &str = "mcp-token-0123456789abcdef0123456789";
pub const PAGE: &str = "<!doctype html><title>KX-Bridge</title>";

pub struct Bench {
    pub printer: FakePrinter,
    pub camera: Arc<FakeCamera>,
    pub ui: Client,
    pub mcp: Client,
    dir: tempfile::TempDir,
}

impl Bench {
    pub async fn new() -> Self {
        Self::at("127.0.0.1:0", "127.0.0.1:0", None).await
    }

    /// Listening on fixed addresses, for the demo.
    pub async fn at(ui_addr: &str, mcp_addr: &str, page: Option<PathBuf>) -> Self {
        let printer = FakePrinter::start().await;
        let dir = tempfile::tempdir().unwrap();
        let link = KobraLink::start(proto_config(&printer), Arc::new(SystemClock)).unwrap();
        let mut status = link.link();
        timeout(Duration::from_secs(10), status.wait_for(|l| l.status == LinkStatus::Online)).await.unwrap().unwrap();
        let camera = Arc::new(FakeCamera::default());
        let slicer = OrcaSlicer::new(SlicerConfig {
            binary: std::env::var_os("ORCA_BIN").map_or_else(|| fake_orca(dir.path()), Into::into),
            presets_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../presets"),
            timeout: Duration::from_secs(20),
        });
        let config = CoreConfig {
            data_dir: dir.path().join("data"),
            version: "2.0.0".into(),
            install_mode: InstallMode::Dev,
            settings_source: SettingsSource::ConfigFile,
            printer_host: "127.0.0.1".into(),
            mqtt_port: printer.mqtt_port,
            model_id: MODE_ID.into(),
            device_id: DEVICE_ID.into(),
            ui_port: 7125,
            deploy_repository: None,
            github_token: None,
        };
        let deps = CoreDeps {
            link: Arc::new(link),
            camera: camera.clone(),
            slicer: Arc::new(slicer.unwrap()),
            clock: Arc::new(SystemClock),
        };
        let core = kx_core::start(config, deps).await.unwrap();
        let tokens = Tokens { ui: UI_TOKEN.into(), mcp: MCP_TOKEN.into() };
        let page = page.unwrap_or_else(|| {
            let path = dir.path().join("index.html");
            std::fs::write(&path, PAGE).unwrap();
            path
        });
        let ui = kx_server::ui_router(core.clone(), &tokens, Some(page));
        let mcp = kx_server::mcp_router(core.clone(), &tokens);
        let bench = Self {
            printer,
            camera,
            ui: Client::serve(ui, ui_addr, UI_TOKEN).await,
            mcp: Client::serve(mcp, mcp_addr, MCP_TOKEN).await,
            dir,
        };
        wait_for_printer(&core).await;
        bench
    }

    /// Where the bridge reads its page.
    pub fn page(&self) -> PathBuf {
        self.dir.path().join("index.html")
    }

    /// Uploads a G-code through the UI listener and wraps it in a job there.
    pub async fn gcode_job(&self, client: &Client) -> Value {
        let file = self.ui.upload("cube.gcode", gcode()).await;
        let job = client.post("/api/v2/jobs", json!({ "file_id": file["id"] })).await;
        assert_eq!(job.status, StatusCode::CREATED, "{}", job.body);
        job.body
    }

    /// Asks until the job has `status`.
    pub async fn wait_job(&self, id: &Value, status: &str) -> Value {
        let path = format!("/api/v2/jobs/{}", id.as_str().unwrap());
        for _ in 0..500 {
            let job = self.ui.get(&path).await.body;
            if job["status"] == status {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the job never got to {status}: {}", self.ui.get(&path).await.body);
    }
}

async fn wait_for_printer(core: &CoreHandle) {
    let mut state = core.subscribe_state();
    let known = state.wait_for(|s| s.printer.phase.as_str() == "idle" && s.filament.slots.len() == 4);
    timeout(Duration::from_secs(10), known).await.expect("the printer reports").unwrap();
}

fn proto_config(printer: &FakePrinter) -> ProtoConfig {
    ProtoConfig {
        host: "127.0.0.1".into(),
        mqtt_port: printer.mqtt_port,
        http_port: printer.http_port,
        mode_id: MODE_ID.into(),
        device_id: Some(DEVICE_ID.into()),
        credentials: Some(MqttCredentials { username: USERNAME.into(), password: PASSWORD.into() }),
        client_cert_path: printer.client_cert_path.clone(),
        client_key_path: printer.client_key_path.clone(),
        server_cert_pin: ServerCertPin::TrustOnFirstUse { pin_file: printer.dir.path().join("pin") },
        poll_interval: Duration::from_millis(100),
    }
}

/// Answers every slice with the G-code of a real one.
fn fake_orca(dir: &Path) -> std::path::PathBuf {
    let gcode = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/kx-slicer/orca-2.4.2-kx1-razor-stand.gcode");
    let binary = dir.join("orca");
    let script = format!(
        "#!/bin/sh\nwhile [ $# -gt 0 ]; do [ \"$1\" = --outputdir ] && out=$2; shift; done\n\
         cp '{}' \"$out/plate_1.gcode\"\n",
        gcode.display()
    );
    std::fs::write(&binary, script).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    binary
}

pub fn gcode() -> Vec<u8> {
    b"; HEADER_BLOCK_START\n; generated by OrcaSlicer 2.4.2\n; total layer number: 10\n; filament: 1\n\
      ; HEADER_BLOCK_END\nT0\nG1 X1\n; estimated printing time (normal mode) = 1h 2m 3s\n\
      ; total filament used [g] = 9.5\n; filament_colour = #75787B\n; filament_type = PLA\n\
      ; printer_model = Anycubic Kobra X\n"
        .to_vec()
}

/// One facet, binary.
pub fn stl() -> Vec<u8> {
    let mut bytes = vec![0; 80];
    bytes.extend(1u32.to_le_bytes());
    bytes.extend([0; 50]);
    bytes
}

/// A corner of a cube, 10 mm on each side, binary.
pub fn wedge() -> Vec<u8> {
    let corners = [[0.0f32; 3], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]];
    let facets = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let mut bytes = vec![0; 80];
    bytes.extend(4u32.to_le_bytes());
    for facet in facets {
        bytes.extend([0; 12]);
        bytes.extend(facet.iter().flat_map(|corner| corners[*corner]).flat_map(f32::to_le_bytes));
        bytes.extend([0; 2]);
    }
    bytes
}

pub fn confirmation(channel: &str) -> Value {
    json!({ "bed_clear": true, "plate_in_place": true, "confirmed_via": channel })
}

// ----- HTTP -----------------------------------------------------------------

pub struct Answer {
    pub status: StatusCode,
    pub headers: reqwest::header::HeaderMap,
    pub body: Value,
}

/// A client of one listener, holding its token.
pub struct Client {
    pub base: String,
    pub http: reqwest::Client,
    token: &'static str,
}

impl Client {
    async fn serve(router: axum::Router, address: &str, token: &'static str) -> Self {
        let listener = tokio::net::TcpListener::bind(address).await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, router).into_future());
        Self { base, http: reqwest::Client::new(), token }
    }

    pub fn anonymous(&self, method: Method, path: &str) -> RequestBuilder {
        self.http.request(method, format!("{}{path}", self.base))
    }

    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.anonymous(method, path).bearer_auth(self.token)
    }

    pub async fn get(&self, path: &str) -> Answer {
        self.send(self.request(Method::GET, path)).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Answer {
        self.send(self.request(Method::POST, path).json(&body)).await
    }

    pub async fn upload(&self, filename: &str, content: Vec<u8>) -> Value {
        let answer = self.send(self.request(Method::POST, "/api/v2/files").multipart(form(filename, content))).await;
        assert!(answer.status.is_success(), "{}", answer.body);
        answer.body
    }

    /// Sends, and checks a v2 answer against the contract.
    pub async fn send(&self, request: RequestBuilder) -> Answer {
        let request = request.build().unwrap();
        let (method, path) = (request.method().clone(), request.url().path().to_owned());
        let response = self.http.execute(request).await.unwrap();
        let answer = read(response).await;
        if path.starts_with("/api/v2/") {
            check_contract(&method, &path, &answer);
        }
        answer
    }
}

pub fn form(filename: &str, content: Vec<u8>) -> reqwest::multipart::Form {
    let part = reqwest::multipart::Part::bytes(content).file_name(filename.to_owned());
    reqwest::multipart::Form::new().part("file", part)
}

async fn read(response: Response) -> Answer {
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = response.bytes().await.unwrap();
    let body =
        serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    Answer { status, headers, body }
}

/// Every operation: `(method, path template, operation)`.
pub fn operations() -> Vec<(Method, &'static str, &'static Value)> {
    let paths = contract::openapi()["paths"].as_object().unwrap();
    let operations = paths.iter().flat_map(|(path, item)| {
        let methods = item.as_object().unwrap().iter().filter(|(name, _)| *name != "parameters");
        methods.map(move |(name, operation)| (name.to_uppercase().parse().unwrap(), path.as_str(), operation))
    });
    operations.collect()
}

fn check_contract(method: &Method, path: &str, answer: &Answer) {
    let matches = |template: &str| {
        let (mut want, mut got) = (template.split('/'), path.split('/'));
        loop {
            match (want.next(), got.next()) {
                (None, None) => return true,
                (Some(w), Some(g)) if w == g || w.starts_with('{') => {}
                _ => return false,
            }
        }
    };
    let mut candidates: Vec<_> = operations().into_iter().filter(|(m, t, _)| m == method && matches(t)).collect();
    candidates.sort_by_key(|(_, template, _)| template.contains('{'));
    let Some((_, template, operation)) = candidates.first() else {
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{method} {path} is not in the contract");
        return;
    };
    let what = format!("{method} {template} {}", answer.status);
    let status = answer.status.as_str();
    let mut pointer =
        format!("/paths/{}/{}/responses/{status}", template.replace('/', "~1"), method.as_str().to_lowercase());
    let documented = &operation["responses"][status];
    if documented.is_null() {
        // Errors any operation may give, all with the Problem body.
        assert!(matches!(status, "400" | "403" | "404" | "413" | "422" | "500"), "{what} is not in the contract");
        pointer = "/components/responses/Problem".into();
    } else if let Some(reference) = documented["$ref"].as_str() {
        pointer = reference.trim_start_matches('#').to_owned();
    }
    let response = contract::openapi().pointer(&pointer).unwrap();
    let Some(content) = response["content"].as_object() else { return };
    let (media, _) = content.iter().next().unwrap();
    let got = answer.headers["content-type"].to_str().unwrap();
    assert!(got.starts_with(media.as_str()), "{what} answered {got}: {}", answer.body);
    if media.ends_with("json") {
        let schema = format!("{pointer}/content/{}/schema", media.replace('/', "~1"));
        let errors = contract::openapi_errors(&schema, &answer.body);
        assert!(errors.is_empty(), "{what}: {errors:#?}\n{:#}", answer.body);
    }
}

// ----- camera ---------------------------------------------------------------

/// Frames on demand. The real camera has its own tests in kx-proto.
pub struct FakeCamera {
    pub frame: std::sync::Mutex<Option<Snapshot>>,
    pub frames: broadcast::Sender<Bytes>,
}

impl Default for FakeCamera {
    fn default() -> Self {
        Self { frame: std::sync::Mutex::new(None), frames: broadcast::Sender::new(4) }
    }
}

impl FakeCamera {
    fn unavailable(&self) -> CameraUnavailable {
        CameraUnavailable { reason: "no frame yet".into(), status: self.status() }
    }
}

impl Camera for FakeCamera {
    fn set_source(&self, _: &str) {}

    fn set_capture_state(&self, _: CaptureState) {}

    fn status(&self) -> CameraStatus {
        let live = self.frame.lock().unwrap().is_some();
        CameraStatus {
            source_known: true,
            capture: if live { CaptureState::Confirmed } else { CaptureState::Unknown },
            pipeline: if live { PipelineState::Running } else { PipelineState::Idle },
            frame_age_ms: live.then_some(0),
            last_error: None,
            retry_at: None,
        }
    }

    fn snapshot(&self, _: Duration) -> BoxFuture<'_, Result<Snapshot, CameraUnavailable>> {
        let frame = self.frame.lock().unwrap().clone();
        Box::pin(async move { frame.ok_or_else(|| self.unavailable()) })
    }

    fn stream(&self) -> BoxFuture<'_, Result<broadcast::Receiver<Bytes>, CameraUnavailable>> {
        let ready = self.frame.lock().unwrap().is_some();
        Box::pin(async move { if ready { Ok(self.frames.subscribe()) } else { Err(self.unavailable()) } })
    }

    fn reset(&self) -> CameraStatus {
        self.status()
    }

    fn frames(&self) -> watch::Receiver<u64> {
        watch::Sender::new(0).subscribe()
    }
}
