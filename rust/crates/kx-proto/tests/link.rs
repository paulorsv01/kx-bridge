//! [`KobraLink`] against the fake printer on loopback.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kx_core::ports::{
    Command, CommandOutcome, LinkError, PrinterLink, Report, SystemClock, UploadError, UploadRequest,
};
use kx_fake_printer::{DEVICE_ID, FakePrinter, MODE_ID, PASSWORD, StoredGcode, USERNAME};
use kx_proto::{KobraLink, MqttCredentials, ProtoConfig, ServerCertPin};
use kx_types::{ColorHex, LinkReason, LinkStatus};
use serde_json::json;
use tokio::time::timeout;

fn config(printer: &FakePrinter) -> ProtoConfig {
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

fn start(config: ProtoConfig) -> KobraLink {
    KobraLink::start(config, Arc::new(SystemClock)).expect("valid configuration")
}

async fn wait_link(link: &KobraLink, within: Duration, matches: impl Fn(LinkStatus, Option<LinkReason>) -> bool) {
    let mut state = link.link();
    let reached = timeout(within, state.wait_for(|l| matches(l.status, l.reason))).await.is_ok_and(|r| r.is_ok());
    assert!(reached, "link is {:?}", *link.link().borrow());
}

async fn online(link: &KobraLink) {
    wait_link(link, Duration::from_secs(10), |s, _| s == LinkStatus::Online).await;
}

async fn next_report(
    reports: &mut tokio::sync::broadcast::Receiver<kx_core::ports::Inbound>,
    wanted: impl Fn(&Report) -> bool,
) -> Report {
    let find = async {
        loop {
            let inbound = reports.recv().await.expect("reports keep coming");
            if wanted(&inbound.report) {
                return inbound.report;
            }
        }
    };
    timeout(Duration::from_secs(5), find).await.expect("the report arrives")
}

/// Scope items 1, 2 and 7: mutual TLS, one subscription per connect, and a
/// reconnect after a drop.
#[tokio::test]
async fn connects_with_mutual_tls_and_subscribes_after_every_connect() {
    let printer = FakePrinter::start().await;
    let link = start(config(&printer));
    online(&link).await;
    let subscribed = printer.wait_for("SUBSCRIBE", 1).await;
    assert_eq!(subscribed[0].topic, format!("anycubic/anycubicCloud/v1/printer/public/{MODE_ID}/{DEVICE_ID}/#"));

    printer.drop_connections();
    printer.wait_for("SUBSCRIBE", 2).await;
    online(&link).await;
}

/// Scope items 3 and 4: topic family and envelope per command.
#[tokio::test]
async fn commands_go_to_their_topic_with_the_envelope() {
    let printer = FakePrinter::start().await;
    let link = start(config(&printer));
    online(&link).await;
    let commands = [
        (
            Command::LightControl { on: true, brightness_percent: 80 },
            "slicer",
            json!({"type": 3, "status": 1, "brightness": 80}),
        ),
        (
            Command::SetTemperatureIdle { nozzle_target: None, bed_target: Some(60) },
            "web",
            json!({"type": 1, "target_nozzle_temp": 0, "target_hotbed_temp": 60}),
        ),
        (
            Command::SetSlotInfo {
                box_id: -1,
                slot_index: 2,
                material: "PLA".into(),
                color: ColorHex::from_rgb(1, 2, 3),
            },
            "web",
            json!({"multi_color_box": [{"id": -1, "slots": [{"index": 2, "type": "PLA", "color": [1, 2, 3]}]}]}),
        ),
    ];
    for (command, family, data) in commands {
        let name = command.name();
        let outcome = link.send(command).await.expect("published");
        assert!(matches!(outcome, CommandOutcome::Published(_)));
        let received = printer.wait_for(name, 1).await.remove(0);
        let kind = name.split('/').next().unwrap();
        assert_eq!(received.topic, format!("anycubic/anycubicCloud/v1/{family}/printer/{MODE_ID}/{DEVICE_ID}/{kind}"));
        assert_eq!(received.data(), &data);
        assert_eq!(received.msgid(), outcome.sent().request_id.0);
        assert!(received.payload["timestamp"].as_i64().unwrap() > 1_600_000_000_000);
    }
    let query = printer.wait_for("info/query", 1).await.remove(0);
    assert!(query.data().is_null() && query.payload.as_object().unwrap().contains_key("data"));
}

/// Scope item 5 end to end: no msgid means unconfirmed, a msgid confirms.
#[tokio::test]
async fn a_reply_confirms_only_with_the_msgid() {
    let printer = FakePrinter::start().await;
    printer.set_echo_msgid(true);
    printer.set_project(Some(kx_fake_printer::Project {
        state: "printing".into(),
        filename: "a.gcode".into(),
        task_id: "7".into(),
        progress: 1,
        layer: 1,
    }));
    let link = start(config(&printer));
    online(&link).await;
    let confirmed = link.send(Command::PrintPause { task_id: "7".into() }).await;
    assert!(matches!(confirmed, Ok(CommandOutcome::Confirmed(_))), "{confirmed:?}");
    printer.set_echo_msgid(false);
    let unconfirmed = link.send(Command::PrintResume { task_id: "7".into() }).await;
    assert!(matches!(unconfirmed, Ok(CommandOutcome::Unconfirmed(_))), "{unconfirmed:?}");
}

/// Scope item 19: a refused slot edit is one rejection, never a slot report,
/// and later reports still arrive.
#[tokio::test]
async fn a_refused_slot_edit_is_delivered_as_a_rejection() {
    let printer = FakePrinter::start().await;
    printer.set_reactive(false);
    let link = start(config(&printer));
    online(&link).await;
    let mut reports = link.reports();
    let refused = json!({"type": "multiColorBox", "action": "setInfo", "state": "failed", "code": 10501, "msg": "no", "data": []});
    printer.push("multiColorBox/report", refused.clone());
    let edit =
        Command::SetSlotInfo { box_id: -1, slot_index: 1, material: "PETG".into(), color: ColorHex::from_rgb(0, 0, 0) };
    let sent = link.send(edit).await.unwrap();
    printer.wait_for("multiColorBox/setInfo", 1).await;
    printer.push("multiColorBox/report", refused);
    let Report::Rejection(rejection) = next_report(&mut reports, |r| matches!(r, Report::Rejection(_))).await else {
        unreachable!()
    };
    assert_eq!(
        (rejection.request_id, rejection.slot_index, rejection.printer_code),
        (sent.sent().request_id.clone(), Some(1), Some(10501))
    );
    next_report(&mut reports, |r| matches!(r, Report::MultiColorBox(b) if b.boxes[0].slots.len() == 4)).await;
}

/// Scope items 6 and 28: 215 files over two pages, for two concurrent callers.
#[tokio::test]
async fn storage_listing_pages_for_every_concurrent_caller() {
    let printer = FakePrinter::start().await;
    let files = (0..215)
        .map(|n| StoredGcode { filename: format!("{n}.gcode"), size: n, timestamp_ms: 1_734_900_000_000 })
        .collect();
    printer.set_storage(files);
    let link = start(config(&printer));
    online(&link).await;
    let (a, b) = tokio::join!(link.list_storage(), link.list_storage());
    assert_eq!(a.unwrap().len(), 215);
    assert_eq!(b.unwrap().len(), 215);
    link.delete_from_storage("0.gcode".into()).await.unwrap();
    assert_eq!(printer.storage().len(), 214);
}

/// Scope item 9: refused credentials are fetched again once and then work.
#[tokio::test]
async fn refused_credentials_are_fetched_again() {
    let printer = FakePrinter::start().await;
    printer.rotate_password("another-password");
    let link = start(config(&printer));
    online(&link).await;
    assert_eq!(printer.connections(), 1);
}

/// Scope item 10: without configured credentials they come from `/ctrl`.
#[tokio::test]
async fn missing_credentials_are_derived_from_the_http_api() {
    let printer = FakePrinter::start().await;
    let link = start(ProtoConfig { credentials: None, device_id: None, ..config(&printer) });
    online(&link).await;
}

/// Decision D2: another certificate under an existing pin is refused.
#[tokio::test]
async fn a_changed_printer_certificate_is_refused() {
    let printer = FakePrinter::start().await;
    let pin = ServerCertPin::Fingerprint("ab".repeat(32));
    let link = start(ProtoConfig { server_cert_pin: pin, ..config(&printer) });
    wait_link(&link, Duration::from_secs(10), |s, r| s == LinkStatus::Offline && r == Some(LinkReason::TlsFailed))
        .await;
    assert_eq!(printer.connections(), 0);
}

/// Scope item 11: offline publishes fail at once instead of waiting.
#[tokio::test]
async fn publishing_offline_fails_at_once() {
    let printer = FakePrinter::start().await;
    let link = start(ProtoConfig { mqtt_port: 1, ..config(&printer) });
    wait_link(&link, Duration::from_secs(10), |s, r| s == LinkStatus::Offline && r == Some(LinkReason::Unreachable))
        .await;
    let started = Instant::now();
    assert_eq!(link.send(Command::StopCapture).await, Err(LinkError::Offline));
    assert_eq!(link.list_storage().await, Err(LinkError::Offline));
    assert!(started.elapsed() < Duration::from_millis(100));
}

/// Scope item 8: a printer that goes silent without closing the socket is
/// offline within 20 s, also when commands are being sent.
#[tokio::test]
async fn a_silent_printer_is_offline_within_20_seconds() {
    let printer = FakePrinter::start().await;
    let link = start(config(&printer));
    online(&link).await;
    printer.set_silent(true);
    let started = Instant::now();
    link.send(Command::LightControl { on: true, brightness_percent: 10 }).await.expect("the socket still accepts data");
    wait_link(&link, Duration::from_secs(20), |s, r| s == LinkStatus::Offline && r == Some(LinkReason::SessionDropped))
        .await;
    assert!(started.elapsed() > Duration::from_secs(10), "a short stall must not drop the link");
}

/// Scope item 27: multipart fields, declared length and streaming from disk.
#[tokio::test]
async fn uploads_stream_the_file_as_multipart() {
    let printer = FakePrinter::start().await;
    let link = start(config(&printer));
    online(&link).await;
    let mut reports = link.reports();
    next_report(&mut reports, |r| matches!(r, Report::Info(_))).await;
    let path = printer.dir.path().join("big.gcode");
    std::fs::write(&path, vec![b';'; 5_000_000]).unwrap();
    let request = UploadRequest { path, printer_filename: "peça-1a2b3c4d.gcode".into(), size_bytes: 5_000_000 };
    link.upload(request.clone()).await.expect("uploaded");
    let upload = printer.uploads().remove(0);
    assert_eq!((upload.filename.as_str(), upload.size), ("peça-1a2b3c4d.gcode", 5_000_000));
    assert_eq!(upload.declared_length.as_deref(), Some("5000000"));

    printer.set_upload_behavior(Duration::ZERO, 10007);
    assert!(matches!(link.upload(request).await, Err(UploadError::Rejected { printer_code: Some(10007), .. })));
}
