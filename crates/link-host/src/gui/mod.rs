pub mod command_palette;
pub(crate) mod file_commander;
pub mod gl_video;
pub mod host_api;
pub mod hud;
pub(crate) mod i18n;
pub mod icon;
pub mod icons;
mod ime_toggle_key;
pub mod peers;
mod texts;
pub mod theme;
pub mod viewer;
mod views_connect;
mod views_doctor;
mod views_files;
mod views_host;
pub mod widgets;

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::glow;
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use link_capture::{diagnose_system, DoctorReport};
use link_protocol::{
    DisplayInfo, FileListResponse, HostPermissions, KeyModifiers, MouseBtn, QualityPreset,
    TransportMode,
};
use qrcode::{Color as QrColor, QrCode};
use tokio::sync::{mpsc, oneshot};

use crate::auth::formatted_code;
use crate::autostart;
use crate::config::{now_unix_secs, HostStore};
use crate::discovery::MdnsAdvertiser;
use crate::local_admin::{LocalAdminClient, LocalAdminFile};
use crate::rtc::run_relay_bridge;
use crate::server::{build_router, collect_host_urls, is_tailscale_ipv4, pairing_url, AppState};
use crate::tls::load_or_create_tls_config;

use self::command_palette::{render_command_palette, CommandPaletteState, PaletteAction};
use self::file_commander::{
    format_friendly_file_error, list_local_dir, local_delete, local_mkdir, local_rename,
    local_roots, CommanderState, TransferDirection, TransferProgress, TransferSourceItem,
    TransferSummary,
};
use self::gl_video::GlVideoRenderer;
use self::hud::{render_fullscreen_hud, FullscreenHudState, PictureChoices, PictureFacts};
use self::i18n::{t, tf, Language};
use self::icons::{draw_icon, Icon};
use self::peers::{discover_all_peers, DiscoveredPeer};
use self::theme::{semibold_family, ThemeMode, ThemePalette};
use self::viewer::{
    connect_remote_session, normalize_target_url, RemoteSessionHandle, ViewerPhase,
};
use self::widgets::{
    icon_button, pill_badge, pulsing_dot, render_toasts, row_from_right, TelemetryHistory,
    ToastKind, ToastStack,
};

#[derive(Debug, Clone, Default)]
pub struct GuiLaunchOptions {
    pub start_host: bool,
    pub minimized: bool,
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
pub enum ActiveTab {
    Host,
    Connect,
    Files,
    Doctor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewScaleMode {
    Fit,
    ActualOneToOne,
    Fill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PeerFilterMode {
    All,
    Lan,
    Tailscale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StudioPopover {
    MonitorMap,
    Telemetry,
    QuickKeys,
    Clipboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileSortMode {
    Name,
    Size,
    Modified,
}

impl FileSortMode {
    pub(crate) fn as_api_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Size => "size",
            Self::Modified => "mtime",
        }
    }
}

enum AsyncEvent {
    SystemChecked(DoctorReport),
    PeersDiscovered(Vec<DiscoveredPeer>),
    DisplaysRefreshed(Result<Vec<DisplayInfo>>),
    LocalDirLoaded(Result<FileListResponse>),
    LocalOpFinished {
        res: Result<String>,
        reload_dir: String,
    },
    RootsLoaded(Result<Vec<String>>),
    DirLoaded(Result<FileListResponse>),
    FilesUploaded(Result<Vec<String>>, String),
    FolderCreated(Result<()>, String),
    ItemRenamed(Result<()>, String),
    RemoteBatchDeleted {
        ok: usize,
        errs: Vec<String>,
        reload_dir: String,
    },
    TransferProgress(TransferProgress),
    TransferFinished(TransferSummary),
}

pub(crate) struct RunningHost {
    state: AppState,
    urls: Vec<String>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    tls_handle: Option<axum_server::Handle>,
    relay_task: Option<tokio::task::JoinHandle<()>>,
    started_with: ConnectionSettings,
    _mdns: Option<MdnsAdvertiser>,
    _local_admin: Option<LocalAdminFile>,
}

/// Settings that take effect when the host is started.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConnectionSettings {
    name: String,
    bind: String,
    backend: String,
    relay: String,
    tls: bool,
}

impl RunningHost {
    fn stop(&mut self) {
        self.state.remote.shutdown_all_sessions();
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
                    pressed: true,
                    repeat: true,
                    ..
                } if self.suppressed_keys.contains(key) => {
                    continue;
                }
                egui::Event::Key {
                    key,
                    pressed: false,
                    ..
                } if self.suppressed_keys.remove(key) => {
                    continue;
                }
                egui::Event::Text(t) if res.suppress_text_f && t.eq_ignore_ascii_case("f") => {
                    continue;
                }
                _ => out.push(ev),
            }
        }
        (out, res)
    }

    pub fn should_suppress_modifiers(&mut self, current_mods: egui::Modifiers) -> bool {
        if !self.suppress_modifiers_until_released {
            return false;
        }
        if !current_mods.ctrl && !current_mods.alt && !current_mods.shift && !current_mods.mac_cmd {
            self.suppress_modifiers_until_released = false;
            return false;
        }
        true
    }
}

pub fn run_gui(opts: GuiLaunchOptions) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let store = HostStore::load_or_init(opts.config_dir.clone())?;

    let viewport = egui::ViewportBuilder::default()
        .with_title("Link Anything")
        .with_app_id("link-anything")
        .with_inner_size([1240.0, 800.0])
        .with_min_inner_size([840.0, 560.0])
        .with_icon(Arc::new(icon::app_icon_data()));

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event()
        .build()
        .map_err(|e| anyhow::anyhow!("GUI event loop error: {e}"))?;
    let app = eframe::create_native(
        "Link Anything",
        native_options,
        Box::new(move |cc| {
            i18n::choose(
                store
                    .config
                    .read()
                    .expect("config lock")
                    .ui_language
                    .as_deref(),
            );
            if !theme::install_fonts(&cc.egui_ctx) {
                i18n::choose(Some(Language::English.code()));
            }
            let mode = store
                .config
                .read()
                .map(|c| ThemeMode::from_config_str(&c.ui_theme))
                .unwrap_or(ThemeMode::Dark);
            let palette = theme::apply_theme(&cc.egui_ctx, mode);
            let gl = cc.gl.clone();
            Ok(Box::new(LinkAnythingApp::new(
                cc.egui_ctx.clone(),
                gl,
                rt,
                store,
                opts,
                mode,
                palette,
            )))
        }),
        &event_loop,
    );
    // eframe-winit drops the 한/영 key; the tap turns it into an in-order IME toggle.
    event_loop
        .run_app(&mut ime_toggle_key::ImeToggleKeyTap::new(app))
        .map_err(|e| anyhow::anyhow!("GUI runtime error: {e}"))?;
    Ok(())
}

pub(crate) struct LinkAnythingApp {
    pub(crate) ctx: egui::Context,
    pub(crate) rt: tokio::runtime::Runtime,
    pub(crate) store: Arc<HostStore>,
    pub(crate) tab: ActiveTab,
    pub(crate) theme_mode: ThemeMode,
    pub(crate) palette: ThemePalette,
    pub(crate) sidebar_manual_collapsed: Option<bool>,
    pub(crate) toasts: ToastStack,
    pub(crate) command_palette: CommandPaletteState,

    // Async bridge channel
    async_tx: mpsc::UnboundedSender<AsyncEvent>,
    async_rx: mpsc::UnboundedReceiver<AsyncEvent>,

    // Host state
    pub(crate) running_host: Option<RunningHost>,
    pub(crate) name_input: String,
    pub(crate) bind_input: String,
    pub(crate) backend_input: String,
    pub(crate) relay_input: String,
    pub(crate) auto_approve_input: bool,
    pub(crate) tls_input: bool,
    pub(crate) permissions: HostPermissions,
    pub(crate) starts_at_login: bool,
    pub(crate) new_share_path: String,
    pub(crate) qr_texture: Option<egui::TextureHandle>,
    pub(crate) qr_url: String,
    qr_payload: String,
    pub(crate) host_error: Option<String>,

    // Peer discovery & Remote viewer state
    pub(crate) peers: Vec<DiscoveredPeer>,
    pub(crate) scanning_peers: bool,
    pub(crate) peer_search: String,
    pub(crate) peer_filter: PeerFilterMode,
    pub(crate) connect_target_input: String,
    pub(crate) connect_code_input: String,
    pub(crate) session: Option<RemoteSessionHandle>,
    pub(crate) session_recorded_recent: bool,
    pub(crate) gl_video: GlVideoRenderer,
    pub(crate) last_frame_seq: u64,
    pub(crate) last_codec: Option<&'static str>,
    pub(crate) last_hw_encoded: bool,
    pub(crate) last_decode_ms: f32,
    pub(crate) selected_display: Option<String>,
    pub(crate) last_session_active_display: Option<String>,
    pub(crate) selected_quality: QualityPreset,
    pub(crate) selected_transport: TransportMode,
    pub(crate) view_scale_mode: ViewScaleMode,
    pub(crate) active_popover: Option<StudioPopover>,
    pub(crate) popover_rect: Option<Rect>,
    pub(crate) telemetry: TelemetryHistory,
    pub(crate) capture_keyboard: bool,
    pub(crate) viewer_focused: bool,
    pub(crate) hide_viewer_toolbar: bool,
    pub(crate) clipboard_draft: String,
    pub(crate) last_mouse_sent: Instant,
    pub(crate) prev_modifiers: egui::Modifiers,
    pub(crate) held_remote_keys: HashMap<egui::Key, (&'static str, String)>,
    pub(crate) held_remote_buttons: Vec<MouseBtn>,
    pub(crate) synthesized_clipboard_keys: HashSet<egui::Key>,
    pub(crate) suppressed_non_ascii_keys: HashSet<egui::Key>,
    pub(crate) last_command_mod: Option<(Instant, egui::Modifiers)>,

    // Fullscreen & floating HUD state
    pub(crate) is_fullscreen: bool,
    pub(crate) hotkey_tracker: FullscreenHotkeyTracker,
    pub(crate) frame_events: Vec<egui::Event>,
    pub(crate) hud: FullscreenHudState,

    // Dual-pane DOS file commander state
    pub(crate) commander: CommanderState,

    // Doctor report cache
    /// `None` while the check is running.
    pub(crate) doctor: Option<DoctorReport>,
}

impl LinkAnythingApp {
    fn new(
        ctx: egui::Context,
        gl: Option<Arc<glow::Context>>,
        rt: tokio::runtime::Runtime,
        store: Arc<HostStore>,
        opts: GuiLaunchOptions,
        theme_mode: ThemeMode,
        palette: ThemePalette,
    ) -> Self {
        let cfg = store.config.read().expect("config lock").clone();
        let bind_input = opts.bind.clone().unwrap_or(cfg.bind);
        let backend_input = opts.backend.clone().unwrap_or(cfg.capture_backend);
        let relay_input = opts.relay.clone().or(cfg.relay_url).unwrap_or_default();
        let auto_approve_input = opts.auto_approve || cfg.auto_approve;
        store
            .config
            .write()
            .expect("config lock")
            .auto_approve_this_run = opts.auto_approve;
        let tls_input = opts.tls || cfg.tls;
        let permissions = cfg.permissions;
        let (async_tx, async_rx) = mpsc::unbounded_channel();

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
            theme_mode,
            palette,
            sidebar_manual_collapsed: None,
            toasts: ToastStack::default(),
            command_palette: CommandPaletteState::default(),
            async_tx,
            async_rx,
            running_host: None,
            name_input: cfg.host_name,
            bind_input,
            backend_input,
            relay_input,
            auto_approve_input,
            tls_input,
            permissions,
            starts_at_login: autostart::refresh(),
            new_share_path: String::new(),
            qr_texture: None,
            qr_url: String::new(),
            qr_payload: String::new(),
            host_error: None,
            peers: Vec::new(),
            scanning_peers: false,
            peer_search: String::new(),
            peer_filter: PeerFilterMode::All,
            connect_target_input: opts.connect_target.clone().unwrap_or_default(),
            connect_code_input: opts.connect_code.clone().unwrap_or_default(),
            session: None,
            session_recorded_recent: false,
            gl_video: GlVideoRenderer::new(gl),
            last_frame_seq: 0,
            last_codec: None,
            last_hw_encoded: false,
            last_decode_ms: 0.0,
            selected_display: None,
            last_session_active_display: None,
            selected_quality: QualityPreset::Auto,
            selected_transport: TransportMode::Auto,
            view_scale_mode: ViewScaleMode::Fit,
            active_popover: None,
            popover_rect: None,
            telemetry: TelemetryHistory::new(),
            capture_keyboard: true,
            viewer_focused: false,
            hide_viewer_toolbar: false,
            clipboard_draft: String::new(),
            last_mouse_sent: Instant::now(),
            prev_modifiers: egui::Modifiers::NONE,
            held_remote_keys: HashMap::new(),
            held_remote_buttons: Vec::new(),
            synthesized_clipboard_keys: HashSet::new(),
            suppressed_non_ascii_keys: HashSet::new(),
            last_command_mod: None,
            is_fullscreen: false,
            hotkey_tracker: FullscreenHotkeyTracker::new(),
            frame_events: Vec::new(),
            hud: FullscreenHudState::new(Instant::now()),
            commander: CommanderState::default(),
            doctor: None,
        };

        app.commander.left.roots = local_roots();
        app.trigger_load_local_dir(None);

        if opts.minimized {
            app.ctx
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if opts.start_host {
            app.start_host();
        }
        if opts.connect_target.is_some() {
            app.start_connect();
        }
        app.trigger_peer_scan();
        app.check_system();
        app
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(ctx: egui::Context, config_dir: PathBuf) -> Self {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test rt");
        let store = HostStore::load_or_init(Some(config_dir)).expect("test store");
        theme::install_fonts(&ctx);
        let mode = ThemeMode::Dark;
        let palette = theme::apply_theme(&ctx, mode);
        let (async_tx, async_rx) = mpsc::unbounded_channel();
        let cfg = store.config.read().expect("config lock").clone();
        Self {
            ctx,
            rt,
            store,
            tab: ActiveTab::Files,
            theme_mode: mode,
            palette,
            sidebar_manual_collapsed: None,
            toasts: ToastStack::default(),
            command_palette: CommandPaletteState::default(),
            async_tx,
            async_rx,
            running_host: None,
            name_input: cfg.host_name,
            bind_input: cfg.bind,
            backend_input: cfg.capture_backend,
            relay_input: String::new(),
            auto_approve_input: false,
            tls_input: false,
            permissions: cfg.permissions,
            starts_at_login: false,
            new_share_path: String::new(),
            qr_texture: None,
            qr_url: String::new(),
            qr_payload: String::new(),
            host_error: None,
            peers: Vec::new(),
            scanning_peers: false,
            peer_search: String::new(),
            peer_filter: PeerFilterMode::All,
            connect_target_input: String::new(),
            connect_code_input: String::new(),
            session: None,
            session_recorded_recent: false,
            gl_video: GlVideoRenderer::new(None),
            last_frame_seq: 0,
            last_codec: None,
            last_hw_encoded: false,
            last_decode_ms: 0.0,
            selected_display: None,
            last_session_active_display: None,
            selected_quality: QualityPreset::Auto,
            selected_transport: TransportMode::Auto,
            view_scale_mode: ViewScaleMode::Fit,
            active_popover: None,
            popover_rect: None,
            telemetry: TelemetryHistory::new(),
            capture_keyboard: true,
            viewer_focused: false,
            hide_viewer_toolbar: false,
            clipboard_draft: String::new(),
            last_mouse_sent: Instant::now(),
            prev_modifiers: egui::Modifiers::NONE,
            held_remote_keys: HashMap::new(),
            held_remote_buttons: Vec::new(),
            synthesized_clipboard_keys: HashSet::new(),
            suppressed_non_ascii_keys: HashSet::new(),
            last_command_mod: None,
            is_fullscreen: false,
            hotkey_tracker: FullscreenHotkeyTracker::new(),
            frame_events: Vec::new(),
            hud: FullscreenHudState::new(Instant::now()),
            commander: CommanderState::default(),
            doctor: None,
        }
    }

    pub(crate) fn push_toast(&mut self, kind: ToastKind, msg: impl Into<String>) {
        self.toasts.push(kind, msg);
    }

    pub(crate) fn toggle_theme(&mut self) {
        self.theme_mode = self.theme_mode.toggle();
        self.palette = theme::apply_theme(&self.ctx, self.theme_mode);
        if let Ok(mut cfg) = self.store.config.write() {
            cfg.ui_theme = self.theme_mode.as_config_str().to_string();
        }
        let _ = self.store.save_config();
    }

    pub(crate) fn change_language(&mut self, language: Language) {
        i18n::choose(Some(language.code()));
        if !theme::install_fonts(&self.ctx) {
            i18n::choose(Some(Language::English.code()));
            self.push_toast(
                ToastKind::Error,
                "This computer has no font for that language.",
            );
            return;
        }
        if let Ok(mut cfg) = self.store.config.write() {
            cfg.ui_language = Some(language.code().into());
        }
        // The new texts are the answer to the click; only a failure needs words.
        if let Err(e) = self.store.save_config() {
            self.report_saved(Err(e));
        }
    }

    fn report_saved(&mut self, saved: Result<()>) {
        match saved {
            Ok(()) => self.push_toast(ToastKind::Success, t("저장했습니다.")),
            Err(e) => {
                let e = format!("{e:#}");
                self.push_toast(ToastKind::Error, tf!("저장하지 못했습니다: {e}", e = e));
            }
        }
    }

    pub(crate) fn save_and_report(&mut self) {
        let saved = self.store.save_config();
        self.report_saved(saved);
    }

    pub(crate) fn apply_permissions(&mut self) {
        let next = self.permissions.clone();
        let saved = match &self.running_host {
            Some(h) => h.state.apply_permissions(next),
            None => {
                self.store.config.write().expect("config lock").permissions = next;
                self.store.save_config()
            }
        };
        self.report_saved(saved);
    }

    pub(crate) fn saved_connection(&self) -> ConnectionSettings {
        let cfg = self.store.config.read().expect("config lock");
        ConnectionSettings {
            name: cfg.host_name.clone(),
            bind: cfg.bind.clone(),
            backend: cfg.capture_backend.clone(),
            relay: cfg.relay_url.clone().unwrap_or_default(),
            tls: cfg.tls,
        }
    }

    /// What is in the text fields, saved or not.
    pub(crate) fn typed_connection(&self) -> ConnectionSettings {
        let mut typed = ConnectionSettings {
            name: self.name_input.trim().into(),
            bind: self.bind_input.trim().into(),
            backend: self.backend_input.trim().into(),
            relay: self.relay_input.trim().into(),
            tls: self.tls_input,
        };
        if typed.name.is_empty() {
            typed.name = self.saved_connection().name;
        }
        typed
    }

    fn remember_connection(&mut self) -> Result<()> {
        let typed = self.typed_connection();
        {
            let mut cfg = self.store.config.write().expect("config lock");
            cfg.host_name = typed.name;
            cfg.bind = typed.bind;
            cfg.capture_backend = typed.backend;
            cfg.relay_url = Some(typed.relay).filter(|url| !url.is_empty());
            cfg.tls = typed.tls;
        }
        self.store.save_config()
    }

    /// Saves the settings of the connection. A running host starts again with them.
    pub(crate) fn save_connection(&mut self) {
        if let Err(text) = self.listen_address() {
            self.push_toast(ToastKind::Error, text);
        } else if self.running_host.is_some() {
            self.stop_host();
            self.start_host();
        } else {
            let saved = self.remember_connection();
            self.report_saved(saved);
        }
    }

    fn listen_address(&self) -> Result<SocketAddr, String> {
        let typed = self.typed_connection().bind;
        typed.parse().map_err(|_| {
            tf!(
                "접속 주소가 올바르지 않습니다: {address} (예: 0.0.0.0:8484)",
                address = typed
            )
        })
    }

    pub(crate) fn save_start_at_login(&mut self) {
        let wanted = self.starts_at_login;
        match autostart::set_enabled(wanted) {
            Ok(()) if wanted => self.push_toast(
                ToastKind::Success,
                t("이제 로그인하면 최소화된 창으로 시작해 바로 접속을 받습니다."),
            ),
            Ok(()) => self.push_toast(
                ToastKind::Info,
                t("로그인할 때 자동으로 시작하지 않습니다."),
            ),
            Err(e) => {
                self.starts_at_login = !wanted;
                let e = format!("{e:#}");
                self.push_toast(
                    ToastKind::Error,
                    tf!("자동 시작을 바꾸지 못했습니다: {e}", e = e),
                );
            }
        }
    }

    fn why_not_listening(&self, addr: SocketAddr, error: &std::io::Error) -> String {
        let running_already = error.kind() == std::io::ErrorKind::AddrInUse
            && self
                .rt
                .block_on(LocalAdminClient::connect(&self.store.config_dir))
                .is_some();
        if running_already {
            t("이 PC에서 Link Anything이 이미 접속을 받고 있습니다. 다른 창이나 백그라운드 서비스에서 먼저 중지하세요.")
                .into()
        } else {
            tf!(
                "{address}에서 접속을 받을 수 없습니다: {error}",
                address = addr,
                error = error
            )
        }
    }

    pub(crate) fn start_host(&mut self) {
        if self.running_host.is_some() {
            return;
        }
        self.host_error = None;
        let addr = match self.listen_address() {
            Ok(addr) => addr,
            Err(text) => {
                self.host_error = Some(text);
                return;
            }
        };
        if let Err(e) = self.remember_connection() {
            self.report_saved(Err(e));
        }

        let listener = match listen(addr) {
            Ok(l) => l,
            Err(e) => {
                self.host_error = Some(self.why_not_listening(addr, &e));
                return;
            }
        };

        let state = AppState::new(self.store.clone());
        let router = build_router(state.clone());
        let urls = collect_host_urls(addr, self.tls_input);

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let mut tls_handle: Option<axum_server::Handle> = None;

        if self.tls_input {
            let tls_res = self
                .rt
                .block_on(async { load_or_create_tls_config(&self.store.config_dir).await });
            let tls_cfg = match tls_res {
                Ok(c) => c,
                Err(e) => {
                    self.host_error = Some(tf!("암호화 연결을 준비하지 못했습니다: {e}", e = e));
                    return;
                }
            };
            let handle = axum_server::Handle::new();
            tls_handle = Some(handle.clone());
            self.rt.spawn(async move {
                let acceptor = crate::tls::build_tls_acceptor(tls_cfg);
                if let Err(e) = axum_server::from_tcp(listener)
                    .acceptor(acceptor)
                    .handle(handle)
                    .serve(router.into_make_service_with_connect_info::<SocketAddr>())
                    .await
                {
                    tracing::error!("TLS server error: {e}");
                }
            });
        } else {
            let registered = {
                let _runtime = self.rt.enter();
                tokio::net::TcpListener::from_std(listener)
            };
            let listener = match registered {
                Ok(l) => l,
                Err(e) => {
                    self.host_error = Some(self.why_not_listening(addr, &e));
                    return;
                }
            };
            self.rt.spawn(async move {
                let server = axum::serve(
                    listener,
                    router.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .tcp_nodelay(true)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                });
                if let Err(e) = server.await {
                    tracing::error!("HTTP server error: {e}");
                }
            });
        }

        let raw_code = state.auth.current_code();
        let code_fmt = formatted_code(&raw_code);
        let relay_task = if !self.relay_input.trim().is_empty() {
            let relay_url = self.relay_input.trim().to_string();
            let store_clone = self.store.clone();
            let hub_clone = state.remote.clone();
            let auth = Arc::clone(&state.auth);
            Some(self.rt.spawn(async move {
                run_relay_bridge(relay_url, auth, store_clone, hub_clone).await;
            }))
        } else {
            None
        };

        let host_name = self.store.config.read().expect("cfg").host_name.clone();
        let mdns = MdnsAdvertiser::start(
            &self.store.identity.device_id,
            &host_name,
            addr,
            self.tls_input,
            env!("CARGO_PKG_VERSION"),
        );

        if let Some(first_url) = urls.first() {
            self.refresh_qr(first_url, &raw_code);
        }

        let local_admin = LocalAdminFile::publish(&state, addr, self.tls_input);
        tracing::info!(pairing_code = %code_fmt, urls = ?urls, "GUI host active");
        self.running_host = Some(RunningHost {
            started_with: self.saved_connection(),
            state,
            urls,
            shutdown_tx: Some(shutdown_tx),
            tls_handle,
            relay_task,
            _mdns: mdns,
            _local_admin: local_admin,
        });
        self.push_toast(ToastKind::Success, t("공유를 시작했습니다."));
    }

    pub(crate) fn stop_host(&mut self) {
        if let Some(mut h) = self.running_host.take() {
            h.stop();
            self.push_toast(ToastKind::Info, t("공유를 중지했습니다."));
        }
    }

    /// Shows the QR code for `url`. It contains the pairing code, so it changes when that does.
    pub(crate) fn refresh_qr(&mut self, url: &str, pairing_code: &str) {
        let payload = pairing_url(url, pairing_code);
        if self.qr_payload == payload && self.qr_texture.is_some() {
            return;
        }
        self.qr_url = url.to_string();
        if let Ok(code) = QrCode::new(payload.as_bytes()) {
            let w = code.width();
            let quiet = 2usize;
            let scale = 6usize;
            let total = (w + quiet * 2) * scale;
            let mut pixels = vec![Color32::WHITE; total * total];
            for y in 0..w {
                for x in 0..w {
                    if code[(x, y)] == QrColor::Dark {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                let px = (x + quiet) * scale + sx;
                                let py = (y + quiet) * scale + sy;
                                pixels[py * total + px] = Color32::from_rgb(15, 23, 42);
                            }
                        }
                    }
                }
            }
            let img = egui::ColorImage::new([total, total], pixels);
            self.qr_texture = Some(self.ctx.load_texture(
                "host_qr_code",
                img,
                egui::TextureOptions::NEAREST,
            ));
            self.qr_payload = payload;
        }
    }

    /// Trying out the video encoders of the graphics card takes a few seconds.
    pub(crate) fn check_system(&mut self) {
        self.doctor = None;
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn_blocking(move || {
            let _ = tx.send(AsyncEvent::SystemChecked(diagnose_system()));
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_peer_scan(&mut self) {
        self.scanning_peers = true;
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        let own_id = self.store.identity.device_id.clone();
        self.rt.spawn(async move {
            let peers = discover_all_peers(own_id).await;
            let _ = tx.send(AsyncEvent::PeersDiscovered(peers));
            ctx.request_repaint();
        });
    }

    pub(crate) fn start_connect(&mut self) {
        let target = match normalize_target_url(&self.connect_target_input) {
            Ok(u) if !u.is_empty() => u,
            _ => {
                self.push_toast(ToastKind::Warning, t("상대 PC의 주소를 입력하세요."));
                return;
            }
        };
        self.disconnect_viewer();
        let code = self.connect_code_input.trim().to_string();
        match connect_remote_session(
            &self.rt,
            self.ctx.clone(),
            self.store.clone(),
            target,
            code,
            self.selected_transport,
        ) {
            Ok(handle) => {
                self.session = Some(handle);
                self.session_recorded_recent = false;
                self.telemetry.clear();
                self.last_frame_seq = 0;
                self.gl_video.reset();
                self.viewer_focused = true;
                self.tab = ActiveTab::Connect;
            }
            Err(e) => {
                self.push_toast(ToastKind::Error, tf!("연결하지 못했습니다: {e}", e = e));
            }
        }
    }

    pub(crate) fn disconnect_viewer(&mut self) {
        self.release_all_held_remote_inputs();
        if self.is_fullscreen {
            self.set_fullscreen(false);
        }
        if let Some(s) = self.session.take() {
            s.disconnect();
        }
        self.session_recorded_recent = false;
        self.active_popover = None;
        self.popover_rect = None;
        self.telemetry.clear();
        self.gl_video.reset();
        self.last_frame_seq = 0;
        self.last_session_active_display = None;
        self.commander.right.reset_remote();
    }

    pub(crate) fn select_remote_display(&mut self, display_id: String) {
        self.selected_display = Some(display_id.clone());
        if let Some(s) = &self.session {
            s.select_display(display_id);
        }
    }

    pub(crate) fn picture_facts(&self) -> PictureFacts {
        let Some(session) = &self.session else {
            return PictureFacts::default();
        };
        PictureFacts {
            stats: session.stats.lock().ok().and_then(|g| g.clone()),
            session: session.current_session_state(),
            input: session.control_telemetry.lock().ok().map(|g| g.clone()),
            codec: self.last_codec,
            hardware: self.last_hw_encoded,
            decode_ms: self.last_decode_ms,
        }
    }

    pub(crate) fn picture_choices(&self) -> PictureChoices {
        PictureChoices {
            quality: self.selected_quality,
            scale: self.view_scale_mode,
            transport: self.selected_transport,
        }
    }

    pub(crate) fn apply_picture(&mut self, choices: PictureChoices) {
        let before = self.picture_choices();
        self.selected_quality = choices.quality;
        self.view_scale_mode = choices.scale;
        self.selected_transport = choices.transport;
        if let Some(session) = &self.session {
            if choices.quality != before.quality {
                session.set_quality(choices.quality);
            }
            if choices.transport != before.transport {
                session.switch_transport(choices.transport);
            }
        }
    }

    pub(crate) fn send_clipboard_draft(&mut self) {
        if let Some(session) = &self.session {
            session.send_clipboard_set(self.clipboard_draft.clone());
            self.push_toast(
                ToastKind::Success,
                t("글을 보냈습니다. 상대 PC에서 붙여넣을 수 있습니다."),
            );
        }
    }

    pub(crate) fn fetch_remote_clipboard(&mut self) {
        if let Some(session) = &self.session {
            session.request_clipboard_readback();
            self.push_toast(ToastKind::Info, t("상대 PC의 클립보드를 가져옵니다."));
        }
    }

    pub(crate) fn set_fullscreen(&mut self, fullscreen: bool) {
        if self.is_fullscreen == fullscreen {
            return;
        }
        self.is_fullscreen = fullscreen;
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(fullscreen));
        if fullscreen {
            self.hud.reveal_temporarily(Instant::now());
        }
    }

    pub(crate) fn release_all_held_remote_inputs(&mut self) {
        self.synthesized_clipboard_keys.clear();
        self.suppressed_non_ascii_keys.clear();
        self.last_command_mod = None;
        let Some(sess) = &self.session else {
            self.held_remote_keys.clear();
            self.held_remote_buttons.clear();
            self.prev_modifiers = egui::Modifiers::NONE;
            return;
        };
        for (_, (code, key_name)) in self.held_remote_keys.drain() {
            sess.send_key(code.to_string(), key_name, false, KeyModifiers::default());
        }
        for btn in self.held_remote_buttons.drain(..) {
            sess.send_mouse_button_at(btn, false, None, None);
        }
        sync_modifier_diff(sess, &mut self.prev_modifiers, egui::Modifiers::NONE);
    }

    pub(crate) fn trigger_load_local_dir(&mut self, path: Option<String>) {
        let target = path
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                if !self.commander.left.current_dir.is_empty() {
                    Some(PathBuf::from(&self.commander.left.current_dir))
                } else {
                    None
                }
            })
            .unwrap_or_else(crate::config::default_home_dir);
        let sort = self.commander.left.sort;
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.commander.left.loading = true;
        self.commander.left.error = None;

        self.rt.spawn_blocking(move || {
            let res = list_local_dir(&target, sort);
            let _ = tx.send(AsyncEvent::LocalDirLoaded(res));
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_local_mkdir(&mut self, dir: String, name: String) {
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        let reload_dir = dir.clone();
        self.rt.spawn_blocking(move || {
            let res = local_mkdir(PathBuf::from(&dir).as_path(), &name)
                .map(|_| t("새 폴더를 만들었습니다.").into());
            let _ = tx.send(AsyncEvent::LocalOpFinished { res, reload_dir });
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_local_rename(
        &mut self,
        path: String,
        new_name: String,
        reload_dir: String,
    ) {
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn_blocking(move || {
            let res = local_rename(PathBuf::from(&path).as_path(), &new_name)
                .map(|_| t("이름을 바꿨습니다.").into());
            let _ = tx.send(AsyncEvent::LocalOpFinished { res, reload_dir });
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_local_delete(&mut self, paths: Vec<String>, reload_dir: String) {
        if paths.is_empty() {
            return;
        }
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn_blocking(move || {
            let res = local_delete(&paths).map(|n| tf!("{count}개를 삭제했습니다.", count = n));
            let _ = tx.send(AsyncEvent::LocalOpFinished { res, reload_dir });
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_load_files(&mut self, path: Option<String>) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(api) = sess.api() else {
            return;
        };
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        let sort_str = self.commander.right.sort.as_api_str().to_string();
        self.commander.right.loading = true;
        self.commander.right.error = None;

        self.rt.spawn(async move {
            let roots_res = api.roots().await;
            let roots_ok = roots_res.is_ok();
            let first_root = roots_res.as_ref().ok().and_then(|r| r.first().cloned());
            let _ = tx.send(AsyncEvent::RootsLoaded(roots_res));

            let target_path = path.filter(|s| !s.is_empty()).or(first_root);
            if let Some(p) = target_path {
                let dir_res = api.list_dir(&p, Some(&sort_str)).await;
                let _ = tx.send(AsyncEvent::DirLoaded(dir_res));
            } else if roots_ok {
                let _ = tx.send(AsyncEvent::DirLoaded(Err(anyhow::anyhow!(t(
                    "상대 PC가 공유한 폴더가 없습니다."
                )))));
            }
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_upload_files(&mut self, dir: String, files: Vec<(String, Vec<u8>)>) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(api) = sess.api() else {
            return;
        };
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.push_toast(
            ToastKind::Info,
            tf!("파일 {count}개를 보내는 중…", count = files.len()),
        );
        self.rt.spawn(async move {
            let res = api.upload(&dir, files).await;
            let _ = tx.send(AsyncEvent::FilesUploaded(res, dir));
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_transfer_local_to_remote(
        &mut self,
        items: Vec<TransferSourceItem>,
        remote_dest_dir: String,
    ) {
        if items.is_empty() || remote_dest_dir.is_empty() {
            return;
        }
        if self.commander.transfer.is_some() {
            self.push_toast(
                ToastKind::Warning,
                t("지금 하는 전송이 끝난 뒤에 다시 시도하세요."),
            );
            return;
        }
        let Some(sess) = &self.session else {
            self.push_toast(ToastKind::Warning, t("먼저 상대 PC에 연결하세요."));
            return;
        };
        let Some(api) = sess.api() else {
            return;
        };
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.commander.transfer = Some(TransferProgress {
            direction: TransferDirection::LocalToRemote,
            total_files: items.len().max(1),
            completed_files: 0,
            bytes_done: 0,
            bytes_total: 0,
            current_item: t("전송 준비 중…").to_string(),
        });

        self.rt.spawn(async move {
            let tx_prog = tx.clone();
            let ctx_prog = ctx.clone();
            let summary = api
                .copy_to_host(items, remote_dest_dir, move |prog| {
                    let _ = tx_prog.send(AsyncEvent::TransferProgress(prog));
                    ctx_prog.request_repaint();
                })
                .await;
            let _ = tx.send(AsyncEvent::TransferFinished(summary));
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_transfer_remote_to_local(
        &mut self,
        items: Vec<TransferSourceItem>,
        local_dest_dir: PathBuf,
    ) {
        if items.is_empty() {
            return;
        }
        if self.commander.transfer.is_some() {
            self.push_toast(
                ToastKind::Warning,
                t("지금 하는 전송이 끝난 뒤에 다시 시도하세요."),
            );
            return;
        }
        let Some(sess) = &self.session else {
            self.push_toast(ToastKind::Warning, t("먼저 상대 PC에 연결하세요."));
            return;
        };
        let Some(api) = sess.api() else {
            return;
        };
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.commander.transfer = Some(TransferProgress {
            direction: TransferDirection::RemoteToLocal,
            total_files: items.len().max(1),
            completed_files: 0,
            bytes_done: 0,
            bytes_total: 0,
            current_item: t("전송 준비 중…").to_string(),
        });

        self.rt.spawn(async move {
            let tx_prog = tx.clone();
            let ctx_prog = ctx.clone();
            let summary = api
                .copy_from_host(items, local_dest_dir, move |prog| {
                    let _ = tx_prog.send(AsyncEvent::TransferProgress(prog));
                    ctx_prog.request_repaint();
                })
                .await;
            let _ = tx.send(AsyncEvent::TransferFinished(summary));
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_create_folder(&mut self, dir: String, name: String) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(api) = sess.api() else {
            return;
        };
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let res = api.create_folder(&dir, &name, false).await.map(|_| ());
            let _ = tx.send(AsyncEvent::FolderCreated(res, dir));
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_rename_item(
        &mut self,
        path: String,
        new_name: String,
        current_dir: String,
    ) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(api) = sess.api() else {
            return;
        };
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let res = api.rename(&path, &new_name).await;
            let _ = tx.send(AsyncEvent::ItemRenamed(res, current_dir));
            ctx.request_repaint();
        });
    }

    pub(crate) fn trigger_remote_delete_batch(&mut self, paths: Vec<String>, current_dir: String) {
        if paths.is_empty() {
            return;
        }
        let Some(sess) = &self.session else {
            return;
        };
        let Some(api) = sess.api() else {
            return;
        };
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let mut ok = 0usize;
            let mut errs = Vec::new();
            for p in paths {
                match api.delete(&p).await {
                    Ok(()) => ok += 1,
                    Err(e) => errs.push(e.to_string()),
                }
            }
            let _ = tx.send(AsyncEvent::RemoteBatchDeleted {
                ok,
                errs,
                reload_dir: current_dir,
            });
            ctx.request_repaint();
        });
    }

    #[allow(dead_code)]
    fn trigger_refresh_displays(&mut self) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(api) = sess.api() else {
            return;
        };
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let res = api.displays().await;
            let _ = tx.send(AsyncEvent::DisplaysRefreshed(res));
            ctx.request_repaint();
        });
    }

    fn drain_async_events(&mut self) {
        while let Ok(ev) = self.async_rx.try_recv() {
            match ev {
                AsyncEvent::SystemChecked(report) => self.doctor = Some(report),
                AsyncEvent::PeersDiscovered(peers) => {
                    self.peers = peers;
                    self.scanning_peers = false;
                }
                AsyncEvent::DisplaysRefreshed(res) => match res {
                    Ok(displays) => {
                        if let Some(sess) = &self.session {
                            if let Ok(mut ph) = sess.phase.lock() {
                                if let ViewerPhase::Connected(ref mut info) = *ph {
                                    info.displays = displays;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let text = tf!("모니터 목록을 가져오지 못했습니다: {e}", e = e);
                        self.push_toast(ToastKind::Error, text);
                    }
                },
                AsyncEvent::LocalDirLoaded(res) => match res {
                    Ok(list) => self.commander.left.apply_dir_listing(list),
                    Err(e) => {
                        self.commander.left.loading = false;
                        self.commander.left.error = Some(format!("{e:#}"));
                    }
                },
                AsyncEvent::LocalOpFinished { res, reload_dir } => match res {
                    Ok(msg) => {
                        self.push_toast(ToastKind::Success, msg);
                        self.trigger_load_local_dir(Some(reload_dir));
                    }
                    Err(e) => self.push_toast(ToastKind::Error, format!("{e:#}")),
                },
                AsyncEvent::RootsLoaded(res) => match res {
                    Ok(roots) => self.commander.right.roots = roots,
                    Err(e) => {
                        self.commander.right.loading = false;
                        self.commander.right.error = Some(e.to_string());
                    }
                },
                AsyncEvent::DirLoaded(res) => match res {
                    Ok(list) => self.commander.right.apply_dir_listing(list),
                    Err(e) => {
                        self.commander.right.loading = false;
                        self.commander.right.error = Some(e.to_string());
                    }
                },
                AsyncEvent::FilesUploaded(res, dir) => match res {
                    Ok(names) => {
                        let text = tf!("파일 {count}개를 보냈습니다.", count = names.len());
                        self.push_toast(ToastKind::Success, text);
                        self.trigger_load_files(Some(dir));
                    }
                    Err(e) => {
                        let why = format_friendly_file_error(&e.to_string());
                        let text = tf!("보내지 못했습니다: {why}", why = why);
                        self.push_toast(ToastKind::Error, text);
                    }
                },
                AsyncEvent::FolderCreated(res, dir) => match res {
                    Ok(()) => {
                        self.push_toast(ToastKind::Success, t("새 폴더를 만들었습니다."));
                        self.trigger_load_files(Some(dir));
                    }
                    Err(e) => {
                        let why = format_friendly_file_error(&e.to_string());
                        let text = tf!("폴더를 만들지 못했습니다: {why}", why = why);
                        self.push_toast(ToastKind::Error, text);
                    }
                },
                AsyncEvent::ItemRenamed(res, dir) => match res {
                    Ok(()) => {
                        self.push_toast(ToastKind::Success, t("이름을 바꿨습니다."));
                        self.trigger_load_files(Some(dir));
                    }
                    Err(e) => {
                        let why = format_friendly_file_error(&e.to_string());
                        let text = tf!("이름을 바꾸지 못했습니다: {why}", why = why);
                        self.push_toast(ToastKind::Error, text);
                    }
                },
                AsyncEvent::RemoteBatchDeleted {
                    ok,
                    errs,
                    reload_dir,
                } => {
                    if let Some(first) = errs.first() {
                        let text = tf!(
                            "{count}개를 삭제하지 못했습니다: {why}",
                            count = errs.len(),
                            why = format_friendly_file_error(first)
                        );
                        self.push_toast(ToastKind::Error, text);
                    } else {
                        let text = tf!("{count}개를 삭제했습니다.", count = ok);
                        self.push_toast(ToastKind::Success, text);
                    }
                    self.trigger_load_files(Some(reload_dir));
                }
                AsyncEvent::TransferProgress(prog) => {
                    self.commander.transfer = Some(prog);
                }
                AsyncEvent::TransferFinished(summary) => {
                    self.commander.transfer = None;
                    let (kind, text) = transfer_result(&summary);
                    self.push_toast(kind, text);
                    match summary.direction {
                        TransferDirection::LocalToRemote => {
                            if !summary.dest_dir.is_empty() {
                                self.trigger_load_files(Some(summary.dest_dir));
                            }
                        }
                        TransferDirection::RemoteToLocal => {
                            if !summary.dest_dir.is_empty() {
                                self.trigger_load_local_dir(Some(summary.dest_dir));
                            }
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn is_viewer_connected(&self) -> bool {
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

    fn render_sidebar(&mut self, ctx: &egui::Context, pal: &ThemePalette, is_streaming: bool) {
        let collapsed = self.sidebar_manual_collapsed.unwrap_or(is_streaming);
        let width = if collapsed { 62.0 } else { 220.0 };

        egui::SidePanel::left("studio_nav_sidebar")
            .exact_width(width)
            .resizable(false)
            .frame(theme::sidebar_frame(pal))
            .show(ctx, |ui| {
                // Header: BrandLogo + version + collapse button
                ui.horizontal(|ui| {
                    draw_icon(ui, Icon::BrandLogo, 22.0, pal.accent_indigo);
                    if !collapsed {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(
                                RichText::new("Link Anything")
                                    .font(FontId::new(14.0, semibold_family()))
                                    .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                                    .size(10.5)
                                    .color(pal.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(
                                ui,
                                pal,
                                Icon::SidebarCollapse,
                                15.0,
                                t("메뉴 접기"),
                                false,
                            )
                            .clicked()
                            {
                                self.sidebar_manual_collapsed = Some(true);
                            }
                        });
                    }
                });

                if collapsed {
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        if icon_button(ui, pal, Icon::SidebarExpand, 15.0, t("메뉴 펼치기"), false)
                            .clicked()
                        {
                            self.sidebar_manual_collapsed = Some(false);
                        }
                    });
                }

                ui.add_space(10.0);

                // Ctrl+K Command Palette trigger
                if collapsed {
                    ui.vertical_centered(|ui| {
                        if icon_button(ui, pal, Icon::Search, 16.0, t("빠른 찾기 (Ctrl+K)"), false)
                            .clicked()
                        {
                            self.command_palette.open = true;
                            self.command_palette.focus_input = true;
                        }
                    });
                } else {
                    let cmd_btn = egui::Frame::new()
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                draw_icon(ui, Icon::Search, 14.0, pal.text_muted);
                                ui.label(
                                    RichText::new(t("빠른 찾기"))
                                        .size(12.0)
                                        .color(pal.text_muted),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new("Ctrl+K")
                                                .monospace()
                                                .size(10.5)
                                                .color(pal.text_muted),
                                        );
                                    },
                                );
                            });
                        });
                    let resp = ui.interact(
                        cmd_btn.response.rect,
                        ui.id().with("sidebar_cmd_trigger"),
                        egui::Sense::click(),
                    );
                    if resp.clicked() {
                        self.command_palette.open = true;
                        self.command_palette.focus_input = true;
                    }
                }

                ui.add_space(12.0);

                // 4 Navigation Items with active accent bar & live badges
                let host_online = self.running_host.is_some();
                let pending_cnt = self
                    .running_host
                    .as_ref()
                    .map(|h| h.state.auth.pending_approvals().len())
                    .unwrap_or(0);
                let nav_items = [
                    (
                        ActiveTab::Host,
                        Icon::Broadcast,
                        t("이 PC"),
                        if pending_cnt > 0 {
                            Some((format!("{pending_cnt}"), pal.warn_fg, pal.warn_bg))
                        } else if host_online {
                            Some((t("켜짐").to_string(), pal.ok_fg, pal.ok_bg))
                        } else {
                            None
                        },
                    ),
                    (
                        ActiveTab::Connect,
                        Icon::Plug,
                        t("원격 접속"),
                        if is_streaming {
                            Some((t("연결됨").to_string(), pal.ok_fg, pal.ok_bg))
                        } else {
                            let ready = self.peers.iter().filter(|p| p.host_running).count();
                            (ready > 0).then(|| (ready.to_string(), pal.info_fg, pal.info_bg))
                        },
                    ),
                    (ActiveTab::Files, Icon::Folder, t("파일 전송"), None),
                    (ActiveTab::Doctor, Icon::Activity, t("상태 점검"), None),
                ];

                for (tab, ic, label, badge) in nav_items {
                    let active = self.tab == tab;
                    let fill = if active {
                        Color32::from_rgba_unmultiplied(
                            pal.accent_indigo.r(),
                            pal.accent_indigo.g(),
                            pal.accent_indigo.b(),
                            36,
                        )
                    } else {
                        Color32::TRANSPARENT
                    };

                    let item_frame = egui::Frame::new()
                        .fill(fill)
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(if collapsed { 8 } else { 10 }, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let ic_col = if active {
                                    pal.accent_cyan
                                } else {
                                    pal.text_secondary
                                };
                                draw_icon(ui, ic, 17.0, ic_col);
                                if !collapsed {
                                    ui.label(
                                        RichText::new(label)
                                            .font(FontId::new(13.0, semibold_family()))
                                            .color(if active {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            }),
                                    );
                                    if let Some((txt, fg, bg)) = badge {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                pill_badge(ui, &txt, fg, bg);
                                            },
                                        );
                                    }
                                }
                            });
                        });

                    if active {
                        let r = item_frame.response.rect;
                        let bar = Rect::from_min_max(
                            Pos2::new(r.left() + 1.0, r.top() + 6.0),
                            Pos2::new(r.left() + 4.0, r.bottom() - 6.0),
                        );
                        ui.painter()
                            .rect_filled(bar, CornerRadius::same(2), pal.accent_indigo);
                    }

                    let resp = ui
                        .interact(
                            item_frame.response.rect,
                            ui.id().with(("nav_tab", label)),
                            egui::Sense::click(),
                        )
                        .on_hover_text(label);
                    if resp.clicked() {
                        self.tab = tab;
                        if tab == ActiveTab::Files
                            && self.is_viewer_connected()
                            && self.commander.right.current_dir.is_empty()
                        {
                            self.trigger_load_files(None);
                        }
                    }
                    ui.add_space(4.0);
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(4.0);
                    if collapsed {
                        ui.vertical_centered(|ui| self.render_look_buttons(ui, pal));
                        return;
                    }
                    theme::elevated_frame(pal).show(ui, |ui| {
                        row_from_right(ui, 28.0, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            self.render_look_buttons(ui, pal);
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let (color, text) = if host_online {
                                        (pal.ok_fg, t("접속 받는 중"))
                                    } else {
                                        (pal.text_muted, t("공유 꺼짐"))
                                    };
                                    pulsing_dot(ui, color, host_online);
                                    let text = RichText::new(text).size(12.0);
                                    ui.label(text.color(pal.text_secondary));
                                },
                            );
                        });
                    });
                });
            });
    }

    /// Colors and language of the window.
    fn render_look_buttons(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let (icon, tip) = match self.theme_mode {
            ThemeMode::Dark => (Icon::Sun, t("밝은 화면으로 바꾸기")),
            ThemeMode::Light => (Icon::Moon, t("어두운 화면으로 바꾸기")),
        };
        if icon_button(ui, pal, icon, 15.0, tip, false).clicked() {
            self.toggle_theme();
        }
        let globe = icon_button(ui, pal, Icon::Globe, 15.0, "Language", false);
        let mut picked = None;
        egui::Popup::menu(&globe).show(|ui| {
            for language in Language::ALL {
                let current = i18n::current() == language;
                if ui.selectable_label(current, language.own_name()).clicked() {
                    picked = Some(language);
                }
            }
        });
        if let Some(language) = picked {
            self.change_language(language);
        }
    }

    fn execute_palette_action(&mut self, action: PaletteAction) {
        match action {
            PaletteAction::SwitchTab(t) => {
                self.tab = t;
                if t == ActiveTab::Files
                    && self.is_viewer_connected()
                    && self.commander.right.current_dir.is_empty()
                {
                    self.trigger_load_files(None);
                }
            }
            PaletteAction::ToggleHost => {
                if self.running_host.is_some() {
                    self.stop_host();
                } else {
                    self.start_host();
                }
            }
            PaletteAction::ToggleTheme => self.toggle_theme(),
            PaletteAction::RefreshPeers => self.trigger_peer_scan(),
            PaletteAction::ConnectUrl { url, .. } => {
                self.connect_target_input = url;
                self.start_connect();
            }
            PaletteAction::SelectDisplay(id) => self.select_remote_display(id),
            PaletteAction::ToggleFullscreen => self.set_fullscreen(!self.is_fullscreen),
            PaletteAction::RefreshDoctor => {
                self.tab = ActiveTab::Doctor;
                self.check_system();
            }
        }
    }
}

impl eframe::App for LinkAnythingApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.palette.bg_canvas.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_ui(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        self.disconnect_viewer();
        self.stop_host();
    }
}

impl LinkAnythingApp {
    pub(crate) fn update_ui(&mut self, ctx: &egui::Context) {
        self.drain_async_events();

        // Sync active display & record recent host once upon connecting
        let mut received_clipboard: Option<String> = None;
        if let Some(sess) = &self.session {
            let cur_phase = sess.phase.lock().ok().map(|g| g.clone());
            if let Some(ViewerPhase::Connected(info)) = cur_phase {
                if !self.session_recorded_recent {
                    self.session_recorded_recent = true;
                    self.store.record_recent_host(
                        sess.current_base_url(),
                        info.name.clone(),
                        format!("{:?}", info.os),
                    );
                }
            }
            let active_disp = sess.current_active_display();
            sync_selected_display_from_session(
                &mut self.selected_display,
                &mut self.last_session_active_display,
                active_disp.as_deref(),
            );
            // Sample telemetry every 400ms
            if let Some(st) = sess.stats.lock().ok().and_then(|g| g.clone()) {
                self.telemetry.push_throttled(
                    Instant::now(),
                    Duration::from_millis(400),
                    st.fps,
                    st.rtt_ms.unwrap_or(0) as f32,
                    st.bitrate_kbps as f32 / 1000.0,
                    self.last_decode_ms,
                );
            }
            received_clipboard = sess
                .clipboard_from_host
                .lock()
                .ok()
                .and_then(|mut g| g.take());
        }
        if let Some(clip) = received_clipboard {
            // Empty readbacks (image-only selection, clipboard sync disabled on the host) must not
            // wipe the local clipboard. Copies are synced silently; no toast per Ctrl+C.
            if !clip.is_empty() {
                self.clipboard_draft = clip.clone();
                ctx.copy_text(clip);
            }
        }

        let is_streaming = self.is_viewer_connected();
        let allow_fullscreen_hotkeys = is_streaming && self.tab == ActiveTab::Connect;
        let raw_events = ctx.input(|i| i.events.clone());
        let (filtered_events, hotkey_res) = self.hotkey_tracker.process_events(
            raw_events,
            allow_fullscreen_hotkeys,
            self.is_fullscreen,
            self.capture_keyboard,
        );
        self.frame_events = filtered_events;
        if hotkey_res.toggle_fullscreen {
            self.release_all_held_remote_inputs();
            self.set_fullscreen(!self.is_fullscreen);
        } else if hotkey_res.exit_fullscreen {
            self.release_all_held_remote_inputs();
            self.set_fullscreen(false);
        }

        let fullscreen_immersive =
            self.is_fullscreen && is_streaming && self.tab == ActiveTab::Connect;
        let pal = self.palette;

        // Command palette shortcut & egui keyboard zoom: ONLY when NOT capturing remote keyboard
        let capturing_remote_kb = is_streaming
            && self.tab == ActiveTab::Connect
            && self.viewer_focused
            && self.capture_keyboard;
        let lock_remote_canvas_focus = capturing_remote_kb
            && !self.command_palette.open
            && self.active_popover.is_none()
            && !egui::Popup::is_any_open(ctx);
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = !lock_remote_canvas_focus;
        });
        if lock_remote_canvas_focus {
            self.enforce_remote_canvas_focus(ctx);
        }
        let allow_palette_shortcut = !capturing_remote_kb && !fullscreen_immersive;

        let displays_for_palette: Vec<DisplayInfo> = self
            .session
            .as_ref()
            .map(|s| s.current_displays())
            .unwrap_or_default();
        let recents_for_palette = self
            .store
            .recent_hosts
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();

        if let Some(action) = render_command_palette(
            ctx,
            &pal,
            &mut self.command_palette,
            allow_palette_shortcut,
            self.running_host.is_some(),
            is_streaming,
            &self.peers,
            &recents_for_palette,
            &displays_for_palette,
        ) {
            self.execute_palette_action(action);
        }

        if !fullscreen_immersive {
            self.render_sidebar(ctx, &pal, is_streaming);
        }

        // If user switched away from the Connect tab (e.g. via sidebar or command palette),
        // release any modifiers/keys/buttons that were still held on the remote host.
        if self.tab != ActiveTab::Connect
            && (!self.held_remote_keys.is_empty()
                || !self.held_remote_buttons.is_empty()
                || self.prev_modifiers != egui::Modifiers::NONE
                || !self.synthesized_clipboard_keys.is_empty()
                || !self.suppressed_non_ascii_keys.is_empty()
                || self.last_command_mod.is_some())
        {
            self.release_all_held_remote_inputs();
        }

        let central_frame = if fullscreen_immersive {
            egui::Frame::new().fill(Color32::BLACK).inner_margin(0)
        } else {
            egui::Frame::new()
                .fill(pal.bg_canvas)
                .inner_margin(egui::Margin::same(16))
        };

        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ctx, |ui| match self.tab {
                ActiveTab::Host => self.render_host_tab(ui, &pal),
                ActiveTab::Connect => self.render_connect_tab(ui, &pal, fullscreen_immersive),
                ActiveTab::Files => self.render_files_tab(ui, &pal),
                ActiveTab::Doctor => self.render_doctor_tab(ui, &pal),
            });

        // Fullscreen Dynamic Island HUD
        if fullscreen_immersive {
            if let Some(sess) = &self.session {
                let displays = sess.current_displays();
                let facts = self.picture_facts();
                let mut choices = self.picture_choices();
                let acts = render_fullscreen_hud(
                    ctx,
                    &pal,
                    &mut self.hud,
                    &self.telemetry,
                    sess,
                    &displays,
                    self.selected_display.as_deref(),
                    &facts,
                    &mut choices,
                    &mut self.capture_keyboard,
                    !self.clipboard_draft.is_empty(),
                );
                self.apply_picture(choices);
                if acts.exit_fullscreen {
                    self.set_fullscreen(false);
                }
                if let Some(d) = acts.selected_display {
                    self.select_remote_display(d);
                }
                if acts.send_clipboard {
                    self.send_clipboard_draft();
                }
                if acts.fetch_clipboard {
                    self.fetch_remote_clipboard();
                }
            }
        }

        render_toasts(ctx, &pal, &mut self.toasts);
    }
}

pub(crate) fn sync_selected_display_from_session(
    selected_display: &mut Option<String>,
    last_session_active_display: &mut Option<String>,
    session_active_display: Option<&str>,
) {
    let Some(active) = session_active_display else {
        return;
    };
    let changed = last_session_active_display.as_deref() != Some(active);
    if changed {
        *last_session_active_display = Some(active.to_string());
        *selected_display = Some(active.to_string());
    } else if selected_display.is_none() {
        *selected_display = Some(active.to_string());
    }
}

fn is_drive_root_slash(norm: &str) -> bool {
    (norm.len() == 3 && norm.as_bytes()[1] == b':' && norm.as_bytes()[2] == b'/')
        || (norm.len() == 7
            && norm.starts_with("//?/")
            && norm.as_bytes()[5] == b':'
            && norm.as_bytes()[6] == b'/')
}

fn strip_verbatim_slash_prefix(norm: &str) -> String {
    if let Some(rest) = norm.strip_prefix("//?/UNC/") {
        return format!("//{rest}");
    }
    if let Some(rest) = norm.strip_prefix("//?/") {
        return rest.to_string();
    }
    norm.to_string()
}

pub(crate) fn display_path_label(path: &str) -> String {
    if let Some(rest) = path
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| path.strip_prefix("//?/UNC/"))
    {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix("//?/"))
    {
        return rest.to_string();
    }
    path.to_string()
}

fn normalize_path_for_match(path: &str) -> String {
    let mut norm = path.replace('\\', "/");
    while norm.len() > 1 && norm.ends_with('/') && !is_drive_root_slash(&norm) {
        norm.pop();
    }
    norm
}

pub(crate) fn longest_matching_root<'a>(
    roots: &'a [String],
    current_path: &str,
) -> Option<&'a str> {
    if current_path.is_empty() {
        return None;
    }
    let norm_cur = strip_verbatim_slash_prefix(&normalize_path_for_match(current_path));
    let win_like =
        current_path.contains('\\') || (norm_cur.len() >= 2 && norm_cur.as_bytes()[1] == b':');
    let cur_cmp = if win_like {
        norm_cur.to_ascii_lowercase()
    } else {
        norm_cur
    };

    roots
        .iter()
        .filter_map(|raw| {
            let norm_r = strip_verbatim_slash_prefix(&normalize_path_for_match(raw));
            if norm_r.is_empty() {
                return None;
            }
            let r_cmp = if win_like {
                norm_r.to_ascii_lowercase()
            } else {
                norm_r.clone()
            };
            let matches = if r_cmp == "/" {
                cur_cmp.starts_with('/')
            } else if r_cmp.ends_with('/') {
                cur_cmp.starts_with(&r_cmp) || (r_cmp.len() == 3 && cur_cmp == r_cmp[..2])
            } else {
                cur_cmp == r_cmp
                    || (cur_cmp.starts_with(&r_cmp)
                        && cur_cmp.as_bytes().get(r_cmp.len()) == Some(&b'/'))
            };
            matches.then_some((raw.as_str(), norm_r.len()))
        })
        .max_by_key(|(_, len)| *len)
        .map(|(raw, _)| raw)
}

pub(crate) fn build_breadcrumbs(roots: &[String], current_path: &str) -> Vec<(String, String)> {
    if current_path.is_empty() {
        return Vec::new();
    }
    let sep = if current_path.contains('\\')
        || (current_path.len() >= 2 && current_path.as_bytes()[1] == b':')
    {
        '\\'
    } else {
        '/'
    };

    let Some(matched_raw) = longest_matching_root(roots, current_path) else {
        return vec![(display_path_label(current_path), current_path.to_string())];
    };

    let norm_cur_full = normalize_path_for_match(current_path);
    let norm_root_full = normalize_path_for_match(matched_raw);
    let stripped_cur = strip_verbatim_slash_prefix(&norm_cur_full);
    let stripped_root = strip_verbatim_slash_prefix(&norm_root_full);

    // Preserve canonical path for server navigation while stripping `\\?\` for clean display.
    let root_canonical = if sep == '\\' {
        norm_root_full.replace('/', "\\")
    } else {
        norm_root_full.clone()
    };
    let root_display = display_path_label(&root_canonical);

    let mut crumbs = vec![(root_display, root_canonical.clone())];
    let rest = stripped_cur
        .get(stripped_root.len()..)
        .unwrap_or("")
        .trim_start_matches('/');
    if rest.is_empty() {
        return crumbs;
    }

    let mut acc = root_canonical;
    for seg in rest.split('/').filter(|s| !s.is_empty()) {
        if !acc.ends_with(['/', '\\']) {
            acc.push(sep);
        }
        acc.push_str(seg);
        crumbs.push((seg.to_string(), acc.clone()));
    }
    crumbs
}

pub(crate) fn sync_modifier_diff(
    sess: &RemoteSessionHandle,
    prev: &mut egui::Modifiers,
    cur: egui::Modifiers,
) {
    let mut tracked = *prev;
    let pairs = [
        (prev.ctrl, cur.ctrl, "ControlLeft", "Control", 0u8),
        (prev.shift, cur.shift, "ShiftLeft", "Shift", 1u8),
        (prev.alt, cur.alt, "AltLeft", "Alt", 2u8),
        (prev.mac_cmd, cur.mac_cmd, "MetaLeft", "Meta", 3u8),
    ];
    // Release removed modifiers before pressing newly-added ones so modifier swaps
    // (e.g. Ctrl <-> Meta across OS boundaries) never overlap transiently.
    for target_down in [false, true] {
        for (was, now, code, name, slot) in pairs {
            if was != now && now == target_down {
                match slot {
                    0 => tracked.ctrl = now,
                    1 => tracked.shift = now,
                    2 => tracked.alt = now,
                    _ => tracked.mac_cmd = now,
                }
                sess.send_key(
                    code.to_string(),
                    name.to_string(),
                    now,
                    viewer::modifiers_from_egui(&tracked),
                );
            }
        }
    }
    *prev = cur;
}

fn update_modifiers_for_code(mods: &mut KeyModifiers, code: &str, down: bool) {
    match code {
        "ControlLeft" | "ControlRight" => mods.ctrl = down,
        "ShiftLeft" | "ShiftRight" => mods.shift = down,
        "AltLeft" | "AltRight" => mods.alt = down,
        "MetaLeft" | "MetaRight" => mods.meta = down,
        _ => {}
    }
}

pub(crate) fn send_key_combo(sess: &RemoteSessionHandle, codes: &[&str]) {
    let mut mods = KeyModifiers::default();
    for &c in codes {
        update_modifiers_for_code(&mut mods, c, true);
        sess.send_key(c.to_string(), c.to_string(), true, mods);
    }
    for &c in codes.iter().rev() {
        update_modifiers_for_code(&mut mods, c, false);
        sess.send_key(c.to_string(), c.to_string(), false, mods);
    }
}

pub fn compute_viewport_rect(bounds: Rect, tex_size: Vec2, mode: ViewScaleMode) -> Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return bounds;
    }
    match mode {
        ViewScaleMode::Fit => {
            let scale = (bounds.width() / tex_size.x).min(bounds.height() / tex_size.y);
            Rect::from_center_size(bounds.center(), tex_size * scale)
        }
        ViewScaleMode::ActualOneToOne => Rect::from_center_size(bounds.center(), tex_size),
        ViewScaleMode::Fill => {
            let scale = (bounds.width() / tex_size.x).max(bounds.height() / tex_size.y);
            Rect::from_center_size(bounds.center(), tex_size * scale)
        }
    }
}

pub(crate) fn normalize_pos_in_rect(pos: Pos2, rect: Rect) -> (f64, f64) {
    let nx = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0) as f64;
    let ny = ((pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0) as f64;
    (nx, ny)
}

pub(crate) fn scale_scroll_delta(unit: egui::MouseWheelUnit, delta: Vec2) -> (f64, f64) {
    let mult = match unit {
        egui::MouseWheelUnit::Point => 1.0,
        egui::MouseWheelUnit::Line => 36.0,
        egui::MouseWheelUnit::Page => 240.0,
    };
    (-(delta.x as f64) * mult, -(delta.y as f64) * mult)
}

fn transfer_result(summary: &TransferSummary) -> (ToastKind, String) {
    let count = summary.files_ok;
    if let Some(first) = summary.errors.first() {
        let text = tf!(
            "파일 {count}개를 옮겼고, {failed}개는 옮기지 못했습니다: {why}",
            count = count,
            failed = summary.errors.len(),
            why = format_friendly_file_error(first)
        );
        return (ToastKind::Error, text);
    }
    let size = format_bytes(summary.bytes);
    let text = match summary.direction {
        _ if count == 0 => tf!("폴더 {count}개를 만들었습니다.", count = summary.dirs_ok),
        TransferDirection::LocalToRemote => {
            tf!(
                "파일 {count}개를 보냈습니다 ({size}).",
                count = count,
                size = size
            )
        }
        TransferDirection::RemoteToLocal => {
            tf!(
                "파일 {count}개를 받았습니다 ({size}).",
                count = count,
                size = size
            )
        }
    };
    (ToastKind::Success, text)
}

fn listen(addr: SocketAddr) -> std::io::Result<std::net::TcpListener> {
    // A host that was stopped a moment ago may still be closing its port.
    let mut attempts = 10;
    loop {
        match std::net::TcpListener::bind(addr) {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && attempts > 0 => {
                attempts -= 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e),
            Ok(listener) => {
                listener.set_nonblocking(true)?;
                return Ok(listener);
            }
        }
    }
}

/// Which devices an address is good for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Network {
    Tailscale,
    Lan,
    ThisComputer,
    Other,
}

pub(crate) fn network_of(url: &str) -> Network {
    let address = url.split("://").nth(1).unwrap_or(url);
    let host = address.split(['/', ':']).next().unwrap_or_default();
    match host.parse::<Ipv4Addr>() {
        Ok(ip) if ip.is_loopback() => Network::ThisComputer,
        Ok(ip) if is_tailscale_ipv4(ip) => Network::Tailscale,
        Ok(ip) if ip.is_private() => Network::Lan,
        _ if host == "localhost" => Network::ThisComputer,
        _ => Network::Other,
    }
}

/// "3분 전" and the like, for a time in seconds since 1970.
pub(crate) fn time_since(then: i64) -> String {
    let minutes = (now_unix_secs() as i64 - then).max(0) / 60;
    match minutes {
        0 => t("방금").into(),
        1..60 => tf!("{n}분 전", n = minutes),
        60..1440 => tf!("{n}시간 전", n = minutes / 60),
        _ => tf!("{n}일 전", n = minutes / 1440),
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_in_use_is_reported_with_and_without_tls() {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = dir.path().to_path_buf();
        let mut app = LinkAnythingApp::new_for_test(egui::Context::default(), config_dir.clone());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        app.bind_input = addr.to_string();
        let mut start = |tls| {
            app.tls_input = tls;
            app.start_host();
            assert!(app.running_host.is_none());
            app.host_error.take().unwrap()
        };
        for tls in [false, true] {
            assert!(start(tls).contains(&addr.to_string()));
        }

        // Now it is this app that has the port, in another window.
        let store = HostStore::load_or_init(Some(config_dir)).unwrap();
        store.config.write().unwrap().capture_backend = "headless".into();
        let _inside = rt.enter();
        let state = AppState::new(store);
        let _file = LocalAdminFile::publish(&state, addr, false);
        let router = build_router(state).into_make_service_with_connect_info::<SocketAddr>();
        rt.spawn(async move { axum::serve(listener, router).await });
        drop(_inside);
        assert!(start(false).contains("이미 접속을 받고 있습니다"));
    }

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
        let ctrl_alt = egui::Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };

        let (ev1, res1) = tracker.process_events(
            vec![key_ev(egui::Key::F11, true, egui::Modifiers::NONE)],
            true,
            false,
            true,
        );
        assert!(res1.toggle_fullscreen);
        assert!(ev1.is_empty());

        // Held F11 auto-repeat must also be suppressed so it never leaks or sticks on host
        let (ev1_rep, res1_rep) = tracker.process_events(
            vec![egui::Event::Key {
                key: egui::Key::F11,
                physical_key: None,
                pressed: true,
                repeat: true,
                modifiers: egui::Modifiers::NONE,
            }],
            true,
            true,
            true,
        );
        assert!(!res1_rep.toggle_fullscreen);
        assert!(ev1_rep.is_empty());

        let (ev2, res2) = tracker.process_events(
            vec![key_ev(egui::Key::F11, false, egui::Modifiers::NONE)],
            true,
            true,
            true,
        );
        assert!(!res2.toggle_fullscreen);
        assert!(ev2.is_empty());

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
        assert!(!tracker.should_suppress_modifiers(egui::Modifiers::NONE));
    }

    #[test]
    fn breadcrumbs_build_clean_segments_from_matching_root() {
        let roots = vec![
            "/home/user".to_string(),
            "/srv".to_string(),
            "/".to_string(),
        ];
        let crumbs = build_breadcrumbs(&roots, "/home/user/docs/2026");
        assert_eq!(crumbs.len(), 3);
        assert_eq!(crumbs[0], ("/home/user".into(), "/home/user".into()));
        assert_eq!(crumbs[1], ("docs".into(), "/home/user/docs".into()));
        assert_eq!(crumbs[2], ("2026".into(), "/home/user/docs/2026".into()));
        assert_eq!(
            longest_matching_root(&roots, "/home/user/docs/2026"),
            Some("/home/user")
        );

        // Prefix collision "/home/user2" must match "/" instead of "/home/user"
        assert_eq!(longest_matching_root(&roots, "/home/user2/a"), Some("/"));
        let root_crumbs = build_breadcrumbs(&roots, "/etc/systemd");
        assert_eq!(
            root_crumbs,
            vec![
                ("/".into(), "/".into()),
                ("etc".into(), "/etc".into()),
                ("systemd".into(), "/etc/systemd".into()),
            ]
        );

        // Windows drive roots and nested paths must preserve backslash separators
        let win_roots = vec![r"C:\".to_string(), r"D:\".to_string()];
        let win_crumbs = build_breadcrumbs(&win_roots, r"C:\Users\사용자\Downloads");
        assert_eq!(
            win_crumbs,
            vec![
                (r"C:\".into(), r"C:\".into()),
                ("Users".into(), r"C:\Users".into()),
                ("사용자".into(), r"C:\Users\사용자".into()),
                ("Downloads".into(), r"C:\Users\사용자\Downloads".into()),
            ]
        );
        assert_eq!(
            longest_matching_root(&win_roots, r"c:\Users\사용자"),
            Some(r"C:\")
        );

        // Windows verbatim `\\?\` paths from fs::canonicalize must preserve valid `\\?\C:\`
        // navigation targets while stripping `\\?\` for clean display labels.
        let verbatim_roots = vec![r"\\?\C:\".to_string(), r"\\?\D:\Shared".to_string()];
        assert_eq!(
            longest_matching_root(&verbatim_roots, r"\\?\C:\Users\사용자\Downloads"),
            Some(r"\\?\C:\")
        );
        let verbatim_crumbs = build_breadcrumbs(&verbatim_roots, r"\\?\C:\Users\사용자\Downloads");
        assert_eq!(
            verbatim_crumbs,
            vec![
                (r"C:\".into(), r"\\?\C:\".into()),
                ("Users".into(), r"\\?\C:\Users".into()),
                ("사용자".into(), r"\\?\C:\Users\사용자".into()),
                ("Downloads".into(), r"\\?\C:\Users\사용자\Downloads".into()),
            ]
        );
        // Mixed verbatim root + non-verbatim path still matches cleanly
        assert_eq!(
            longest_matching_root(&verbatim_roots, r"D:\Shared\2026"),
            Some(r"\\?\D:\Shared")
        );
        assert_eq!(
            display_path_label(r"\\?\UNC\fileserver\share\docs"),
            r"\\fileserver\share\docs"
        );
    }

    #[test]
    fn sync_selected_display_tracks_server_migration_and_local_selection() {
        let mut selected = None;
        let mut last_active = None;

        sync_selected_display_from_session(&mut selected, &mut last_active, Some("disp-1"));
        assert_eq!(selected.as_deref(), Some("disp-1"));
        assert_eq!(last_active.as_deref(), Some("disp-1"));

        selected = Some("disp-2".into());
        sync_selected_display_from_session(&mut selected, &mut last_active, Some("disp-1"));
        assert_eq!(selected.as_deref(), Some("disp-2"));

        sync_selected_display_from_session(&mut selected, &mut last_active, Some("disp-3"));
        assert_eq!(selected.as_deref(), Some("disp-3"));
    }

    #[test]
    fn view_scale_mode_computes_fit_actual_and_fill_rects() {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0));
        let tex = Vec2::new(1920.0, 1080.0);

        let fit = compute_viewport_rect(bounds, tex, ViewScaleMode::Fit);
        assert!((fit.height() - 500.0).abs() < 0.5);
        assert!(fit.width() < 1000.0);

        let actual = compute_viewport_rect(bounds, tex, ViewScaleMode::ActualOneToOne);
        assert!((actual.width() - 1920.0).abs() < 0.5);
        assert!((actual.height() - 1080.0).abs() < 0.5);

        let fill = compute_viewport_rect(bounds, tex, ViewScaleMode::Fill);
        assert!((fill.width() - 1000.0).abs() < 0.5);
        assert!(fill.height() > 500.0);
    }
}
