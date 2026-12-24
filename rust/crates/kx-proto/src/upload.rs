//! G-code upload to printer storage over HTTP 18910 (protocol.md §8.5, scope
//! item 27). The body is streamed from disk: files reach tens of megabytes.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures::{StreamExt as _, TryStreamExt as _};
use kx_core::ports::{UploadError, UploadRequest};
use reqwest::multipart::{Form, Part};
use serde_json::Value;
use tokio::sync::Notify;
use tokio_util::io::ReaderStream;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest silence tolerated: while sending, the time between two chunks the
/// socket accepts; afterwards, the printer's processing time before it
/// answers. A total limit would fail large files on slow Wi-Fi.
const STALL_TIMEOUT: Duration = Duration::from_secs(180);
const CHUNK_SIZE: usize = 64 * 1024;

/// The session token of `info/report data.urls.fileUploadurl`.
pub fn session_token(upload_url: &str) -> Option<&str> {
    upload_url.split_once("?s=").map(|(_, token)| token).filter(|t| !t.is_empty())
}

/// Sends the file as Anycubic Slicer Next does (fields `filename`, `gcode`).
pub async fn upload(host: &str, http_port: u16, token: &str, request: &UploadRequest) -> Result<(), UploadError> {
    let name = &request.printer_filename;
    if name.is_empty() || name.chars().any(|c| c == '"' || c.is_control()) {
        return Err(UploadError::Io(format!("file name {name:?} cannot be sent in a multipart header")));
    }
    let io = |e: std::io::Error| UploadError::Io(e.to_string());
    let file = tokio::fs::File::open(&request.path).await.map_err(io)?;
    let size = file.metadata().await.map_err(io)?.len();

    let progress = Arc::new(Notify::new());
    let sent = progress.clone();
    let body = ReaderStream::with_capacity(file, CHUNK_SIZE).inspect_ok(move |_: &Bytes| sent.notify_one()).boxed();
    let gcode = Part::stream_with_length(reqwest::Body::wrap_stream(body), size)
        .file_name(name.clone())
        .mime_str("application/octet-stream")
        .expect("a valid MIME type");
    // The firmware expects the raw name, not RFC 5987 encoding.
    let form = Form::new().percent_encode_noop().text("filename", name.clone()).part("gcode", gcode);

    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        // The firmware does not find `content-type` and `content-length` in lowercase.
        .http1_title_case_headers()
        .no_proxy()
        .build()
        .map_err(|e| UploadError::Io(e.to_string()))?;
    let send = async {
        let response = client
            .post(format!("http://{host}:{http_port}/gcode_upload?s={token}"))
            .header("User-Agent", "AnycubicSlicerNext/1.3.9.4")
            .header("Accept", "*/*")
            .header("X-BBL-Client-Name", "AnycubicSlicerNext")
            .header("X-BBL-Client-Type", "slicer")
            .header("X-BBL-Client-Version", "01.03.09.04")
            .header("X-BBL-Device-ID", uuid::Uuid::new_v4().to_string())
            .header("X-BBL-Language", "en-US")
            .header("X-BBL-OS-Type", "windows")
            .header("X-BBL-OS-Version", "10.0.26200")
            .header("X-File-Length", size)
            .header("Connection", "close")
            .multipart(form)
            .send()
            .await?;
        let status = response.status();
        response.bytes().await.map(|body| (status, body))
    };
    tokio::pin!(send);
    let (status, answer) = loop {
        tokio::select! {
            // The error may quote the URL, which holds the session token.
            result = &mut send => break result.map_err(|e| UploadError::Io(describe(&e.without_url())))?,
            stalled = tokio::time::timeout(STALL_TIMEOUT, progress.notified()) => {
                if stalled.is_err() {
                    return Err(UploadError::Io(format!("no progress for {} s", STALL_TIMEOUT.as_secs())));
                }
            }
        }
    };
    if !status.is_success() {
        return Err(UploadError::Http { status: status.as_u16() });
    }
    check_answer(&answer)
}

/// reqwest hides the cause (`connection reset`) behind a generic message.
fn describe(error: &reqwest::Error) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text = format!("{text}: {cause}");
        source = cause.source();
    }
    text
}

fn check_answer(body: &[u8]) -> Result<(), UploadError> {
    let answer: Value = serde_json::from_slice(body)
        .map_err(|_| UploadError::Rejected { printer_code: None, message: "the answer is not JSON".into() })?;
    let printer_code = answer.get("code").and_then(Value::as_i64);
    if matches!(printer_code, None | Some(0 | 200)) {
        return Ok(());
    }
    let message = ["msg", "message"].iter().find_map(|k| answer.get(k)?.as_str()).unwrap_or("no reason given");
    Err(UploadError::Rejected { printer_code, message: message.to_owned() })
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    /// Firmware 1.2.0.6 answers "Parsing form fail" to lowercase names.
    #[tokio::test]
    async fn header_names_are_capitalized() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let printer = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut received = Vec::new();
            while !received.ends_with(b"--\r\n") {
                assert_ne!(socket.read_buf(&mut received).await.unwrap(), 0, "the form ended early");
            }
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n{\"code\":200}").await.unwrap();
            String::from_utf8(received).unwrap()
        });
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), "G28\n").unwrap();
        let request =
            UploadRequest { path: file.path().to_owned(), printer_filename: "a.gcode".to_owned(), size_bytes: 4 };
        upload("127.0.0.1", port, "tok", &request).await.unwrap();
        let received = printer.await.unwrap();
        for name in ["\r\nContent-Type: multipart/form-data", "\r\nContent-Length: "] {
            assert!(received.contains(name), "{name:?} is missing in {received}");
        }
    }

    #[test]
    fn the_answer_decides_success() {
        assert_eq!(check_answer(br#"{"code":200}"#), Ok(()));
        assert!(matches!(
            check_answer(br#"{"code":10007,"msg":"storage full"}"#),
            Err(UploadError::Rejected { printer_code: Some(10007), message }) if message == "storage full"
        ));
        assert!(check_answer(b"<html>").is_err());
    }

    #[test]
    fn an_upload_url_without_a_token_is_unusable() {
        assert_eq!(session_token("http://10.0.0.2:18910/gcode_upload?s=tok"), Some("tok"));
        assert_eq!(session_token("http://10.0.0.2:18910/gcode_upload"), None);
    }
}
