mod auth;
mod client_cli;
mod config;
mod discovery;
mod files;
mod rtc;
mod server;
mod tls;
mod video;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use link_capture::CaptureBackend;
use link_relay::{RelayConfig, RelayState};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

use crate::auth::formatted_code;
use crate::config::HostStore;
use crate::discovery::MdnsAdvertiser;
use crate::rtc::run_relay_bridge;
use crate::server::{build_router, print_host_banner, AppState};
use crate::tls::load_or_create_tls_config;

#[derive(Parser)]
#[command(
    name = "link-anything",
    version,
    about = "All-to-all cross-platform remote desktop, file explorer, and video streaming"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the host daemon (embedded PWA + WebRTC/WS remote desktop + files + video)
    Host {
        #[arg(long, default_value = "0.0.0.0:8484")]
        bind: String,
        #[arg(long)]
        tls: bool,
        #[arg(long)]
        relay: Option<String>,
        #[arg(long, default_value = "auto")]
        backend: String,
        #[arg(long)]
        auto_approve: bool,
        #[arg(long = "share")]
        share_roots: Vec<PathBuf>,
        #[arg(long)]
        config_dir: Option<PathBuf>,
    },
    /// Run a self-hosted WebSocket signaling relay server
    Relay {
        #[arg(long, default_value = "0.0.0.0:9443")]
        bind: String,
        #[arg(long = "stun", default_value = "stun:stun.l.google.com:19302")]
        stun_urls: Vec<String>,
        #[arg(long = "turn")]
        turn_urls: Vec<String>,
        #[arg(long)]
        turn_username: Option<String>,
        #[arg(long)]
        turn_credential: Option<String>,
    },
    /// Connect to a host URL, mDNS LAN name, or 10-digit relay code
    Connect {
        target: String,
        #[arg(long)]
        relay: Option<String>,
        #[arg(long)]
        code: Option<String>,
        #[arg(long)]
        open: bool,
    },
    /// Manage trusted devices or scan for LAN hosts
    Devices {
        #[arg(long)]
        scan: bool,
        #[arg(long)]
        revoke: Option<String>,
    },
    /// Diagnose OS capture, input, audio, clipboard, and GPU capabilities
    Doctor,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Host {
            bind,
            tls,
            relay,
            backend,
            auto_approve,
            share_roots,
            config_dir,
        } => {
            let store = HostStore::load_or_init(config_dir)?;
            {
                let mut cfg = store.config.write().expect("cfg lock");
                cfg.bind = bind.clone();
                if tls {
                    cfg.tls = true;
                }
                if relay.is_some() {
                    cfg.relay_url = relay.clone();
                }
                if CaptureBackend::parse(&backend).is_some() {
                    cfg.capture_backend = backend;
                }
                if auto_approve {
                    cfg.auto_approve = true;
                }
                if !share_roots.is_empty() {
                    cfg.shared_roots = share_roots;
                }
            }
            let _ = store.save_config();

            let use_tls = store.config.read().expect("cfg").tls;
            let active_relay = store.config.read().expect("cfg").relay_url.clone();
            let host_name = store.config.read().expect("cfg").host_name.clone();

            let state = AppState::new(Arc::clone(&store));
            let code = formatted_code(&state.auth.current_code());

            let addr: SocketAddr = bind.parse()?;
            let _mdns = MdnsAdvertiser::start(
                &store.identity.device_id,
                &host_name,
                addr.port(),
                use_tls,
                env!("CARGO_PKG_VERSION"),
            );

            if let Some(relay_url) = active_relay.clone() {
                let st = Arc::clone(&store);
                let hub = Arc::clone(&state.remote);
                let raw_code = state.auth.current_code();
                tokio::spawn(async move {
                    run_relay_bridge(relay_url, raw_code, st, hub).await;
                });
            }

            let app = build_router(state);
            print_host_banner(addr.port(), use_tls, &code, active_relay.as_deref());

            if use_tls {
                let tls_cfg = load_or_create_tls_config(&store.config_dir).await?;
                axum_server::bind_rustls(addr, tls_cfg)
                    .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                    .await?;
            } else {
                let listener = TcpListener::bind(addr).await?;
                axum::serve(
                    listener,
                    app.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await?;
            }
        }
        Commands::Relay {
            bind,
            stun_urls,
            turn_urls,
            turn_username,
            turn_credential,
        } => {
            let state = Arc::new(RelayState::new(RelayConfig {
                stun_urls,
                turn_urls,
                turn_username,
                turn_credential,
                room_ttl: Duration::from_secs(900),
            }));
            let app = link_relay::build_router(state);
            let listener = TcpListener::bind(&bind).await?;
            println!("link-anything relay listening on {bind} (/ws/relay, /health, /ice-config)");
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await?;
        }
        Commands::Connect {
            target,
            relay,
            code,
            open,
        } => {
            client_cli::run_connect(&target, relay.as_deref(), code.as_deref(), open).await?;
        }
        Commands::Devices { scan, revoke } => {
            client_cli::run_devices(scan, revoke.as_deref())?;
        }
        Commands::Doctor => {
            client_cli::run_doctor();
        }
    }

    Ok(())
}
