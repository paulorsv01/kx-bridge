//! Serde types for the KX-Bridge v2 contract.
//!
//! One Rust type per DTO, enum and event in `api/openapi.yaml` and
//! `api/schemas/*.json`. This crate is data only: no I/O, no async, no
//! business rules beyond value validation (patterns, ranges) and the few
//! lookups the contract states as fixed tables (problem code -> HTTP status,
//! terminal statuses).
//!
//! Conventions, from the contract:
//! - Field names are snake_case, exactly as on the wire.
//! - A schema field that is required and nullable is `Option<T>` and is
//!   always serialized (as `null` when `None`).
//! - A schema field that is not required is `Option<T>` with
//!   `skip_serializing_if = "Option::is_none"`, unless the schema also allows
//!   `null`, in which case it is always serialized.
//! - Objects with `additionalProperties: false` reject unknown fields.
//! - Times are [`Timestamp`] (RFC 3339 UTC, millisecond precision, `Z`).
//!   Colours are [`ColorHex`] (`#RRGGBB`, upper case).

#[macro_use]
mod macros;

pub mod camera;
pub mod commands;
pub mod common;
pub mod events;
pub mod filament;
pub mod files;
pub mod jobs;
pub mod presets;
pub mod printer;
pub mod problem;
pub mod system;
pub mod values;

pub use camera::*;
pub use commands::*;
pub use common::*;
pub use events::*;
pub use filament::*;
pub use files::*;
pub use jobs::*;
pub use presets::*;
pub use printer::*;
pub use problem::*;
pub use system::*;
pub use values::*;

/// A string that is not one of the variants of a contract enum.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown {type_name} value {value:?}")]
pub struct UnknownVariant {
    pub type_name: &'static str,
    pub value: String,
}

/// A string that does not match the contract pattern of an id.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {type_name} {value:?}: expected {expected}")]
pub struct InvalidId {
    pub type_name: &'static str,
    pub expected: &'static str,
    pub value: String,
}
