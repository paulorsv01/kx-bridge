//! The broker side of the fake printer.

use std::path::Path;
use std::sync::Arc;

use futures::{SinkExt as _, StreamExt as _};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use rumqttc::mqttbytes::QoS;
use rumqttc::mqttbytes::v4::{Codec, ConnAck, ConnectReturnCode, Packet, Publish, SubAck, SubscribeReasonCode};
use rustls::RootCertStore;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::WebPkiClientVerifier;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_util::codec::Framed;

use crate::{CAMERA_TOKEN, DEVICE_ID, MODE_ID, Project, Received, Shared, State, UPLOAD_TOKEN, USERNAME};

const PAGE_SIZE: usize = 200;

/// A self-signed server certificate that requires a client certificate from
/// a throwaway CA, whose client certificate is written to the given paths.
pub fn server_tls(client_cert: &Path, client_key: &Path) -> Arc<rustls::ServerConfig> {
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = CertifiedIssuer::self_signed(ca_params, KeyPair::generate().expect("key")).expect("CA");

    let key = KeyPair::generate().expect("key");
    let client =
        CertificateParams::new(vec!["AnycubicSlicer".into()]).expect("params").signed_by(&key, &ca).expect("sign");
    std::fs::write(client_cert, client.pem()).expect("write certificate");
    std::fs::write(client_key, key.serialize_pem()).expect("write key");

    let mut roots = RootCertStore::empty();
    roots.add(ca.der().clone()).expect("CA root");
    let server = rcgen::generate_simple_self_signed(vec!["AnyCubic".into()]).expect("server certificate");
    let server_key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(server.signing_key.serialize_der()));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .expect("client verifier");
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![server.cert.der().clone()], server_key)
        .expect("server TLS");
    Arc::new(config)
}

pub async fn serve(listener: TcpListener, tls: Arc<rustls::ServerConfig>, shared: Arc<Shared>) {
    let acceptor = TlsAcceptor::from(tls);
    while let Ok((tcp, _)) = listener.accept().await {
        let (acceptor, shared) = (acceptor.clone(), shared.clone());
        tokio::spawn(async move { connection(tcp, acceptor, shared).await });
    }
}

/// Ends on any protocol or socket error; the client then sees a closed socket.
async fn connection(tcp: TcpStream, acceptor: TlsAcceptor, shared: Arc<Shared>) -> Option<()> {
    let tls = acceptor.accept(tcp).await.ok()?;
    let mut framed = Framed::new(tls, Codec { max_incoming_size: 1 << 20, max_outgoing_size: 1 << 24 });
    let mut kick = shared.kick.subscribe();
    kick.mark_unchanged();
    let mut pushes = shared.pushes.subscribe();

    let Packet::Connect(connect) = framed.next().await?.ok()? else { return None };
    let password = shared.state().password.clone();
    if !connect.login.is_some_and(|l| l.validate(USERNAME, &password)) {
        framed.send(Packet::ConnAck(ConnAck::new(ConnectReturnCode::NotAuthorized, false))).await.ok()?;
        return None;
    }
    framed.send(Packet::ConnAck(ConnAck::new(ConnectReturnCode::Success, false))).await.ok()?;
    shared.state().connections += 1;
    loop {
        tokio::select! {
            packet = framed.next() => {
                let packet = packet?.ok()?;
                if shared.state().silent {
                    continue;
                }
                match packet {
                    Packet::PingReq => framed.send(Packet::PingResp).await.ok()?,
                    Packet::Subscribe(subscribe) => {
                        record(&shared, Received {
                            topic: subscribe.filters[0].path.clone(),
                            command: "SUBSCRIBE".into(),
                            payload: Value::Null,
                        });
                        let code = SubscribeReasonCode::Success(QoS::AtMostOnce);
                        framed.send(Packet::SubAck(SubAck::new(subscribe.pkid, vec![code]))).await.ok()?;
                    }
                    Packet::Publish(publish) => {
                        for (suffix, payload) in handle(&shared, &publish) {
                            framed.send(report(&suffix, &payload)).await.ok()?;
                        }
                    }
                    _ => {}
                }
            }
            push = pushes.recv() => {
                let (suffix, payload) = push.ok()?;
                if !shared.state().silent {
                    framed.send(report(&suffix, &payload)).await.ok()?;
                }
            }
            _ = kick.changed() => return None,
        }
    }
}

fn report(suffix: &str, payload: &Value) -> Packet {
    let topic = format!("anycubic/anycubicCloud/v1/printer/public/{MODE_ID}/{DEVICE_ID}/{suffix}");
    Packet::Publish(Publish::new(topic, QoS::AtMostOnce, payload.to_string()))
}

fn record(shared: &Shared, received: Received) {
    shared.state().received.push(received);
    shared.activity.send_modify(|n| *n += 1);
}

fn handle(shared: &Shared, publish: &Publish) -> Vec<(String, Value)> {
    let payload: Value = serde_json::from_slice(&publish.payload).expect("the bridge publishes JSON");
    let command = format!("{}/{}", payload["type"].as_str().unwrap(), payload["action"].as_str().unwrap());
    record(shared, Received { topic: publish.topic.clone(), command: command.clone(), payload: payload.clone() });
    let mut state = shared.state();
    let is_poll = matches!(command.as_str(), "info/query" | "print/query" | "multiColorBox/getInfo");
    if !is_poll && !state.reactive {
        return Vec::new();
    }
    let mut replies = react(&mut state, &command, &payload["data"], shared.http_port);
    if state.echo_msgid {
        for (_, reply) in &mut replies {
            reply["msgid"] = payload["msgid"].clone();
        }
    }
    replies
}

/// The printer's behaviour. Unknown commands get no answer.
fn react(state: &mut State, command: &str, data: &Value, http_port: u16) -> Vec<(String, Value)> {
    let one = |suffix: &str, payload: Value| vec![(suffix.to_owned(), payload)];
    match command {
        "info/query" => one("info/report", info_report(state, http_port)),
        "multiColorBox/getInfo" => one("multiColorBox/report", box_report(state)),
        "print/query" => state.project.as_ref().map_or_else(Vec::new, |p| one("print/report", print_report(p, None))),
        "light/control" => one(
            "light/report",
            json!({"type": "light", "action": "control", "code": 200,
            "data": {"type": 3, "status": data["status"], "brightness": data["brightness"]}}),
        ),
        "tempature/set" => {
            if data["type"] != 1 {
                state.nozzle_target = data["target_nozzle_temp"].as_i64().unwrap_or(0);
            }
            if data["type"] != 0 {
                state.bed_target = data["target_hotbed_temp"].as_i64().unwrap_or(0);
            }
            one(
                "tempature/report",
                json!({"type": "tempature", "action": "auto", "code": 200, "data": temperatures(state)}),
            )
        }
        "multiColorBox/setInfo" => {
            let slot = &data["multi_color_box"][0]["slots"][0];
            let index = slot["index"].as_u64().expect("a slot index") as usize;
            state.slots[index]["type"] = slot["type"].clone();
            state.slots[index]["color"] = slot["color"].clone();
            one("multiColorBox/report", box_report(state))
        }
        "file/listLocal" => {
            let page = data["page_num"].as_u64().unwrap_or(1).max(1) as usize;
            let records: Vec<Value> = state
                .storage
                .iter()
                .skip((page - 1) * PAGE_SIZE)
                .take(PAGE_SIZE)
                .map(|f| json!({"filename": f.filename, "is_dir": false, "size": f.size, "timestamp": f.timestamp_ms}))
                .collect();
            file_answer("listLocal", json!({"records": records}))
        }
        "file/deleteBatch" => {
            let name = data["files"][0]["filename"].as_str().unwrap_or_default().to_owned();
            state.storage.retain(|f| f.filename != name);
            file_answer("deleteBatch", Value::Null)
        }
        "print/start" => {
            let filename = data["filename"].as_str().unwrap_or_default().to_owned();
            state.next_task += 1;
            let project = Project {
                state: "preheating".into(),
                filename,
                task_id: state.next_task.to_string(),
                progress: 0,
                layer: 0,
            };
            let report = print_report(&project, None);
            state.project = Some(project);
            one("print/report", report)
        }
        "print/pause" | "print/resume" | "print/stop" => {
            let Some(project) = &mut state.project else { return Vec::new() };
            project.state = match command {
                "print/pause" => "paused",
                "print/resume" => "printing",
                _ => "stoped",
            }
            .into();
            one("print/report", print_report(project, None))
        }
        _ => Vec::new(),
    }
}

/// The empty ACK, then the real answer (protocol.md §8.6).
fn file_answer(action: &str, data: Value) -> Vec<(String, Value)> {
    let answer = |code: i64, data: Value| {
        (
            "file/report".to_owned(),
            json!({"type": "file", "action": action, "code": code, "state": "", "msg": "", "data": data}),
        )
    };
    vec![answer(0, Value::Null), answer(200, data)]
}

fn info_report(state: &State, http_port: u16) -> Value {
    let project = state.project.as_ref().map(|p| json!({
        "state": p.state, "filename": p.filename, "progress": p.progress, "print_time": 1, "remain_time": 100 - p.progress,
        "curr_layer": p.layer, "total_layers": 100}));
    let busy = state.project.as_ref().is_some_and(|p| !matches!(p.state.as_str(), "finished" | "stoped" | "failed"));
    json!({"type": "info", "action": "report", "code": 200, "data": {
    "printerName": "Fake Kobra X", "version": "1.2.0.6", "state": if busy { "busy" } else { "free" },
    "project": project, "temp": temperatures(state), "fan_speed_pct": 0, "print_speed_mode": 2,
    "urls": {
        "fileUploadurl": format!("http://127.0.0.1:{http_port}/gcode_upload?s={UPLOAD_TOKEN}"),
        "rtspUrl": format!("http://127.0.0.1:{http_port}/live/{CAMERA_TOKEN}"),
    }}})
}

fn temperatures(state: &State) -> Value {
    json!({"curr_nozzle_temp": 25, "target_nozzle_temp": state.nozzle_target,
        "curr_hotbed_temp": 24, "target_hotbed_temp": state.bed_target})
}

fn box_report(state: &State) -> Value {
    json!({"type": "multiColorBox", "action": "getInfo", "code": 200, "state": "success", "data": {"multi_color_box": [
        {"id": -1, "loaded_slot": -1, "auto_feed": 0, "feed_status": {"current_status": -1, "slot_index": -1, "type": -1}, "slots": state.slots}]}})
}

pub fn print_report(project: &Project, reason: Option<(i64, &str)>) -> Value {
    let (code, message) = reason.unwrap_or((200, ""));
    json!({"type": "print", "action": "report", "code": code, "msg": message, "state": project.state, "data": {
        "taskid": project.task_id, "filename": project.filename, "progress": project.progress, "print_time": 1,
        "remain_time": 100 - project.progress, "curr_layer": project.layer, "total_layers": 100}})
}
