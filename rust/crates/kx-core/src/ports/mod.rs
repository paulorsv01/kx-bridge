//! Boundary traits between kx-core and the crates it runs against.
//!
//! kx-proto implements [`PrinterLink`] and [`Camera`]; kx-slicer implements
//! [`Slicer`]. [`Clock`] has its implementations here: [`SystemClock`], and
//! [`ManualClock`] for tests.
//!
//! The traits use [`BoxFuture`] instead of `async fn` so they stay usable as
//! `Arc<dyn Trait>`. Implementations write `Box::pin(async move { ... })`.

pub mod camera;
pub mod clock;
pub mod link;
pub mod slicer;

pub use camera::{Camera, CameraUnavailable, Snapshot};
pub use clock::{Clock, ManualClock, SystemClock};
pub use link::{
    AmsBoxMapping, BoxReport, Command, CommandOutcome, CommandRejection, FeedKind, FeedStatus, Inbound, InfoReport,
    LightReport, LinkError, MultiColorBoxReport, PrintReport, PrintSetting, PrintStart, PrintStartedReport,
    PrinterLink, ProjectReport, Report, RequestId, SentCommand, SlotReport, StorageEntry, TemperatureReport,
    UploadError, UploadRequest,
};
pub use slicer::{SliceError, SliceFilament, SliceOutput, SliceRequest, SliceSource, Slicer};

/// A boxed, `Send` future, so the boundary traits are object safe.
pub type BoxFuture<'a, T> = futures::future::BoxFuture<'a, T>;
