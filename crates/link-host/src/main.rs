use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use link_capture::CaptureBackend;
#[cfg(feature = "gui")]
use link_host::gui;
use link_host::{
    auth::formatted_code,
    client_cli,
    config::HostStore,
    discovery::MdnsAdvertiser,
    rtc::run_relay_bridge,
    server::{build_router, print_host_banner, AppState},
    tls::{self, load_or_create_tls_config},
};
use link_relay::{RelayConfig, RelayState};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "link-anything",
    version,
    about = "All-to-all cross-platform remote desktop, file explorer, and video streaming"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Launch the native desktop GUI (default when no subcommand is given)
    Gui {
        #[arg(long)]
        start_host: bool,
        #[arg(long)]
        bind: Option<String>,
        #[arg(long)]
        tls: bool,
        #[arg(long)]
        relay: Option<String>,
        #[arg(long)]
        backend: Option<String>,
        #[arg(long)]
        auto_approve: bool,
        #[arg(long)]
        connect: Option<String>,
        #[arg(long)]
        code: Option<String>,
        #[arg(long)]
        config_dir: Option<PathBuf>,
    },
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

fn main() -> Result<()> {
    link_capture::enable_per_monitor_dpi_awareness();
    tls::install_default_crypto_provider();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    let cmd = match cli.command {
        Some(c) => c,
        None => {
            #[cfg(feature = "gui")]
            {
                return gui::run_gui(gui::GuiLaunchOptions::default());
            }
            #[cfg(not(feature = "gui"))]
            {
                use clap::CommandFactory;
                Cli::command().print_help()?;
                println!();
                return Ok(());
            }
        }
    };

    match cmd {
        Commands::Gui {
            start_host,
            bind,
            tls,
            relay,
            backend,
            auto_approve,
            connect,
            code,
            config_dir,
        } => {
            #[cfg(feature = "gui")]
            {
                gui::run_gui(gui::GuiLaunchOptions {
                    start_host,
                    bind,
                    tls,
                    relay,
                    backend,
                    auto_approve,
                    connect_target: connect,
                    connect_code: code,
                    config_dir,
                })?;
            }
            #[cfg(not(feature = "gui"))]
            {
                let _ = (
                    start_host,
                    bind,
                    tls,
                    relay,
                    backend,
                    auto_approve,
                    connect,
                    code,
                    config_dir,
                );
                anyhow::bail!(
                    "Built without `gui` feature; rebuild with default features or run `link-anything host`"
                );
            }
        }
        Commands::Host {
            bind,
            tls,
            relay,
            backend,
            auto_approve,
            share_roots,
            config_dir,
        } => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async move {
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

                let remote_shutdown = Arc::clone(&state.remote);
                let app = build_router(state);
                print_host_banner(addr.port(), use_tls, &code, active_relay.as_deref());

                if use_tls {
                    let tls_cfg = load_or_create_tls_config(&store.config_dir).await?;
                    let acceptor = crate::tls::build_tls_acceptor(tls_cfg);
                    let handle = axum_server::Handle::new();
                    let shutdown_handle = handle.clone();
                    tokio::spawn(async move {
                        let _ = tokio::signal::ctrl_c().await;
                        remote_shutdown.shutdown_all_sessions();
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        shutdown_handle.graceful_shutdown(Some(Duration::from_millis(500)));
                    });
                    axum_server::bind(addr)
                        .acceptor(acceptor)
                        .handle(handle)
                        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                        .await?;
                } else {
                    let listener = TcpListener::bind(addr).await?;
                    axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .tcp_nodelay(true)
                    .with_graceful_shutdown(async move {
                        let _ = tokio::signal::ctrl_c().await;
                        remote_shutdown.shutdown_all_sessions();
                        tokio::time::sleep(Duration::from_millis(150)).await;
                    })
                    .await?;
                }
                Ok::<(), anyhow::Error>(())
            })?;
        }
        Commands::Relay {
            bind,
            stun_urls,
            turn_urls,
            turn_username,
            turn_credential,
        } => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async move {
                let state = Arc::new(RelayState::new(RelayConfig {
                    stun_urls,
                    turn_urls,
                    turn_username,
                    turn_credential,
                    room_ttl: Duration::from_secs(900),
                }));
                let app = link_relay::build_router(state);
                let listener = TcpListener::bind(&bind).await?;
                println!(
                    "link-anything relay listening on {bind} (/ws/relay, /health, /ice-config)"
                );
                axum::serve(
                    listener,
                    app.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await?;
                Ok::<(), anyhow::Error>(())
            })?;
        }
        Commands::Connect {
            target,
            relay,
            code,
            open,
        } => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(client_cli::run_connect(
                &target,
                relay.as_deref(),
                code.as_deref(),
                open,
            ))?;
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
