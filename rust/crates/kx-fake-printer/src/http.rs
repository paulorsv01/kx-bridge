//! Port 18910 of the fake printer: `/info`, `/ctrl` and `/gcode_upload`.

use std::collections::HashMap;
use std::sync::Arc;

use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockModeEncrypt, KeyIvInit};
use axum::extract::{DefaultBodyLimit, Multipart, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use md5::{Digest, Md5};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::{DEVICE_ID, MODE_ID, ReceivedUpload, Shared, StoredGcode, UPLOAD_TOKEN, USERNAME};

const TOKEN: &str = "0123456789abcdefFEDCBA9876543210";
const IV: &str = "iv0123456789abcd";

pub async fn serve(listener: TcpListener, shared: Arc<Shared>) {
    let app = Router::new()
        .route("/info", get(|| async { Json(json!({"token": TOKEN})) }))
        .route("/ctrl", post(ctrl))
        .route("/gcode_upload", post(gcode_upload))
        .layer(DefaultBodyLimit::disable())
        .with_state(shared);
    axum::serve(listener, app).await.expect("serve");
}

async fn ctrl(
    State(shared): State<Arc<Shared>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    let first = hex::encode(Md5::digest(&TOKEN[..16]));
    let expected = hex::encode(Md5::digest(format!("{first}{}{}", query["ts"], query["nonce"])));
    if query["sign"] != expected {
        return Err(StatusCode::FORBIDDEN);
    }
    let plaintext =
        json!({"username": USERNAME, "password": shared.state().password, "deviceId": DEVICE_ID, "modeId": MODE_ID});
    let plaintext = plaintext.to_string();
    let mut buffer = vec![0; plaintext.len() + 16];
    buffer[..plaintext.len()].copy_from_slice(plaintext.as_bytes());
    let encrypted = cbc::Encryptor::<aes::Aes128>::new_from_slices(&TOKEN.as_bytes()[16..], IV.as_bytes())
        .expect("key and IV sizes")
        .encrypt_padded::<Pkcs7>(&mut buffer, plaintext.len())
        .expect("room for the padding");
    let info = base64::engine::general_purpose::STANDARD.encode(encrypted);
    Ok(Json(json!({"data": {"info": info, "token": IV}})))
}

async fn gcode_upload(
    State(shared): State<Arc<Shared>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    mut form: Multipart,
) -> Result<Json<Value>, StatusCode> {
    if query.get("s").map(String::as_str) != Some(UPLOAD_TOKEN) {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut filename = String::new();
    let mut size = 0;
    while let Some(mut field) = form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)? {
        if field.name() == Some("filename") {
            filename = field.text().await.map_err(|_| StatusCode::BAD_REQUEST)?;
        } else {
            while let Some(chunk) = field.chunk().await.map_err(|_| StatusCode::BAD_REQUEST)? {
                size += chunk.len();
            }
        }
    }
    let (delay, code) = {
        let state = shared.state();
        (state.upload_delay, state.upload_code)
    };
    tokio::time::sleep(delay).await;
    let declared_length = headers.get("x-file-length").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let mut state = shared.state();
    state.uploads.push(ReceivedUpload { filename: filename.clone(), size, declared_length });
    if code == 200 {
        state.storage.retain(|f| f.filename != filename);
        state.storage.push(StoredGcode { filename, size: size as u64, timestamp_ms: 1_734_900_000_000 });
        return Ok(Json(json!({"code": 200})));
    }
    Ok(Json(json!({"code": code, "msg": "refused by the fake printer"})))
}
