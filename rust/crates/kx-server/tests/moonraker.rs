//! OrcaSlicer's view of the bridge: the contract tests of
//! `api/moonraker-compat.md` §5.

mod support;

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use pretty_assertions::assert_eq;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use support::{Answer, Bench, UI_TOKEN, form, gcode};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

async fn upload(bench: &Bench, name: &str, content: Vec<u8>) -> Answer {
    let form = form(name, content).text("root", "gcodes").text("print", "true");
    bench.ui.send(bench.ui.request(Method::POST, "/server/files/upload").multipart(form)).await
}

#[tokio::test]
async fn the_connection_test_and_the_storage_check_pass() {
    let bench = Bench::new().await;
    let info = bench.ui.get("/server/info").await;
    assert_eq!(info.body["result"]["klippy_state"], "ready");
    let anonymous = bench.ui.anonymous(Method::GET, "/server/info").send().await.unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous.json::<Value>().await.unwrap()["error"]["code"], 401, "in the shape Orca reads");

    let directory = bench.ui.get("/server/files/directory?path=gcodes").await.body;
    assert!(directory["result"]["disk_usage"]["free"].as_u64().unwrap() > 0, "{directory}");
    let unknown = bench.ui.get("/machine/system_info").await;
    assert_eq!((unknown.status, &unknown.body["error"]["message"]), (StatusCode::NOT_FOUND, &json!("Not Found")));
}

#[tokio::test]
async fn upload_and_print_starts_once_and_starts_the_named_file() {
    let bench = Bench::new().await;
    let sent = upload(&bench, "first.gcode", gcode()).await;
    assert_eq!(sent.status, StatusCode::CREATED);
    let expected = json!({
        "item": { "path": "first.gcode", "root": "gcodes" },
        "action": "create_file",
        "print_started": false,
        "print_queued": false,
    });
    assert_eq!(sent.body, expected);
    let mut other = gcode();
    other.extend(b"; another file\n");
    upload(&bench, "second.gcode", other).await;
    assert_eq!(bench.printer.received("print/start"), [], "an upload never starts a print");

    let started = bench.ui.post("/printer/print/start", json!({ "filename": "first.gcode" })).await;
    assert_eq!((started.status, &started.body), (StatusCode::OK, &json!({ "result": "ok" })));
    let start = bench.printer.wait_for("print/start", 1).await;
    assert_eq!(start[0].data()["filename"], bench.printer.uploads()[0].filename.as_str());
    let jobs = bench.ui.get("/api/v2/jobs?origin=orca").await.body["jobs"].clone();
    let job = jobs.as_array().unwrap().iter().find(|job| job["name"] == "first").unwrap();
    assert_eq!(job["confirmation"]["confirmed_via"], "orca_click");

    let again = bench.ui.post("/printer/print/start", json!({ "filename": "second.gcode" })).await;
    assert_eq!((again.status, &again.body["error"]["code"]), (StatusCode::CONFLICT, &json!(409)));
    let package = upload(&bench, "third.gcode.3mf", gcode()).await;
    assert_eq!((package.status, &package.body["error"]["code"]), (StatusCode::UNSUPPORTED_MEDIA_TYPE, &json!(415)));
}

#[tokio::test]
async fn a_running_print_shows_its_time_and_obeys_the_device_tab() {
    let bench = Bench::new().await;
    upload(&bench, "cube.gcode", gcode()).await;
    bench.ui.post("/printer/print/start", json!({ "filename": "cube.gcode" })).await;
    bench.printer.wait_for("print/start", 1).await;
    bench.printer.advance_print("printing", 40);
    let id = bench.ui.get("/api/v2/jobs").await.body["jobs"][0]["id"].clone();
    bench.wait_job(&id, "printing").await;
    let objects = bench.ui.get("/printer/objects/query?print_stats&virtual_sdcard&box").await.body;
    let status = &objects["result"]["status"];
    assert!(status.get("box").is_none(), "unknown objects are left out");
    assert_eq!(status["print_stats"]["state"], "printing");
    assert_eq!(
        status["virtual_sdcard"],
        json!({ "progress": 0.4, "is_active": true, "file_path": status["print_stats"]["filename"] })
    );
    let remaining = &bench.ui.get("/api/v2/printer").await.body["progress"]["remaining_s"];
    let seconds = |field: &str| status["print_stats"][field].as_u64().unwrap();
    assert_eq!(json!(seconds("total_duration") - seconds("print_duration")), *remaining);

    let run = async |script: &str| bench.ui.post("/printer/gcode/script", json!({ "script": script })).await.status;
    // The fake never names the request it answers; the paused print is enough.
    assert_eq!(timeout(Duration::from_secs(3), run("PAUSE")).await.expect("answers at once"), StatusCode::OK);
    bench.printer.wait_for("print/pause", 1).await;
    bench.wait_job(&id, "paused").await;
    assert_eq!(run("G28").await, StatusCode::BAD_REQUEST);
    assert_eq!(run("CANCEL_PRINT").await, StatusCode::OK);
    bench.wait_job(&id, "cancelled").await;
    assert_eq!(run("PAUSE").await, StatusCode::CONFLICT, "nothing is printing");
    assert_eq!(run("SET_HEATER_TEMPERATURE HEATER=heater_bed TARGET=60").await, StatusCode::OK);
    assert_eq!(bench.printer.wait_for("tempature/set", 1).await[0].data()["target_hotbed_temp"], 60);
}

#[tokio::test]
async fn filament_sync_keeps_every_slot_in_its_lane() {
    let bench = Bench::new().await;
    bench.printer.patch_slot(1, json!({ "status": 0 }));
    for _ in 0..100 {
        if bench.ui.get("/api/v2/filament/slots").await.body["slots"][1]["status"] == "empty" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let lanes = bench.ui.get("/server/database/item?namespace=lane_data").await.body["result"]["value"].clone();
    let expected = json!({ "lane": "1", "material": null, "color": null, "bed_temp": null, "nozzle_temp": null,
        "name": null, "vendor_name": null });
    assert_eq!(lanes["lane1"], expected);
    let grey = &lanes["lane0"];
    assert_eq!((&grey["lane"], &grey["material"], &grey["color"]), (&json!("0"), &json!("PLA"), &json!("75787B")));
    assert_eq!((&grey["nozzle_temp"], &grey["bed_temp"]), (&json!(210), &json!(60)));
    let mmu = bench.ui.get("/printer/objects/query?mmu").await.body["result"]["status"]["mmu"].clone();
    assert_eq!((&mmu["num_gates"], &mmu["gate_status"]), (&json!(4), &json!([1, 0, 1, 1])));
    let other = bench.ui.get("/server/database/item?namespace=mainsail").await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_websocket_pushes_only_what_was_subscribed() {
    let bench = Bench::new().await;
    let mut request = format!("{}/websocket", bench.ui.base.replace("http", "ws")).into_client_request().unwrap();
    request.headers_mut().insert("x-api-key", UI_TOKEN.parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let mut call = async |message: Message| {
        socket.send(message).await.unwrap();
        timeout(Duration::from_secs(5), socket.next()).await.unwrap().unwrap().unwrap()
    };
    let json_of = |message: Message| serde_json::from_str::<Value>(message.to_text().unwrap()).unwrap();
    let rpc = |id: u32, method: &str, params: Value| {
        Message::text(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string())
    };
    assert_eq!(json_of(call(rpc(0, "server.connection.identify", json!({}))).await)["result"]["connection_id"], 1);
    assert_eq!(call(Message::Ping("orca".into())).await, Message::Pong("orca".into()));
    assert_eq!(json_of(call(rpc(2, "printer.print.start", json!({}))).await)["error"]["code"], -32601);
    // A few of the objects Orca subscribes to; the answer names only those
    // the bridge has.
    let objects = json!({ "objects": { "extruder": null, "display_status": null, "heater_bed": null } });
    let subscribed = json_of(call(rpc(1, "printer.objects.subscribe", objects)).await);
    let status = subscribed["result"]["status"].as_object().unwrap();
    assert_eq!(status.keys().collect::<Vec<_>>(), ["extruder", "heater_bed"]);

    // The light is not in the subscription, the bed is.
    bench.ui.post("/api/v2/printer/light", json!({ "on": true })).await;
    bench.printer.wait_for("light/control", 1).await;
    bench.ui.post("/api/v2/printer/temperatures", json!({ "bed_target": 60 })).await;
    let push = json_of(timeout(Duration::from_secs(5), socket.next()).await.unwrap().unwrap().unwrap());
    assert_eq!(push["method"], "notify_status_update");
    assert_eq!(push["params"][0], json!({ "heater_bed": { "target": 60.0 } }));
}

/// The Device tab loads one document and nothing else.
#[tokio::test]
async fn the_page_is_served_whole_without_a_token() {
    let bench = Bench::new().await;
    let page = bench.ui.anonymous(Method::GET, "/").send().await.unwrap();
    assert_eq!(page.headers()["content-type"], "text/html; charset=utf-8");
    assert_eq!(page.text().await.unwrap(), support::PAGE);
}

/// A restart would lose sight of a running print.
#[tokio::test]
async fn a_new_page_needs_no_restart() {
    let bench = Bench::new().await;
    let visit = async || bench.ui.anonymous(Method::GET, "/").send().await.unwrap();
    std::fs::write(bench.page(), "a new page").unwrap();
    assert_eq!(visit().await.text().await.unwrap(), "a new page");
    std::fs::remove_file(bench.page()).unwrap();
    assert_eq!(visit().await.status(), StatusCode::SERVICE_UNAVAILABLE);
}
