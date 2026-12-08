pub mod peers;
pub mod viewer;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use link_capture::{diagnose_system, CaptureBackend, DoctorReport};
use link_protocol::{
    ControlMessage, FileListResponse, HostPermissions, InputEvent, MouseBtn, QualityPreset,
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

use self::peers::{discover_all_peers, DiscoveredPeer, PeerSource};
use self::viewer::{
    connect_remote_session, create_remote_folder, download_remote_file, egui_key_to_web_code,
    fetch_remote_dir, fetch_remote_roots, modifiers_from_egui, normalize_target_url,
    RemoteSessionHandle, ViewerPhase,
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

enum AsyncEvent {
    PeersDiscovered(Vec<DiscoveredPeer>),
    RootsLoaded(Result<Vec<String>>),
    DirLoaded(Result<FileListResponse>),
    FileDownloaded(Result<PathBuf>),
    FolderCreated(Result<()>, String),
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
            .with_inner_size([1180.0, 780.0])
            .with_min_inner_size([840.0, 560.0])
            .with_title("link-anything"),
        ..Default::default()
    };

    let launch_opts = opts.clone();
    eframe::run_native(
        "link-anything",
        native_opts,
        Box::new(move |cc| {
            install_cjk_fonts(&cc.egui_ctx);
            apply_theme(&cc.egui_ctx);
            let app = LinkAnythingApp::new(cc.egui_ctx.clone(), rt, store, launch_opts);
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
    viewer_texture: Option<egui::TextureHandle>,
    last_frame_seq: u64,
    selected_display: Option<String>,
    selected_quality: QualityPreset,
    capture_keyboard: bool,
    viewer_focused: bool,
    hide_viewer_toolbar: bool,
    clipboard_draft: String,
    last_mouse_sent: Instant,
    prev_modifiers: egui::Modifiers,

    // Remote files tab state
    file_roots: Vec<String>,
    file_list: Option<FileListResponse>,
    files_loading: bool,
    files_error: Option<String>,
    new_folder_name: String,

    // Doctor report cache
    doctor: DoctorReport,
}

impl LinkAnythingApp {
    fn new(
        ctx: egui::Context,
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
            viewer_texture: None,
            last_frame_seq: 0,
            selected_display: None,
            selected_quality: QualityPreset::Auto,
            capture_keyboard: true,
            viewer_focused: false,
            hide_viewer_toolbar: false,
            clipboard_draft: String::new(),
            last_mouse_sent: Instant::now() - Duration::from_secs(1),
            prev_modifiers: egui::Modifiers::NONE,
            file_roots: Vec::new(),
            file_list: None,
            files_loading: false,
            files_error: None,
            new_folder_name: String::new(),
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
        let dark = egui::Color32::from_rgb(15, 20, 30);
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
        self.viewer_texture = None;
        self.last_frame_seq = 0;
        self.selected_display = None;
        self.file_roots.clear();
        self.file_list = None;
        self.files_error = None;

        match connect_remote_session(
            &self.rt,
            self.ctx.clone(),
            Arc::clone(&self.store),
            self.connect_target_input.clone(),
            self.connect_code_input.clone(),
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
        if let Some(sess) = self.session.take() {
            sess.disconnect();
        }
        self.viewer_focused = false;
    }

    fn trigger_load_files(&mut self, path: Option<String>) {
        let Some(sess) = &self.session else {
            return;
        };
        let Some(token) = sess.current_token() else {
            return;
        };
        let base_url = sess.base_url.clone();
        let tx = self.async_tx.clone();
        let ctx = self.ctx.clone();
        self.files_loading = true;
        self.files_error = None;

        self.rt.spawn(async move {
            if path.is_none() {
                let roots = fetch_remote_roots(base_url.clone(), token.clone()).await;
                let _ = tx.send(AsyncEvent::RootsLoaded(roots));
            }
            let dir_res = fetch_remote_dir(base_url, token, path).await;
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

    fn drain_async_events(&mut self) {
        while let Ok(ev) = self.async_rx.try_recv() {
            match ev {
                AsyncEvent::PeersDiscovered(list) => {
                    self.peers = list;
                    self.scanning_peers = false;
                }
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
                AsyncEvent::FolderCreated(res, dir) => match res {
                    Ok(()) => {
                        self.new_folder_name.clear();
                        self.set_toast("새 폴더를 생성했습니다.");
                        self.trigger_load_files(Some(dir));
                    }
                    Err(e) => self.set_toast(format!("폴더 생성 실패: {e}")),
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

    fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(
                egui::RichText::new("link-anything")
                    .strong()
                    .color(egui::Color32::from_rgb(226, 232, 240)),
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
                    ui.label(
                        egui::RichText::new("● 호스트 활성")
                            .color(egui::Color32::from_rgb(52, 211, 153))
                            .strong(),
                    );
                } else {
                    ui.label(
                        egui::RichText::new("○ 호스트 대기")
                            .color(egui::Color32::from_rgb(148, 163, 184)),
                    );
                }

                if let Some((msg, at)) = &self.status_toast {
                    if at.elapsed() < Duration::from_secs(6) {
                        ui.separator();
                        ui.label(
                            egui::RichText::new(msg).color(egui::Color32::from_rgb(147, 197, 253)),
                        );
                    }
                }
            });
        });
    }

    fn render_host_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("host_scroll")
            .show(ui, |ui| {
                card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("호스트 제어");
                        ui.add_space(12.0);
                        if self.running_host.is_some() {
                            let stop_btn = egui::Button::new(
                                egui::RichText::new("호스트 중지").color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_rgb(220, 38, 38));
                            if ui.add(stop_btn).clicked() {
                                self.stop_host();
                            }
                        } else {
                            let start_btn = egui::Button::new(
                                egui::RichText::new("호스트 시작").color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_rgb(37, 99, 235));
                            if ui.add(start_btn).clicked() {
                                self.start_host();
                            }
                        }
                    });

                    if let Some(err) = &self.host_error {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(err).color(egui::Color32::from_rgb(248, 113, 113)),
                        );
                    }

                    ui.add_space(8.0);
                    let running = self.running_host.is_some();
                    ui.add_enabled_ui(!running, |ui| {
                        egui::Grid::new("host_cfg_grid")
                            .num_columns(4)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                ui.label("바인드 주소:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.bind_input)
                                        .desired_width(180.0),
                                );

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

                let active_host = self
                    .running_host
                    .as_ref()
                    .map(|h| (Arc::clone(&h.state.auth), h.urls.clone()));

                if let Some((auth_arc, urls)) = active_host {
                    let raw_code = auth_arc.current_code();
                    let code_fmt = formatted_code(&raw_code);
                    let pending = auth_arc.pending_approvals();
                    let mut next_qr_url: Option<String> = None;
                    let mut toast_msg: Option<String> = None;

                    ui.add_space(10.0);
                    card_frame().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    egui::RichText::new("10자리 페어링 코드")
                                        .color(egui::Color32::from_rgb(148, 163, 184)),
                                );
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(&code_fmt)
                                            .size(28.0)
                                            .monospace()
                                            .strong()
                                            .color(egui::Color32::from_rgb(96, 165, 250)),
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

                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("접속 URL")
                                        .color(egui::Color32::from_rgb(148, 163, 184)),
                                );
                                for url in &urls {
                                    let tag = url_network_tag(url);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!("[{tag}]"))
                                                .strong()
                                                .color(egui::Color32::from_rgb(52, 211, 153)),
                                        );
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

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if let Some(qr) = &self.qr_texture {
                                        ui.vertical(|ui| {
                                            ui.image((qr.id(), egui::vec2(144.0, 144.0)));
                                            ui.label(
                                                egui::RichText::new(format!("QR: {}", self.qr_url))
                                                    .small()
                                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                                            );
                                        });
                                    }
                                },
                            );
                        });
                    });

                    if !pending.is_empty() {
                        ui.add_space(10.0);
                        egui::Frame::new()
                            .fill(egui::Color32::from_rgb(45, 34, 15))
                            .stroke(egui::Stroke::new(
                                1.5_f32,
                                egui::Color32::from_rgb(245, 158, 11),
                            ))
                            .corner_radius(8)
                            .inner_margin(12)
                            .show(ui, |ui| {
                                ui.heading(
                                    egui::RichText::new("승인 대기 중인 연결 요청")
                                        .color(egui::Color32::from_rgb(251, 191, 36)),
                                );
                                for req in pending {
                                    ui.horizontal(|ui| {
                                        ui.label(format!(
                                            "{} ({:?}) — IP: {}",
                                            req.device_name, req.os, req.remote_addr
                                        ));
                                        let approve = egui::Button::new(
                                            egui::RichText::new("승인").color(egui::Color32::WHITE),
                                        )
                                        .fill(egui::Color32::from_rgb(22, 163, 74));
                                        if ui.add(approve).clicked() {
                                            let _ = auth_arc.decide_approval(&req.request_id, true);
                                            toast_msg = Some(format!(
                                                "{} 연결을 승인했습니다.",
                                                req.device_name
                                            ));
                                        }
                                        let deny = egui::Button::new(
                                            egui::RichText::new("거부").color(egui::Color32::WHITE),
                                        )
                                        .fill(egui::Color32::from_rgb(220, 38, 38));
                                        if ui.add(deny).clicked() {
                                            let _ =
                                                auth_arc.decide_approval(&req.request_id, false);
                                            toast_msg = Some(format!(
                                                "{} 연결을 거부했습니다.",
                                                req.device_name
                                            ));
                                        }
                                    });
                                }
                            });
                    }

                    if let Some(url) = next_qr_url {
                        self.refresh_qr(&url);
                    }
                    if let Some(msg) = toast_msg {
                        self.set_toast(msg);
                    }
                }

                ui.add_space(10.0);
                card_frame().show(ui, |ui| {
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
                card_frame().show(ui, |ui| {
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
                                .desired_width(340.0),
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

                ui.add_space(10.0);
                let active_auth = self
                    .running_host
                    .as_ref()
                    .map(|h| Arc::clone(&h.state.auth));
                let mut revoke_target: Option<(String, String)> = None;
                card_frame().show(ui, |ui| {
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
                                .color(egui::Color32::from_rgb(148, 163, 184)),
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
                    self.set_toast(format!("{dev_name} 권한을 해제했습니다."));
                }
            });
    }

    fn render_connect_tab(&mut self, ui: &mut egui::Ui) {
        let phase = self
            .session
            .as_ref()
            .and_then(|s| s.phase.lock().ok().map(|g| g.clone()))
            .unwrap_or(ViewerPhase::Disconnected);
        let is_connected = matches!(phase, ViewerPhase::Connected(_));

        if !is_connected || !self.hide_viewer_toolbar {
            card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("호스트 주소:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.connect_target_input)
                            .hint_text("100.x.y.z 또는 http://192.168.0.10:8484")
                            .desired_width(250.0),
                    );
                    ui.label("페어링 코드:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.connect_code_input)
                            .hint_text("12345-67890 (등록 기기 생략 가능)")
                            .desired_width(170.0),
                    );

                    if self.session.is_some() {
                        let disc = egui::Button::new(
                            egui::RichText::new("연결 끊기").color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(220, 38, 38));
                        if ui.add(disc).clicked() {
                            self.disconnect_viewer();
                        }
                    } else {
                        let conn_btn = egui::Button::new(
                            egui::RichText::new("연결").color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(37, 99, 235));
                        if ui.add(conn_btn).clicked() {
                            self.start_connect();
                        }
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
                card_frame().show(ui, |ui| {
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
                card_frame().show(ui, |ui| {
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
                card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("연결 오류: {msg}"))
                            .color(egui::Color32::from_rgb(248, 113, 113)),
                    );
                });
                ui.add_space(10.0);
                self.render_peer_discovery_panel(ui);
            }
            ViewerPhase::Connected(info) => {
                ui.add_space(6.0);
                self.render_remote_toolbar(ui, info);
                ui.add_space(6.0);
                self.render_remote_canvas(ui);
            }
        }
    }

    fn render_peer_discovery_panel(&mut self, ui: &mut egui::Ui) {
        let mut quick_connect: Option<String> = None;
        let mut selected_target: Option<String> = None;
        let mut rescan_clicked = false;

        card_frame().show(ui, |ui| {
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
                    .color(egui::Color32::from_rgb(148, 163, 184)),
                );
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("peers_scroll")
                    .max_height(380.0)
                    .show(ui, |ui| {
                        for peer in &self.peers {
                            ui.horizontal(|ui| {
                                let (dot, state_text) = if peer.host_running {
                                    (egui::Color32::from_rgb(52, 211, 153), "호스트 실행 중")
                                } else if peer.online_tailscale {
                                    (egui::Color32::from_rgb(251, 191, 36), "온라인 (포트 대기)")
                                } else {
                                    (egui::Color32::from_rgb(100, 116, 139), "오프라인")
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
                                            .color(egui::Color32::from_rgb(148, 163, 184)),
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

        card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format!("🖥 {} ({:?})", info.name, info.os)).strong());

                if !info.displays.is_empty() {
                    let current_id = self
                        .selected_display
                        .clone()
                        .unwrap_or_else(|| info.displays[0].id.clone());
                    let current_label = info
                        .displays
                        .iter()
                        .find(|d| d.id == current_id)
                        .map(|d| format!("{} ({}x{})", d.name, d.width, d.height))
                        .unwrap_or(current_id.clone());

                    egui::ComboBox::from_id_salt("viewer_disp_combo")
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            for d in &info.displays {
                                let label = format!("{} ({}x{})", d.name, d.width, d.height);
                                if ui.selectable_label(current_id == d.id, label).clicked() {
                                    self.selected_display = Some(d.id.clone());
                                    sess.send_control(ControlMessage::SelectDisplay {
                                        id: d.id.clone(),
                                    });
                                }
                            }
                        });
                }

                let qual_label = match self.selected_quality {
                    QualityPreset::Auto => "화질: 자동",
                    QualityPreset::Crisp => "화질: 선명",
                    QualityPreset::Balanced => "화질: 균형",
                    QualityPreset::Low => "화질: 절전",
                };
                egui::ComboBox::from_id_salt("viewer_qual_combo")
                    .selected_text(qual_label)
                    .show_ui(ui, |ui| {
                        for (q, lbl) in [
                            (QualityPreset::Auto, "자동 (30fps)"),
                            (QualityPreset::Crisp, "선명 (60fps)"),
                            (QualityPreset::Balanced, "균형 (30fps)"),
                            (QualityPreset::Low, "절전 (15fps)"),
                        ] {
                            if ui
                                .selectable_label(self.selected_quality == q, lbl)
                                .clicked()
                            {
                                self.selected_quality = q;
                                sess.send_control(ControlMessage::SetQuality {
                                    preset: q,
                                    fps: None,
                                    max_edge: None,
                                    bitrate_kbps: None,
                                });
                            }
                        }
                    });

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
                        .desired_width(130.0),
                );
                if ui.small_button("→전송").clicked() && !self.clipboard_draft.is_empty() {
                    sess.send_control(ControlMessage::ClipboardSet {
                        text: self.clipboard_draft.clone(),
                    });
                    toast_msg = Some("클립보드 텍스트를 원격 호스트로 보냈습니다.");
                }

                if let Some(st) = sess.stats.lock().ok().and_then(|g| g.clone()) {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}x{} · {:.0}fps · {}kbps",
                            st.width, st.height, st.fps, st.bitrate_kbps
                        ))
                        .small()
                        .color(egui::Color32::from_rgb(148, 163, 184)),
                    );
                }

                let toggle_lbl = if self.hide_viewer_toolbar {
                    "상단 바 펼치기"
                } else {
                    "상단 바 접기"
                };
                if ui.small_button(toggle_lbl).clicked() {
                    self.hide_viewer_toolbar = !self.hide_viewer_toolbar;
                }
            });
        });

        if let Some(msg) = toast_msg {
            self.set_toast(msg);
        }
    }

    fn render_remote_canvas(&mut self, ui: &mut egui::Ui) {
        let Some(sess) = &self.session else {
            return;
        };

        let frame_snapshot = sess.latest_frame.lock().ok().and_then(|g| g.clone());

        if let Some(frame) = frame_snapshot {
            if frame.seq != self.last_frame_seq {
                self.last_frame_seq = frame.seq;
                self.viewer_texture = Some(self.ctx.load_texture(
                    "remote-desktop-frame",
                    frame.image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }

        let avail = ui.available_size();
        let (outer_rect, response) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
        ui.painter()
            .rect_filled(outer_rect, 6.0, egui::Color32::from_rgb(7, 10, 16));

        let Some(tex) = &self.viewer_texture else {
            ui.painter().text(
                outer_rect.center(),
                egui::Align2::CENTER_CENTER,
                "원격 화면 프레임 수신 중...",
                egui::FontId::proportional(16.0),
                egui::Color32::from_rgb(148, 163, 184),
            );
            return;
        };

        let tex_size = tex.size_vec2();
        let img_rect = fit_aspect_rect(outer_rect, tex_size);
        ui.painter().image(
            tex.id(),
            img_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );

        if response.clicked() || response.drag_started() {
            self.viewer_focused = true;
        }

        let events = ui.ctx().input(|i| i.events.clone());
        let cur_mods = ui.ctx().input(|i| i.modifiers);
        let hovered = ui
            .ctx()
            .input(|i| i.pointer.hover_pos())
            .filter(|p| img_rect.contains(*p));

        if let Some(pos) = hovered {
            if self.last_mouse_sent.elapsed() >= Duration::from_millis(16) {
                let (nx, ny) = normalize_pos_in_rect(pos, img_rect);
                sess.send_control(ControlMessage::Input(InputEvent::MouseMoveAbs {
                    x: nx,
                    y: ny,
                    display_id: self.selected_display.clone(),
                }));
                self.last_mouse_sent = Instant::now();
            }
        }

        for ev in events {
            match ev {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    if img_rect.contains(pos) {
                        let (nx, ny) = normalize_pos_in_rect(pos, img_rect);
                        sess.send_control(ControlMessage::Input(InputEvent::MouseMoveAbs {
                            x: nx,
                            y: ny,
                            display_id: self.selected_display.clone(),
                        }));
                        let mapped = match button {
                            egui::PointerButton::Primary => Some(MouseBtn::Left),
                            egui::PointerButton::Secondary => Some(MouseBtn::Right),
                            egui::PointerButton::Middle => Some(MouseBtn::Middle),
                            _ => None,
                        };
                        if let Some(btn) = mapped {
                            sess.send_control(ControlMessage::Input(InputEvent::MouseButton {
                                button: btn,
                                down: pressed,
                            }));
                        }
                    } else if pressed {
                        self.viewer_focused = false;
                    }
                }
                egui::Event::MouseWheel { unit, delta, .. } => {
                    if hovered.is_some() {
                        let (dx, dy) = scale_scroll_delta(unit, delta);
                        sess.send_control(ControlMessage::Input(InputEvent::MouseScroll {
                            dx,
                            dy,
                        }));
                    }
                }
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    if self.capture_keyboard
                        && self.viewer_focused
                        && !repeat
                        && !ui.ctx().wants_keyboard_input()
                    {
                        sync_modifier_diff(sess, &mut self.prev_modifiers, modifiers);
                        if let Some(code) = egui_key_to_web_code(key) {
                            sess.send_control(ControlMessage::Input(InputEvent::Key {
                                code: code.to_string(),
                                key: format!("{key:?}"),
                                down: pressed,
                                modifiers: modifiers_from_egui(&modifiers),
                            }));
                        }
                    }
                }
                egui::Event::Text(text) | egui::Event::Paste(text)
                    if self.capture_keyboard
                        && self.viewer_focused
                        && !ui.ctx().wants_keyboard_input()
                        && !text.is_empty()
                        && (!text.is_ascii()
                            || !text.chars().all(|c| c.is_ascii_alphanumeric())) =>
                {
                    sess.send_control(ControlMessage::Input(InputEvent::Text { text }));
                }
                _ => {}
            }
        }

        if self.capture_keyboard && self.viewer_focused && !ui.ctx().wants_keyboard_input() {
            sync_modifier_diff(sess, &mut self.prev_modifiers, cur_mods);
        }
    }

    fn render_files_tab(&mut self, ui: &mut egui::Ui) {
        let connected = self
            .session
            .as_ref()
            .and_then(|s| s.current_token())
            .is_some();

        if !connected {
            card_frame().show(ui, |ui| {
                ui.label("먼저 [원격 연결] 탭에서 호스트에 연결하세요.");
            });
            return;
        }

        let mut nav_target: Option<Option<String>> = None;
        let mut download_target: Option<(String, String)> = None;
        let mut mkdir_target: Option<(String, String)> = None;

        card_frame().show(ui, |ui| {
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

            if self.files_loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("불러오는 중...");
                });
            }

            if let Some(err) = &self.files_error {
                ui.label(egui::RichText::new(err).color(egui::Color32::from_rgb(248, 113, 113)));
            }

            if let Some(list) = &self.file_list {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if let Some(parent) = &list.parent {
                        if ui.button("⬆ 상위 폴더").clicked() {
                            nav_target = Some(Some(parent.clone()));
                        }
                    }
                    ui.monospace(&list.path);
                });

                if list.writable {
                    ui.horizontal(|ui| {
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
                    });
                }

                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .id_salt("files_scroll")
                    .show(ui, |ui| {
                        for entry in &list.entries {
                            ui.horizontal(|ui| {
                                let icon = if entry.is_dir { "📁" } else { "📄" };
                                if entry.is_dir {
                                    if ui.button(format!("{icon} {}", entry.name)).clicked() {
                                        nav_target = Some(Some(entry.path.clone()));
                                    }
                                } else {
                                    ui.label(format!("{icon} {}", entry.name));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("다운로드").clicked() {
                                                download_target =
                                                    Some((entry.path.clone(), entry.name.clone()));
                                            }
                                            ui.label(
                                                egui::RichText::new(format_bytes(entry.size))
                                                    .small()
                                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                                            );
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
        if let Some((dir, name)) = mkdir_target {
            self.trigger_create_folder(dir, name);
        }
    }

    fn render_doctor_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("doctor_scroll")
            .show(ui, |ui| {
                card_frame().show(ui, |ui| {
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
                        });

                    ui.add_space(10.0);
                    ui.heading("항목별 점검");
                    for (label, ok, detail) in &self.doctor.checks {
                        ui.horizontal(|ui| {
                            let badge = if *ok {
                                egui::RichText::new("[OK]")
                                    .color(egui::Color32::from_rgb(52, 211, 153))
                                    .strong()
                            } else {
                                egui::RichText::new("[--]")
                                    .color(egui::Color32::from_rgb(251, 191, 36))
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

        if self.running_host.is_some()
            || matches!(
                self.session
                    .as_ref()
                    .and_then(|s| s.phase.lock().ok().map(|g| g.clone())),
                Some(ViewerPhase::Connecting(_) | ViewerPhase::WaitingApproval { .. })
            )
        {
            ctx.request_repaint_after(Duration::from_millis(400));
        }

        egui::TopBottomPanel::top("top_nav").show(ctx, |ui| {
            ui.add_space(4.0);
            self.render_top_bar(ui);
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            ActiveTab::Host => self.render_host_tab(ui),
            ActiveTab::Connect => self.render_connect_tab(ui),
            ActiveTab::Files => self.render_files_tab(ui),
            ActiveTab::Doctor => self.render_doctor_tab(ui),
        });
    }
}

fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(24, 32, 48))
        .stroke(egui::Stroke::new(
            1.0_f32,
            egui::Color32::from_rgb(42, 54, 79),
        ))
        .corner_radius(8)
        .inner_margin(12)
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = egui::Color32::from_rgb(15, 20, 30);
    visuals.window_fill = egui::Color32::from_rgb(15, 20, 30);
    visuals.extreme_bg_color = egui::Color32::from_rgb(10, 14, 22);
    ctx.set_visuals(visuals);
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
    let pairs = [
        (prev.ctrl, next.ctrl, "ControlLeft"),
        (prev.shift, next.shift, "ShiftLeft"),
        (prev.alt, next.alt, "AltLeft"),
        (prev.mac_cmd, next.mac_cmd, "MetaLeft"),
    ];
    for (was, is, code) in pairs {
        if was != is {
            sess.send_control(ControlMessage::Input(InputEvent::Key {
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
