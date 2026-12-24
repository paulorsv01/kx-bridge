//! The v2 API over HTTP, on both listeners.

mod support;

use std::time::Duration;

use bytes::Bytes;
use futures::StreamExt;
use kx_core::ports::Snapshot;
use kx_fake_printer::{CAMERA_TOKEN, PASSWORD, UPLOAD_TOKEN, USERNAME};
use pretty_assertions::assert_eq;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use support::{Bench, MCP_TOKEN, UI_TOKEN, confirmation, form, gcode, operations, stl, wedge};
use tokio::time::timeout;

/// A path with valid ids that name nothing.
fn example(template: &str) -> String {
    template
        .replace("{file_id}", &"0".repeat(64))
        .replace("{job_id}", "job_0000000000")
        .replace("{slot_index}", "9")
        .replace("{printer_filename}", "nothing.gcode")
        .replace("{profile_id}", "nothing")
}

#[tokio::test]
async fn each_listener_serves_its_operations_to_its_token_alone() {
    let bench = Bench::new().await;
    for (method, template, operation) in operations() {
        let path = example(template);
        let is_mcp = operation["x-surface"].as_array().unwrap().contains(&json!("mcp"));
        let is_public = operation["security"].as_array().is_some_and(Vec::is_empty);
        for (listener, token, other, served) in
            [(&bench.ui, UI_TOKEN, MCP_TOKEN, true), (&bench.mcp, MCP_TOKEN, UI_TOKEN, is_mcp)]
        {
            let what = format!("{method} {path} on {}", if token == UI_TOKEN { "ui" } else { "mcp" });
            let ask = async |header: Option<(&str, &str)>| {
                let mut request = listener.anonymous(method.clone(), &path);
                if let Some((name, value)) = header {
                    request = request.header(name, value);
                }
                request.send().await.unwrap().status().as_u16()
            };
            let expected = match (served, is_public) {
                (false, _) => (404, 404),
                (true, true) => (200, 200),
                (true, false) => (401, 403),
            };
            assert_eq!(ask(None).await, expected.0, "{what} without a token");
            assert_eq!(ask(Some(("x-api-key", "wrong"))).await, expected.0, "{what} with an unknown token");
            assert_eq!(ask(Some(("x-api-key", other))).await, expected.1, "{what} with the other token");
            let answered = ask(Some(("x-api-key", token))).await;
            assert!(served != (answered == 404) || path != template, "{what} answered {answered}");
            assert!(![401, 403, 405].contains(&answered), "{what} answered {answered}");
        }
    }
    let orca = bench.mcp.request(Method::GET, "/server/info").send().await.unwrap();
    assert_eq!(orca.status(), StatusCode::NOT_FOUND, "no Moonraker behind the tunnel");
}

#[tokio::test]
async fn reads_match_the_contract_and_leak_no_credential() {
    let bench = Bench::new().await;
    bench.gcode_job(&bench.ui).await;
    for path in [
        "/api/v2/health",
        "/api/v2/system",
        "/api/v2/system/update",
        "/api/v2/preferences",
        "/api/v2/printer",
        "/api/v2/printer/storage",
        "/api/v2/camera",
        "/api/v2/filament/slots",
        "/api/v2/filament/profiles?material=PLA&source=system",
        "/api/v2/files?kind=gcode&q=CUBE&limit=1",
        "/api/v2/presets",
        "/api/v2/presets/settings",
        "/api/v2/jobs?state=active&origin=ui",
        "/api/v2/events?start=oldest&type=print.job&type=printer.error&origin=mcp&include_cleared=false",
    ] {
        let answer = bench.ui.get(path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.body);
        let text = answer.body.to_string();
        for secret in [USERNAME, PASSWORD, CAMERA_TOKEN, UPLOAD_TOKEN, kx_fake_printer::DEVICE_ID] {
            assert!(!text.contains(secret), "{path} leaks {secret}");
        }
    }
}

#[tokio::test]
async fn files_are_uploaded_listed_and_downloaded() {
    let bench = Bench::new().await;
    let upload = async |name: &str, content: Vec<u8>| {
        bench.ui.send(bench.ui.request(Method::POST, "/api/v2/files").multipart(form(name, content))).await
    };
    let first = upload("Peça nº 1.gcode", gcode()).await;
    assert_eq!(first.status, StatusCode::CREATED);
    let path = format!("/api/v2/files/{}", first.body["id"].as_str().unwrap());
    assert_eq!(first.headers["location"], path.as_str());
    assert_eq!(upload("Peça nº 1.gcode", gcode()).await.status, StatusCode::OK, "stored already");

    let content = bench.ui.get(&format!("{path}/content")).await;
    assert_eq!(content.headers["content-disposition"], "attachment; filename*=UTF-8''Pe%C3%A7a%20n%C2%BA%201.gcode");
    assert_eq!(content.headers["content-length"], first.body["size_bytes"].to_string().as_str());
    assert!(content.body.as_str().unwrap().contains("G1 X1"));

    assert_eq!(upload("cube.gcode.3mf", gcode()).await.body["code"], "unsupported_file_type");
    let renamed = form("blob", stl()).text("filename", "cube.stl");
    let model = bench.ui.send(bench.ui.request(Method::POST, "/api/v2/files").multipart(renamed)).await;
    assert_eq!(model.body["filename"], "cube.stl");
    let empty = reqwest::multipart::Form::new().text("filename", "cube.stl");
    let missing = bench.ui.send(bench.ui.request(Method::POST, "/api/v2/files").multipart(empty)).await;
    assert_eq!(missing.body["errors"][0]["pointer"], "/file");

    assert_eq!(bench.ui.send(bench.ui.request(Method::DELETE, &path)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(bench.ui.get(&path).await.status, StatusCode::NOT_FOUND);
}

/// Catches the web interface losing a plate it laid out, or one that does not
/// fit in a request.
#[tokio::test]
async fn a_plate_laid_out_in_the_browser_is_sliced_and_opens_again() {
    let bench = Bench::new().await;
    let model = bench.ui.upload("wedge.stl", wedge()).await["id"].clone();
    let geometry = bench.ui.get(&format!("/api/v2/files/{}/geometry", model.as_str().unwrap())).await;
    assert_eq!(
        (geometry.status, &geometry.headers["content-type"]),
        (StatusCode::OK, &"application/octet-stream".parse().unwrap())
    );

    let painted: Vec<_> = (0..200_000).map(|_| json!([0, 1, 1])).collect();
    let request = json!({
        "file_id": model,
        "name": "two wedges",
        "materials": [{ "paint_index": 0, "material": "PLA" }, { "paint_index": 1, "material": "PLA" }],
        "process_settings": { "wall_loops": "4" },
        "scene": { "objects": [
            { "name": "a", "matrix": [1, 0, 0, 0, 1, 0, 0, 0, 1, -20, 0, 0],
              "parts": [{ "file_id": model, "painting": { "supports": painted } }] },
            { "name": "b", "matrix": [1, 0, 0, 0, 1, 0, 0, 0, 1, 20, 0, 0], "paint_index": 1,
              "parts": [{ "file_id": model }] },
        ] },
    });
    let created = bench.ui.post("/api/v2/jobs", request).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let job = bench.wait_job(&created.body["id"], "ready").await;
    let again = bench.ui.get(&format!("/api/v2/jobs/{}/request", job["id"].as_str().unwrap())).await;
    assert_eq!(again.body["process_settings"], json!({ "wall_loops": "4" }));
    assert_eq!(again.body["scene"]["objects"][1]["matrix"][9], json!(20.0));

    let gcode = format!("/api/v2/files/{}/toolpath", job["slice"]["gcode_file_id"].as_str().unwrap());
    assert_eq!(bench.ui.get(&gcode).await.status, StatusCode::OK);
}

#[tokio::test]
async fn bad_requests_are_problems_and_reach_no_printer() {
    let bench = Bench::new().await;
    let code = async |path: &str, body: &str| {
        let request = bench.ui.request(Method::POST, path).body(body.to_owned());
        bench.ui.send(request).await.body["code"].as_str().unwrap().to_owned()
    };
    assert_eq!(code("/api/v2/printer/light", "{").await, "validation_failed");
    assert_eq!(code("/api/v2/printer/light", "").await, "validation_failed");
    assert_eq!(code("/api/v2/printer/light", r#"{"on":true,"brightness_percent":101}"#).await, "validation_failed");
    assert_eq!(code("/api/v2/printer/light", r#"{"on":true,"colour":"red"}"#).await, "validation_failed");
    assert_eq!(code("/api/v2/printer/fan", r#"{"percent":101}"#).await, "validation_failed");
    assert_eq!(code("/api/v2/printer/temperatures", r#"{"bed_target":121}"#).await, "validation_failed");
    assert_eq!(code("/api/v2/jobs/nonsense/pause", "").await, "not_found");
    for query in ["limit=many", "type=print", "colour=red"] {
        assert_eq!(bench.ui.get(&format!("/api/v2/events?{query}")).await.body["code"], "validation_failed", "{query}");
    }
    assert_eq!(bench.ui.get("/api/v2/events?after=garbage").await.body["code"], "invalid_cursor");
    for command in ["light/control", "fan/setSpeed", "tempature/set"] {
        assert_eq!(bench.printer.received(command), [], "{command}");
    }
}

/// The path the whole project exists for.
#[tokio::test]
async fn a_model_sent_through_mcp_is_sliced_confirmed_printed_and_reported() {
    let bench = Bench::new().await;
    let now = bench.mcp.get("/api/v2/events").await.body["cursor"].as_str().unwrap().to_owned();
    let model = bench.mcp.upload("stand.stl", stl()).await;
    let request = json!({ "file_id": model["id"], "materials": [{ "material": "PLA", "color": "#75787B" }] });
    let created = bench.mcp.post("/api/v2/jobs", request).await;
    assert_eq!((created.status, &created.body["status"]), (StatusCode::CREATED, &json!("slicing")));
    let id = &created.body["id"];
    let job = bench.wait_job(id, "ready").await;
    assert_eq!(job["slice"]["estimated_duration_s"], 13_426);
    let path = format!("/api/v2/jobs/{}", id.as_str().unwrap());

    let print = format!("{path}/print");
    let slice = &job["slice"]["slice_id"];
    let unconfirmed = bench.mcp.post(&print, json!({ "slice_id": slice, "nonsense": 1 })).await;
    assert_eq!(unconfirmed.body["code"], "confirmation_required");
    let as_ui = json!({ "slice_id": slice, "confirmation": confirmation("ui_dialog") });
    assert_eq!(bench.mcp.post(&print, as_ui).await.body["code"], "validation_failed");
    assert_eq!(bench.printer.uploads(), [], "nothing reached the printer yet");

    let confirmed = json!({ "slice_id": slice, "confirmation": confirmation("mcp_elicitation") });
    assert_eq!(bench.mcp.post(&print, confirmed).await.status, StatusCode::ACCEPTED);
    let start = bench.printer.wait_for("print/start", 1).await;
    assert_eq!(start[0].data()["filename"], bench.printer.uploads()[0].filename.as_str());
    bench.wait_job(id, "preparing").await;
    bench.printer.advance_print("printing", 40);
    bench.wait_job(id, "printing").await;
    bench.printer.advance_print("finished", 100);
    bench.wait_job(id, "completed").await;
    assert_eq!(bench.printer.received("print/start").len(), 1);

    // As the Worker polls: from its cursor, its own prints only.
    let page = bench.mcp.get(&format!("/api/v2/events?after={now}&origin=mcp&type=print.job")).await.body;
    let steps: Vec<_> = page["events"].as_array().unwrap().iter().map(|e| e["data"]["status"].clone()).collect();
    let printing = ["starting", "preparing", "printing", "completed"].map(Value::from);
    assert!(steps.ends_with(&printing), "{steps:?}");
    let next = format!("/api/v2/events?after={}", page["cursor"].as_str().unwrap());
    assert_eq!(bench.mcp.get(&next).await.body["events"], json!([]));
    let etag = |answer: &support::Answer| answer.headers["etag"].clone();
    assert_eq!(etag(&bench.mcp.get(&path).await), etag(&bench.mcp.get(&path).await));
}

#[tokio::test]
async fn images_open_with_a_camera_token_and_nothing_else_does() {
    let bench = Bench::new().await;
    let minted = bench.ui.send(bench.ui.request(Method::POST, "/api/v2/camera/stream-token")).await;
    assert_eq!(minted.status, StatusCode::CREATED);
    let token = minted.body["token"].as_str().unwrap();
    let open = async |path: &str| {
        let url = format!("{path}?token={token}");
        bench.ui.anonymous(Method::GET, &url).send().await.unwrap()
    };
    let dark = open("/api/v2/camera/snapshot").await;
    assert_eq!(dark.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(dark.json::<Value>().await.unwrap()["camera"]["capture"], "unknown");
    assert_eq!(open("/api/v2/stream").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(open("/api/v2/printer").await.status(), StatusCode::UNAUTHORIZED);
    let tunnel = bench.mcp.anonymous(Method::GET, &format!("/api/v2/camera/snapshot?token={token}"));
    assert_eq!(tunnel.send().await.unwrap().status(), StatusCode::UNAUTHORIZED);

    let frame = Snapshot { jpeg: Bytes::from_static(b"\xff\xd8jpeg"), age: Duration::from_millis(70) };
    *bench.camera.frame.lock().unwrap() = Some(frame.clone());
    let snapshot = open("/api/v2/camera/snapshot").await;
    assert_eq!(snapshot.headers()["x-frame-age-ms"], "70");
    assert_eq!(snapshot.headers()["cache-control"], "no-store");
    assert_eq!(snapshot.bytes().await.unwrap(), frame.jpeg);

    let stream = open("/api/v2/camera/stream").await;
    assert_eq!(stream.headers()["content-type"], "multipart/x-mixed-replace;boundary=kobraxframe");
    bench.camera.frames.send(frame.jpeg).unwrap();
    let expected = b"--kobraxframe\r\nContent-Type: image/jpeg\r\nContent-Length: 6\r\n\r\n\xff\xd8jpeg\r\n";
    let mut body = stream.bytes_stream();
    let mut got = Vec::new();
    while got.len() < expected.len() {
        got.extend(timeout(Duration::from_secs(5), body.next()).await.unwrap().unwrap().unwrap());
    }
    assert_eq!(got, expected);
}

/// `(event, id, data)` of the next message.
async fn next_message(
    body: &mut (impl StreamExt<Item = reqwest::Result<Bytes>> + Unpin),
    buffer: &mut String,
) -> (String, Option<String>, Value) {
    let end = loop {
        match buffer.find("\n\n") {
            Some(end) => break end,
            None => {
                let chunk = timeout(Duration::from_secs(5), body.next()).await.expect("a message").unwrap().unwrap();
                buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    };
    let message: String = buffer.drain(..end + 2).collect();
    let field = |name: &str| message.lines().find_map(|l| l.strip_prefix(name)).map(|v| v.trim().to_owned());
    let data = serde_json::from_str(&field("data:").unwrap()).unwrap();
    (field("event:").unwrap(), field("id:"), data)
}

#[tokio::test]
async fn the_live_feed_starts_with_the_state_and_resumes_after_its_last_entry() {
    let bench = Bench::new().await;
    let request = json!({ "scope": "stream" });
    let token = bench.ui.post("/api/v2/camera/stream-token", request).await.body["token"].as_str().unwrap().to_owned();
    let open = async |last: Option<&str>| {
        let request = bench.ui.anonymous(Method::GET, &format!("/api/v2/stream?token={token}"));
        last.into_iter().fold(request, |r, id| r.header("last-event-id", id)).send().await.unwrap()
    };
    let response = open(None).await;
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let (mut body, mut buffer) = (response.bytes_stream(), String::new());
    let (name, id, state) = next_message(&mut body, &mut buffer).await;
    assert_eq!((name.as_str(), id), ("state", None));
    assert_eq!(support::contract::openapi_errors("/components/schemas/PrinterState", &state), [""; 0]);

    let job = bench.gcode_job(&bench.ui).await;
    let print = format!("/api/v2/jobs/{}/print", job["id"].as_str().unwrap());
    bench.ui.post(&print, json!({ "confirmation": confirmation("ui_dialog") })).await;
    let (mut seen, mut last_ids) = (Vec::new(), Vec::new());
    while !seen.contains(&"preparing".to_owned()) {
        let (name, id, data) = next_message(&mut body, &mut buffer).await;
        match name.as_str() {
            "log" => {
                assert_eq!(support::contract::schema_file_errors("event.json", &data), [""; 0]);
                seen.push(data["data"]["status"].as_str().unwrap().to_owned());
                last_ids.push(id.expect("log entries carry their cursor"));
            }
            "job" => assert_eq!(support::contract::openapi_errors("/components/schemas/Job", &data), [""; 0]),
            other => assert_eq!(other, "state"),
        }
    }
    drop(body);

    // Reconnecting after the first entry replays exactly the rest.
    let (mut body, mut buffer) = (open(Some(&last_ids[0])).await.bytes_stream(), String::new());
    let mut replayed = Vec::new();
    while replayed.len() < last_ids.len() - 1 {
        let (name, id, _) = next_message(&mut body, &mut buffer).await;
        if name == "log" {
            replayed.push(id.unwrap());
        }
    }
    assert_eq!(replayed, last_ids[1..]);
    assert_eq!(open(Some("garbage")).await.status(), StatusCode::BAD_REQUEST);
}
