//! Request parsing whose failures are contract problems, not axum's texts.

use std::collections::HashMap;
use std::path::Path;

use axum::extract::multipart::{Multipart, MultipartError};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::StatusCode;
use axum::http::request::Parts;
use bytes::Bytes;
use kx_core::api::StagedUpload;
use kx_types::ProblemCode;
use serde::de::DeserializeOwned;
use tokio::io::AsyncWriteExt;

use crate::error::ApiError;

/// A JSON body. An empty one reads as `{}`, for the operations whose body is
/// optional; a required field then reports itself.
pub(crate) struct Body<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let bytes = Bytes::from_request(request, state).await.map_err(|e| match e.status() {
            StatusCode::PAYLOAD_TOO_LARGE => ApiError::new(ProblemCode::FileTooLarge, e.body_text()),
            _ => ApiError::invalid("", e.body_text()),
        })?;
        let json = if bytes.is_empty() { &b"{}"[..] } else { &bytes };
        serde_json::from_slice(json).map(Self).map_err(|e| ApiError::invalid("", e.to_string()))
    }
}

pub(crate) struct Query<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Query<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let query = axum::extract::Query::from_request_parts(parts, state).await;
        query.map(|q| Self(q.0)).map_err(|e| ApiError::invalid("", e.body_text()))
    }
}

/// A path parameter. A malformed id names nothing, so it is `404`.
pub(crate) struct Path1<T>(pub T);

impl<T: std::str::FromStr, S: Send + Sync> FromRequestParts<S> for Path1<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let text = axum::extract::Path::<String>::from_request_parts(parts, state).await;
        let value = text.ok().and_then(|text| text.0.parse().ok());
        value.map(Self).ok_or_else(|| ApiError::not_found("malformed id"))
    }
}

/// A received form. The staged file is deleted unless [`Form::upload`] hands
/// it to the core.
pub(crate) struct Form {
    file: Option<(tempfile::TempPath, String, u64)>,
    pub fields: HashMap<String, String>,
}

impl Form {
    /// Streams the `file` part into `staging`, refusing more than `limit` bytes.
    pub(crate) async fn receive(mut form: Multipart, staging: &Path, limit: u64) -> Result<Self, ApiError> {
        let broken = |e: MultipartError| ApiError::invalid("", format!("unreadable form: {}", e.body_text()));
        let mut received = Self { file: None, fields: HashMap::new() };
        while let Some(mut field) = form.next_field().await.map_err(broken)? {
            let name = field.name().unwrap_or_default().to_owned();
            if name != "file" {
                received.fields.insert(name, field.text().await.map_err(broken)?);
                continue;
            }
            let filename = field.file_name().unwrap_or_default().to_owned();
            let staged = tempfile::NamedTempFile::new_in(staging).map_err(failed)?;
            let mut file = tokio::fs::File::from_std(staged.reopen().map_err(failed)?);
            let mut size = 0;
            while let Some(chunk) = field.chunk().await.map_err(broken)? {
                size += chunk.len() as u64;
                if size > limit {
                    let limit = limit >> 20;
                    return Err(ApiError::new(ProblemCode::FileTooLarge, format!("the limit is {limit} MiB")));
                }
                file.write_all(&chunk).await.map_err(failed)?;
            }
            file.flush().await.map_err(failed)?;
            received.file = Some((staged.into_temp_path(), filename, size));
        }
        Ok(received)
    }

    /// The upload, which the core owns from here on.
    pub(crate) fn upload(self) -> Result<StagedUpload, ApiError> {
        let (path, part_name, size_bytes) = self.file.ok_or_else(|| ApiError::invalid("/file", "is required"))?;
        let override_name = self.fields.get("filename").filter(|name| !name.is_empty());
        let filename = override_name.cloned().unwrap_or(part_name);
        if filename.is_empty() {
            return Err(ApiError::invalid("/filename", "the file needs a name"));
        }
        let path = path.keep().map_err(|e| failed(e.error))?;
        Ok(StagedUpload { path, filename, size_bytes })
    }
}

fn failed(error: std::io::Error) -> ApiError {
    tracing::error!(%error, "cannot store an upload");
    ApiError::new(ProblemCode::InternalError, "the upload could not be stored")
}
