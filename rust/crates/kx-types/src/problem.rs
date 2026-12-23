//! RFC 9457 problem details with the contract's stable codes (openapi `Problem`).

use serde::{Deserialize, Serialize};

use crate::CameraStatus;

string_enum! {
    /// openapi `Problem.code`. [`ProblemCode::http_status`] is the only
    /// code -> status table.
    pub enum ProblemCode {
        Unauthorized = "unauthorized",
        Forbidden = "forbidden",
        NotFound = "not_found",
        InvalidCursor = "invalid_cursor",
        ValidationFailed = "validation_failed",
        /// Print without both confirmations.
        ConfirmationRequired = "confirmation_required",
        /// A used paint has no slot.
        MappingUnresolved = "mapping_unresolved",
        UnsupportedFileType = "unsupported_file_type",
        FileTooLarge = "file_too_large",
        PrinterOffline = "printer_offline",
        /// The printer phase does not allow the action.
        PrinterBusy = "printer_busy",
        NoActivePrint = "no_active_print",
        /// Another job is active or the file is in use.
        JobConflict = "job_conflict",
        /// The action is not allowed in the job's status.
        InvalidTransition = "invalid_transition",
        /// `slice_id` is not the job's current slice.
        SliceMismatch = "slice_mismatch",
        /// The loaded slots no longer satisfy the mapping.
        SlotsChanged = "slots_changed",
        RateLimited = "rate_limited",
        /// The printer answered with a failure code.
        PrinterRejected = "printer_rejected",
        /// No printer answer in time.
        PrinterTimeout = "printer_timeout",
        SlicerUnavailable = "slicer_unavailable",
        CameraUnavailable = "camera_unavailable",
        /// The bridge itself failed; the details are in its log.
        InternalError = "internal_error",
    }
}

impl ProblemCode {
    /// The HTTP status the contract gives this code (comments on
    /// `Problem.code` in openapi.yaml).
    pub const fn http_status(self) -> u16 {
        match self {
            Self::InvalidCursor => 400,
            Self::InternalError => 500,
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::FileTooLarge => 413,
            Self::UnsupportedFileType => 415,
            Self::ValidationFailed | Self::ConfirmationRequired | Self::MappingUnresolved => 422,
            Self::RateLimited => 429,
            Self::PrinterOffline
            | Self::PrinterBusy
            | Self::NoActivePrint
            | Self::JobConflict
            | Self::InvalidTransition
            | Self::SliceMismatch
            | Self::SlotsChanged => 409,
            Self::PrinterRejected => 502,
            Self::SlicerUnavailable | Self::CameraUnavailable => 503,
            Self::PrinterTimeout => 504,
        }
    }

    /// A short human title for the problem.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Unauthorized => "Unauthorized",
            Self::Forbidden => "Forbidden",
            Self::NotFound => "Not found",
            Self::InvalidCursor => "Invalid cursor",
            Self::ValidationFailed => "Validation failed",
            Self::ConfirmationRequired => "Confirmation required",
            Self::MappingUnresolved => "Slot mapping unresolved",
            Self::UnsupportedFileType => "Unsupported file type",
            Self::FileTooLarge => "File too large",
            Self::PrinterOffline => "Printer offline",
            Self::PrinterBusy => "Printer busy",
            Self::NoActivePrint => "No active print",
            Self::JobConflict => "Job conflict",
            Self::InvalidTransition => "Invalid transition",
            Self::SliceMismatch => "Slice mismatch",
            Self::SlotsChanged => "Slots changed",
            Self::RateLimited => "Rate limited",
            Self::PrinterRejected => "Printer rejected the command",
            Self::PrinterTimeout => "Printer timeout",
            Self::SlicerUnavailable => "Slicer unavailable",
            Self::CameraUnavailable => "Camera unavailable",
            Self::InternalError => "Internal error",
        }
    }
}

/// openapi `Problem`, served as `application/problem+json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    #[serde(rename = "type")]
    pub type_uri: String,
    pub title: String,
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub code: ProblemCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer_code: Option<i64>,
    /// Field errors for `validation_failed`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<FieldError>,
    /// Camera state on `camera_unavailable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<CameraStatus>,
}

impl Problem {
    /// A problem with `type: about:blank` and the code's status and title.
    pub fn new(code: ProblemCode, detail: impl Into<String>) -> Self {
        Self {
            type_uri: "about:blank".to_owned(),
            title: code.title().to_owned(),
            status: code.http_status(),
            detail: Some(detail.into()),
            code,
            printer_code: None,
            errors: Vec::new(),
            camera: None,
        }
    }
}

/// `Problem.errors[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldError {
    /// JSON Pointer into the request body (`""` is the whole body).
    pub pointer: String,
    pub message: String,
}

impl FieldError {
    pub fn new(pointer: impl Into<String>, message: impl Into<String>) -> Self {
        Self { pointer: pointer.into(), message: message.into() }
    }
}
