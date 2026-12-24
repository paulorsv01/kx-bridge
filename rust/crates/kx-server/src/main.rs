//! `kx-bridge`: reads the configuration, wires the printer link, camera and
//! slicer into the core, and serves both listeners.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use bytes::Bytes;
use kx_core::ports::SystemClock;
use kx_core::{CoreConfig, CoreDeps, GithubToken};
use kx_proto::{CameraConfig, FfmpegCamera, KobraLink, MqttCredentials, ProtoConfig, ServerCertPin};
use kx_server::config::{Config, secret};
use kx_slicer::{OrcaSlicer, SlicerConfig};
use kx_types::{InstallMode, SettingsSource};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

const HELP: &str = "\
kx-bridge: bridge between an Anycubic Kobra X, OrcaSlicer, a web UI and MCP

Usage: kx-bridge --config <FILE>

  -c, --config <FILE>  configuration file (see kx-bridge.example.toml)
  -h, --help           print this help
      --version        print the version

The log level comes from RUST_LOG, for example RUST_LOG=kx_proto=debug,info.";

/// Open streams never end by themselves, so a stop does not wait for them.
const DRAIN: Duration = Duration::from_secs(3);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Some(path) = config_path()? else { return Ok(()) };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr)
        .init();
    // One crypto provider for every rustls user in the process.
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| anyhow::anyhow!("a rustls crypto provider was already installed"))?;
    run(Config::load(&path)?).await
}

/// `None` after `--help` or `--version`.
fn config_path() -> anyhow::Result<Option<PathBuf>> {
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next();
    match first.as_ref().and_then(|argument| argument.to_str()) {
        Some("-h" | "--help") => println!("{HELP}"),
        Some("--version") => println!("kx-bridge {}", env!("CARGO_PKG_VERSION")),
        Some("-c" | "--config") => {
            let path = arguments.next().context("--config needs a file")?;
            return Ok(Some(path.into()));
        }
        _ => bail!("pass --config <FILE>, or --help"),
    }
    Ok(None)
}

async fn run(config: Config) -> anyhow::Result<()> {
    let tokens = config.tokens()?;
    let ui = match &config.ui_file {
        Some(path) => std::fs::read(path).with_context(|| path.display().to_string())?.into(),
        None => Bytes::from_static(b"<!doctype html><title>KX-Bridge</title><p>No UI is installed (ui_file)."),
    };
    // Before anything else starts, so a second copy fails without touching
    // the printer or the database.
    let ui_listener = TcpListener::bind(config.listen.ui).await.with_context(|| config.listen.ui.to_string())?;
    let mcp_listener = TcpListener::bind(config.listen.mcp).await.with_context(|| config.listen.mcp.to_string())?;

    std::fs::create_dir_all(&config.data_dir).with_context(|| config.data_dir.display().to_string())?;
    let core = kx_core::start(core_config(&config)?, core_deps(&config)?).await?;
    let ui_router = kx_server::ui_router(core.clone(), &tokens, ui);
    let mcp_router = kx_server::mcp_router(core, &tokens);
    tracing::info!(version = env!("CARGO_PKG_VERSION"), ui = %config.listen.ui, mcp = %config.listen.mcp, "serving");

    let (stop, _) = tokio::sync::watch::channel(());
    let stopped = || {
        let mut stop = stop.subscribe();
        async move { _ = stop.changed().await }
    };
    let servers = async {
        tokio::try_join!(
            axum::serve(ui_listener, ui_router).with_graceful_shutdown(stopped()).into_future(),
            axum::serve(mcp_listener, mcp_router).with_graceful_shutdown(stopped()).into_future(),
        )
    };
    tokio::pin!(servers);
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        ended = &mut servers => {
            ended?;
            bail!("the listeners ended");
        }
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    tracing::info!("stopping");
    stop.send_replace(());
    _ = tokio::time::timeout(DRAIN, servers).await;
    Ok(())
}

fn core_config(config: &Config) -> anyhow::Result<CoreConfig> {
    let install_mode = match option_env!("KX_INSTALL_MODE") {
        Some(mode) => mode.parse().context("KX_INSTALL_MODE at build time")?,
        None => InstallMode::Dev,
    };
    Ok(CoreConfig {
        data_dir: config.data_dir.clone(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        settings_source: if install_mode == InstallMode::Nix {
            SettingsSource::Nix
        } else {
            SettingsSource::ConfigFile
        },
        install_mode,
        printer_host: config.printer.host.clone(),
        mqtt_port: config.printer.mqtt_port,
        model_id: config.printer.mode_id.clone(),
        device_id: config.printer.device_id.clone().unwrap_or_default(),
        ui_port: config.listen.ui.port(),
        github_token: match &config.update.github_token_file {
            Some(file) => {
                Some(GithubToken { value: secret(file)?, deploy_repository: config.update.deploy_repository.clone() })
            }
            None => None,
        },
    })
}

fn core_deps(config: &Config) -> anyhow::Result<CoreDeps> {
    let clock = Arc::new(SystemClock);
    let printer = &config.printer;
    let credentials = match (&printer.username, &printer.password_file) {
        (Some(username), Some(file)) => Some(MqttCredentials { username: username.clone(), password: secret(file)? }),
        _ => None,
    };
    let link = KobraLink::start(
        ProtoConfig {
            host: printer.host.clone(),
            mqtt_port: printer.mqtt_port,
            http_port: printer.http_port,
            mode_id: printer.mode_id.clone(),
            device_id: printer.device_id.clone(),
            credentials,
            client_cert_path: printer.client_cert_file.clone(),
            client_key_path: printer.client_key_file.clone(),
            server_cert_pin: match &printer.certificate_fingerprint {
                Some(fingerprint) => ServerCertPin::Fingerprint(fingerprint.clone()),
                None => ServerCertPin::TrustOnFirstUse { pin_file: config.data_dir.join("printer-certificate.sha256") },
            },
            poll_interval: Duration::from_secs(3),
        },
        clock.clone(),
    )?;
    let camera = FfmpegCamera::start(CameraConfig {
        ffmpeg_path: config.camera.ffmpeg.clone(),
        idle_stop: Duration::from_secs(60),
        first_frame_timeout: Duration::from_secs(5),
    });
    let slicer = OrcaSlicer::new(SlicerConfig {
        binary: config.slicer.binary.clone(),
        presets_dir: config.slicer.presets_dir.clone(),
        timeout: Duration::from_secs(600),
    })?;
    Ok(CoreDeps { link: Arc::new(link), camera: Arc::new(camera), slicer: Arc::new(slicer), clock })
}
