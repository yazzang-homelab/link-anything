pub mod gl_video;
pub mod hud;
pub mod icon;
pub mod peers;
pub mod theme;
pub mod viewer;

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::glow;
use link_capture::{diagnose_system, CaptureBackend, DoctorReport};
use link_protocol::{
    ArbitrationPolicy, ControlMessage, DisplayInfo, FileListResponse, HostPermissions, InputEvent,
    InputRole, MouseBtn, QualityPreset, TransportMode,
};
use qrcode::{Color as QrColor, QrCode};
use tokio::sync::{mpsc, oneshot};

use crate::auth::formatted_code;
use crate::client_cli::open_in_browser;
use crate::config::HostStore;
use crate::discovery::MdnsAdvertiser;
use crate::rtc::run_relay_bridge;
use crate::server::{build_router, collect_host_urls, is_tailscale_ipv4, AppState};
use crate::tls::load_or_create_tls_config;

use self::gl_video::{GlVideoRenderer, YuvColorSpace};
use self::hud::{
    format_telemetry_pill, quality_label, render_diagnostics_details, render_fullscreen_hud,
    transport_label, FullscreenHudState,
};
use self::peers::{discover_all_peers, DiscoveredPeer, PeerSource};
use self::viewer::{
    connect_remote_session, create_remote_folder, delete_remote_item, download_remote_file,
    egui_key_to_web_code, fetch_remote_dir, fetch_remote_displays, fetch_remote_roots,
    modifiers_from_egui, normalize_target_url, rename_remote_item, resolve_default_display_id,
    upload_remote_files, RemoteSessionHandle, ViewerPhase,
};

#[derive(Debug, Clone, Default)]
pub struct GuiLaunchOptions {
    pub start_host: bool,
    pub bind: Option<String>,
    pub tls: bool,
    pub relay: Option<String>,
    pub backend: Option<String>,
    pub auto_approve: bool,
    pub connect_target: Option<String>,
    pub connect_code: Option<String>,
    pub config_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Host,
    Connect,
    Files,
    Doctor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileSortMode {
    Name,
    Size,
    Modified,
}

impl FileSortMode {
    fn as_api_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Size => "size",
            Self::Modified => "mtime",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "이름순",
            Self::Size => "크기순",
            Self::Modified => "수정일순",
        }
    }
}

enum AsyncEvent {
    PeersDiscovered(Vec<DiscoveredPeer>),
    DisplaysRefreshed(Result<Vec<DisplayInfo>>),
    RootsLoaded(Result<Vec<String>>),
    DirLoaded(Result<FileListResponse>),
    FileDownloaded(Result<PathBuf>),
    FilesUploaded(Result<Vec<String>>, String),
    FolderCreated(Result<()>, String),
    ItemRenamed(Result<()>, String),
    ItemDeleted(Result<()>, String),
}

struct RunningHost {
    state: AppState,
    urls: Vec<String>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    tls_handle: Option<axum_server::Handle>,
    relay_task: Option<tokio::task::JoinHandle<()>>,
    _mdns: Option<MdnsAdvertiser>,
}

impl RunningHost {
    fn stop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.tls_handle.take() {
            handle.graceful_shutdown(Some(Duration::from_millis(500)));
        }
        if let Some(task) = self.relay_task.take() {
            task.abort();
        }
        self._mdns = None;
    }
}

impl Drop for RunningHost {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Intercepts `F11`, `Ctrl+Alt+F`, and `Escape` (when `!capture_keyboard`) BEFORE remote
/// keyboard forwarding, consuming both key-down and matching key-up events so `Ctrl`/`Alt`/`F`
/// never leak or stick on the host.
#[derive(Debug, Default)]
pub struct FullscreenHotkeyTracker {
    suppressed_keys: HashSet<egui::Key>,
    suppress_modifiers_until_released: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct HotkeyFilterResult {
    pub toggle_fullscreen: bool,
    pub exit_fullscreen: bool,
    pub suppress_text_f: bool,
}

impl FullscreenHotkeyTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn process_events(
        &mut self,
        events: Vec<egui::Event>,
        allow_fullscreen_hotkeys: bool,
        is_fullscreen: bool,
        capture_keyboard: bool,
    ) -> (Vec<egui::Event>, HotkeyFilterResult) {
        let mut out = Vec::with_capacity(events.len());
        let mut res = HotkeyFilterResult::default();

        for ev in events {
            match &ev {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } if allow_fullscreen_hotkeys && !repeat => {
                    let is_f11 = *key == egui::Key::F11;
                    let is_ctrl_alt_f = *key == egui::Key::F
                        && modifiers.ctrl
                        && modifiers.alt
                        && !modifiers.shift
                        && !modifiers.mac_cmd;
                    let is_esc_exit =
                        *key == egui::Key::Escape && is_fullscreen && !capture_keyboard;

                    if is_f11 || is_ctrl_alt_f {
                        res.toggle_fullscreen = true;
                        self.suppressed_keys.insert(*key);
                        if is_ctrl_alt_f {
                            res.suppress_text_f = true;
                            self.suppress_modifiers_until_released = true;
                        }
                        continue;
                    }
                    if is_esc_exit {
                        res.exit_fullscreen = true;
                        self.suppressed_keys.insert(*key);
                        continue;
                    }
                    out.push(ev);
                }
                egui::Event::Key {
                    key,
                    pressed: false,
                    ..
                } if self.suppressed_keys.remove(key) => {
                    // Consume matching key-up event so it never reaches remote host
                    continue;
                }
                egui::Event::Text(text)
                    if res.suppress_text_f && text.eq_ignore_ascii_case("f") =>
                {
                    continue;
                }
                _ => out.push(ev),
            }
        }

        (out, res)
    }

    pub fn should_suppress_modifiers(&mut self, current_mods: egui::Modifiers) -> bool {
        if self.suppress_modifiers_until_released {
            if !current_mods.ctrl
                && !current_mods.alt
                && !current_mods.shift
                && !current_mods.mac_cmd
            {
                self.suppress_modifiers_until_released = false;
                false
            } else {
                true
            }
        } else {
            false
        }
    }
}

pub fn run_gui(opts: GuiLaunchOptions) -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let store = HostStore::load_or_init(opts.config_dir.clone())?;

    {
        let mut cfg = store.config.write().expect("cfg lock");
        let mut modified = false;
        if let Some(b) = &opts.bind {
            cfg.bind = b.clone();
            modified = true;
        }
        if opts.tls {
            cfg.tls = true;
            modified = true;
        }
        if let Some(r) = &opts.relay {
            cfg.relay_url = Some(r.clone());
            modified = true;
        }
        if let Some(backend) = &opts.backend {
            if CaptureBackend::parse(backend).is_some() {
                cfg.capture_backend = backend.clone();
                modified = true;
            }
        }
        if opts.auto_approve {
            cfg.auto_approve = true;
            modified = true;
        }
        drop(cfg);
        if modified {
            let _ = store.save_config();
        }
    }

    let native_opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([880.0, 580.0])
            .with_title("link-anything")
            .with_app_id("link-anything")
            .with_icon(Arc::new(icon::app_icon_data())),
        ..Default::default()
    };

    let launch_opts = opts.clone();
    eframe::run_native(
        "link-anything",
        native_opts,
        Box::new(move |cc| {
            install_cjk_fonts(&cc.egui_ctx);
            theme::apply_theme(&cc.egui_ctx);
            let app =
                LinkAnythingApp::new(cc.egui_ctx.clone(), cc.gl.clone(), rt, store, launch_opts);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Failed to launch native GUI window: {e}"))?;

    Ok(())
}

struct LinkAnythingApp {
    ctx: egui::Context,
    rt: tokio::runtime::Runtime,
    store: Arc<HostStore>,
    tab: ActiveTab,
    status_toast: Option<(String, Instant)>,

    // Async bridge channel for background tasks
    async_tx: mpsc::UnboundedSender<AsyncEvent>,
    async_rx: mpsc::UnboundedReceiver<AsyncEvent>,

    // Host state
    running_host: Option<RunningHost>,
    bind_input: String,
    backend_input: String,
    relay_input: String,
    auto_approve_input: bool,
    tls_input: bool,
    permissions: HostPermissions,
    new_share_path: String,
    qr_texture: Option<egui::TextureHandle>,
    qr_url: String,
    host_error: Option<String>,

    // Peer discovery & Remote viewer state
    peers: Vec<DiscoveredPeer>,
    scanning_peers: bool,
    connect_target_input: String,
    connect_code_input: String,
    session: Option<RemoteSessionHandle>,
    gl_video: GlVideoRenderer,
    last_frame_seq: u64,
    last_codec: Option<&'static str>,
    last_hw_encoded: bool,
    last_decode_ms: f32,
    selected_display: Option<String>,
    last_session_active_display: Option<String>,
    selected_quality: QualityPreset,
    selected_transport: TransportMode,
    capture_keyboard: bool,
    viewer_focused: bool,
    hide_viewer_toolbar: bool,
    show_diagnostics_panel: bool,
    clipboard_draft: String,
    last_mouse_sent: Instant,
    prev_modifiers: egui::Modifiers,
    held_remote_keys: HashMap<egui::Key, (&'static str, String)>,
    held_remote_buttons: Vec<MouseBtn>,

    // Fullscreen & floating HUD state
    is_fullscreen: bool,
    hotkey_tracker: FullscreenHotkeyTracker,
    frame_events: Vec<egui::Event>,
    hud: FullscreenHudState,

    // Remote files tab state
    file_roots: Vec<String>,
    file_list: Option<FileListResponse>,
    files_loading: bool,
    files_error: Option<String>,
    new_folder_name: String,
    files_search: String,
    files_sort: FileSortMode,
    renaming_path: Option<String>,
    rename_draft: String,
    confirm_delete_path: Option<(String, String)>,

    // Doctor report cache
    doctor: DoctorReport,
}

impl LinkAnythingApp {
    fn new(
        ctx: egui::Context,
        gl: Option<Arc<glow::Context>>,
        rt: tokio::runtime::Runtime,
        store: Arc<HostStore>,
        opts: GuiLaunchOptions,
    ) -> Self {
        let cfg = store.config.read().expect("cfg lock").clone();
        let (async_tx, async_rx) = mpsc::unbounded_channel();

        let connect_target_input = opts.connect_target.clone().unwrap_or_default();
        let connect_code_input = opts.connect_code.clone().unwrap_or_default();
        let initial_tab = if opts.connect_target.is_some() {
            ActiveTab::Connect
        } else {
            ActiveTab::Host
        };

        let mut app = Self {
            ctx,
            rt,
            store,
            tab: initial_tab,
            status_toast: None,
            async_tx,
            async_rx,
            running_host: None,
            bind_input: cfg.bind,
            backend_input: cfg.capture_backend,
            relay_input: cfg.relay_url.unwrap_or_default(),
            auto_approve_input: cfg.auto_approve,
            tls_input: cfg.tls,
            permissions: cfg.permissions,
            new_share_path: String::new(),
            qr_texture: None,
            qr_url: String::new(),
            host_error: None,
            peers: Vec::new(),
            scanning_peers: false,
            connect_target_input,
            connect_code_input,
            session: None,
            gl_video: GlVideoRenderer::new(gl),
            last_frame_seq: 0,
            last_codec: None,
            last_hw_encoded: false,
            last_decode_ms: 0.0,
            selected_display: None,
            last_session_active_display: None,
            selected_quality: QualityPreset::Auto,
            selected_transport: TransportMode::Auto,
            capture_keyboard: true,
            viewer_focused: false,
            hide_viewer_toolbar: false,
            show_diagnostics_panel: false,
            clipboard_draft: String::new(),
            last_mouse_sent: Instant::now() - Duration::from_secs(1),
            prev_modifiers: egui::Modifiers::NONE,
            held_remote_keys: HashMap::new(),
            held_remote_buttons: Vec::new(),
            is_fullscreen: false,
            hotkey_tracker: FullscreenHotkeyTracker::new(),
            frame_events: Vec::new(),
            hud: FullscreenHudState::new(Instant::now()),
            file_roots: Vec::new(),
            file_list: None,
            files_loading: false,
            files_error: None,
            new_folder_name: String::new(),
            files_search: String::new(),
            files_sort: FileSortMode::Name,
            renaming_path: None,
            rename_draft: String::new(),
            confirm_delete_path: None,
            doctor: diagnose_system(),
        };

        app.trigger_peer_scan();
        if opts.start_host {
            app.start_host();
        }
        if opts.connect_target.is_some() {
            app.start_connect();
        }
        app
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    fn save_host_settings(&mut self) {
        {
            let mut cfg = self.store.config.write().expect("cfg lock");
            cfg.bind = self.bind_input.trim().to_string();
            cfg.capture_backend = self.backend_input.clone();
            cfg.auto_approve = self.auto_approve_input;
            cfg.tls = self.tls_input;
            let relay_trimmed = self.relay_input.trim();
            cfg.relay_url = if relay_trimmed.is_empty() {
                None
            } else {
                Some(relay_trimmed.to_string())
            };
            cfg.permissions = self.permissions.clone();
        }
        let _ = self.store.save_config();
    }

    fn start_host(&mut self) {
        if self.running_host.is_some() {
            return;
        }
        self.host_error = None;
        self.save_host_settings();

        let cfg = self.store.config.read().expect("cfg lock").clone();
        let addr: SocketAddr = match cfg.bind.parse() {
            Ok(a) => a,
            Err(e) => {
                self.host_error = Some(format!("잘못된 바인드 주소 '{}': {e}", cfg.bind));
                return;
            }
        };

        let state = AppState::new(Arc::clone(&self.store));
        let code_fmt = formatted_code(&state.auth.current_code());
        let mdns = MdnsAdvertiser::start(
            &self.store.identity.device_id,
            &cfg.host_name,
            addr.port(),
            cfg.tls,
            env!("CARGO_PKG_VERSION"),
        );

        let relay_task = cfg.relay_url.clone().map(|relay_url| {
            let st = Arc::clone(&self.store);
            let hub = Arc::clone(&state.remote);
            let raw_code = state.auth.current_code();
            self.rt.spawn(async move {
                run_relay_bridge(relay_url, raw_code, st, hub).await;
            })
        });

        let app_router = build_router(state.clone());
        let urls = collect_host_urls(addr.port(), cfg.tls);
        let urls_log = urls.clone();
        if let Some(first_url) = urls.first().cloned() {
            self.refresh_qr(&first_url);
        }

        if cfg.tls {
            let tls_cfg = match self
                .rt
                .block_on(load_or_create_tls_config(&self.store.config_dir))
            {
                Ok(c) => c,
                Err(e) => {
                    self.host_error = Some(format!("TLS 인증서 준비 실패: {e}"));
                    if let Some(t) = relay_task {
                        t.abort();
                    }
                    return;
                }
            };
            let handle = axum_server::Handle::new();
            let srv_handle = handle.clone();
            self.rt.spawn(async move {
                let _ = axum_server::bind_rustls(addr, tls_cfg)
                    .handle(srv_handle)
                    .serve(app_router.into_make_service_with_connect_info::<SocketAddr>())
                    .await;
            });
            self.running_host = Some(RunningHost {
                state,
                urls,
                shutdown_tx: None,
                tls_handle: Some(handle),
                relay_task,
                _mdns: mdns,
            });
        } else {
            let listener = match self.rt.block_on(tokio::net::TcpListener::bind(addr)) {
                Ok(l) => l,
                Err(e) => {
                    self.host_error = Some(format!("포트 바인딩 실패 ({addr}): {e}"));
                    if let Some(t) = relay_task {
                        t.abort();
                    }
                    return;
                }
            };
            let (tx, rx) = oneshot::channel::<()>();
            self.rt.spawn(async move {
                let _ = axum::serve(
                    listener,
                    app_router.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
            });
            self.running_host = Some(RunningHost {
                state,
                urls,
                shutdown_tx: Some(tx),
                tls_handle: None,
                relay_task,
                _mdns: mdns,
            });
        }

        tracing::info!(pairing_code = %code_fmt, urls = ?urls_log, "GUI host active");
        self.set_toast("호스트가 시작되었습니다.");
    }

    fn stop_host(&mut self) {
        if let Some(mut host) = self.running_host.take() {
            host.stop();
            self.set_toast("호스트를 중지했습니다.");
        }
    }

    fn refresh_qr(&mut self, url: &str) {
        self.qr_url = url.to_string();
        let Ok(code) = QrCode::new(url.as_bytes()) else {
            self.qr_texture = None;
            return;
        };
        let modules = code.width();
        let border = 2usize;
        let side = modules + border * 2;
        let mut pixels = vec![egui::Color32::WHITE; side * side];
        let dark = theme::BG_BASE;
        for y in 0..modules {
            for x in 0..modules {
                if code[(x, y)] == QrColor::Dark {
                    pixels[(y + border) * side + (x + border)] = dark;
                }
            }
        }
        let img = egui::ColorImage {
            size: [side, side],
            pixels,
        };
        self.qr_texture = Some(self.ctx.load_texture(
            "host-qr",
            img,
            egui::TextureOptions::NEAREST,
        ));
    }

    fn trigger_peer_scan(&mut self) {
        if self.scanning_peers {
            return;
        }
        self.scanning_peers = true;
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let list = discover_all_peers().await;
            let _ = tx.send(AsyncEvent::PeersDiscovered(list));
            ctx.request_repaint();
        });
    }

    fn start_connect(&mut self) {
        self.disconnect_viewer();
        self.gl_video.reset();
        self.last_frame_seq = 0;
        self.last_codec = None;
        self.last_hw_encoded = false;
        self.last_decode_ms = 0.0;
        self.selected_display = None;
        self.last_session_active_display = None;
        self.selected_quality = QualityPreset::Auto;
        self.selected_transport = TransportMode::Auto;
        self.file_roots.clear();
        self.file_list = None;
        self.files_error = None;
        self.renaming_path = None;
        self.confirm_delete_path = None;

        match connect_remote_session(
            &self.rt,
            self.ctx.clone(),
            Arc::clone(&self.store),
            self.connect_target_input.clone(),
            self.connect_code_input.clone(),
            self.selected_transport,
        ) {
            Ok(handle) => {
                self.session = Some(handle);
                self.viewer_focused = true;
            }
            Err(e) => {
                self.set_toast(format!("연결 오류: {e}"));
            }
        }
    }

    fn disconnect_viewer(&mut self) {
        self.release_all_held_remote_inputs();
        if let Some(sess) = self.session.take() {
            sess.disconnect();
        }
        self.selected_display = None;
        self.last_session_active_display = None;
        self.viewer_focused = false;
        if self.is_fullscreen {
            self.set_fullscreen(false);
        }
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        self.is_fullscreen = fullscreen;
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(fullscreen));
        if fullscreen {
            self.hud.reveal_temporarily(Instant::now());
        }
    }

    fn release_all_held_remote_inputs(&mut self) {
        let Some(sess) = &self.session else {
            self.held_remote_keys.clear();
            self.held_remote_buttons.clear();
            self.prev_modifiers = egui::Modifiers::NONE;
            return;
        };
        for (_k, (code, key_name)) in self.held_remote_keys.drain() {
            sess.send_control(ControlMessage::Input(InputEvent::Key {
                code: code.to_string(),
                key: key_name,
                down: false,
                modifiers: Default::default(),
            }));
        }
        for btn in self.held_remote_buttons.drain(..) {
            sess.send_control(ControlMessage::Input(InputEvent::MouseButton {
                button: btn,
                down: false,
            }));
        }
        sync_modifier_diff(sess, &mut self.prev_modifiers, egui::Modifiers::NONE);
    }

    fn trigger_refresh_displays(&mut self) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(token) = sess.current_token() else {
            return;
        };
        let base_url = sess.base_url.clone();
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let res = fetch_remote_displays(base_url, token).await;
            let _ = tx.send(AsyncEvent::DisplaysRefreshed(res));
            ctx.request_repaint();
        });
    }

    fn trigger_load_files(&mut self, path: Option<String>) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(token) = sess.current_token() else {
            return;
        };
        let base_url = sess.base_url.clone();
        let sort = Some(self.files_sort.as_api_str().to_string());
        let q = (!self.files_search.trim().is_empty()).then(|| self.files_search.clone());
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.files_loading = true;
        self.files_error = None;

        self.rt.spawn(async move {
            if path.is_none() {
                let roots = fetch_remote_roots(base_url.clone(), token.clone()).await;
                let _ = tx.send(AsyncEvent::RootsLoaded(roots));
            }
            let dir_res = fetch_remote_dir(base_url, token, path, sort, q).await;
            let _ = tx.send(AsyncEvent::DirLoaded(dir_res));
            ctx.request_repaint();
        });
    }

    fn trigger_download_file(&mut self, remote_path: String, filename: String) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(token) = sess.current_token() else {
            return;
        };
        let base_url = sess.base_url.clone();
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.set_toast(format!("다운로드 중: {filename}..."));
        self.rt.spawn(async move {
            let res = download_remote_file(base_url, token, remote_path, filename).await;
            let _ = tx.send(AsyncEvent::FileDownloaded(res));
            ctx.request_repaint();
        });
    }

    fn trigger_upload_files(&mut self, dir: String, files: Vec<(String, Vec<u8>)>) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(token) = sess.current_token() else {
            return;
        };
        if files.is_empty() {
            return;
        }
        let count = files.len();
        let base_url = sess.base_url.clone();
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.set_toast(format!("업로드 중: {count}개 파일..."));
        self.rt.spawn(async move {
            let res = upload_remote_files(base_url, token, dir.clone(), files).await;
            let _ = tx.send(AsyncEvent::FilesUploaded(res, dir));
            ctx.request_repaint();
        });
    }

    fn trigger_create_folder(&mut self, dir: String, name: String) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(token) = sess.current_token() else {
            return;
        };
        let base_url = sess.base_url.clone();
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let res = create_remote_folder(base_url, token, dir.clone(), name).await;
            let _ = tx.send(AsyncEvent::FolderCreated(res, dir));
            ctx.request_repaint();
        });
    }

    fn trigger_rename_item(&mut self, path: String, new_name: String, current_dir: String) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(token) = sess.current_token() else {
            return;
        };
        let base_url = sess.base_url.clone();
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let res = rename_remote_item(base_url, token, path, new_name).await;
            let _ = tx.send(AsyncEvent::ItemRenamed(res, current_dir));
            ctx.request_repaint();
        });
    }

    fn trigger_delete_item(&mut self, path: String, current_dir: String) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(token) = sess.current_token() else {
            return;
        };
        let base_url = sess.base_url.clone();
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let res = delete_remote_item(base_url, token, path).await;
            let _ = tx.send(AsyncEvent::ItemDeleted(res, current_dir));
            ctx.request_repaint();
        });
    }

    fn drain_async_events(&mut self) {
        while let Ok(ev) = self.async_rx.try_recv() {
            match ev {
                AsyncEvent::PeersDiscovered(list) => {
                    self.peers = list;
                    self.scanning_peers = false;
                }
                AsyncEvent::DisplaysRefreshed(res) => match res {
                    Ok(displays) => {
                        if let Some(sess) = &self.session {
                            sess.update_displays(displays.clone());
                        }
                        self.selected_display =
                            resolve_default_display_id(&displays, self.selected_display.as_deref());
                        self.set_toast(format!("디스플레이 {}개 새로고침 완료", displays.len()));
                    }
                    Err(e) => self.set_toast(format!("디스플레이 조회 실패: {e}")),
                },
                AsyncEvent::RootsLoaded(res) => match res {
                    Ok(roots) => self.file_roots = roots,
                    Err(e) => self.files_error = Some(e.to_string()),
                },
                AsyncEvent::DirLoaded(res) => {
                    self.files_loading = false;
                    match res {
                        Ok(list) => {
                            self.file_list = Some(list);
                            self.files_error = None;
                        }
                        Err(e) => self.files_error = Some(e.to_string()),
                    }
                }
                AsyncEvent::FileDownloaded(res) => match res {
                    Ok(path) => self.set_toast(format!("저장 완료: {}", path.display())),
                    Err(e) => self.set_toast(format!("다운로드 실패: {e}")),
                },
                AsyncEvent::FilesUploaded(res, dir) => match res {
                    Ok(paths) => {
                        self.set_toast(format!("업로드 완료: {}개 파일", paths.len()));
                        self.trigger_load_files(Some(dir));
                    }
                    Err(e) => self.set_toast(format!("업로드 실패: {e}")),
                },
                AsyncEvent::FolderCreated(res, dir) => match res {
                    Ok(()) => {
                        self.new_folder_name.clear();
                        self.set_toast("새 폴더를 생성했습니다.");
                        self.trigger_load_files(Some(dir));
                    }
                    Err(e) => self.set_toast(format!("폴더 생성 실패: {e}")),
                },
                AsyncEvent::ItemRenamed(res, dir) => match res {
                    Ok(()) => {
                        self.renaming_path = None;
                        self.rename_draft.clear();
                        self.set_toast("이름을 변경했습니다.");
                        self.trigger_load_files(Some(dir));
                    }
                    Err(e) => self.set_toast(format!("이름 변경 실패: {e}")),
                },
                AsyncEvent::ItemDeleted(res, dir) => match res {
                    Ok(()) => {
                        self.confirm_delete_path = None;
                        self.set_toast("항목을 삭제했습니다.");
                        self.trigger_load_files(Some(dir));
                    }
                    Err(e) => self.set_toast(format!("삭제 실패: {e}")),
                },
            }
        }

        let clip_text = self.session.as_ref().and_then(|sess| {
            sess.clipboard_from_host
                .lock()
                .ok()
                .and_then(|mut g| g.take())
        });
        if let Some(txt) = clip_text {
            self.clipboard_draft = txt.clone();
            self.ctx.copy_text(txt);
            self.set_toast("호스트 클립보드를 로컬 클립보드로 복사했습니다.");
        }
    }

    fn is_viewer_connected(&self) -> bool {
        self.session
            .as_ref()
            .and_then(|s| {
                s.phase
                    .lock()
                    .ok()
                    .map(|g| matches!(*g, ViewerPhase::Connected(_)))
            })
            .unwrap_or(false)
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(
                egui::RichText::new("link-anything")
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(12.0);

            let tabs = [
                (ActiveTab::Host, "호스트 (내 화면 공유)"),
                (ActiveTab::Connect, "원격 연결 (뷰어)"),
                (ActiveTab::Files, "원격 파일"),
                (ActiveTab::Doctor, "시스템 진단"),
            ];
            for (t, label) in tabs {
                if ui.selectable_label(self.tab == t, label).clicked() {
                    self.tab = t;
                    if t == ActiveTab::Files && self.file_list.is_none() && !self.files_loading {
                        self.trigger_load_files(None);
                    }
                    if t == ActiveTab::Doctor {
                        self.doctor = diagnose_system();
                    }
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.running_host.is_some() {
                    theme::status_indicator(ui, "호스트 활성", theme::STATUS_OK);
                } else {
                    theme::status_indicator(ui, "호스트 대기", theme::TEXT_SECONDARY);
                }

                if let Some((msg, at)) = &self.status_toast {
                    if at.elapsed() < Duration::from_secs(6) {
                        ui.separator();
                        ui.label(egui::RichText::new(msg).color(theme::ACCENT_CYAN));
                    }
                }
            });
        });
    }

    fn render_host_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("host_scroll")
            .show(ui, |ui| {
                let two_col = ui.available_width() >= 920.0;
                if two_col {
                    ui.columns(2, |cols| {
                        self.render_host_left_column(&mut cols[0]);
                        self.render_host_right_column(&mut cols[1]);
                    });
                } else {
                    self.render_host_left_column(ui);
                    ui.add_space(10.0);
                    self.render_host_right_column(ui);
                }
            });
    }

    fn render_host_left_column(&mut self, ui: &mut egui::Ui) {
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("호스트 제어");
                ui.add_space(12.0);
                if self.running_host.is_some() {
                    if ui.add(theme::danger_button("호스트 중지")).clicked() {
                        self.stop_host();
                    }
                } else if ui.add(theme::primary_button("호스트 시작")).clicked() {
                    self.start_host();
                }
            });

            if let Some(err) = &self.host_error {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(err).color(theme::STATUS_ERR));
            }

            ui.add_space(8.0);
            let running = self.running_host.is_some();
            ui.add_enabled_ui(!running, |ui| {
                egui::Grid::new("host_cfg_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("바인드 주소:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.bind_input).desired_width(210.0),
                        );
                        ui.end_row();

                        ui.label("캡처 백엔드:");
                        egui::ComboBox::from_id_salt("backend_combo")
                            .selected_text(&self.backend_input)
                            .show_ui(ui, |ui| {
                                for opt in ["auto", "portal", "x11", "headless"] {
                                    ui.selectable_value(
                                        &mut self.backend_input,
                                        opt.to_string(),
                                        opt,
                                    );
                                }
                            });
                        ui.end_row();

                        ui.label("릴레이 URL (선택):");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.relay_input)
                                .hint_text("wss://relay.example.com/ws/relay")
                                .desired_width(240.0),
                        );
                        ui.end_row();

                        ui.label("보안:");
                        ui.checkbox(&mut self.tls_input, "HTTPS (TLS)");
                        ui.end_row();
                    });
            });

            ui.add_space(4.0);
            if ui
                .checkbox(
                    &mut self.auto_approve_input,
                    "페어링 코드 일치 시 자동 승인 (Auto-approve)",
                )
                .changed()
            {
                self.save_host_settings();
            }
        });

        ui.add_space(10.0);
        theme::card_frame().show(ui, |ui| {
            ui.heading("권한 설정");
            ui.add_space(4.0);
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .checkbox(&mut self.permissions.allow_remote, "원격 제어")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.permissions.allow_files, "파일 읽기")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.permissions.allow_file_write, "파일 쓰기/삭제")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.permissions.allow_clipboard, "클립보드 동기화")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.permissions.allow_audio, "오디오 스트리밍")
                    .changed();
            });
            if changed {
                self.save_host_settings();
            }
        });

        ui.add_space(10.0);
        theme::card_frame().show(ui, |ui| {
            ui.heading("공유 루트 폴더");
            let roots = self.store.shared_roots();
            let mut remove_idx = None;
            for (idx, r) in roots.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.monospace(r.to_string_lossy().as_ref());
                    if roots.len() > 1 && ui.small_button("제거").clicked() {
                        remove_idx = Some(idx);
                    }
                });
            }
            if let Some(idx) = remove_idx {
                let mut cfg = self.store.config.write().expect("cfg lock");
                if idx < cfg.shared_roots.len() {
                    cfg.shared_roots.remove(idx);
                }
                drop(cfg);
                let _ = self.store.save_config();
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_share_path)
                        .hint_text("추가할 폴더 경로")
                        .desired_width(280.0),
                );
                if ui.button("폴더 추가").clicked() {
                    let p = PathBuf::from(self.new_share_path.trim());
                    if p.is_dir() {
                        {
                            let mut cfg = self.store.config.write().expect("cfg lock");
                            if !cfg.shared_roots.contains(&p) {
                                cfg.shared_roots.push(p);
                            }
                        }
                        let _ = self.store.save_config();
                        self.new_share_path.clear();
                        self.set_toast("공유 폴더를 추가했습니다.");
                    } else {
                        self.set_toast("유효한 디렉터리 경로가 아닙니다.");
                    }
                }
            });
        });
    }

    fn render_host_right_column(&mut self, ui: &mut egui::Ui) {
        let active_host = self.running_host.as_ref().map(|h| {
            (
                Arc::clone(&h.state.auth),
                Arc::clone(&h.state.remote),
                h.urls.clone(),
            )
        });

        let mut next_qr_url: Option<String> = None;
        let mut toast_msg: Option<String> = None;

        if let Some((auth_arc, remote_arc, urls)) = active_host {
            let raw_code = auth_arc.current_code();
            let code_fmt = formatted_code(&raw_code);
            let pending = auth_arc.pending_approvals();

            theme::card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("10자리 페어링 코드").color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&code_fmt)
                                    .size(26.0)
                                    .monospace()
                                    .strong()
                                    .color(theme::ACCENT_CYAN),
                            );
                            if ui.button("복사").clicked() {
                                ui.ctx().copy_text(code_fmt.clone());
                                toast_msg = Some("페어링 코드를 복사했습니다.".into());
                            }
                            if ui.button("재발급").clicked() {
                                let _ = auth_arc.rotate_code();
                                toast_msg = Some("새 페어링 코드를 발급했습니다.".into());
                            }
                        });

                        ui.add_space(8.0);
                        ui.label(egui::RichText::new("접속 URL").color(theme::TEXT_SECONDARY));
                        for url in &urls {
                            let tag = url_network_tag(url);
                            ui.horizontal_wrapped(|ui| {
                                theme::pill_badge(ui, tag, theme::STATUS_OK, theme::BG_ELEVATED);
                                ui.monospace(url);
                                if ui.small_button("복사").clicked() {
                                    ui.ctx().copy_text(url.clone());
                                    toast_msg = Some(format!("복사됨: {url}"));
                                }
                                if ui.small_button("브라우저").clicked() {
                                    open_in_browser(url);
                                }
                                if ui.small_button("QR").clicked() {
                                    next_qr_url = Some(url.clone());
                                }
                            });
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(qr) = &self.qr_texture {
                            ui.vertical(|ui| {
                                ui.image((qr.id(), egui::vec2(132.0, 132.0)));
                                ui.label(
                                    egui::RichText::new(format!("QR: {}", self.qr_url))
                                        .small()
                                        .color(theme::TEXT_SECONDARY),
                                );
                            });
                        }
                    });
                });
            });

            if !pending.is_empty() {
                ui.add_space(10.0);
                theme::warn_frame().show(ui, |ui| {
                    ui.heading(
                        egui::RichText::new("승인 대기 중인 연결 요청").color(theme::STATUS_WARN),
                    );
                    for req in pending {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!(
                                "{} ({:?}) — IP: {}",
                                req.device_name, req.os, req.remote_addr
                            ));
                            if ui.add(theme::success_button("승인")).clicked() {
                                let _ = auth_arc.decide_approval(&req.request_id, true);
                                toast_msg =
                                    Some(format!("{} 연결을 승인했습니다.", req.device_name));
                            }
                            if ui.add(theme::danger_button("거부")).clicked() {
                                let _ = auth_arc.decide_approval(&req.request_id, false);
                                toast_msg =
                                    Some(format!("{} 연결을 거부했습니다.", req.device_name));
                            }
                        });
                    }
                });
            }

            // Active Connected Viewers & Input Arbitration Panel
            ui.add_space(10.0);
            let summary = remote_arc.sessions_summary();
            theme::card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.heading(format!("활성 연결 뷰어 ({})", summary.viewers.len()));
                    let is_hw = summary.encoder_backend != "openh264"
                        && !summary.encoder_backend.is_empty();
                    theme::pill_badge(
                        ui,
                        &format!(
                            "Encoder: {}{}",
                            summary.encoder_backend,
                            if is_hw { " (HW)" } else { " (SW)" }
                        ),
                        if is_hw {
                            theme::STATUS_OK
                        } else {
                            theme::ACCENT_CYAN
                        },
                        theme::BG_ELEVATED,
                    );
                    theme::pill_badge(
                        ui,
                        &format!("Capture: {}", summary.capture_backend),
                        theme::TEXT_SECONDARY,
                        theme::BG_ELEVATED,
                    );
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("입력 중재 정책:").color(theme::TEXT_SECONDARY));
                    for (pol, label) in [
                        (ArbitrationPolicy::Shared, "Shared (공동 제어)"),
                        (ArbitrationPolicy::SingleLock, "Single Lock (단독 잠금)"),
                        (
                            ArbitrationPolicy::HostPriority,
                            "Host Priority (호스트 우선)",
                        ),
                    ] {
                        if ui.selectable_label(summary.policy == pol, label).clicked()
                            && summary.policy != pol
                        {
                            remote_arc.set_policy(pol);
                            toast_msg = Some(format!("중재 정책을 {label} 로 변경했습니다."));
                        }
                    }
                });

                ui.add_space(6.0);
                if summary.viewers.is_empty() {
                    ui.label(
                        egui::RichText::new("현재 연결된 원격 뷰어가 없습니다.")
                            .color(theme::TEXT_MUTED),
                    );
                } else {
                    for v in &summary.viewers {
                        theme::sub_card_frame().show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("{} ({:?})", v.device_name, v.os))
                                        .strong(),
                                );
                                theme::pill_badge(
                                    ui,
                                    &v.transport,
                                    theme::ACCENT_CYAN,
                                    theme::BG_BASE,
                                );
                                theme::pill_badge(
                                    ui,
                                    &v.display_id,
                                    theme::TEXT_SECONDARY,
                                    theme::BG_BASE,
                                );
                                let rtt = v
                                    .rtt_ms
                                    .map(|r| format!("{r}ms"))
                                    .unwrap_or_else(|| "--".into());
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{:.0}fps · {}kbps · RTT {rtt} · drop {}",
                                        v.fps, v.bitrate_kbps, v.dropped_frames
                                    ))
                                    .small()
                                    .monospace()
                                    .color(theme::TEXT_SECONDARY),
                                );
                            });

                            ui.horizontal_wrapped(|ui| {
                                let (role_lbl, role_col) = match v.role {
                                    InputRole::Controller => ("Controller", theme::STATUS_OK),
                                    InputRole::ViewOnly => ("View-Only", theme::STATUS_WARN),
                                };
                                theme::pill_badge(ui, role_lbl, role_col, theme::BG_BASE);
                                if v.has_input_lock {
                                    theme::pill_badge(
                                        ui,
                                        "LOCK",
                                        theme::ACCENT_PURPLE,
                                        theme::BG_BASE,
                                    );
                                }

                                let toggle_role = if v.role == InputRole::Controller {
                                    InputRole::ViewOnly
                                } else {
                                    InputRole::Controller
                                };
                                let role_btn_lbl = if v.role == InputRole::Controller {
                                    "View-Only로 전환"
                                } else {
                                    "Controller로 전환"
                                };
                                if ui.small_button(role_btn_lbl).clicked() {
                                    let _ = remote_arc.set_viewer_role(
                                        &v.session_id,
                                        toggle_role,
                                        None,
                                    );
                                }

                                if summary.policy == ArbitrationPolicy::SingleLock
                                    && v.role == InputRole::Controller
                                {
                                    let lock_lbl = if v.has_input_lock {
                                        "Lock 해제"
                                    } else {
                                        "Grant Lock"
                                    };
                                    if ui.small_button(lock_lbl).clicked() {
                                        let _ = remote_arc.set_viewer_role(
                                            &v.session_id,
                                            InputRole::Controller,
                                            Some(!v.has_input_lock),
                                        );
                                    }
                                }

                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("Kick")
                                                .small()
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(theme::BTN_DANGER),
                                    )
                                    .clicked()
                                    && remote_arc.kick_viewer(&v.session_id)
                                {
                                    toast_msg =
                                        Some(format!("{} 세션을 추방했습니다.", v.device_name));
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                }
            });

            if let Some(url) = next_qr_url {
                self.refresh_qr(&url);
            }
            ui.add_space(10.0);
        }

        let active_auth = self
            .running_host
            .as_ref()
            .map(|h| Arc::clone(&h.state.auth));
        let mut revoke_target: Option<(String, String)> = None;
        theme::card_frame().show(ui, |ui| {
            ui.heading("신뢰된 기기");
            let trusted = self
                .store
                .trusted_devices
                .read()
                .expect("trusted lock")
                .clone();
            if trusted.is_empty() {
                ui.label(
                    egui::RichText::new("등록된 신뢰 기기가 없습니다.")
                        .color(theme::TEXT_SECONDARY),
                );
            } else {
                for dev in trusted {
                    ui.horizontal(|ui| {
                        let fp_short = &dev.fingerprint[..12.min(dev.fingerprint.len())];
                        ui.label(format!("{} ({:?}) — {}", dev.name, dev.os, fp_short));
                        if ui.small_button("권한 해제").clicked() {
                            revoke_target = Some((dev.device_id, dev.name));
                        }
                    });
                }
            }
        });
        if let Some((dev_id, dev_name)) = revoke_target {
            if let Some(auth) = active_auth {
                auth.revoke_device(&dev_id);
            } else {
                if let Ok(mut list) = self.store.trusted_devices.write() {
                    list.retain(|d| d.device_id != dev_id);
                }
                let _ = self.store.save_trusted();
            }
            toast_msg = Some(format!("{dev_name} 권한을 해제했습니다."));
        }
        if let Some(msg) = toast_msg {
            self.set_toast(msg);
        }
    }

    fn render_connect_tab(&mut self, ui: &mut egui::Ui, fullscreen_immersive: bool) {
        let phase = self
            .session
            .as_ref()
            .and_then(|s| s.phase.lock().ok().map(|g| g.clone()))
            .unwrap_or(ViewerPhase::Disconnected);
        let is_connected = matches!(phase, ViewerPhase::Connected(_));

        if !fullscreen_immersive && (!is_connected || !self.hide_viewer_toolbar) {
            theme::card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("호스트 주소:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.connect_target_input)
                            .hint_text("100.x.y.z 또는 http://192.168.0.10:8484")
                            .desired_width(240.0),
                    );
                    ui.label("페어링 코드:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.connect_code_input)
                            .hint_text("12345-67890 (등록 기기 생략 가능)")
                            .desired_width(170.0),
                    );

                    if self.session.is_some() {
                        if ui.add(theme::danger_button("연결 끊기")).clicked() {
                            self.disconnect_viewer();
                        }
                    } else if ui.add(theme::primary_button("연결")).clicked() {
                        self.start_connect();
                    }

                    if ui.button("브라우저 PWA (WebRTC H.264)").clicked() {
                        if let Ok(base) = normalize_target_url(&self.connect_target_input) {
                            let url = if let Some(tk) =
                                self.session.as_ref().and_then(|s| s.current_token())
                            {
                                format!("{base}/#token={tk}")
                            } else {
                                base
                            };
                            open_in_browser(&url);
                        } else {
                            self.set_toast("먼저 호스트 주소를 입력하세요.");
                        }
                    }
                });
            });
        }

        match &phase {
            ViewerPhase::Disconnected => {
                ui.add_space(10.0);
                self.render_peer_discovery_panel(ui);
            }
            ViewerPhase::Connecting(url) => {
                ui.add_space(10.0);
                theme::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("{url} 에 연결 중..."));
                    });
                });
                ui.add_space(10.0);
                self.render_peer_discovery_panel(ui);
            }
            ViewerPhase::WaitingApproval { request_id } => {
                ui.add_space(10.0);
                theme::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!(
                            "호스트에서 연결 승인을 기다리는 중... (요청 ID: {request_id})"
                        ));
                    });
                });
            }
            ViewerPhase::Error(msg) => {
                ui.add_space(10.0);
                theme::card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("연결 오류: {msg}")).color(theme::STATUS_ERR),
                    );
                });
                ui.add_space(10.0);
                self.render_peer_discovery_panel(ui);
            }
            ViewerPhase::Connected(info) => {
                if !fullscreen_immersive {
                    ui.add_space(6.0);
                    self.render_remote_toolbar(ui, info);
                    ui.add_space(6.0);
                }
                self.render_remote_canvas(ui, fullscreen_immersive);
            }
        }
    }

    fn render_peer_discovery_panel(&mut self, ui: &mut egui::Ui) {
        let mut quick_connect: Option<String> = None;
        let mut selected_target: Option<String> = None;
        let mut rescan_clicked = false;

        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("주변 기기 및 Tailscale 피어");
                ui.add_space(8.0);
                if self.scanning_peers {
                    ui.spinner();
                    ui.label("스캔 중...");
                } else if ui.button("다시 스캔").clicked() {
                    rescan_clicked = true;
                }
            });
            ui.add_space(6.0);

            if self.peers.is_empty() && !self.scanning_peers {
                ui.label(
                    egui::RichText::new(
                        "발견된 LAN / Tailscale 피어가 없습니다. 위 입력창에 IP를 직접 입력하세요.",
                    )
                    .color(theme::TEXT_SECONDARY),
                );
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("peers_scroll")
                    .max_height(400.0)
                    .show(ui, |ui| {
                        for peer in &self.peers {
                            ui.horizontal(|ui| {
                                let (dot, state_text) = if peer.host_running {
                                    (theme::STATUS_OK, "호스트 실행 중")
                                } else if peer.online_tailscale {
                                    (theme::STATUS_WARN, "온라인 (포트 대기)")
                                } else {
                                    (theme::TEXT_MUTED, "오프라인")
                                };

                                ui.label(egui::RichText::new("●").color(dot));
                                let src = match peer.source {
                                    PeerSource::LanMdns => "LAN",
                                    PeerSource::Tailscale => "Tailscale",
                                };
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} ({:?} · {src})",
                                        peer.name, peer.os
                                    ))
                                    .strong(),
                                );
                                ui.monospace(format!("{}:{}", peer.address, peer.port));
                                ui.label(egui::RichText::new(state_text).small().color(dot));
                                if let Some(v) = &peer.host_version {
                                    ui.label(
                                        egui::RichText::new(format!("v{v}"))
                                            .small()
                                            .color(theme::TEXT_SECONDARY),
                                    );
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("바로 연결").clicked() {
                                            quick_connect = Some(peer.url());
                                        }
                                        if ui.small_button("선택").clicked() {
                                            selected_target = Some(peer.url());
                                        }
                                    },
                                );
                            });
                            ui.separator();
                        }
                    });
            }
        });

        if rescan_clicked {
            self.trigger_peer_scan();
        }
        if let Some(target) = selected_target {
            self.connect_target_input = target;
        }
        if let Some(target) = quick_connect {
            self.connect_target_input = target;
            self.start_connect();
        }
    }

    fn render_remote_toolbar(&mut self, ui: &mut egui::Ui, info: &link_protocol::HostInfo) {
        let Some(sess) = &self.session else {
            return;
        };
        let mut toast_msg: Option<&'static str> = None;
        let mut refresh_displays_clicked = false;
        let mut enter_fullscreen = false;
        let mut next_display: Option<String> = None;
        let mut next_quality: Option<QualityPreset> = None;
        let mut next_transport: Option<TransportMode> = None;
        let mut req_lock = false;
        let mut rel_lock = false;

        let displays = {
            let live = sess.current_displays();
            if live.is_empty() {
                info.displays.clone()
            } else {
                live
            }
        };
        let resolved_disp = resolve_default_display_id(&displays, self.selected_display.as_deref());
        if self.selected_display.is_none() {
            self.selected_display = resolved_disp.clone();
        }

        let stats = sess.stats.lock().ok().and_then(|g| g.clone());
        let session_state = sess.current_session_state();

        theme::card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format!("🖥 {} ({:?})", info.name, info.os)).strong());

                if !displays.is_empty() {
                    let current_id = resolved_disp
                        .clone()
                        .unwrap_or_else(|| displays[0].id.clone());
                    let current_label = displays
                        .iter()
                        .find(|d| d.id == current_id)
                        .map(|d| format!("{} ({}x{})", d.name, d.width, d.height))
                        .unwrap_or_else(|| current_id.clone());

                    egui::ComboBox::from_id_salt("viewer_disp_combo")
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            for d in &displays {
                                let label = if d.primary {
                                    format!("★ {} ({}x{})", d.name, d.width, d.height)
                                } else {
                                    format!("{} ({}x{})", d.name, d.width, d.height)
                                };
                                if ui.selectable_label(current_id == d.id, label).clicked() {
                                    next_display = Some(d.id.clone());
                                }
                            }
                        });
                }

                if ui
                    .small_button("🔄")
                    .on_hover_text("디스플레이 목록 새로고침")
                    .clicked()
                {
                    refresh_displays_clicked = true;
                }

                egui::ComboBox::from_id_salt("viewer_transport_combo")
                    .selected_text(transport_label(self.selected_transport))
                    .show_ui(ui, |ui| {
                        for mode in [
                            TransportMode::Auto,
                            TransportMode::WsH264,
                            TransportMode::WsTile,
                            TransportMode::WsMjpeg,
                        ] {
                            if ui
                                .selectable_label(
                                    self.selected_transport == mode,
                                    transport_label(mode),
                                )
                                .clicked()
                            {
                                next_transport = Some(mode);
                            }
                        }
                    });

                egui::ComboBox::from_id_salt("viewer_qual_combo")
                    .selected_text(quality_label(self.selected_quality))
                    .show_ui(ui, |ui| {
                        for q in [
                            QualityPreset::Auto,
                            QualityPreset::Crisp,
                            QualityPreset::Balanced,
                            QualityPreset::Low,
                        ] {
                            if ui
                                .selectable_label(self.selected_quality == q, quality_label(q))
                                .clicked()
                            {
                                next_quality = Some(q);
                            }
                        }
                    });

                // Input arbitration status & lock request/release
                if let Some(ss) = &session_state {
                    let (role_lbl, role_col) = match ss.role {
                        InputRole::ViewOnly => ("View-Only", theme::STATUS_WARN),
                        InputRole::Controller => {
                            if ss.policy == ArbitrationPolicy::SingleLock {
                                if ss.lock_holder.as_deref() == Some(ss.session_id.as_str()) {
                                    ("Controller (Lock)", theme::STATUS_OK)
                                } else {
                                    ("Controller (대기)", theme::STATUS_ERR)
                                }
                            } else {
                                ("Controller", theme::STATUS_OK)
                            }
                        }
                    };
                    theme::pill_badge(ui, role_lbl, role_col, theme::BG_ELEVATED);
                    if ss.role == InputRole::Controller
                        && ss.policy == ArbitrationPolicy::SingleLock
                    {
                        let has_lock = ss.lock_holder.as_deref() == Some(ss.session_id.as_str());
                        if has_lock {
                            if ui.small_button("잠금 해제").clicked() {
                                rel_lock = true;
                            }
                        } else if ui.small_button("제어권 요청").clicked() {
                            req_lock = true;
                        }
                    }
                }

                if ui.small_button("한/영").clicked() {
                    sess.send_control(ControlMessage::ToggleIme);
                }
                if ui.small_button("Ctrl+C").clicked() {
                    send_key_combo(sess, &["ControlLeft", "KeyC"]);
                }
                if ui.small_button("Ctrl+V").clicked() {
                    send_key_combo(sess, &["ControlLeft", "KeyV"]);
                }
                if ui.small_button("Alt+Tab").clicked() {
                    send_key_combo(sess, &["AltLeft", "Tab"]);
                }
                if ui.small_button("Win").clicked() {
                    send_key_combo(sess, &["MetaLeft"]);
                }

                ui.checkbox(&mut self.capture_keyboard, "키보드 캡처");

                if ui.small_button("클립보드←").clicked() {
                    sess.send_control(ControlMessage::ClipboardGet);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.clipboard_draft)
                        .hint_text("클립보드 텍스트")
                        .desired_width(120.0),
                );
                if ui.small_button("→전송").clicked() && !self.clipboard_draft.is_empty() {
                    sess.send_control(ControlMessage::ClipboardSet {
                        text: self.clipboard_draft.clone(),
                    });
                    toast_msg = Some("클립보드 텍스트를 원격 호스트로 보냈습니다.");
                }

                // Clickable diagnostics pill
                let telem =
                    format_telemetry_pill(stats.as_ref(), self.last_codec, self.last_hw_encoded);
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(telem)
                                .small()
                                .monospace()
                                .color(theme::ACCENT_CYAN),
                        )
                        .fill(theme::BG_ELEVATED),
                    )
                    .on_hover_text("클릭하여 상세 스트림 진단 열기/닫기")
                    .clicked()
                {
                    self.show_diagnostics_panel = !self.show_diagnostics_panel;
                }

                if ui.add(theme::primary_button("⛶ 전체화면 (F11)")).clicked() {
                    enter_fullscreen = true;
                }

                let toggle_lbl = if self.hide_viewer_toolbar {
                    "연결 바 펼치기"
                } else {
                    "연결 바 접기"
                };
                if ui.small_button(toggle_lbl).clicked() {
                    self.hide_viewer_toolbar = !self.hide_viewer_toolbar;
                }
            });

            if self.show_diagnostics_panel {
                ui.add_space(6.0);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    render_diagnostics_details(
                        ui,
                        stats.as_ref(),
                        session_state.as_ref(),
                        self.last_codec,
                        self.last_hw_encoded,
                        self.last_decode_ms,
                    );
                    ui.separator();
                    ui.label(
                        egui::RichText::new("색공간:")
                            .small()
                            .color(theme::TEXT_SECONDARY),
                    );
                    let mut cs = self.gl_video.color_space();
                    if ui
                        .selectable_label(cs == YuvColorSpace::Bt601Limited, "BT.601")
                        .clicked()
                    {
                        cs = YuvColorSpace::Bt601Limited;
                        self.gl_video.set_color_space(cs);
                    }
                    if ui
                        .selectable_label(cs == YuvColorSpace::Bt709Limited, "BT.709")
                        .clicked()
                    {
                        cs = YuvColorSpace::Bt709Limited;
                        self.gl_video.set_color_space(cs);
                    }
                });
            }
        });

        if let Some(id) = next_display {
            self.selected_display = Some(id.clone());
            self.last_session_active_display = Some(id.clone());
            sess.select_display(id);
        }
        if let Some(mode) = next_transport {
            self.selected_transport = mode;
            sess.switch_transport(mode);
        }
        if let Some(q) = next_quality {
            self.selected_quality = q;
            sess.set_quality(q);
        }
        if req_lock {
            sess.request_input_control();
        }
        if rel_lock {
            sess.release_input_control();
        }
        if refresh_displays_clicked {
            self.trigger_refresh_displays();
        }
        if enter_fullscreen {
            self.set_fullscreen(true);
        }
        if let Some(msg) = toast_msg {
            self.set_toast(msg);
        }
    }

    fn render_remote_canvas(&mut self, ui: &mut egui::Ui, fullscreen_immersive: bool) {
        let Some(sess_ref) = self.session.as_ref() else {
            return;
        };
        let frame_snapshot = sess_ref.latest_frame.lock().ok().and_then(|g| g.clone());

        if let Some(frame) = frame_snapshot {
            if frame.seq != self.last_frame_seq {
                self.last_frame_seq = frame.seq;
                self.last_codec = Some(frame.codec);
                self.last_hw_encoded = frame.hw_encoded;
                self.last_decode_ms = frame.decode_ms;
                self.gl_video
                    .update_frame(&self.ctx, frame.seq, &frame.data);
            }
        }

        let avail = ui.available_size();
        let (outer_rect, response) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
        let bg_color = if fullscreen_immersive {
            egui::Color32::BLACK
        } else {
            egui::Color32::from_rgb(7, 10, 16)
        };
        let rounding = if fullscreen_immersive { 0.0 } else { 6.0 };
        ui.painter().rect_filled(outer_rect, rounding, bg_color);

        let Some(video_dims) = self.gl_video.video_size() else {
            ui.painter().text(
                outer_rect.center(),
                egui::Align2::CENTER_CENTER,
                "원격 화면 프레임 수신 중...",
                egui::FontId::proportional(16.0),
                theme::TEXT_SECONDARY,
            );
            return;
        };

        let tex_size = egui::vec2(video_dims[0] as f32, video_dims[1] as f32);
        let img_rect = fit_aspect_rect(outer_rect, tex_size);
        self.gl_video.paint(ui, img_rect);

        let hud_visible = self.hud.visible;
        let hud_rect = self.hud.hud_rect;
        let pointer_over_foreground = |pos: egui::Pos2| -> bool {
            let over_hud = hud_visible
                && hud_rect
                    .map(|r| r.expand(6.0).contains(pos))
                    .unwrap_or(false);
            ui.ctx().memory(|m| m.any_popup_open())
                || over_hud
                || ui
                    .ctx()
                    .layer_id_at(pos)
                    .map(|l| l.order != egui::Order::Background)
                    .unwrap_or(false)
        };

        if (response.clicked() || response.drag_started())
            && !ui.ctx().memory(|m| m.any_popup_open())
        {
            self.viewer_focused = true;
        }

        let window_focused = ui.ctx().input(|i| i.focused);
        if !window_focused || !self.viewer_focused || !self.capture_keyboard {
            self.release_all_held_remote_inputs();
        }

        let events = std::mem::take(&mut self.frame_events);

        let cur_mods = ui.ctx().input(|i| i.modifiers);
        let raw_hover = ui.ctx().input(|i| i.pointer.hover_pos());
        let hovered = raw_hover.filter(|p| {
            img_rect.contains(*p)
                && !pointer_over_foreground(*p)
                && (response.hovered() || response.dragged())
        });

        let Some(ctrl_tx) = self.session.as_ref().map(|s| s.control_tx.clone()) else {
            return;
        };

        if let Some(pos) = hovered {
            if self.last_mouse_sent.elapsed() >= Duration::from_millis(16) {
                let (nx, ny) = normalize_pos_in_rect(pos, img_rect);
                let _ = ctrl_tx.send(ControlMessage::Input(InputEvent::MouseMoveAbs {
                    x: nx,
                    y: ny,
                    display_id: self.selected_display.clone(),
                }));
                self.last_mouse_sent = Instant::now();
            }
        }

        let wants_kb = ui.ctx().wants_keyboard_input();
        let suppress_mods = self.hotkey_tracker.should_suppress_modifiers(cur_mods);

        for ev in events {
            match ev {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    let mapped = match button {
                        egui::PointerButton::Primary => Some(MouseBtn::Left),
                        egui::PointerButton::Secondary => Some(MouseBtn::Right),
                        egui::PointerButton::Middle => Some(MouseBtn::Middle),
                        _ => None,
                    };
                    let blocked = pointer_over_foreground(pos);
                    if img_rect.contains(pos) && !blocked {
                        let (nx, ny) = normalize_pos_in_rect(pos, img_rect);
                        let _ = ctrl_tx.send(ControlMessage::Input(InputEvent::MouseMoveAbs {
                            x: nx,
                            y: ny,
                            display_id: self.selected_display.clone(),
                        }));
                        if let Some(btn) = mapped {
                            if pressed {
                                if !self.held_remote_buttons.contains(&btn) {
                                    self.held_remote_buttons.push(btn);
                                }
                            } else {
                                self.held_remote_buttons.retain(|b| *b != btn);
                            }
                            let _ = ctrl_tx.send(ControlMessage::Input(InputEvent::MouseButton {
                                button: btn,
                                down: pressed,
                            }));
                        }
                    } else if !pressed {
                        if let Some(btn) = mapped {
                            let before = self.held_remote_buttons.len();
                            self.held_remote_buttons.retain(|b| *b != btn);
                            if self.held_remote_buttons.len() != before {
                                let _ =
                                    ctrl_tx.send(ControlMessage::Input(InputEvent::MouseButton {
                                        button: btn,
                                        down: false,
                                    }));
                            }
                        }
                    } else if pressed && !blocked {
                        self.viewer_focused = false;
                        self.release_all_held_remote_inputs();
                    }
                }
                egui::Event::MouseWheel { unit, delta, .. } => {
                    if hovered.is_some() {
                        let (dx, dy) = scale_scroll_delta(unit, delta);
                        let _ =
                            ctrl_tx.send(ControlMessage::Input(InputEvent::MouseScroll { dx, dy }));
                    }
                }
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    if self.capture_keyboard && self.viewer_focused && !repeat && !wants_kb {
                        if !suppress_mods {
                            sync_modifier_diff_tx(&ctrl_tx, &mut self.prev_modifiers, modifiers);
                        }
                        if let Some(code) = egui_key_to_web_code(key) {
                            let key_name = format!("{key:?}");
                            if pressed {
                                self.held_remote_keys.insert(key, (code, key_name.clone()));
                            } else {
                                self.held_remote_keys.remove(&key);
                            }
                            let _ = ctrl_tx.send(ControlMessage::Input(InputEvent::Key {
                                code: code.to_string(),
                                key: key_name,
                                down: pressed,
                                modifiers: modifiers_from_egui(&modifiers),
                            }));
                        }
                    }
                }
                egui::Event::Text(text) | egui::Event::Paste(text)
                    if self.capture_keyboard
                        && self.viewer_focused
                        && !wants_kb
                        && !text.is_empty()
                        && (!text.is_ascii()
                            || !text.chars().all(|c| c.is_ascii_alphanumeric())) =>
                {
                    let _ = ctrl_tx.send(ControlMessage::Input(InputEvent::Text { text }));
                }
                _ => {}
            }
        }

        if self.capture_keyboard && self.viewer_focused && !wants_kb && !suppress_mods {
            sync_modifier_diff_tx(&ctrl_tx, &mut self.prev_modifiers, cur_mods);
        }
    }

    fn render_files_tab(&mut self, ui: &mut egui::Ui) {
        let connected = self
            .session
            .as_ref()
            .and_then(|s| s.current_token())
            .is_some();

        if !connected {
            theme::card_frame().show(ui, |ui| {
                ui.label("먼저 [원격 연결] 탭에서 호스트에 연결하세요.");
            });
            return;
        }

        let mut nav_target: Option<Option<String>> = None;
        let mut download_target: Option<(String, String)> = None;
        let mut mkdir_target: Option<(String, String)> = None;
        let mut rename_target: Option<(String, String, String)> = None;
        let mut delete_target: Option<(String, String)> = None;
        type UploadBatch = (String, Vec<(String, Vec<u8>)>);
        let mut upload_batch: Option<UploadBatch> = None;

        // Handle drag-and-drop file upload on Files tab
        if let Some(list) = &self.file_list {
            if list.writable {
                let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
                if !dropped.is_empty() {
                    let mut batch = Vec::new();
                    for df in dropped {
                        if let Some(bytes) = df.bytes {
                            let name = if df.name.is_empty() {
                                "upload.bin".to_string()
                            } else {
                                df.name
                            };
                            batch.push((name, bytes.to_vec()));
                        } else if let Some(path) = df.path {
                            if let Ok(bytes) = std::fs::read(&path) {
                                let name = path
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "upload.bin".into());
                                batch.push((name, bytes));
                            }
                        }
                    }
                    if !batch.is_empty() {
                        upload_batch = Some((list.path.clone(), batch));
                    }
                }
            }
        }

        let hovering_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());

        theme::card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("원격 파일 탐색기");
                if ui.button("새로고침").clicked() {
                    let cur = self.file_list.as_ref().map(|l| l.path.clone());
                    nav_target = Some(cur);
                }
                if !self.file_roots.is_empty() {
                    ui.label("루트:");
                    for r in &self.file_roots {
                        if ui.small_button(r).clicked() {
                            nav_target = Some(Some(r.clone()));
                        }
                    }
                }
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("검색:");
                let search_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.files_search)
                        .hint_text("파일/폴더 이름 필터...")
                        .desired_width(200.0),
                );
                if search_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let cur = self.file_list.as_ref().map(|l| l.path.clone());
                    nav_target = Some(cur);
                }
                if ui.small_button("검색").clicked() {
                    let cur = self.file_list.as_ref().map(|l| l.path.clone());
                    nav_target = Some(cur);
                }

                ui.separator();
                ui.label("정렬:");
                for mode in [
                    FileSortMode::Name,
                    FileSortMode::Size,
                    FileSortMode::Modified,
                ] {
                    if ui
                        .selectable_label(self.files_sort == mode, mode.label())
                        .clicked()
                        && self.files_sort != mode
                    {
                        self.files_sort = mode;
                        let cur = self.file_list.as_ref().map(|l| l.path.clone());
                        nav_target = Some(cur);
                    }
                }
            });

            if self.files_loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("불러오는 중...");
                });
            }

            if let Some(err) = &self.files_error {
                ui.label(egui::RichText::new(err).color(theme::STATUS_ERR));
            }

            if let Some(list) = &self.file_list {
                ui.add_space(6.0);
                // Breadcrumbs bar
                ui.horizontal_wrapped(|ui| {
                    if let Some(parent) = &list.parent {
                        if ui.button("⬆ 상위 폴더").clicked() {
                            nav_target = Some(Some(parent.clone()));
                        }
                    }
                    for (label, target_path) in build_breadcrumbs(&self.file_roots, &list.path) {
                        if ui.small_button(&label).clicked() {
                            nav_target = Some(Some(target_path));
                        }
                        ui.label(egui::RichText::new("/").color(theme::TEXT_MUTED));
                    }
                });

                if list.writable {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.new_folder_name)
                                .hint_text("새 폴더 이름")
                                .desired_width(180.0),
                        );
                        if ui.small_button("폴더 생성").clicked()
                            && !self.new_folder_name.trim().is_empty()
                        {
                            mkdir_target =
                                Some((list.path.clone(), self.new_folder_name.trim().to_string()));
                        }
                        ui.separator();
                        let drop_text = if hovering_files {
                            "📥 여기에 파일을 놓으면 업로드됩니다!"
                        } else {
                            "💡 창으로 파일을 드래그 앤 드롭하여 업로드"
                        };
                        theme::pill_badge(
                            ui,
                            drop_text,
                            if hovering_files {
                                theme::STATUS_OK
                            } else {
                                theme::TEXT_SECONDARY
                            },
                            theme::BG_ELEVATED,
                        );
                    });
                }

                // Inline delete confirmation banner
                if let Some((del_path, del_name)) = &self.confirm_delete_path.clone() {
                    ui.add_space(6.0);
                    theme::warn_frame().show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("정말 '{del_name}' 을(를) 삭제하시겠습니까?"));
                            if ui.add(theme::danger_button("삭제 확인")).clicked() {
                                delete_target = Some((del_path.clone(), list.path.clone()));
                            }
                            if ui.button("취소").clicked() {
                                self.confirm_delete_path = None;
                            }
                        });
                    });
                }

                ui.add_space(6.0);
                let q_lower = self.files_search.trim().to_ascii_lowercase();
                egui::ScrollArea::vertical()
                    .id_salt("files_scroll")
                    .show(ui, |ui| {
                        for entry in &list.entries {
                            if !q_lower.is_empty()
                                && !entry.name.to_ascii_lowercase().contains(&q_lower)
                            {
                                continue;
                            }
                            let is_renaming = self.renaming_path.as_deref() == Some(&entry.path);
                            ui.horizontal(|ui| {
                                let icon_glyph = if entry.is_dir { "📁" } else { "📄" };
                                if is_renaming {
                                    ui.label(icon_glyph);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.rename_draft)
                                            .desired_width(200.0),
                                    );
                                    if ui.small_button("저장").clicked()
                                        && !self.rename_draft.trim().is_empty()
                                    {
                                        rename_target = Some((
                                            entry.path.clone(),
                                            self.rename_draft.trim().to_string(),
                                            list.path.clone(),
                                        ));
                                    }
                                    if ui.small_button("취소").clicked() {
                                        self.renaming_path = None;
                                        self.rename_draft.clear();
                                    }
                                } else {
                                    if entry.is_dir {
                                        if ui
                                            .button(format!("{icon_glyph} {}", entry.name))
                                            .clicked()
                                        {
                                            nav_target = Some(Some(entry.path.clone()));
                                        }
                                    } else {
                                        ui.label(format!("{icon_glyph} {}", entry.name));
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if list.writable {
                                                if ui.small_button("삭제").clicked() {
                                                    self.confirm_delete_path = Some((
                                                        entry.path.clone(),
                                                        entry.name.clone(),
                                                    ));
                                                }
                                                if ui.small_button("이름변경").clicked() {
                                                    self.renaming_path = Some(entry.path.clone());
                                                    self.rename_draft = entry.name.clone();
                                                }
                                            }
                                            if !entry.is_dir
                                                && ui.small_button("다운로드").clicked()
                                            {
                                                download_target =
                                                    Some((entry.path.clone(), entry.name.clone()));
                                            }
                                            if !entry.is_dir {
                                                ui.label(
                                                    egui::RichText::new(format_bytes(entry.size))
                                                        .small()
                                                        .color(theme::TEXT_SECONDARY),
                                                );
                                            }
                                        },
                                    );
                                }
                            });
                        }
                    });
            }
        });

        if let Some(path_opt) = nav_target {
            self.trigger_load_files(path_opt);
        }
        if let Some((path, name)) = download_target {
            self.trigger_download_file(path, name);
        }
        if let Some((dir, files)) = upload_batch {
            self.trigger_upload_files(dir, files);
        }
        if let Some((dir, name)) = mkdir_target {
            self.trigger_create_folder(dir, name);
        }
        if let Some((path, new_name, dir)) = rename_target {
            self.trigger_rename_item(path, new_name, dir);
        }
        if let Some((path, dir)) = delete_target {
            self.trigger_delete_item(path, dir);
        }
    }

    fn render_doctor_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("doctor_scroll")
            .show(ui, |ui| {
                theme::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("시스템 진단 (Doctor)");
                        if ui.button("다시 검사").clicked() {
                            self.doctor = diagnose_system();
                        }
                    });
                    ui.add_space(8.0);
                    egui::Grid::new("doctor_grid")
                        .num_columns(2)
                        .spacing([18.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("OS:");
                            ui.monospace(format!("{:?}", self.doctor.os));
                            ui.end_row();
                            ui.label("세션:");
                            ui.monospace(&self.doctor.session_type);
                            ui.end_row();
                            ui.label("화면 캡처:");
                            ui.monospace(&self.doctor.capture_backend);
                            ui.end_row();
                            ui.label("입력 주입:");
                            ui.monospace(&self.doctor.input_backend);
                            ui.end_row();
                            ui.label("오디오:");
                            ui.monospace(&self.doctor.audio_backend);
                            ui.end_row();
                            ui.label("클립보드:");
                            ui.monospace(&self.doctor.clipboard_backend);
                            ui.end_row();
                            ui.label("ffmpeg:");
                            ui.monospace(if self.doctor.ffmpeg_available {
                                "사용 가능"
                            } else {
                                "없음"
                            });
                            ui.end_row();
                            ui.label("HW 인코더:");
                            ui.horizontal_wrapped(|ui| {
                                if self.doctor.hw_encoders.is_empty() {
                                    theme::pill_badge(
                                        ui,
                                        "감지된 HW 인코더 없음 (OpenH264 SW 사용)",
                                        theme::TEXT_SECONDARY,
                                        theme::BG_ELEVATED,
                                    );
                                } else {
                                    for enc in &self.doctor.hw_encoders {
                                        theme::pill_badge(
                                            ui,
                                            enc,
                                            theme::STATUS_OK,
                                            theme::BG_ELEVATED,
                                        );
                                    }
                                }
                            });
                            ui.end_row();
                        });

                    ui.add_space(10.0);
                    ui.heading("항목별 점검");
                    for (label, ok, detail) in &self.doctor.checks {
                        ui.horizontal(|ui| {
                            let badge = if *ok {
                                egui::RichText::new("[OK]").color(theme::STATUS_OK).strong()
                            } else {
                                egui::RichText::new("[--]").color(theme::STATUS_WARN)
                            };
                            ui.label(badge);
                            ui.label(label);
                            ui.monospace(detail);
                        });
                    }

                    if !self.doctor.hints.is_empty() {
                        ui.add_space(10.0);
                        ui.heading("권장 사항");
                        for h in &self.doctor.hints {
                            ui.label(format!("• {h}"));
                        }
                    }
                });
            });
    }
}

impl eframe::App for LinkAnythingApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_async_events();

        if let Some(sess) = &self.session {
            let sess_active = sess.current_active_display();
            let displays = sess.current_displays();
            sync_selected_display_from_session(
                &mut self.selected_display,
                &mut self.last_session_active_display,
                sess_active,
                &displays,
            );
        }

        // Sync fullscreen state with OS/viewport every frame
        if let Some(vp_fs) = ctx.input(|i| i.viewport().fullscreen) {
            self.is_fullscreen = vp_fs;
        }

        let is_connected = self.is_viewer_connected();
        let allow_hotkeys = self.tab == ActiveTab::Connect && is_connected;

        // Intercept F11 / Ctrl+Alt+F / Escape BEFORE remote keyboard capture
        let raw_events = ctx.input(|i| i.events.clone());
        let (filtered, hk) = self.hotkey_tracker.process_events(
            raw_events,
            allow_hotkeys,
            self.is_fullscreen,
            self.capture_keyboard,
        );
        self.frame_events = filtered;
        if hk.toggle_fullscreen {
            self.release_all_held_remote_inputs();
            self.set_fullscreen(!self.is_fullscreen);
        } else if hk.exit_fullscreen {
            self.release_all_held_remote_inputs();
            self.set_fullscreen(false);
        }

        // Notify HostPriority when local GUI receives pointer/keyboard activity
        if let Some(host) = &self.running_host {
            if host.state.remote.policy() == ArbitrationPolicy::HostPriority {
                let has_local_activity = ctx.input(|i| {
                    i.events.iter().any(|ev| {
                        matches!(
                            ev,
                            egui::Event::PointerButton { .. }
                                | egui::Event::PointerMoved(_)
                                | egui::Event::Key { .. }
                                | egui::Event::MouseWheel { .. }
                        )
                    })
                });
                if has_local_activity {
                    host.state.remote.notify_host_activity();
                }
            }
        }

        let fullscreen_immersive =
            self.is_fullscreen && self.tab == ActiveTab::Connect && is_connected;

        if self.running_host.is_some()
            || matches!(
                self.session
                    .as_ref()
                    .and_then(|s| s.phase.lock().ok().map(|g| g.clone())),
                Some(ViewerPhase::Connecting(_) | ViewerPhase::WaitingApproval { .. })
            )
        {
            ctx.request_repaint_after(Duration::from_millis(400));
        } else if fullscreen_immersive && self.hud.visible && !self.hud.pinned {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        if !fullscreen_immersive {
            egui::TopBottomPanel::top("top_nav").show(ctx, |ui| {
                ui.add_space(4.0);
                self.render_top_bar(ui);
                ui.add_space(4.0);
            });
        }

        let central_frame = if fullscreen_immersive {
            egui::Frame::NONE.fill(egui::Color32::BLACK)
        } else {
            egui::Frame::central_panel(&ctx.style())
        };

        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ctx, |ui| match self.tab {
                ActiveTab::Host => self.render_host_tab(ui),
                ActiveTab::Connect => self.render_connect_tab(ui, fullscreen_immersive),
                ActiveTab::Files => self.render_files_tab(ui),
                ActiveTab::Doctor => self.render_doctor_tab(ui),
            });

        if fullscreen_immersive {
            let hud_actions = if let Some(sess) = &self.session {
                let displays = sess.current_displays();
                Some(render_fullscreen_hud(
                    ctx,
                    &mut self.hud,
                    sess,
                    &displays,
                    self.selected_display.as_deref(),
                    self.selected_quality,
                    self.selected_transport,
                    &mut self.capture_keyboard,
                    &self.clipboard_draft,
                    self.last_codec,
                    self.last_hw_encoded,
                    self.last_decode_ms,
                ))
            } else {
                None
            };

            if let Some(act) = hud_actions {
                if let Some(id) = act.selected_display {
                    self.selected_display = Some(id.clone());
                    self.last_session_active_display = Some(id.clone());
                    if let Some(sess) = &self.session {
                        sess.select_display(id);
                    }
                }
                if let Some(q) = act.selected_quality {
                    self.selected_quality = q;
                    if let Some(sess) = &self.session {
                        sess.set_quality(q);
                    }
                }
                if let Some(mode) = act.selected_transport {
                    self.selected_transport = mode;
                    if let Some(sess) = &self.session {
                        sess.switch_transport(mode);
                    }
                }
                if act.send_clipboard_text && !self.clipboard_draft.is_empty() {
                    if let Some(sess) = &self.session {
                        sess.send_control(ControlMessage::ClipboardSet {
                            text: self.clipboard_draft.clone(),
                        });
                    }
                    self.set_toast("클립보드 텍스트를 원격 호스트로 보냈습니다.");
                }
                if let Some(msg) = act.toast {
                    self.set_toast(msg);
                }
                if act.exit_fullscreen {
                    self.release_all_held_remote_inputs();
                    self.set_fullscreen(false);
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        self.gl_video.destroy();
    }
}

fn sync_selected_display_from_session(
    selected_display: &mut Option<String>,
    last_session_active: &mut Option<String>,
    session_active: Option<String>,
    displays: &[DisplayInfo],
) {
    if session_active != *last_session_active {
        *last_session_active = session_active.clone();
        if let Some(id) = session_active {
            *selected_display = Some(id);
        }
    }
    if !displays.is_empty() {
        let resolved = resolve_default_display_id(displays, selected_display.as_deref());
        if *selected_display != resolved {
            *selected_display = resolved;
        }
    }
}

fn build_breadcrumbs(roots: &[String], current_path: &str) -> Vec<(String, String)> {
    let matched_root = roots
        .iter()
        .filter(|r| current_path.starts_with(r.as_str()))
        .max_by_key(|r| r.len());

    let Some(root) = matched_root else {
        return vec![(current_path.to_string(), current_path.to_string())];
    };

    let mut crumbs = vec![(root.clone(), root.clone())];
    let rest = current_path[root.len()..].trim_start_matches(['/', '\\']);
    if rest.is_empty() {
        return crumbs;
    }

    let sep = if root.contains('\\') || current_path.contains('\\') {
        '\\'
    } else {
        '/'
    };
    let mut acc = root.clone();
    for seg in rest.split(['/', '\\']).filter(|s| !s.is_empty()) {
        if !acc.ends_with(['/', '\\']) {
            acc.push(sep);
        }
        acc.push_str(seg);
        crumbs.push((seg.to_string(), acc.clone()));
    }
    crumbs
}

fn install_cjk_fonts(ctx: &egui::Context) {
    let candidates = [
        "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
        "/usr/share/fonts/truetype/nanum/NanumSquareRoundL.ttf",
        "/usr/share/fonts/truetype/unfonts-core/UnDotum.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        r"C:\Windows\Fonts\malgun.ttf",
        r"C:\Windows\Fonts\gulim.ttc",
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
    ];

    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "cjk".to_string(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .push("cjk".to_string());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("cjk".to_string());
            ctx.set_fonts(fonts);
            tracing::debug!(font = path, "Loaded system CJK font for GUI");
            return;
        }
    }
}

fn sync_modifier_diff(
    sess: &RemoteSessionHandle,
    prev: &mut egui::Modifiers,
    next: egui::Modifiers,
) {
    sync_modifier_diff_tx(&sess.control_tx, prev, next);
}

fn sync_modifier_diff_tx(
    ctrl_tx: &mpsc::UnboundedSender<ControlMessage>,
    prev: &mut egui::Modifiers,
    next: egui::Modifiers,
) {
    let pairs = [
        (prev.ctrl, next.ctrl, "ControlLeft"),
        (prev.shift, next.shift, "ShiftLeft"),
        (prev.alt, next.alt, "AltLeft"),
        (prev.mac_cmd, next.mac_cmd, "MetaLeft"),
    ];
    for (was, is, code) in pairs {
        if was != is {
            let _ = ctrl_tx.send(ControlMessage::Input(InputEvent::Key {
                code: code.to_string(),
                key: code.to_string(),
                down: is,
                modifiers: modifiers_from_egui(&next),
            }));
        }
    }
    *prev = next;
}

fn send_key_combo(sess: &RemoteSessionHandle, codes: &[&str]) {
    for &code in codes {
        sess.send_control(ControlMessage::Input(InputEvent::Key {
            code: code.to_string(),
            key: code.to_string(),
            down: true,
            modifiers: Default::default(),
        }));
    }
    for &code in codes.iter().rev() {
        sess.send_control(ControlMessage::Input(InputEvent::Key {
            code: code.to_string(),
            key: code.to_string(),
            down: false,
            modifiers: Default::default(),
        }));
    }
}

fn fit_aspect_rect(bounds: egui::Rect, tex_size: egui::Vec2) -> egui::Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
        return bounds;
    }
    let scale = (bounds.width() / tex_size.x).min(bounds.height() / tex_size.y);
    let draw_size = tex_size * scale;
    egui::Rect::from_center_size(bounds.center(), draw_size)
}

fn normalize_pos_in_rect(pos: egui::Pos2, rect: egui::Rect) -> (f64, f64) {
    let x = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0) as f64;
    let y = ((pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0) as f64;
    (x, y)
}

fn scale_scroll_delta(unit: egui::MouseWheelUnit, delta: egui::Vec2) -> (f64, f64) {
    let mult = match unit {
        egui::MouseWheelUnit::Point => 1.0,
        egui::MouseWheelUnit::Line => 40.0,
        egui::MouseWheelUnit::Page => 240.0,
    };
    (-delta.x as f64 * mult, -delta.y as f64 * mult)
}

fn url_network_tag(url: &str) -> &'static str {
    let host = url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split(':')
        .next()
        .unwrap_or("");
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        if ip.is_loopback() {
            return "Local";
        }
        if is_tailscale_ipv4(ip) {
            return "Tailscale";
        }
        return "LAN";
    }
    "Host"
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_ev(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn fullscreen_hotkey_tracker_consumes_f11_and_ctrl_alt_f_down_and_up() {
        let mut tracker = FullscreenHotkeyTracker::new();

        // F11 press + release -> toggles fullscreen and suppresses both events
        let (ev1, res1) = tracker.process_events(
            vec![key_ev(egui::Key::F11, true, egui::Modifiers::NONE)],
            true,
            false,
            true,
        );
        assert!(res1.toggle_fullscreen);
        assert!(ev1.is_empty());

        let (ev2, res2) = tracker.process_events(
            vec![key_ev(egui::Key::F11, false, egui::Modifiers::NONE)],
            true,
            true,
            true,
        );
        assert!(!res2.toggle_fullscreen);
        assert!(ev2.is_empty(), "matching F11 key-up must be suppressed");

        // Ctrl+Alt+F press + Text("f") + release -> toggles fullscreen, suppresses Text and key-up
        let ctrl_alt = egui::Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        let (ev3, res3) = tracker.process_events(
            vec![
                key_ev(egui::Key::F, true, ctrl_alt),
                egui::Event::Text("f".into()),
            ],
            true,
            true,
            true,
        );
        assert!(res3.toggle_fullscreen);
        assert!(res3.suppress_text_f);
        assert!(ev3.is_empty());
        assert!(tracker.should_suppress_modifiers(ctrl_alt));

        let (ev4, _) = tracker.process_events(
            vec![key_ev(egui::Key::F, false, ctrl_alt)],
            true,
            false,
            true,
        );
        assert!(ev4.is_empty(), "matching F key-up must be suppressed");
        assert!(!tracker.should_suppress_modifiers(egui::Modifiers::NONE));

        // Escape exits fullscreen ONLY when !capture_keyboard
        let (ev5, res5) = tracker.process_events(
            vec![key_ev(egui::Key::Escape, true, egui::Modifiers::NONE)],
            true,
            true,
            true,
        );
        assert!(!res5.exit_fullscreen);
        assert_eq!(ev5.len(), 1);

        let (ev6, res6) = tracker.process_events(
            vec![key_ev(egui::Key::Escape, true, egui::Modifiers::NONE)],
            true,
            true,
            false,
        );
        assert!(res6.exit_fullscreen);
        assert!(ev6.is_empty());

        let (ev7, _) = tracker.process_events(
            vec![key_ev(egui::Key::Escape, false, egui::Modifiers::NONE)],
            true,
            false,
            false,
        );
        assert!(ev7.is_empty(), "matching Escape key-up must be suppressed");
    }

    #[test]
    fn breadcrumbs_build_clean_segments_from_matching_root() {
        let roots = vec!["/srv/share".to_string(), "/home/user/docs".to_string()];
        let crumbs = build_breadcrumbs(&roots, "/srv/share/projects/alpha");
        assert_eq!(
            crumbs,
            vec![
                ("/srv/share".to_string(), "/srv/share".to_string()),
                ("projects".to_string(), "/srv/share/projects".to_string()),
                ("alpha".to_string(), "/srv/share/projects/alpha".to_string()),
            ]
        );

        let win_roots = vec![r"C:\Users\demo".to_string()];
        let win_crumbs = build_breadcrumbs(&win_roots, r"C:\Users\demo\Docs\sub");
        assert_eq!(
            win_crumbs,
            vec![
                (r"C:\Users\demo".to_string(), r"C:\Users\demo".to_string()),
                ("Docs".to_string(), r"C:\Users\demo\Docs".to_string()),
                ("sub".to_string(), r"C:\Users\demo\Docs\sub".to_string()),
            ]
        );
    }

    #[test]
    fn sync_selected_display_tracks_server_migration_and_local_selection() {
        let placeholder = vec![DisplayInfo {
            id: "default".into(),
            name: "Primary".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            scale: 1.0,
            primary: true,
        }];
        let wayland_displays = vec![
            DisplayInfo {
                id: "pw-101".into(),
                name: "Stream 1".into(),
                width: 2560,
                height: 1440,
                x: 0,
                y: 0,
                scale: 1.0,
                primary: true,
            },
            DisplayInfo {
                id: "pw-102".into(),
                name: "Stream 2".into(),
                width: 1920,
                height: 1080,
                x: 2560,
                y: 0,
                scale: 1.0,
                primary: false,
            },
        ];

        let mut selected = None;
        let mut last_sess = None;

        // Initial connection syncs to "default"
        sync_selected_display_from_session(
            &mut selected,
            &mut last_sess,
            Some("default".into()),
            &placeholder,
        );
        assert_eq!(selected.as_deref(), Some("default"));
        assert_eq!(last_sess.as_deref(), Some("default"));

        // Server migrates display on lazy Wayland init ("default" -> "pw-101")
        sync_selected_display_from_session(
            &mut selected,
            &mut last_sess,
            Some("pw-101".into()),
            &wayland_displays,
        );
        assert_eq!(selected.as_deref(), Some("pw-101"));
        assert_eq!(last_sess.as_deref(), Some("pw-101"));

        // Local user selects "pw-102" (toolbar/HUD updates both selected & last_sess via select_display)
        selected = Some("pw-102".into());
        last_sess = Some("pw-102".into());
        sync_selected_display_from_session(
            &mut selected,
            &mut last_sess,
            Some("pw-102".into()),
            &wayland_displays,
        );
        assert_eq!(selected.as_deref(), Some("pw-102"));

        // If displays list updates and drops "pw-102", falls back to primary ("pw-101")
        let only_primary = vec![wayland_displays[0].clone()];
        sync_selected_display_from_session(
            &mut selected,
            &mut last_sess,
            Some("pw-102".into()),
            &only_primary,
        );
        assert_eq!(selected.as_deref(), Some("pw-101"));
    }
}
