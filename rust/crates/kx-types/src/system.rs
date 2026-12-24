//! System operations: health, system info, update status and preferences.

use serde::{Deserialize, Serialize};

use crate::{DEFAULT_PROCESS_PRESET, FieldError, LinkStatus, Timestamp};

string_enum! {
    /// `getHealth` `status` (`const: ok`).
    pub enum HealthStatus {
        Ok = "ok",
    }
}

/// Response of `GET /api/v2/health` (`getHealth`, no authentication).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Health {
    pub status: HealthStatus,
    pub version: String,
    pub link: LinkStatus,
}

string_enum! {
    /// openapi `InstallMode`, fixed at build time (docs/update.md §2).
    pub enum InstallMode {
        /// Nix store; updated only through the server's own configuration
        /// (docs/update.md §3).
        Nix = "nix",
        /// Release binary outside Nix (update by hand).
        Standalone = "standalone",
        /// Local build (no update check).
        Dev = "dev",
    }
}

string_enum! {
    /// `SystemInfo.printer.settings_source`.
    pub enum SettingsSource {
        Nix = "nix",
        ConfigFile = "config_file",
    }
}

/// openapi `SystemInfo`. Never returns credentials (docs/design.md C9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemInfo {
    pub version: String,
    pub install_mode: InstallMode,
    pub started_at: Timestamp,
    pub printer: SystemPrinter,
    pub data_dir_bytes_free: u64,
    pub slicer: SlicerInfo,
}

/// `SystemInfo.printer`: read-only connection settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemPrinter {
    pub host: String,
    pub mqtt_port: u16,
    /// Anycubic mode id; `20030` is the Kobra X.
    pub model_id: String,
    /// Last 4 characters of the device id only.
    pub device_id_suffix: String,
    pub settings_source: SettingsSource,
}

/// The name in `SystemInfo.slicer.name` (`const: OrcaSlicer`).
pub const SLICER_NAME: &str = "OrcaSlicer";

/// `SystemInfo.slicer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlicerInfo {
    /// Always [`SLICER_NAME`].
    pub name: String,
    /// Pinned CLI version, `None` if not found.
    pub version: Option<String>,
    pub available: bool,
}

/// openapi `UpdateStatus` (docs/update.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateStatus {
    pub current_version: String,
    pub install_mode: InstallMode,
    pub latest: Option<ReleaseInfo>,
    /// `latest.version > current_version` under semver precedence.
    pub update_available: bool,
    pub checked_at: Option<Timestamp>,
    pub check_error: Option<UpdateCheckError>,
    pub apply: UpdateApply,
}

/// `UpdateStatus.latest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub published_at: Timestamp,
    /// Untrusted text; render as Markdown without raw HTML.
    pub notes_markdown: String,
    pub html_url: String,
}

string_enum! {
    /// `UpdateStatus.check_error.code`.
    pub enum UpdateCheckErrorCode {
        NoToken = "no_token",
        GithubUnreachable = "github_unreachable",
        GithubRejected = "github_rejected",
        RateLimited = "rate_limited",
        NoReleases = "no_releases",
    }
}

/// `UpdateStatus.check_error`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateCheckError {
    pub code: UpdateCheckErrorCode,
    pub message: String,
}

string_enum! {
    /// `UpdateStatus.apply.mode`.
    pub enum ApplyMode {
        /// install_mode nix: lands through the server's own configuration.
        Pipeline = "pipeline",
        /// install_mode standalone: download the release asset.
        Manual = "manual",
        /// install_mode dev: nothing to apply.
        Disabled = "none",
    }
}

impl From<InstallMode> for ApplyMode {
    fn from(mode: InstallMode) -> Self {
        match mode {
            InstallMode::Nix => Self::Pipeline,
            InstallMode::Standalone => Self::Manual,
            InstallMode::Dev => Self::Disabled,
        }
    }
}

/// `UpdateStatus.apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateApply {
    pub mode: ApplyMode,
    pub instructions: String,
    /// Open pull request for `latest.version` in the deployment repository, if
    /// any.
    #[serde(default)]
    pub pipeline_pr_url: Option<String>,
}

string_enum! {
    /// `Preferences.printer_filename_style` (docs/design.md D3).
    pub enum PrinterFilenameStyle {
        /// `<stem>-<sha256[0:8]>.gcode` on printer storage (no collisions).
        HashSuffix = "hash_suffix",
        /// Keep the upload name; different files with one name then collide.
        Original = "original",
    }
}

/// openapi `Preferences`, stored in SQLite and applied live
/// (docs/design.md C10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub default_process_preset: String,
    pub auto_leveling: bool,
    pub vibration_compensation: bool,
    pub camera_on_print: bool,
    pub delete_printer_file_after_print: bool,
    pub tip_forming_after_feed: bool,
    pub printer_filename_style: PrinterFilenameStyle,
}

impl Default for Preferences {
    /// The `default`s in the schema.
    fn default() -> Self {
        Self {
            default_process_preset: DEFAULT_PROCESS_PRESET.to_owned(),
            auto_leveling: true,
            vibration_compensation: false,
            camera_on_print: false,
            delete_printer_file_after_print: false,
            tip_forming_after_feed: true,
            printer_filename_style: PrinterFilenameStyle::HashSuffix,
        }
    }
}

/// openapi `PreferencesPatch`: merge-patch body of `PATCH /api/v2/preferences`.
/// Missing fields are left unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreferencesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_process_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_leveling: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vibration_compensation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_on_print: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_printer_file_after_print: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_forming_after_feed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer_filename_style: Option<PrinterFilenameStyle>,
}

impl PreferencesPatch {
    /// `minProperties: 1`.
    pub fn validate(&self) -> Result<(), Vec<FieldError>> {
        if *self == Self::default() { Err(vec![FieldError::new("", "set at least one preference")]) } else { Ok(()) }
    }

    /// `preferences` with the named fields replaced.
    pub fn apply_to(&self, preferences: &Preferences) -> Preferences {
        let mut next = preferences.clone();
        if let Some(value) = &self.default_process_preset {
            next.default_process_preset.clone_from(value);
        }
        if let Some(value) = self.auto_leveling {
            next.auto_leveling = value;
        }
        if let Some(value) = self.vibration_compensation {
            next.vibration_compensation = value;
        }
        if let Some(value) = self.camera_on_print {
            next.camera_on_print = value;
        }
        if let Some(value) = self.delete_printer_file_after_print {
            next.delete_printer_file_after_print = value;
        }
        if let Some(value) = self.tip_forming_after_feed {
            next.tip_forming_after_feed = value;
        }
        if let Some(value) = self.printer_filename_style {
            next.printer_filename_style = value;
        }
        next
    }
}
