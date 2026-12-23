//! Error bodies of the two HTTP surfaces.
//!
//! - The v2 API answers RFC 9457 problems (`application/problem+json`) whose
//!   status comes only from [`ProblemCode::http_status`].
//! - The Moonraker routes answer the shape OrcaSlicer can read
//!   (`{"error":{"code","message","traceback"}}`, moonraker-compat §2.10).

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use kx_core::CoreError;
use kx_types::{FieldError, Problem, ProblemCode};

/// A v2 API error, rendered as `application/problem+json`.
#[derive(Debug, Clone)]
pub(crate) struct ApiError(Box<Problem>);

impl ApiError {
    pub(crate) fn new(code: ProblemCode, detail: impl Into<String>) -> Self {
        Self(Box::new(Problem::new(code, detail)))
    }

    /// One field error; `pointer` is a JSON Pointer into the body, or `""`.
    pub(crate) fn invalid(pointer: &str, message: impl Into<String>) -> Self {
        CoreError::validation(vec![FieldError::new(pointer, message)]).into()
    }

    pub(crate) fn not_found(detail: impl Into<String>) -> Self {
        Self::new(ProblemCode::NotFound, detail)
    }
}

impl From<CoreError> for ApiError {
    fn from(error: CoreError) -> Self {
        Self(Box::new(error.to_problem()))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = serde_json::to_vec(&*self.0).expect("a problem serializes");
        let mut response = (status, body).into_response();
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/problem+json"));
        if self.0.code == ProblemCode::Unauthorized {
            headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}

/// An error on a Moonraker route, in the shape OrcaSlicer turns into a
/// readable message (`orca: Utils/PrintHost.cpp:134-208`).
#[derive(Debug, Clone)]
pub(crate) struct OrcaError {
    status: StatusCode,
    message: String,
}

impl OrcaError {
    pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self { status, message: message.into() }
    }

    pub(crate) fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "Not Found")
    }
}

impl From<CoreError> for OrcaError {
    fn from(error: CoreError) -> Self {
        let status = StatusCode::from_u16(error.code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        Self::new(status, error.message)
    }
}

impl From<ApiError> for OrcaError {
    fn from(error: ApiError) -> Self {
        let status = StatusCode::from_u16(error.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let problem = *error.0;
        let message = problem.detail.unwrap_or(problem.title);
        Self::new(status, message)
    }
}

impl IntoResponse for OrcaError {
    fn into_response(self) -> Response {
        let code = self.status.as_u16();
        let body = serde_json::json!({
            "error": {
                "code": code,
                "message": self.message,
                "traceback": format!("HTTP {code}: {}", self.message),
            }
        });
        let mut response = (self.status, axum::Json(body)).into_response();
        if self.status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}
