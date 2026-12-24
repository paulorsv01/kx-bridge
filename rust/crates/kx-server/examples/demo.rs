//! The bridge against a fake printer, to work on the UI and the MCP server.
//!
//! `cargo run -p kx-server --example demo [-- <ui.html>]`
//!
//! Slicing answers with a fixed G-code, unless `ORCA_BIN` names a real slicer.
//! A print advances by itself. The pages at `/demo/...` on the UI listener's
//! neighbour port script the rest; see the list it prints.

#[path = "../tests/support/mod.rs"]
mod support;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::routing::post;
use bytes::Bytes;
use kx_core::ports::Snapshot;
use support::{Bench, MCP_TOKEN, UI_TOKEN};

const UI: &str = "127.0.0.1:7125";
const MCP: &str = "127.0.0.1:7126";
const SCRIPT: &str = "127.0.0.1:7127";

#[tokio::main]
async fn main() {
    let ui = std::env::args().nth(1).map(|path| Bytes::from(std::fs::read(path).expect("the UI document")));
    let bench = Arc::new(Bench::at(UI, MCP, ui).await);
    println!("UI and API  http://{UI}  token {UI_TOKEN}");
    println!("MCP         http://{MCP}  token {MCP_TOKEN}");
    println!("Script      POST http://{SCRIPT}/demo/{{pause,fail,offline,camera}}");

    let printer = bench.clone();
    let script = Router::new()
        .route("/demo/pause", {
            let bench = bench.clone();
            post(async move || bench.printer.pause_with_reason(11402, "Filament runout"))
        })
        .route("/demo/fail", {
            let bench = bench.clone();
            post(async move || bench.printer.advance_print("failed", 40))
        })
        .route("/demo/offline", {
            let bench = bench.clone();
            post(async move || bench.printer.drop_connections())
        })
        .route("/demo/camera", {
            let bench = bench.clone();
            post(async move |jpeg: Bytes| {
                *bench.camera.frame.lock().unwrap() = Some(Snapshot { jpeg, age: Duration::ZERO });
            })
        });
    let listener = tokio::net::TcpListener::bind(SCRIPT).await.expect("the script port is free");
    tokio::spawn(axum::serve(listener, script).into_future());

    let mut progress = 0;
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if let Some(frame) = printer.camera.frame.lock().unwrap().clone() {
            _ = printer.camera.frames.send(frame.jpeg);
        }
        match printer.printer.project_state().as_deref() {
            Some("preheating") => {
                progress = 1;
                printer.printer.advance_print("printing", progress);
            }
            Some("printing") if progress < 99 => {
                progress += 1;
                printer.printer.advance_print("printing", progress);
            }
            Some("printing") => printer.printer.advance_print("finished", 100),
            _ => {}
        }
    }
}
