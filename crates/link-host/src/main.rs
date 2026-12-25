use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use link_capture::CaptureBackend;
#[cfg(feature = "gui")]
use link_host::gui;
use link_host::{
    auth::formatted_code,
    client_cli,
    config::HostStore,
    discovery::MdnsAdvertiser,
    local_admin::LocalAdminFile,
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
        /// Start with the window minimized
        #[arg(long)]
        minimized: bool,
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
    ///
    /// Options given here are remembered; options left out keep their saved value.
    Host {
        /// Address to listen on [default: the saved one, or 0.0.0.0:8484]
        #[arg(long)]
        bind: Option<String>,
        #[arg(long)]
        tls: bool,
        #[arg(long)]
        relay: Option<String>,
        /// Screen capture backend [default: the saved one, or auto]
        #[arg(long)]
        backend: Option<String>,
        /// Let in every device that knows the pairing code, without asking (only for this run)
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
    /// Sign in to a host and print the address of its viewer
    Connect {
        /// Its address, such as 192.168.0.10 or https://my-pc:8484, or its name on the local network
        target: String,
        /// Only test whether this relay reaches the host with the pairing code given as TARGET
        #[arg(long)]
        relay: Option<String>,
        /// The pairing code; asked for when needed
        #[arg(long)]
        code: Option<String>,
        /// Open the viewer in the browser
        #[arg(long)]
        open: bool,
        /// Trust the host again after it was set up anew or its TLS was turned off
        #[arg(long)]
        forget_certificate: bool,
    },
    /// List, approve or remove devices; scan the LAN for hosts
    Devices {
        /// Look for hosts on the local network
        #[arg(long)]
        scan: bool,
        /// Show the current pairing code of the running host
        #[arg(long)]
        code: bool,
        /// Let a waiting device in: its id, its name, or `last`
        #[arg(long, value_name = "ID")]
        approve: Option<String>,
        /// Turn a waiting device away
        #[arg(long, value_name = "ID")]
        deny: Option<String>,
        /// Remove a trusted device and close its sessions: its id or its name
        #[arg(long, value_name = "ID")]
        revoke: Option<String>,
        #[arg(long)]
        config_dir: Option<PathBuf>,
    },
    /// Diagnose OS capture, input, audio, clipboard, and GPU capabilities
    Doctor,
}

/// Ctrl+C in a terminal, or `systemctl stop` / logout for a service. Both must end sessions properly,
/// otherwise a key a viewer was holding stays down on this computer.
async fn stop_requested() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Started by a double click, the app gets a console window of its own that shows nothing but the log.
/// Started from a terminal, it shares that terminal and stays attached.
#[cfg(all(windows, feature = "gui"))]
fn close_own_console() {
    use windows_sys::Win32::System::Console::{
        FreeConsole, GetConsoleProcessList, SetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE,
    };
    let mut processes = [0u32; 2];
    // SAFETY: the buffer is as long as stated, and the handles are not used after being cleared.
    unsafe {
        if GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32) == 1
            && FreeConsole() != 0
        {
            for handle in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                SetStdHandle(handle, std::ptr::null_mut());
            }
        }
    }
}

fn main() -> Result<()> {
    link_capture::enable_per_monitor_dpi_awareness();
    tls::install_default_crypto_provider();
    tracing_subscriber::fmt()
        .with_env_filter(
            // mdns_sd logs every probe at "info", which buries the pairing code.
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,mdns_sd=warn")),
        )
        .init();

    let cli = Cli::parse();
    #[cfg(all(windows, feature = "gui"))]
    if matches!(cli.command, None | Some(Commands::Gui { .. })) {
        close_own_console();
    }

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
            minimized,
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
                    minimized,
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
                    minimized,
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
                let backend = match backend {
                    Some(b) => {
                        anyhow::ensure!(
                            CaptureBackend::parse(&b).is_some(),
                            "unknown capture backend {b:?}"
                        );
                        Some(b)
                    }
                    None => None,
                };
                let store = HostStore::load_or_init(config_dir)?;
                {
                    let mut cfg = store.config.write().expect("cfg lock");
                    if let Some(bind) = bind {
                        cfg.bind = bind;
                    }
                    if tls {
                        cfg.tls = true;
                    }
                    if relay.is_some() {
                        cfg.relay_url = relay.clone();
                    }
                    if let Some(backend) = backend {
                        cfg.capture_backend = backend;
                    }
                    cfg.auto_approve_this_run = auto_approve;
                    if !share_roots.is_empty() {
                        cfg.shared_roots = share_roots;
                    }
                }
                if let Err(e) = store.save_config() {
                    tracing::warn!("these options will not be remembered: {e:#}");
                }

                let bind = store.config.read().expect("cfg").bind.clone();
                let use_tls = store.config.read().expect("cfg").tls;
                let active_relay = store.config.read().expect("cfg").relay_url.clone();
                let host_name = store.config.read().expect("cfg").host_name.clone();

                let state = AppState::new(Arc::clone(&store));
                let code = formatted_code(&state.auth.current_code());

                let addr: SocketAddr = bind
                    .parse()
                    .with_context(|| format!("cannot listen on {bind:?}; expected IP:PORT"))?;
                // Taken before announcing the host, so a busy port fails right away.
                let listener = std::net::TcpListener::bind(addr)
                    .with_context(|| format!("cannot listen on {addr}"))?;
                listener.set_nonblocking(true)?;
                let _local_admin = LocalAdminFile::publish(&state, addr, use_tls);
                client_cli::spawn_terminal_approver(Arc::clone(&state.auth));
                let _mdns = MdnsAdvertiser::start(
                    &store.identity.device_id,
                    &host_name,
                    addr,
                    use_tls,
                    env!("CARGO_PKG_VERSION"),
                );

                if let Some(relay_url) = active_relay.clone() {
                    let st = Arc::clone(&store);
                    let hub = Arc::clone(&state.remote);
                    let auth = Arc::clone(&state.auth);
                    tokio::spawn(async move {
                        run_relay_bridge(relay_url, auth, st, hub).await;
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
                        stop_requested().await;
                        remote_shutdown.shutdown_all_sessions();
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        shutdown_handle.graceful_shutdown(Some(Duration::from_millis(500)));
                    });
                    axum_server::from_tcp(listener)
                        .acceptor(acceptor)
                        .handle(handle)
                        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                        .await?;
                } else {
                    let listener = TcpListener::from_std(listener)?;
                    axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .tcp_nodelay(true)
                    .with_graceful_shutdown(async move {
                        stop_requested().await;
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
            forget_certificate,
        } => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(client_cli::run_connect(
                &target,
                relay.as_deref(),
                code.as_deref(),
                open,
                forget_certificate,
            ))?;
        }
        Commands::Devices {
            scan,
            code,
            approve,
            deny,
            revoke,
            config_dir,
        } => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(client_cli::run_devices(client_cli::DevicesOptions {
                scan,
                code,
                approve,
                deny,
                revoke,
                config_dir,
            }))?;
        }
        Commands::Doctor => {
            client_cli::run_doctor();
        }
    }

    Ok(())
}
