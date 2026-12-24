//! The deployment's configuration file (TOML). It is read once at startup and
//! never written; settings a user changes are preferences in the database.
//!
//! Secrets are named by file, so the configuration itself may be readable by
//! everyone (the Nix store is).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Tokens;

/// See `kx-bridge.example.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Database, stored files and work directories.
    pub data_dir: PathBuf,
    /// The built UI: one HTML document.
    pub ui_file: Option<PathBuf>,
    pub listen: Listen,
    pub auth: AuthFiles,
    pub printer: Printer,
    #[serde(default)]
    pub camera: Camera,
    pub slicer: Slicer,
    #[serde(default)]
    pub update: Update,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listen {
    /// UI, OrcaSlicer and the whole API, for the LAN.
    pub ui: SocketAddr,
    /// The MCP operations, for the tunnel on this machine.
    pub mcp: SocketAddr,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthFiles {
    pub ui_token_file: PathBuf,
    pub mcp_token_file: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Printer {
    pub host: String,
    #[serde(default = "mqtt_port")]
    pub mqtt_port: u16,
    #[serde(default = "http_port")]
    pub http_port: u16,
    #[serde(default = "mode_id")]
    pub mode_id: String,
    /// Read from the printer when absent, like the MQTT credentials.
    pub device_id: Option<String>,
    pub username: Option<String>,
    pub password_file: Option<PathBuf>,
    pub client_cert_file: PathBuf,
    pub client_key_file: PathBuf,
    /// SHA-256 of the printer's certificate. Without it, the first
    /// certificate seen is trusted and remembered.
    pub certificate_fingerprint: Option<String>,
}

fn mqtt_port() -> u16 {
    9883
}

fn http_port() -> u16 {
    18910
}

fn mode_id() -> String {
    "20030".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    pub ffmpeg: PathBuf,
}

impl Default for Camera {
    fn default() -> Self {
        Self { ffmpeg: "ffmpeg".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slicer {
    /// The OrcaSlicer CLI.
    pub binary: PathBuf,
    pub presets_dir: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    /// Read-only token for the releases of the bridge's repository.
    pub github_token_file: Option<PathBuf>,
    /// `owner/repository` with the server's configuration, where a pull
    /// request may bring a new version (docs/update.md §3).
    pub deploy_repository: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{path}: {source}")]
    Read { path: PathBuf, source: std::io::Error },
    #[error("{path}: {source}")]
    Parse { path: PathBuf, source: toml::de::Error },
    #[error("{0}")]
    Invalid(String),
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let config: Self =
            toml::from_str(&read(path)?).map_err(|source| ConfigError::Parse { path: path.to_owned(), source })?;
        // The MCP listener is safe to tunnel because nothing else reaches it.
        if !config.listen.mcp.ip().is_loopback() {
            return Err(ConfigError::Invalid(format!(
                "listen.mcp must be a loopback address, not {}",
                config.listen.mcp
            )));
        }
        if config.printer.username.is_some() != config.printer.password_file.is_some() {
            return Err(ConfigError::Invalid("printer.username and printer.password_file go together".into()));
        }
        if let Some(name) = &config.update.deploy_repository
            && !is_repository(name)
        {
            return Err(ConfigError::Invalid(format!("update.deploy_repository must be owner/repository, not {name}")));
        }
        Ok(config)
    }

    pub fn tokens(&self) -> Result<Tokens, ConfigError> {
        let token = |path: &Path| {
            let token = secret(path)?;
            if token.len() < 32 {
                return Err(ConfigError::Invalid(format!("{}: a token needs 32 characters or more", path.display())));
            }
            Ok(token)
        };
        let tokens = Tokens { ui: token(&self.auth.ui_token_file)?, mcp: token(&self.auth.mcp_token_file)? };
        if tokens.ui == tokens.mcp {
            return Err(ConfigError::Invalid("the ui and mcp tokens must differ".into()));
        }
        Ok(tokens)
    }
}

fn is_repository(name: &str) -> bool {
    let is_name = |part: &str| {
        !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    name.split_once('/').is_some_and(|(owner, repository)| is_name(owner) && is_name(repository))
}

/// A secret file's content without the newline editors leave at the end.
pub fn secret(path: &Path) -> Result<String, ConfigError> {
    Ok(read(path)?.trim().to_owned())
}

fn read(path: &Path) -> Result<String, ConfigError> {
    std::fs::read_to_string(path).map_err(|source| ConfigError::Read { path: path.to_owned(), source })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../kx-bridge.example.toml");

    fn load(text: &str) -> Result<Config, ConfigError> {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(&file, text).unwrap();
        Config::load(file.path())
    }

    #[test]
    fn the_example_is_valid() {
        assert_eq!(load(EXAMPLE).unwrap().printer.mqtt_port, 9883);
    }

    #[test]
    fn a_reachable_mcp_listener_is_refused() {
        let error = load(&EXAMPLE.replace("127.0.0.1:7126", "0.0.0.0:7126")).unwrap_err();
        assert!(error.to_string().contains("loopback"), "{error}");
    }

    #[test]
    fn the_deployment_repository_has_an_owner_and_a_name() {
        let load = |name: &str| load(&format!("{EXAMPLE}\ndeploy_repository = \"{name}\""));
        assert_eq!(load("someone/server").unwrap().update.deploy_repository.unwrap(), "someone/server");
        for wrong in ["", "server", "/server", "someone/", "https://github.com/someone/server"] {
            assert!(load(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn weak_or_shared_tokens_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = load(EXAMPLE).unwrap();
        config.auth.ui_token_file = dir.path().join("ui");
        config.auth.mcp_token_file = dir.path().join("mcp");
        let tokens = |ui: &str, mcp: &str| {
            std::fs::write(dir.path().join("ui"), ui).unwrap();
            std::fs::write(dir.path().join("mcp"), mcp).unwrap();
            config.tokens().map(|tokens| tokens.ui)
        };
        let (one, two) = ("a".repeat(32), "b".repeat(32));
        assert_eq!(tokens(&format!("{one}\n"), &two).unwrap(), one);
        assert!(tokens(&one, &one).is_err());
        assert!(tokens("short", &two).is_err());
        assert!(tokens(&one, "\n").is_err());
    }
}
