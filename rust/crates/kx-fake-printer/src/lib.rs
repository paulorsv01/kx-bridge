//! A fake Kobra X for tests, on loopback only.
//!
//! It speaks the printer's side of docs/rewrite/protocol.md: MQTT 3.1.1 behind
//! mutual TLS with a self-signed certificate, and the HTTP API (`/info`,
//! `/ctrl`, `/gcode_upload`). By default it reacts to commands like a printer;
//! [`FakePrinter::set_reactive`] turns that off so a test can script replies.
//!
//! It never echoes a msgid unless told to: whether the real printer does is
//! unverified (protocol.md §8.6), so nothing may depend on it.

mod http;
mod mqtt;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

pub const MODE_ID: &str = "20030";
pub const DEVICE_ID: &str = "0123456789abcdef0123456789abcdef";
pub const USERNAME: &str = "fakeUser01";
/// Appears in no response of the bridge; tests search for it.
pub const PASSWORD: &str = "fakePassword-must-not-leak";
pub const UPLOAD_TOKEN: &str = "uploadToken-must-not-leak";
pub const CAMERA_TOKEN: &str = "cameraToken-must-not-leak";

/// One request the bridge published.
#[derive(Debug, Clone, PartialEq)]
pub struct Received {
    pub topic: String,
    /// `type/action`.
    pub command: String,
    pub payload: Value,
}

impl Received {
    pub fn data(&self) -> &Value {
        &self.payload["data"]
    }

    pub fn msgid(&self) -> &str {
        self.payload["msgid"].as_str().unwrap_or_default()
    }
}

/// One `POST /gcode_upload`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedUpload {
    pub filename: String,
    pub size: usize,
    pub declared_length: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredGcode {
    pub filename: String,
    pub size: u64,
    pub timestamp_ms: i64,
}

/// What the printer currently reports as `info/report data.project`.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub state: String,
    pub filename: String,
    pub task_id: String,
    pub progress: u32,
    pub layer: u32,
}

pub(crate) struct State {
    pub password: String,
    pub received: Vec<Received>,
    pub uploads: Vec<ReceivedUpload>,
    pub storage: Vec<StoredGcode>,
    pub project: Option<Project>,
    pub slots: Vec<Value>,
    pub nozzle_target: i64,
    pub bed_target: i64,
    pub reactive: bool,
    pub echo_msgid: bool,
    pub silent: bool,
    pub upload_delay: Duration,
    pub upload_code: i64,
    pub next_task: u32,
    pub connections: usize,
}

pub(crate) struct Shared {
    pub state: Mutex<State>,
    /// `(topic suffix, payload)` pushed to the connected client.
    pub pushes: broadcast::Sender<(String, Value)>,
    /// Bumped to drop every open connection.
    pub kick: watch::Sender<u64>,
    /// Bumped after every received publish.
    pub activity: watch::Sender<u64>,
    pub http_port: u16,
}

impl Shared {
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("fake printer lock")
    }

    pub fn push(&self, suffix: &str, payload: Value) {
        let _ = self.pushes.send((suffix.to_owned(), payload));
    }
}

/// The running fake. Stops on drop.
pub struct FakePrinter {
    shared: Arc<Shared>,
    pub mqtt_port: u16,
    pub http_port: u16,
    /// The client certificate the broker requires, and its key (PEM).
    pub client_cert_path: PathBuf,
    pub client_key_path: PathBuf,
    /// For the pin file and anything else a test needs on disk.
    pub dir: tempfile::TempDir,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for FakePrinter {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl FakePrinter {
    pub async fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let mqtt = TcpListener::bind("127.0.0.1:0").await.expect("bind broker");
        let http = TcpListener::bind("127.0.0.1:0").await.expect("bind HTTP");
        let mqtt_port = mqtt.local_addr().expect("address").port();
        let http_port = http.local_addr().expect("address").port();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                password: PASSWORD.into(),
                received: Vec::new(),
                uploads: Vec::new(),
                storage: Vec::new(),
                project: None,
                slots: live_slots(),
                nozzle_target: 0,
                bed_target: 0,
                reactive: true,
                echo_msgid: false,
                silent: false,
                upload_delay: Duration::ZERO,
                upload_code: 200,
                next_task: 1000,
                connections: 0,
            }),
            pushes: broadcast::Sender::new(256),
            kick: watch::Sender::new(0),
            activity: watch::Sender::new(0),
            http_port,
        });
        let client_cert_path = dir.path().join("client.crt");
        let client_key_path = dir.path().join("client.key");
        let tls = mqtt::server_tls(&client_cert_path, &client_key_path);
        let tasks =
            vec![tokio::spawn(mqtt::serve(mqtt, tls, shared.clone())), tokio::spawn(http::serve(http, shared.clone()))];
        Self { shared, mqtt_port, http_port, client_cert_path, client_key_path, dir, tasks }
    }

    // ----- scripting ------------------------------------------------------

    /// `false`: commands are recorded but not answered; polls still are.
    pub fn set_reactive(&self, reactive: bool) {
        self.shared.state().reactive = reactive;
    }

    pub fn set_echo_msgid(&self, echo: bool) {
        self.shared.state().echo_msgid = echo;
    }

    /// The broker stops answering anything, connections stay open.
    pub fn set_silent(&self, silent: bool) {
        self.shared.state().silent = silent;
    }

    /// Changes the password the broker accepts and `/ctrl` hands out.
    pub fn rotate_password(&self, password: &str) {
        self.shared.state().password = password.to_owned();
    }

    /// Delay and result code of the next uploads.
    pub fn set_upload_behavior(&self, delay: Duration, code: i64) {
        let mut state = self.shared.state();
        state.upload_delay = delay;
        state.upload_code = code;
    }

    pub fn set_storage(&self, files: Vec<StoredGcode>) {
        self.shared.state().storage = files;
    }

    /// Replaces one slot's fields, for example `{"status": 0}`.
    pub fn patch_slot(&self, index: usize, patch: Value) {
        let mut state = self.shared.state();
        for (key, value) in patch.as_object().expect("an object") {
            state.slots[index][key] = value.clone();
        }
    }

    /// Sets what polls report, without pushing anything.
    pub fn set_project(&self, project: Option<Project>) {
        self.shared.state().project = project;
    }

    /// The state of the current print.
    pub fn project_state(&self) -> Option<String> {
        self.shared.state().project.as_ref().map(|project| project.state.clone())
    }

    /// Moves the current project to `state` and pushes a `print/report`.
    pub fn advance_print(&self, state: &str, progress: u32) {
        let report = {
            let mut guard = self.shared.state();
            let project = guard.project.as_mut().expect("a print is running");
            project.state = state.to_owned();
            project.progress = progress;
            project.layer = progress;
            mqtt::print_report(project, None)
        };
        self.shared.push("print/report", report);
    }

    /// The printer pauses by itself with a reason.
    pub fn pause_with_reason(&self, code: i64, message: &str) {
        let report = {
            let mut guard = self.shared.state();
            let project = guard.project.as_mut().expect("a print is running");
            project.state = "paused".into();
            mqtt::print_report(project, Some((code, message)))
        };
        self.shared.push("print/report", report);
    }

    pub fn push(&self, suffix: &str, payload: Value) {
        self.shared.push(suffix, payload);
    }

    /// Closes every open MQTT connection.
    pub fn drop_connections(&self) {
        self.shared.kick.send_modify(|n| *n += 1);
    }

    // ----- observation ----------------------------------------------------

    pub fn received(&self, command: &str) -> Vec<Received> {
        self.shared.state().received.iter().filter(|r| r.command == command).cloned().collect()
    }

    pub fn uploads(&self) -> Vec<ReceivedUpload> {
        self.shared.state().uploads.clone()
    }

    pub fn storage(&self) -> Vec<StoredGcode> {
        self.shared.state().storage.clone()
    }

    /// Successful MQTT connections so far.
    pub fn connections(&self) -> usize {
        self.shared.state().connections
    }

    /// Waits until `count` requests named `command` arrived (10 s at most).
    pub async fn wait_for(&self, command: &str, count: usize) -> Vec<Received> {
        let mut activity = self.shared.activity.subscribe();
        let wait = async {
            loop {
                let received = self.received(command);
                if received.len() >= count {
                    return received;
                }
                activity.changed().await.expect("the fake is running");
            }
        };
        match tokio::time::timeout(Duration::from_secs(10), wait).await {
            Ok(received) => received,
            Err(_) => panic!("expected {count} {command}, got {:?}", self.received(command)),
        }
    }
}

/// The four slots of the live printer (`api/fixtures/live-0.9.29/api_state.json`).
fn live_slots() -> Vec<Value> {
    [[117, 120, 123], [255, 127, 50], [158, 166, 180], [33, 39, 33]]
        .iter()
        .enumerate()
        .map(|(index, color)| {
            json!({"index": index, "type": "PLA", "color": color, "color_group": [], "status": 5, "sku": "",
                "edit_status": 1, "icon_type": 0, "consumables_percent": 100, "weight": 1000})
        })
        .collect()
}
