use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use link_protocol::{
    decode_binary_input_ack, encode_binary_input, ArbitrationPolicy, BinaryInputFrame,
    BinaryInputPayload, CaptureState, ControlMessage, DisplayInfo, FileListResponse, HostInfo,
    HostSessionSummary, InputEvent, InputRole, KeyModifiers, MouseBtn, OsKind, QualityPreset,
    SessionEndReason, StreamStats, TransportMode,
};
use openh264::decoder::Decoder as OpenH264Decoder;
use openh264::formats::YUVSource;
use serde_json::json;
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{error::ProtocolError, Error as WsError, Message as TMsg},
};

use crate::client_cli::{
    parse_api_json, poll_pair_status_once, submit_pair_request, try_ed25519_login,
};
use crate::config::{default_home_dir, HostStore};

use super::gl_video::{VideoFrameData, YuvColorSpace, YuvFrame};

const MAX_VIDEO_QUEUE_LEN: usize = 3;

#[derive(Clone)]
pub struct DecodedFrame {
    pub data: VideoFrameData,
    pub seq: u64,
    pub codec: &'static str,
    pub hw_encoded: bool,
    pub decode_ms: f32,
}

#[derive(Debug, Clone)]
pub struct SessionStateSnapshot {
    pub session_id: String,
    pub role: InputRole,
    pub policy: ArbitrationPolicy,
    pub lock_holder: Option<String>,
    pub active_display: String,
    pub encoder_backend: String,
    pub capture_backend: String,
    pub viewer_count: usize,
}

/// Why there is no fresh picture, or `None` while the host is sending one.
pub fn capture_state_text(state: CaptureState) -> Option<&'static str> {
    match state {
        CaptureState::Live => None,
        CaptureState::Locked => Some("상대 PC가 잠겨 있습니다. 잠금을 풀면 화면이 나옵니다."),
        CaptureState::AwaitingPermission => {
            Some("상대 PC에 화면 공유를 허용할지 묻는 창이 떠 있습니다. 허용해 주세요.")
        }
        CaptureState::Denied => {
            Some("상대 PC에서 화면 공유를 거부했습니다. 다시 연결하면 한 번 더 묻습니다.")
        }
        CaptureState::Unavailable => {
            Some("상대 PC의 화면을 가져오지 못하고 있습니다. 자동으로 다시 시도합니다.")
        }
    }
}

fn session_end_text(reason: SessionEndReason) -> &'static str {
    match reason {
        SessionEndReason::Kicked => "상대 PC에서 이 연결을 끊었습니다",
        SessionEndReason::Revoked => {
            "상대 PC에서 이 기기의 등록을 해제했습니다. 다시 연결하려면 새 코드가 필요합니다"
        }
        SessionEndReason::RemoteDisabled => "상대 PC에서 원격 제어를 껐습니다",
    }
}

#[derive(Debug, Clone)]
pub enum ViewerPhase {
    Disconnected,
    Connecting(String),
    WaitingApproval { request_id: String },
    Connected(HostInfo),
    Error(String),
}

#[derive(Debug, Clone, Default)]
pub struct ControlTelemetry {
    pub control_connected: bool,
    pub dedicated_channel: bool,
    pub input_rtt_ms: Option<u32>,
    pub input_rtt_p99_ms: Option<u32>,
    pub host_exec_us: Option<u32>,
    pub coalesced_moves: u64,
    pub reliable_sent: u64,
}

#[derive(Debug, Clone)]
enum ClientReliableInput {
    MouseButtonWithPos {
        button: MouseBtn,
        down: bool,
        pos: Option<(f64, f64)>,
        display_id: Option<String>,
    },
    Key {
        code: String,
        down: bool,
        modifiers: KeyModifiers,
    },
    Text {
        text: String,
    },
    ImeToggle,
    ClipboardSet {
        text: String,
    },
    ClipboardReadback,
}

pub struct ClientInputQueue {
    latest_move: Mutex<Option<(f64, f64, Option<String>)>>,
    pending_scroll: Mutex<(f64, f64)>,
    reliable: Mutex<VecDeque<ClientReliableInput>>,
    coalesced_moves: AtomicU64,
    reliable_sent: AtomicU64,
    wake: Notify,
}

impl ClientInputQueue {
    fn new() -> Self {
        Self {
            latest_move: Mutex::new(None),
            pending_scroll: Mutex::new((0.0, 0.0)),
            reliable: Mutex::new(VecDeque::with_capacity(64)),
            coalesced_moves: AtomicU64::new(0),
            reliable_sent: AtomicU64::new(0),
            wake: Notify::new(),
        }
    }

    pub fn push_move(&self, x: f64, y: f64, display_id: Option<String>) {
        if let Ok(mut g) = self.latest_move.lock() {
            if g.is_some() {
                self.coalesced_moves.fetch_add(1, Ordering::Relaxed);
            }
            *g = Some((x, y, display_id));
        }
        self.wake.notify_one();
    }

    pub fn push_scroll(&self, dx: f64, dy: f64) {
        if let Ok(mut g) = self.pending_scroll.lock() {
            g.0 += dx;
            g.1 += dy;
        }
        self.wake.notify_one();
    }

    fn push_reliable(&self, ev: ClientReliableInput) {
        if let Ok(mut q) = self.reliable.lock() {
            if q.len() < 256 {
                q.push_back(ev);
                self.reliable_sent.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.wake.notify_one();
    }

    fn take_next_payload(&self) -> Option<BinaryInputPayload> {
        if let Ok(mut q) = self.reliable.lock() {
            if let Some(ev) = q.pop_front() {
                return Some(match ev {
                    ClientReliableInput::MouseButtonWithPos {
                        button,
                        down,
                        pos,
                        display_id,
                    } => BinaryInputPayload::MouseButtonWithPos {
                        button,
                        down,
                        pos,
                        display_id,
                    },
                    ClientReliableInput::Key {
                        code,
                        down,
                        modifiers,
                    } => BinaryInputPayload::Key {
                        code,
                        down,
                        modifiers,
                    },
                    ClientReliableInput::Text { text } => BinaryInputPayload::Text { text },
                    ClientReliableInput::ImeToggle => BinaryInputPayload::ImeToggle,
                    ClientReliableInput::ClipboardSet { text } => {
                        BinaryInputPayload::ClipboardSet { text }
                    }
                    ClientReliableInput::ClipboardReadback => BinaryInputPayload::ClipboardReadback,
                });
            }
        }
        if let Ok(mut s) = self.pending_scroll.lock() {
            if s.0.abs() > 0.01 || s.1.abs() > 0.01 {
                let (dx, dy) = (s.0, s.1);
                *s = (0.0, 0.0);
                return Some(BinaryInputPayload::MouseScroll { dx, dy });
            }
        }
        if let Ok(mut m) = self.latest_move.lock() {
            if let Some((x, y, display_id)) = m.take() {
                return Some(BinaryInputPayload::MouseMoveAbs { x, y, display_id });
            }
        }
        None
    }

    #[cfg(test)]
    pub fn drain_for_test(&self) -> Vec<BinaryInputPayload> {
        let mut out = Vec::new();
        while let Some(payload) = self.take_next_payload() {
            out.push(payload);
        }
        out
    }
}

pub struct RemoteSessionHandle {
    pub phase: Arc<Mutex<ViewerPhase>>,
    pub latest_frame: Arc<Mutex<Option<DecodedFrame>>>,
    pub stats: Arc<Mutex<Option<StreamStats>>>,
    pub session_state: Arc<Mutex<Option<SessionStateSnapshot>>>,
    pub viewers_summary: Arc<Mutex<Option<HostSessionSummary>>>,
    pub capture_state: Arc<Mutex<CaptureState>>,
    pub displays: Arc<Mutex<Vec<DisplayInfo>>>,
    pub active_display: Arc<Mutex<Option<String>>>,
    pub clipboard_from_host: Arc<Mutex<Option<String>>>,
    pub control_telemetry: Arc<Mutex<ControlTelemetry>>,
    pub input_queue: Arc<ClientInputQueue>,
    pub control_tx: mpsc::UnboundedSender<ControlMessage>,
    pub base_url: String,
    resolved_base_url: Arc<Mutex<String>>,
    pub token: Arc<Mutex<Option<String>>>,
    pub shutdown: Arc<AtomicBool>,
    notify_stop: Arc<Notify>,
}

impl RemoteSessionHandle {
    pub fn send_control(&self, msg: ControlMessage) {
        let _ = self.control_tx.send(msg);
    }

    pub fn send_mouse_move(&self, x: f64, y: f64, display_id: Option<String>) {
        self.input_queue.push_move(x, y, display_id);
    }

    pub fn send_mouse_button_at(
        &self,
        button: MouseBtn,
        down: bool,
        pos: Option<(f64, f64)>,
        display_id: Option<String>,
    ) {
        self.input_queue
            .push_reliable(ClientReliableInput::MouseButtonWithPos {
                button,
                down,
                pos,
                display_id,
            });
    }

    pub fn send_mouse_scroll(&self, dx: f64, dy: f64) {
        self.input_queue.push_scroll(dx, dy);
    }

    pub fn send_key(&self, code: String, _key: String, down: bool, modifiers: KeyModifiers) {
        self.input_queue.push_reliable(ClientReliableInput::Key {
            code,
            down,
            modifiers,
        });
    }

    pub fn send_text(&self, text: String) {
        self.input_queue
            .push_reliable(ClientReliableInput::Text { text });
    }

    pub fn remote_os(&self) -> Option<OsKind> {
        self.phase.lock().ok().and_then(|g| match &*g {
            ViewerPhase::Connected(info) => Some(info.os),
            _ => None,
        })
    }

    #[cfg(test)]
    pub fn dummy_connected_with_ctrl_rx_for_test(
        info: HostInfo,
    ) -> (Self, mpsc::UnboundedReceiver<ControlMessage>) {
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        let handle = Self {
            phase: Arc::new(Mutex::new(ViewerPhase::Connected(info))),
            latest_frame: Arc::new(Mutex::new(None)),
            stats: Arc::new(Mutex::new(None)),
            session_state: Arc::new(Mutex::new(None)),
            viewers_summary: Arc::new(Mutex::new(None)),
            capture_state: Arc::default(),
            displays: Arc::new(Mutex::new(Vec::new())),
            active_display: Arc::new(Mutex::new(None)),
            clipboard_from_host: Arc::new(Mutex::new(None)),
            control_telemetry: Arc::new(Mutex::new(ControlTelemetry::default())),
            input_queue: Arc::new(ClientInputQueue::new()),
            control_tx,
            base_url: "http://127.0.0.1:9999".to_string(),
            resolved_base_url: Arc::new(Mutex::new("http://127.0.0.1:9999".to_string())),
            token: Arc::new(Mutex::new(Some("test-token".to_string()))),
            shutdown: Arc::new(AtomicBool::new(false)),
            notify_stop: Arc::new(Notify::new()),
        };
        (handle, control_rx)
    }

    #[cfg(test)]
    pub fn dummy_connected_for_test(info: HostInfo) -> Self {
        Self::dummy_connected_with_ctrl_rx_for_test(info).0
    }

    pub fn send_ime_toggle(&self) {
        self.input_queue
            .push_reliable(ClientReliableInput::ImeToggle);
    }

    /// Publishes viewer clipboard text to the host ahead of any later key in the same ordered
    /// input stream, so a forwarded paste shortcut pastes exactly this text.
    pub fn send_clipboard_set(&self, text: String) {
        self.input_queue
            .push_reliable(ClientReliableInput::ClipboardSet { text });
    }

    /// Requests the host clipboard after every earlier queued input (e.g. a forwarded copy
    /// shortcut) was injected; the reply arrives as `clipboard_data`.
    pub fn request_clipboard_readback(&self) {
        self.input_queue
            .push_reliable(ClientReliableInput::ClipboardReadback);
    }

    pub fn select_display(&self, id: String) {
        if let Ok(mut g) = self.active_display.lock() {
            *g = Some(id.clone());
        }
        self.send_control(ControlMessage::SelectDisplay { id });
    }

    pub fn set_quality(&self, preset: QualityPreset) {
        self.send_control(ControlMessage::SetQuality {
            preset,
            fps: None,
            max_edge: None,
            bitrate_kbps: None,
        });
    }

    pub fn switch_transport(&self, mode: TransportMode) {
        self.send_control(ControlMessage::SwitchTransport {
            mode,
            audio_only: false,
        });
    }

    pub fn request_input_control(&self) {
        self.send_control(ControlMessage::RequestInputControl);
    }

    pub fn release_input_control(&self) {
        self.send_control(ControlMessage::ReleaseInputControl);
    }

    pub fn request_keyframe(&self) {
        self.send_control(ControlMessage::RequestKeyframe);
    }

    pub fn current_displays(&self) -> Vec<DisplayInfo> {
        self.displays.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn update_displays(&self, next: Vec<DisplayInfo>) {
        if let Ok(mut g) = self.displays.lock() {
            *g = next.clone();
        }
        if let Ok(mut p) = self.phase.lock() {
            if let ViewerPhase::Connected(info) = &mut *p {
                info.displays = next;
            }
        }
    }

    pub fn current_session_state(&self) -> Option<SessionStateSnapshot> {
        self.session_state.lock().ok().and_then(|g| g.clone())
    }

    pub fn current_active_display(&self) -> Option<String> {
        self.active_display.lock().ok().and_then(|g| g.clone())
    }

    pub fn current_viewers_summary(&self) -> Option<HostSessionSummary> {
        self.viewers_summary.lock().ok().and_then(|g| g.clone())
    }

    pub fn disconnect(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.notify_stop.notify_waiters();
    }

    pub fn current_token(&self) -> Option<String> {
        self.token.lock().ok().and_then(|g| g.clone())
    }

    pub fn current_base_url(&self) -> String {
        self.resolved_base_url
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_else(|| self.base_url.clone())
    }
}

impl Drop for RemoteSessionHandle {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Resolves the active display ID, keeping `current` if still present, else preferring `primary`,
/// else falling back to the first display.
pub fn resolve_default_display_id(
    displays: &[DisplayInfo],
    current: Option<&str>,
) -> Option<String> {
    if let Some(cur) = current {
        if displays.iter().any(|d| d.id == cur) {
            return Some(cur.to_string());
        }
    }
    displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| displays.first())
        .map(|d| d.id.clone())
}

pub fn normalize_target_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("Host address is empty");
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    if trimmed.contains(':') {
        return Ok(format!("http://{trimmed}"));
    }
    Ok(format!("http://{trimmed}:8484"))
}

pub fn alternate_scheme_url(base_url: &str) -> Option<String> {
    if let Some(rest) = base_url.strip_prefix("https://") {
        Some(format!("http://{rest}"))
    } else {
        base_url
            .strip_prefix("http://")
            .map(|rest| format!("https://{rest}"))
    }
}

async fn resolve_reachable_base_url(client: &reqwest::Client, initial_url: &str) -> Result<String> {
    let first_err = match client
        .get(format!("{initial_url}/api/health"))
        .timeout(Duration::from_secs(3))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => return Ok(initial_url.to_string()),
        Ok(resp) => format!("HTTP {}", resp.status()),
        Err(e) => e.to_string(),
    };

    if let Some(alt_url) = alternate_scheme_url(initial_url) {
        if let Ok(resp) = client
            .get(format!("{alt_url}/api/health"))
            .timeout(Duration::from_secs(3))
            .send()
            .await
        {
            if resp.status().is_success() {
                return Ok(alt_url);
            }
        }
    }

    bail!(
        "호스트에 연결할 수 없습니다 ({initial_url}) — 상대 PC에서 Link Anything 호스트가 실행 중인지, 네트워크/방화벽을 확인하세요. ({first_err})"
    )
}

pub fn to_ws_url(base_url: &str, token: &str) -> String {
    let ws_base = if let Some(rest) = base_url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base_url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        format!("ws://{base_url}")
    };
    format!("{ws_base}/ws/remote?token={token}")
}

pub fn to_control_ws_url(base_url: &str, token: &str, session_id: Option<&str>) -> String {
    let ws_base = if let Some(rest) = base_url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base_url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        format!("ws://{base_url}")
    };
    match session_id {
        Some(sid) if !sid.is_empty() => {
            format!("{ws_base}/ws/control?token={token}&session_id={sid}")
        }
        _ => format!("{ws_base}/ws/control?token={token}"),
    }
}

pub(crate) fn build_http_client(timeout_secs: u64) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .danger_accept_invalid_certs(true)
        .build()?)
}

pub fn is_recoverable_ws_error(err: &WsError) -> bool {
    match err {
        WsError::Io(io_err) => {
            if matches!(
                io_err.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::TimedOut
            ) {
                return true;
            }
            let msg = io_err.to_string();
            msg.contains("close_notify") || msg.contains("unexpected-eof")
        }
        WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => true,
        _ => false,
    }
}

pub fn format_ws_stream_error(err: &WsError) -> String {
    if is_recoverable_ws_error(err) {
        "호스트와의 보안 스트림 연결이 예기치 않게 종료되었습니다 (호스트 종료·재시작 또는 네트워크 단절)".to_string()
    } else {
        let raw = err.to_string();
        if raw.contains("docs.rs/rustls") {
            "호스트와의 TLS 스트림 오류가 발생했습니다".to_string()
        } else {
            format!("스트림 오류: {raw}")
        }
    }
}

pub fn build_viewer_hello(
    viewer_id: Option<String>,
    device_name: Option<String>,
    preferred_transport: TransportMode,
) -> ControlMessage {
    ControlMessage::Hello {
        viewer_id,
        device_name,
        os: Some(OsKind::current_host()),
        supports_h264: true,
        supports_tile: true,
        preferred_transport: Some(preferred_transport),
        audio_only: false,
    }
}

pub fn connect_remote_session(
    rt: &tokio::runtime::Runtime,
    ctx: egui::Context,
    store: Arc<HostStore>,
    raw_target: String,
    code: String,
    preferred_transport: TransportMode,
) -> Result<RemoteSessionHandle> {
    let base_url = normalize_target_url(&raw_target)?;
    let resolved_base_url = Arc::new(Mutex::new(base_url.clone()));
    let (control_tx, mut control_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let phase = Arc::new(Mutex::new(ViewerPhase::Connecting(base_url.clone())));
    let latest_frame = Arc::new(Mutex::new(None));
    let stats = Arc::new(Mutex::new(None));
    let session_state = Arc::new(Mutex::new(None));
    let viewers_summary = Arc::new(Mutex::new(None));
    let capture_state: Arc<Mutex<CaptureState>> = Arc::default();
    let displays_slot = Arc::new(Mutex::new(Vec::new()));
    let active_display = Arc::new(Mutex::new(None));
    let clipboard_from_host = Arc::new(Mutex::new(None));
    let control_telemetry = Arc::new(Mutex::new(ControlTelemetry::default()));
    let input_queue = Arc::new(ClientInputQueue::new());
    let token_slot = Arc::new(Mutex::new(None));
    let shutdown = Arc::new(AtomicBool::new(false));
    let notify_stop = Arc::new(Notify::new());

    let handle = RemoteSessionHandle {
        phase: Arc::clone(&phase),
        latest_frame: Arc::clone(&latest_frame),
        stats: Arc::clone(&stats),
        session_state: Arc::clone(&session_state),
        viewers_summary: Arc::clone(&viewers_summary),
        capture_state: Arc::clone(&capture_state),
        displays: Arc::clone(&displays_slot),
        active_display: Arc::clone(&active_display),
        clipboard_from_host: Arc::clone(&clipboard_from_host),
        control_telemetry: Arc::clone(&control_telemetry),
        input_queue: Arc::clone(&input_queue),
        control_tx: control_tx.clone(),
        base_url: base_url.clone(),
        resolved_base_url: Arc::clone(&resolved_base_url),
        token: Arc::clone(&token_slot),
        shutdown: Arc::clone(&shutdown),
        notify_stop: Arc::clone(&notify_stop),
    };

    let viewer_device_id = store.identity.device_id.clone();
    let viewer_device_name = store
        .config
        .read()
        .map(|c| c.host_name.clone())
        .unwrap_or_else(|_| "Desktop Viewer".to_string());

    rt.spawn(async move {
        let client = match build_http_client(15) {
            Ok(c) => c,
            Err(e) => {
                set_phase(&phase, ViewerPhase::Error(e.to_string()), &ctx);
                return;
            }
        };

        let mut active_url = match resolve_reachable_base_url(&client, &base_url).await {
            Ok(url) => url,
            Err(e) => {
                if !shutdown.load(Ordering::Relaxed) {
                    set_phase(&phase, ViewerPhase::Error(e.to_string()), &ctx);
                }
                return;
            }
        };
        if active_url != base_url {
            if let Ok(mut g) = resolved_base_url.lock() {
                *g = active_url.clone();
            }
            set_phase(&phase, ViewerPhase::Connecting(active_url.clone()), &ctx);
        }

        let auth_res =
            authenticate_viewer(&client, &active_url, &store, &code, &phase, &shutdown, &ctx).await;

        let mut session_token = match auth_res {
            Ok(tk) => tk,
            Err(e) => {
                if !shutdown.load(Ordering::Relaxed) {
                    set_phase(&phase, ViewerPhase::Error(e.to_string()), &ctx);
                }
                return;
            }
        };

        if shutdown.load(Ordering::Relaxed) {
            return;
        }

        let info_resp = match client
            .get(format!("{active_url}/api/host"))
            .bearer_auth(&session_token)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                set_phase(&phase, ViewerPhase::Error(e.to_string()), &ctx);
                return;
            }
        };
        let host_info: HostInfo = match parse_api_json(info_resp).await {
            Ok(info) => info,
            Err(e) => {
                set_phase(&phase, ViewerPhase::Error(e.to_string()), &ctx);
                return;
            }
        };

        let default_disp = resolve_default_display_id(&host_info.displays, None);
        if let Ok(mut g) = displays_slot.lock() {
            *g = host_info.displays.clone();
        }
        if let Ok(mut g) = active_display.lock() {
            *g = default_disp.clone();
        }
        if let Ok(mut g) = token_slot.lock() {
            *g = Some(session_token.clone());
        }
        set_phase(&phase, ViewerPhase::Connected(host_info), &ctx);

        let frame_seq = Arc::new(AtomicU64::new(0));
        let decoder_queue = spawn_video_decoder_thread(
            Arc::clone(&latest_frame),
            Arc::clone(&frame_seq),
            control_tx.clone(),
            Arc::clone(&shutdown),
            ctx.clone(),
        );

        enum DisconnectReason {
            UserShutdown,
            ServerClosed,
            RecoverableDrop(String),
            FatalError(String),
        }

        const MAX_WS_RECONNECTS: usize = 3;
        const RECONNECT_BACKOFF_MS: [u64; MAX_WS_RECONNECTS] = [400, 1000, 2000];
        let mut reconnect_attempts = 0usize;
        let mut last_disconnect_msg =
            "호스트와의 보안 스트림 연결이 예기치 않게 종료되었습니다".to_string();

        'ws_reconnect: loop {
            if shutdown.load(Ordering::Relaxed) {
                break;
            }

            let ws_url = to_ws_url(&active_url, &session_token);
            let connector = ws_url
                .starts_with("wss://")
                .then(crate::tls::self_signed_ws_connector);
            // disable_nagle = true eliminates 40-200ms Nagle + Delayed ACK stalls.
            let mut ws_res = connect_async_tls_with_config(&ws_url, None, true, connector).await;

            // If a reconnect hits HTTP 401/403 (e.g. host restarted and cleared in-memory sessions),
            // silently refresh the session token via Ed25519 trusted-device login once.
            if reconnect_attempts > 0 {
                if let Err(WsError::Http(ref resp)) = ws_res {
                    let status = resp.status().as_u16();
                    if status == 401 || status == 403 {
                        if let Ok(fresh_token) =
                            try_ed25519_login(&client, &active_url, &store).await
                        {
                            session_token = fresh_token;
                            if let Ok(mut g) = token_slot.lock() {
                                *g = Some(session_token.clone());
                            }
                            let retry_url = to_ws_url(&active_url, &session_token);
                            let retry_conn = retry_url
                                .starts_with("wss://")
                                .then(crate::tls::self_signed_ws_connector);
                            ws_res = connect_async_tls_with_config(
                                &retry_url, None, true, retry_conn,
                            )
                            .await;
                        }
                    }
                }
            }

            let ws_stream = match ws_res {
                Ok((ws, _)) => ws,
                Err(e) => {
                    if reconnect_attempts == 0 {
                        if !shutdown.load(Ordering::Relaxed) {
                            set_phase(
                                &phase,
                                ViewerPhase::Error(format!("WebSocket connection failed: {e}")),
                                &ctx,
                            );
                        }
                        break;
                    }
                    if reconnect_attempts < MAX_WS_RECONNECTS && !shutdown.load(Ordering::Relaxed) {
                        let delay = RECONNECT_BACKOFF_MS[reconnect_attempts];
                        reconnect_attempts += 1;
                        tokio::select! {
                            _ = notify_stop.notified() => break 'ws_reconnect,
                            _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
                        }
                        if let Ok(next_url) =
                            resolve_reachable_base_url(&client, &active_url).await
                        {
                            if next_url != active_url {
                                active_url = next_url;
                                if let Ok(mut g) = resolved_base_url.lock() {
                                    *g = active_url.clone();
                                }
                            }
                        }
                        continue 'ws_reconnect;
                    }
                    if !shutdown.load(Ordering::Relaxed) {
                        set_phase(&phase, ViewerPhase::Error(last_disconnect_msg), &ctx);
                    }
                    break;
                }
            };

            let (mut ws_tx, mut ws_rx) = ws_stream.split();

            let hello = build_viewer_hello(
                Some(viewer_device_id.clone()),
                Some(viewer_device_name.clone()),
                preferred_transport,
            );
            if let Ok(txt) = serde_json::to_string(&hello) {
                if ws_tx.send(TMsg::Text(txt)).await.is_err() {
                    if reconnect_attempts == 0 {
                        set_phase(
                            &phase,
                            ViewerPhase::Error("초기 Hello 전송 실패".into()),
                            &ctx,
                        );
                        break;
                    }
                    if reconnect_attempts < MAX_WS_RECONNECTS && !shutdown.load(Ordering::Relaxed) {
                        let delay = RECONNECT_BACKOFF_MS[reconnect_attempts];
                        reconnect_attempts += 1;
                        tokio::select! {
                            _ = notify_stop.notified() => break 'ws_reconnect,
                            _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
                        }
                        continue 'ws_reconnect;
                    }
                    set_phase(&phase, ViewerPhase::Error(last_disconnect_msg), &ctx);
                    break;
                }
            }
            let current_disp = active_display
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .or_else(|| default_disp.clone());
            if let Some(disp_id) = current_disp {
                let sel = ControlMessage::SelectDisplay { id: disp_id };
                if let Ok(txt) = serde_json::to_string(&sel) {
                    let _ = ws_tx.send(TMsg::Text(txt)).await;
                }
            }

            // Decouple outgoing video-channel control/pong writes from incoming video reads so
            // TCP backpressure never stalls reading frames or stats.
            let (video_out_tx, mut video_out_rx) = mpsc::unbounded_channel::<TMsg>();
            let video_writer_stop = Arc::clone(&shutdown);
            let video_writer_task = tokio::spawn(async move {
                while let Some(msg) = video_out_rx.recv().await {
                    if video_writer_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if ws_tx.send(msg).await.is_err() {
                        break;
                    }
                }
                let _ = ws_tx.close().await;
            });

            // Spawn dedicated Control Island task (`/ws/control`) decoupled from video transport.
            let (sid_tx, sid_rx) = tokio::sync::watch::channel::<Option<String>>(None);
            let ctrl_island_task = tokio::spawn(run_control_island_loop(
                active_url.clone(),
                session_token.clone(),
                sid_rx,
                Arc::clone(&input_queue),
                Arc::clone(&control_telemetry),
                Arc::clone(&clipboard_from_host),
                video_out_tx.clone(),
                Arc::clone(&shutdown),
                Arc::clone(&notify_stop),
                ctx.clone(),
            ));

            let mut received_any_activity = false;
            let disconnect_reason = loop {
                if shutdown.load(Ordering::Relaxed) {
                    break DisconnectReason::UserShutdown;
                }

                tokio::select! {
                    biased;
                    _ = notify_stop.notified() => {
                        break DisconnectReason::UserShutdown;
                    }
                    maybe_ctrl = control_rx.recv() => {
                        let Some(ctrl) = maybe_ctrl else {
                            break DisconnectReason::UserShutdown;
                        };
                        if let ControlMessage::SwitchTransport { .. } | ControlMessage::SelectDisplay { .. } = &ctrl {
                            decoder_queue.signal_resync();
                        }
                        if let Ok(txt) = serde_json::to_string(&ctrl) {
                            if video_out_tx.send(TMsg::Text(txt)).is_err() {
                                break DisconnectReason::RecoverableDrop(
                                    "원격 제어 채널이 끊어졌습니다".into(),
                                );
                            }
                        }
                    }
                    maybe_msg = ws_rx.next() => {
                        match maybe_msg {
                            Some(Ok(TMsg::Binary(bin))) => {
                                received_any_activity = true;
                                if let Some(&magic) = bin.first() {
                                    if matches!(magic, 0x01 | 0x03 | 0x04) {
                                        decoder_queue.push(bin.to_vec());
                                    }
                                }
                            }
                            Some(Ok(TMsg::Ping(payload))) => {
                                let _ = video_out_tx.send(TMsg::Pong(payload));
                            }
                            Some(Ok(TMsg::Text(txt))) => {
                                if let Ok(ctrl) = serde_json::from_str::<ControlMessage>(&txt) {
                                    match ctrl {
                                        ControlMessage::Stats(st) => {
                                            if let Ok(mut g) = stats.lock() {
                                                *g = Some(st);
                                            }
                                            ctx.request_repaint();
                                        }
                                        ControlMessage::ClipboardData { text } => {
                                            if let Ok(mut g) = clipboard_from_host.lock() {
                                                *g = Some(text);
                                            }
                                            ctx.request_repaint();
                                        }
                                        ControlMessage::DisplaysUpdated { displays } => {
                                            if let Ok(mut g) = displays_slot.lock() {
                                                *g = displays.clone();
                                            }
                                            if let Ok(mut act) = active_display.lock() {
                                                *act = resolve_default_display_id(&displays, act.as_deref());
                                            }
                                            if let Ok(mut p) = phase.lock() {
                                                if let ViewerPhase::Connected(info) = &mut *p {
                                                    info.displays = displays;
                                                }
                                            }
                                            ctx.request_repaint();
                                        }
                                        ControlMessage::DisplaySelected { id, width, height } => {
                                            if let Ok(mut act) = active_display.lock() {
                                                *act = Some(id.clone());
                                            }
                                            if let Ok(mut ds) = displays_slot.lock() {
                                                if let Some(d) = ds.iter_mut().find(|d| d.id == id) {
                                                    d.width = width;
                                                    d.height = height;
                                                }
                                            }
                                            if let Ok(mut p) = phase.lock() {
                                                if let ViewerPhase::Connected(info) = &mut *p {
                                                    if let Some(d) = info.displays.iter_mut().find(|d| d.id == id) {
                                                        d.width = width;
                                                        d.height = height;
                                                    }
                                                }
                                            }
                                            decoder_queue.signal_resync();
                                            ctx.request_repaint();
                                        }
                                        ControlMessage::SessionState {
                                            session_id,
                                            role,
                                            policy,
                                            lock_holder,
                                            active_display: disp_id,
                                            encoder_backend,
                                            capture_backend,
                                            viewer_count,
                                        } => {
                                            received_any_activity = true;
                                            let _ = sid_tx.send(Some(session_id.clone()));
                                            if let Ok(mut act) = active_display.lock() {
                                                let current_invalid = act
                                                    .as_deref()
                                                    .and_then(|cur| {
                                                        displays_slot
                                                            .lock()
                                                            .ok()
                                                            .map(|ds| !ds.is_empty() && !ds.iter().any(|d| d.id == cur))
                                                    })
                                                    .unwrap_or(false);
                                                if (act.is_none() || current_invalid) && !disp_id.is_empty() {
                                                    *act = Some(disp_id.clone());
                                                }
                                            }
                                            if let Ok(mut g) = session_state.lock() {
                                                *g = Some(SessionStateSnapshot {
                                                    session_id,
                                                    role,
                                                    policy,
                                                    lock_holder,
                                                    active_display: disp_id,
                                                    encoder_backend,
                                                    capture_backend,
                                                    viewer_count,
                                                });
                                            }
                                            ctx.request_repaint();
                                        }
                                        ControlMessage::CaptureState { state, .. } => {
                                            if let Ok(mut g) = capture_state.lock() {
                                                *g = state;
                                            }
                                            ctx.request_repaint();
                                        }
                                        ControlMessage::SessionEnded { reason } => {
                                            break DisconnectReason::FatalError(
                                                session_end_text(reason).into(),
                                            );
                                        }
                                        ControlMessage::ViewersUpdated { summary } => {
                                            if let Ok(mut g) = viewers_summary.lock() {
                                                *g = Some(summary);
                                            }
                                            ctx.request_repaint();
                                        }
                                        ControlMessage::Ping { ts } => {
                                            if let Ok(pong_txt) = serde_json::to_string(&ControlMessage::Pong { ts }) {
                                                let _ = video_out_tx.send(TMsg::Text(pong_txt));
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            Some(Ok(TMsg::Close(_))) => {
                                break DisconnectReason::ServerClosed;
                            }
                            None => {
                                break DisconnectReason::RecoverableDrop(
                                    "호스트와의 보안 스트림 연결이 예기치 않게 종료되었습니다 (호스트 종료·재시작 또는 네트워크 단절)".into(),
                                );
                            }
                            Some(Err(e)) => {
                                let formatted = format_ws_stream_error(&e);
                                if is_recoverable_ws_error(&e) {
                                    break DisconnectReason::RecoverableDrop(formatted);
                                }
                                break DisconnectReason::FatalError(formatted);
                            }
                            _ => {}
                        }
                    }
                }
            };

            drop(video_out_tx);
            ctrl_island_task.abort();
            let _ = tokio::time::timeout(Duration::from_millis(150), video_writer_task).await;

            if received_any_activity {
                reconnect_attempts = 0;
            }

            match disconnect_reason {
                DisconnectReason::UserShutdown => break,
                DisconnectReason::ServerClosed => {
                    if !shutdown.load(Ordering::Relaxed) {
                        set_phase(
                            &phase,
                            ViewerPhase::Error("호스트와의 연결이 종료되었습니다".into()),
                            &ctx,
                        );
                    }
                    break;
                }
                DisconnectReason::FatalError(msg) => {
                    if !shutdown.load(Ordering::Relaxed) {
                        set_phase(&phase, ViewerPhase::Error(msg), &ctx);
                    }
                    break;
                }
                DisconnectReason::RecoverableDrop(msg) => {
                    last_disconnect_msg = msg;
                    if shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    if reconnect_attempts >= MAX_WS_RECONNECTS {
                        set_phase(&phase, ViewerPhase::Error(last_disconnect_msg), &ctx);
                        break;
                    }
                    let delay = RECONNECT_BACKOFF_MS[reconnect_attempts];
                    reconnect_attempts += 1;
                    tracing::warn!(
                        attempt = reconnect_attempts,
                        max = MAX_WS_RECONNECTS,
                        delay_ms = delay,
                        "ws/remote stream dropped unexpectedly; attempting reconnect"
                    );
                    tokio::select! {
                        _ = notify_stop.notified() => break 'ws_reconnect,
                        _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
                    }
                    if let Ok(next_url) = resolve_reachable_base_url(&client, &active_url).await {
                        if next_url != active_url {
                            active_url = next_url;
                            if let Ok(mut g) = resolved_base_url.lock() {
                                *g = active_url.clone();
                            }
                        }
                    }
                    decoder_queue.signal_resync();
                }
            }
        }

        decoder_queue.stop();
    });

    Ok(handle)
}

#[allow(clippy::too_many_arguments)]
async fn run_control_island_loop(
    base_url: String,
    token: String,
    mut sid_rx: tokio::sync::watch::Receiver<Option<String>>,
    input_queue: Arc<ClientInputQueue>,
    telemetry: Arc<Mutex<ControlTelemetry>>,
    clipboard_from_host: Arc<Mutex<Option<String>>>,
    fallback_video_tx: mpsc::UnboundedSender<TMsg>,
    shutdown: Arc<AtomicBool>,
    notify_stop: Arc<Notify>,
    ctx: egui::Context,
) {
    let start_epoch = Instant::now();
    let seq_counter = Arc::new(AtomicU32::new(1));
    let mut backoff_ms = 1000u64;

    // Wait briefly (up to 600ms) for `SessionState` so `/ws/control` binds to the video `session_id`.
    let _ = tokio::time::timeout(Duration::from_millis(600), sid_rx.changed()).await;

    while !shutdown.load(Ordering::Relaxed) {
        let session_id = sid_rx.borrow().clone();
        let ctrl_url = to_control_ws_url(&base_url, &token, session_id.as_deref());
        let connector = ctrl_url
            .starts_with("wss://")
            .then(crate::tls::self_signed_ws_connector);

        match connect_async_tls_with_config(&ctrl_url, None, true, connector).await {
            Ok((ws, _)) => {
                backoff_ms = 1000;
                if let Ok(mut t) = telemetry.lock() {
                    t.control_connected = true;
                    t.dedicated_channel = true;
                }
                ctx.request_repaint();

                let (mut tx, mut rx) = ws.split();
                let rtt_samples = Arc::new(Mutex::new(VecDeque::<u32>::with_capacity(64)));
                let rtt_samples_rd = Arc::clone(&rtt_samples);
                let tele_rd = Arc::clone(&telemetry);
                let iq_rd = Arc::clone(&input_queue);
                let clip_rd = Arc::clone(&clipboard_from_host);
                let ctx_rd = ctx.clone();

                let reader = tokio::spawn(async move {
                    while let Some(Ok(msg)) = rx.next().await {
                        if let TMsg::Binary(bin) = msg {
                            if let Some(ack) = decode_binary_input_ack(&bin) {
                                let now_ms = start_epoch.elapsed().as_millis() as u32;
                                let rtt = now_ms.saturating_sub(ack.client_ts_ms).min(10_000);
                                let p99 = if let Ok(mut q) = rtt_samples_rd.lock() {
                                    if q.len() >= 64 {
                                        q.pop_front();
                                    }
                                    q.push_back(rtt);
                                    let mut sorted: Vec<u32> = q.iter().copied().collect();
                                    sorted.sort_unstable();
                                    let idx = ((sorted.len() * 99) / 100)
                                        .min(sorted.len().saturating_sub(1));
                                    sorted.get(idx).copied()
                                } else {
                                    Some(rtt)
                                };
                                if let Ok(mut t) = tele_rd.lock() {
                                    t.input_rtt_ms = Some(rtt);
                                    t.input_rtt_p99_ms = p99;
                                    t.host_exec_us = Some(ack.host_exec_us);
                                    t.coalesced_moves =
                                        iq_rd.coalesced_moves.load(Ordering::Relaxed);
                                    t.reliable_sent = iq_rd.reliable_sent.load(Ordering::Relaxed);
                                }
                                ctx_rd.request_repaint();
                            }
                        } else if let TMsg::Text(txt) = &msg {
                            // Ordered clipboard readbacks reply on the control island itself.
                            if let Ok(ControlMessage::ClipboardData { text }) =
                                serde_json::from_str::<ControlMessage>(txt)
                            {
                                if let Ok(mut g) = clip_rd.lock() {
                                    *g = Some(text);
                                }
                                ctx_rd.request_repaint();
                            }
                        } else if matches!(msg, TMsg::Close(_)) {
                            break;
                        }
                    }
                });

                loop {
                    if shutdown.load(Ordering::Relaxed) || reader.is_finished() {
                        break;
                    }
                    while let Some(payload) = input_queue.take_next_payload() {
                        let seq = seq_counter.fetch_add(1, Ordering::Relaxed);
                        let client_ts_ms = start_epoch.elapsed().as_millis() as u32;
                        let frame = BinaryInputFrame {
                            seq,
                            client_ts_ms,
                            payload,
                        };
                        let bin = encode_binary_input(&frame);
                        if tx.send(TMsg::Binary(bin)).await.is_err() {
                            reader.abort();
                            break;
                        }
                    }
                    if reader.is_finished() {
                        break;
                    }
                    tokio::select! {
                        _ = notify_stop.notified() => break,
                        _ = input_queue.wake.notified() => {}
                        _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                    }
                }

                let _ = tx.close().await;
                reader.abort();
                if let Ok(mut t) = telemetry.lock() {
                    t.control_connected = false;
                    t.dedicated_channel = false;
                }
                ctx.request_repaint();
            }
            Err(_) => {
                // Dedicated `/ws/control` unavailable (e.g. older host or transient drop):
                // drain pending inputs transparently over `/ws/remote` text channel while backing off.
                if let Ok(mut t) = telemetry.lock() {
                    t.control_connected = true;
                    t.dedicated_channel = false;
                }
                let retry_at = Instant::now() + Duration::from_millis(backoff_ms);
                backoff_ms = (backoff_ms * 2).min(5000);
                while !shutdown.load(Ordering::Relaxed) && Instant::now() < retry_at {
                    while let Some(payload) = input_queue.take_next_payload() {
                        send_payload_via_legacy_text(&fallback_video_tx, payload);
                    }
                    tokio::select! {
                        _ = notify_stop.notified() => return,
                        _ = input_queue.wake.notified() => {}
                        _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                    }
                }
            }
        }
    }
}

fn send_payload_via_legacy_text(tx: &mpsc::UnboundedSender<TMsg>, payload: BinaryInputPayload) {
    let send_ctrl = |msg: ControlMessage| {
        if let Ok(txt) = serde_json::to_string(&msg) {
            let _ = tx.send(TMsg::Text(txt));
        }
    };
    let send_ev = |ev: InputEvent| send_ctrl(ControlMessage::Input(ev));
    match payload {
        BinaryInputPayload::MouseMoveAbs { x, y, display_id } => {
            send_ev(InputEvent::MouseMoveAbs { x, y, display_id });
        }
        BinaryInputPayload::MouseMoveRel { dx, dy } => {
            send_ev(InputEvent::MouseMoveRel { dx, dy });
        }
        BinaryInputPayload::MouseButtonWithPos {
            button,
            down,
            pos,
            display_id,
        } => {
            if let Some((x, y)) = pos {
                send_ev(InputEvent::MouseMoveAbs { x, y, display_id });
            }
            send_ev(InputEvent::MouseButton { button, down });
        }
        BinaryInputPayload::MouseScroll { dx, dy } => {
            send_ev(InputEvent::MouseScroll { dx, dy });
        }
        BinaryInputPayload::Key {
            code,
            down,
            modifiers,
        } => {
            send_ev(InputEvent::Key {
                key: code.clone(),
                code,
                down,
                modifiers,
            });
        }
        BinaryInputPayload::ImeToggle => send_ev(InputEvent::ImeToggle),
        BinaryInputPayload::Text { text } => send_ev(InputEvent::Text { text }),
        BinaryInputPayload::ClipboardSet { text } => {
            send_ctrl(ControlMessage::ClipboardSet { text })
        }
        BinaryInputPayload::ClipboardReadback => send_ctrl(ControlMessage::ClipboardGet),
    }
}

async fn authenticate_viewer(
    client: &reqwest::Client,
    base_url: &str,
    store: &HostStore,
    code: &str,
    phase: &Arc<Mutex<ViewerPhase>>,
    shutdown: &Arc<AtomicBool>,
    ctx: &egui::Context,
) -> Result<String> {
    if let Ok(token) = try_ed25519_login(client, base_url, store).await {
        return Ok(token);
    }

    if code.trim().is_empty() {
        bail!("첫 연결 또는 미등록 기기입니다. 10자리 페어링 코드를 입력하세요.");
    }

    let pair = submit_pair_request(client, base_url, store, code).await?;
    if pair.status == "approved" {
        return pair.token.context("approved without token");
    }

    let req_id = pair.request_id.context("pending without request_id")?;
    set_phase(
        phase,
        ViewerPhase::WaitingApproval {
            request_id: req_id.clone(),
        },
        ctx,
    );

    for _ in 0..90 {
        if shutdown.load(Ordering::Relaxed) {
            bail!("연결이 취소되었습니다.");
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if shutdown.load(Ordering::Relaxed) {
            bail!("연결이 취소되었습니다.");
        }
        let st = poll_pair_status_once(client, base_url, &req_id).await?;
        if st.status == "approved" {
            return st.token.context("approved without token");
        }
    }

    bail!("호스트 승인 대기 시간이 초과되었습니다.")
}

fn set_phase(phase: &Arc<Mutex<ViewerPhase>>, next: ViewerPhase, ctx: &egui::Context) {
    if let Ok(mut g) = phase.lock() {
        *g = next;
    }
    ctx.request_repaint();
}

struct VideoQueueState {
    packets: VecDeque<Vec<u8>>,
    resync: bool,
    stopped: bool,
}

#[derive(Clone)]
struct VideoQueueHandle {
    state: Arc<(Mutex<VideoQueueState>, Condvar)>,
}

impl VideoQueueHandle {
    fn push(&self, pkt: Vec<u8>) {
        let (lock, cv) = &*self.state;
        if let Ok(mut st) = lock.lock() {
            if st.stopped {
                return;
            }
            if st.packets.len() >= MAX_VIDEO_QUEUE_LEN {
                // Keep only the newest keyframe if present, else flush and request keyframe.
                let latest_kf_pos = st.packets.iter().rposition(|p| is_keyframe_packet(p));
                if let Some(pos) = latest_kf_pos {
                    st.packets.drain(..pos);
                } else {
                    st.packets.clear();
                    st.resync = true;
                }
            }
            st.packets.push_back(pkt);
        }
        cv.notify_one();
    }

    fn signal_resync(&self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut st) = lock.lock() {
            st.packets.clear();
            st.resync = true;
        }
        cv.notify_one();
    }

    fn stop(&self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut st) = lock.lock() {
            st.stopped = true;
            st.packets.clear();
        }
        cv.notify_all();
    }
}

fn is_keyframe_packet(pkt: &[u8]) -> bool {
    match pkt.first().copied() {
        Some(0x01) => true,
        Some(0x03) => pkt.get(1).map(|f| (f & 0x01) != 0).unwrap_or(false),
        Some(0x04) => pkt.get(1).map(|f| (f & 0x01) != 0).unwrap_or(false),
        _ => false,
    }
}

fn spawn_video_decoder_thread(
    latest_frame: Arc<Mutex<Option<DecodedFrame>>>,
    frame_seq: Arc<AtomicU64>,
    control_tx: mpsc::UnboundedSender<ControlMessage>,
    shutdown: Arc<AtomicBool>,
    ctx: egui::Context,
) -> VideoQueueHandle {
    let state = Arc::new((
        Mutex::new(VideoQueueState {
            packets: VecDeque::with_capacity(MAX_VIDEO_QUEUE_LEN),
            resync: false,
            stopped: false,
        }),
        Condvar::new(),
    ));
    let handle = VideoQueueHandle {
        state: Arc::clone(&state),
    };

    let _ = std::thread::Builder::new()
        .name("link-gui-decoder".into())
        .spawn(move || {
            let mut h264_dec = H264StreamDecoder::new();
            let mut tile_dec = TileDeltaDecoder::new();
            let mut last_kf_req = Instant::now() - Duration::from_secs(5);

            loop {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }

                let (pkt_opt, resync_req) = {
                    let (lock, cv) = &*state;
                    let mut st = lock.lock().expect("video queue lock");
                    while st.packets.is_empty() && !st.stopped && !st.resync {
                        st = cv.wait(st).expect("video queue condvar");
                    }
                    if st.stopped {
                        break;
                    }
                    let resync = std::mem::take(&mut st.resync);
                    let pkt = st.packets.pop_front();
                    (pkt, resync)
                };

                if resync_req {
                    h264_dec.reset_keyframe_gate();
                    tile_dec.reset();
                }

                let Some(bin) = pkt_opt else {
                    continue;
                };

                let t0 = Instant::now();
                let decoded_opt: Option<(VideoFrameData, &'static str, bool)> = match bin[0] {
                    0x03 => match h264_dec.decode_packet(&bin) {
                        Ok(Some((yuv, hw))) => {
                            Some((VideoFrameData::Yuv(Arc::new(yuv)), "h264", hw))
                        }
                        Ok(None) => None,
                        Err(e) => {
                            tracing::debug!("H.264 decode error ({e}); requesting keyframe");
                            if last_kf_req.elapsed() >= Duration::from_millis(150) {
                                let _ = control_tx.send(ControlMessage::RequestKeyframe);
                                last_kf_req = Instant::now();
                            }
                            None
                        }
                    },
                    0x04 => match tile_dec.decode_packet(&bin) {
                        Ok(img) => Some((VideoFrameData::Rgba(img), "tile", false)),
                        Err(e) => {
                            tracing::debug!("TileDelta decode resync ({e}); requesting keyframe");
                            if last_kf_req.elapsed() >= Duration::from_millis(150) {
                                let _ = control_tx.send(ControlMessage::RequestKeyframe);
                                last_kf_req = Instant::now();
                            }
                            None
                        }
                    },
                    0x01 if bin.len() > 13 => decode_jpeg_frame(&bin[13..])
                        .map(|img| (VideoFrameData::Rgba(Arc::new(img)), "mjpeg", false)),
                    _ => None,
                };

                if let Some((data, codec, hw_encoded)) = decoded_opt {
                    let seq = frame_seq.fetch_add(1, Ordering::Relaxed) + 1;
                    let decode_ms = t0.elapsed().as_secs_f32() * 1000.0;
                    if let Ok(mut g) = latest_frame.lock() {
                        *g = Some(DecodedFrame {
                            data,
                            seq,
                            codec,
                            hw_encoded,
                            decode_ms,
                        });
                    }
                    ctx.request_repaint();
                }
            }
        });

    handle
}

fn decode_jpeg_frame(jpeg_bytes: &[u8]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory_with_format(jpeg_bytes, image::ImageFormat::Jpeg).ok()?;
    let rgba = img.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

/// Stateful H.264 Annex-B `0x03` stream decoder using `openh264::decoder::Decoder` with
/// keyframe-before-delta gating and reusable planar YUV buffers.
pub struct H264StreamDecoder {
    decoder: Option<OpenH264Decoder>,
    awaiting_keyframe: bool,
    y_scratch: Vec<u8>,
    u_scratch: Vec<u8>,
    v_scratch: Vec<u8>,
}

impl Default for H264StreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl H264StreamDecoder {
    pub fn new() -> Self {
        Self {
            decoder: OpenH264Decoder::new().ok(),
            awaiting_keyframe: true,
            y_scratch: Vec::new(),
            u_scratch: Vec::new(),
            v_scratch: Vec::new(),
        }
    }

    pub fn reset_keyframe_gate(&mut self) {
        self.awaiting_keyframe = true;
    }

    pub fn is_awaiting_keyframe(&self) -> bool {
        self.awaiting_keyframe
    }

    pub fn decode_packet(&mut self, bin: &[u8]) -> Result<Option<(YuvFrame, bool)>> {
        if bin.len() <= 18 || bin[0] != 0x03 {
            bail!("invalid 0x03 H.264 packet");
        }
        let flags = bin[1];
        let is_keyframe = (flags & 0x01) != 0;
        let hw_encoded = (flags & 0x02) != 0;
        let annex_b = &bin[18..];

        if self.awaiting_keyframe {
            if !is_keyframe {
                return Ok(None);
            }
            self.awaiting_keyframe = false;
        }

        if self.decoder.is_none() {
            self.decoder = Some(
                OpenH264Decoder::new()
                    .map_err(|e| anyhow::anyhow!("OpenH264 decoder init failed: {e}"))?,
            );
        }
        let dec = self.decoder.as_mut().expect("decoder initialized");

        match dec.decode(annex_b) {
            Ok(Some(yuv)) => {
                let (w, h) = yuv.dimensions();
                let (y_stride, uv_stride, _) = yuv.strides();
                self.y_scratch.clear();
                self.y_scratch.extend_from_slice(yuv.y());
                self.u_scratch.clear();
                self.u_scratch.extend_from_slice(yuv.u());
                self.v_scratch.clear();
                self.v_scratch.extend_from_slice(yuv.v());

                let frame = YuvFrame {
                    width: w as u32,
                    height: h as u32,
                    y_stride,
                    uv_stride,
                    y: self.y_scratch.clone(),
                    u: self.u_scratch.clone(),
                    v: self.v_scratch.clone(),
                    color_space: YuvColorSpace::Bt601Limited,
                };
                Ok(Some((frame, hw_encoded)))
            }
            Ok(None) => Ok(None),
            Err(e) => {
                self.awaiting_keyframe = true;
                bail!("openh264 decode failed: {e}");
            }
        }
    }
}

/// Stateful `0x04` Dirty-Tile Delta RGBA compositor verifying `base_seq == last_seq`.
pub struct TileDeltaDecoder {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    last_seq: Option<u32>,
}

impl Default for TileDeltaDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl TileDeltaDecoder {
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            rgba: Vec::new(),
            last_seq: None,
        }
    }

    pub fn reset(&mut self) {
        self.last_seq = None;
    }

    pub fn last_seq(&self) -> Option<u32> {
        self.last_seq
    }

    pub fn decode_packet(&mut self, bin: &[u8]) -> Result<Arc<egui::ColorImage>> {
        if bin.len() < 24 || bin[0] != 0x04 {
            bail!("invalid 0x04 tile packet header");
        }
        let flags = bin[1];
        let full_reset = (flags & 0x01) != 0;
        let seq = u32::from_be_bytes(bin[2..6].try_into()?);
        let base_seq = u32::from_be_bytes(bin[6..10].try_into()?);
        let fb_w = u16::from_be_bytes(bin[10..12].try_into()?) as u32;
        let fb_h = u16::from_be_bytes(bin[12..14].try_into()?) as u32;
        let _ts_ms = u64::from_be_bytes(bin[14..22].try_into()?);
        let tile_count = u16::from_be_bytes(bin[22..24].try_into()?) as usize;

        if fb_w == 0 || fb_h == 0 {
            bail!("empty tile framebuffer dimensions");
        }
        let expected_len = (fb_w as usize)
            .checked_mul(fb_h as usize)
            .and_then(|px| px.checked_mul(4))
            .context("framebuffer overflow")?;

        if !full_reset {
            if self.last_seq != Some(base_seq) {
                self.last_seq = None;
                bail!(
                    "tile delta base_seq mismatch: expected {:?}, got {}",
                    self.last_seq,
                    base_seq
                );
            }
            if self.width != fb_w || self.height != fb_h || self.rgba.len() != expected_len {
                self.last_seq = None;
                bail!("tile delta dimensions changed without full_frame_reset");
            }
        } else {
            self.width = fb_w;
            self.height = fb_h;
            self.rgba.resize(expected_len, 0);
        }

        let fb_stride = (fb_w as usize) * 4;
        let mut cursor = 24usize;
        for _ in 0..tile_count {
            if cursor + 13 > bin.len() {
                self.last_seq = None;
                bail!("truncated tile header");
            }
            let tx = u16::from_be_bytes(bin[cursor..cursor + 2].try_into()?) as usize;
            let ty = u16::from_be_bytes(bin[cursor + 2..cursor + 4].try_into()?) as usize;
            let tw = u16::from_be_bytes(bin[cursor + 4..cursor + 6].try_into()?) as usize;
            let th = u16::from_be_bytes(bin[cursor + 6..cursor + 8].try_into()?) as usize;
            let codec = bin[cursor + 8];
            let payload_len = u32::from_be_bytes(bin[cursor + 9..cursor + 13].try_into()?) as usize;
            cursor += 13;

            if cursor + payload_len > bin.len() {
                self.last_seq = None;
                bail!("truncated tile payload");
            }
            let payload = &bin[cursor..cursor + payload_len];
            cursor += payload_len;

            if tx + tw > fb_w as usize || ty + th > fb_h as usize {
                self.last_seq = None;
                bail!("tile out of framebuffer bounds");
            }

            let tile_rgba: std::borrow::Cow<'_, [u8]> = match codec {
                0 => {
                    let needed = tw * th * 4;
                    if payload.len() < needed {
                        self.last_seq = None;
                        bail!("raw RGBA tile underflow");
                    }
                    std::borrow::Cow::Borrowed(&payload[..needed])
                }
                1 => {
                    let img = image::load_from_memory_with_format(payload, image::ImageFormat::Png)
                        .context("PNG tile decode failed")?;
                    std::borrow::Cow::Owned(img.to_rgba8().into_raw())
                }
                2 => {
                    let img =
                        image::load_from_memory_with_format(payload, image::ImageFormat::Jpeg)
                            .context("JPEG tile decode failed")?;
                    std::borrow::Cow::Owned(img.to_rgba8().into_raw())
                }
                other => {
                    self.last_seq = None;
                    bail!("unsupported tile codec {other}");
                }
            };

            let tile_stride = tw * 4;
            if tile_rgba.len() < tile_stride * th {
                self.last_seq = None;
                bail!("decoded tile size mismatch");
            }
            for row in 0..th {
                let src_off = row * tile_stride;
                let dst_off = (ty + row) * fb_stride + tx * 4;
                self.rgba[dst_off..dst_off + tile_stride]
                    .copy_from_slice(&tile_rgba[src_off..src_off + tile_stride]);
            }
        }

        self.last_seq = Some(seq);
        Ok(Arc::new(egui::ColorImage::from_rgba_unmultiplied(
            [fb_w as usize, fb_h as usize],
            &self.rgba,
        )))
    }
}

pub async fn fetch_remote_displays(base_url: String, token: String) -> Result<Vec<DisplayInfo>> {
    let client = build_http_client(15)?;
    let resp = client
        .get(format!("{base_url}/api/remote/displays"))
        .bearer_auth(&token)
        .send()
        .await?;
    parse_api_json(resp).await
}

pub async fn fetch_remote_roots(base_url: String, token: String) -> Result<Vec<String>> {
    let client = build_http_client(15)?;
    let resp = client
        .get(format!("{base_url}/api/files/roots"))
        .bearer_auth(&token)
        .send()
        .await?;
    parse_api_json(resp).await
}

pub async fn fetch_remote_dir(
    base_url: String,
    token: String,
    path: Option<String>,
    sort: Option<String>,
    query: Option<String>,
) -> Result<FileListResponse> {
    let client = build_http_client(20)?;
    let mut req = client
        .get(format!("{base_url}/api/files/list"))
        .bearer_auth(&token);
    if let Some(p) = path.filter(|s| !s.is_empty()) {
        req = req.query(&[("path", p)]);
    }
    if let Some(s) = sort.filter(|s| !s.is_empty()) {
        req = req.query(&[("sort", s)]);
    }
    if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
        req = req.query(&[("q", q.trim().to_string())]);
    }
    let resp = req.send().await?;
    parse_api_json(resp).await
}

pub async fn download_remote_file(
    base_url: String,
    token: String,
    remote_path: String,
    filename: String,
) -> Result<PathBuf> {
    let download_dir = default_home_dir().join("Downloads").join("link-anything");
    download_remote_file_to_dir(
        base_url,
        token,
        remote_path,
        filename,
        download_dir,
        false,
        |_| {},
    )
    .await
}

pub async fn download_remote_file_to_dir(
    base_url: String,
    token: String,
    remote_path: String,
    filename: String,
    dest_dir: PathBuf,
    overwrite: bool,
    mut on_chunk: impl FnMut(u64),
) -> Result<PathBuf> {
    let client = build_http_client(3600)?;
    let mut resp = client
        .get(format!("{base_url}/api/files/download"))
        .bearer_auth(&token)
        .query(&[("path", remote_path)])
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        bail!("Download failed ({status}): {body}");
    }

    tokio::fs::create_dir_all(&dest_dir).await?;
    let safe_name = sanitize_download_name(&filename);
    let target = if overwrite {
        dest_dir.join(&safe_name)
    } else {
        unique_destination(&dest_dir, &safe_name)
    };

    let mut file = tokio::fs::File::create(&target).await?;
    use tokio::io::AsyncWriteExt;
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if let Err(e) = file.write_all(&chunk).await {
                    let _ = tokio::fs::remove_file(&target).await;
                    return Err(e.into());
                }
                on_chunk(chunk.len() as u64);
            }
            Ok(None) => break,
            Err(e) => {
                let _ = tokio::fs::remove_file(&target).await;
                return Err(e.into());
            }
        }
    }
    file.flush().await?;
    Ok(target)
}

pub async fn upload_remote_files(
    base_url: String,
    token: String,
    dir: String,
    files: Vec<(String, Vec<u8>)>,
) -> Result<Vec<String>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let client = build_http_client(3600)?;
    let mut form = reqwest::multipart::Form::new();
    for (name, data) in files {
        let part = reqwest::multipart::Part::bytes(data).file_name(name);
        form = form.part("file", part);
    }
    let resp = client
        .post(format!("{base_url}/api/files/upload"))
        .bearer_auth(&token)
        .query(&[("dir", dir)])
        .multipart(form)
        .send()
        .await?;
    let val: serde_json::Value = parse_api_json(resp).await?;
    let uploaded = val["uploaded"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok(uploaded)
}

pub async fn upload_local_file_streaming(
    base_url: String,
    token: String,
    remote_dir: String,
    local_path: PathBuf,
) -> Result<(String, u64)> {
    let filename = local_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "upload.bin".to_string());
    let file = tokio::fs::File::open(&local_path).await?;
    let len = file.metadata().await?.len();
    let stream = tokio_util::io::ReaderStream::new(file);
    let body = reqwest::Body::wrap_stream(stream);
    let part = reqwest::multipart::Part::stream_with_length(body, len).file_name(filename.clone());
    let form = reqwest::multipart::Form::new().part("file", part);

    let client = build_http_client(3600)?;
    let resp = client
        .post(format!("{base_url}/api/files/upload"))
        .bearer_auth(&token)
        .query(&[("dir", remote_dir)])
        .multipart(form)
        .send()
        .await?;
    let _: serde_json::Value = parse_api_json(resp).await?;
    Ok((filename, len))
}

pub async fn create_remote_folder_opts(
    base_url: String,
    token: String,
    dir: String,
    name: String,
    exist_ok: bool,
) -> Result<String> {
    let client = build_http_client(15)?;
    let resp = client
        .post(format!("{base_url}/api/files/mkdir"))
        .bearer_auth(&token)
        .json(&json!({ "dir": dir, "name": name, "exist_ok": exist_ok }))
        .send()
        .await?;
    let val: serde_json::Value = parse_api_json(resp).await?;
    Ok(val["created"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_default())
}

pub async fn create_remote_folder(
    base_url: String,
    token: String,
    dir: String,
    name: String,
) -> Result<()> {
    create_remote_folder_opts(base_url, token, dir, name, false)
        .await
        .map(|_| ())
}

pub async fn transfer_local_to_remote(
    base_url: String,
    token: String,
    items: Vec<super::file_commander::TransferSourceItem>,
    remote_dest_dir: String,
    progress_cb: impl Fn(super::file_commander::TransferProgress) + Send + Sync,
) -> super::file_commander::TransferSummary {
    use super::file_commander::{TransferDirection, TransferProgress, TransferSummary};
    use std::collections::HashMap;

    struct LocalFileTask {
        local_path: PathBuf,
        rel_dir: Vec<String>,
        name: String,
        size: u64,
    }

    let mut dirs_to_create: Vec<Vec<String>> = Vec::new();
    let mut files_to_upload: Vec<LocalFileTask> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut total_bytes: u64 = 0;

    fn walk_local(
        path: &Path,
        rel_dir: &[String],
        depth: usize,
        dirs_out: &mut Vec<Vec<String>>,
        files_out: &mut Vec<LocalFileTask>,
        total_bytes: &mut u64,
        errors: &mut Vec<String>,
    ) {
        if depth > 32 {
            errors.push(format!("최대 폴더 깊이 초과: {}", path.display()));
            return;
        }
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            errors.push(format!("읽기 실패: {}", path.display()));
            return;
        };
        if meta.file_type().is_symlink() {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.is_empty() {
            return;
        }
        if meta.is_dir() {
            let mut next_rel = rel_dir.to_vec();
            next_rel.push(name);
            dirs_out.push(next_rel.clone());
            match std::fs::read_dir(path) {
                Ok(rd) => {
                    for entry in rd.flatten() {
                        walk_local(
                            &entry.path(),
                            &next_rel,
                            depth + 1,
                            dirs_out,
                            files_out,
                            total_bytes,
                            errors,
                        );
                    }
                }
                Err(e) => errors.push(format!("폴더 열기 실패 ({}): {e}", path.display())),
            }
        } else if meta.is_file() {
            let sz = meta.len();
            *total_bytes = total_bytes.saturating_add(sz);
            files_out.push(LocalFileTask {
                local_path: path.to_path_buf(),
                rel_dir: rel_dir.to_vec(),
                name,
                size: sz,
            });
        }
    }

    for item in &items {
        walk_local(
            Path::new(&item.path),
            &[],
            0,
            &mut dirs_to_create,
            &mut files_to_upload,
            &mut total_bytes,
            &mut errors,
        );
    }

    let total_files = files_to_upload.len();
    let mut remote_dir_map: HashMap<Vec<String>, String> = HashMap::new();
    remote_dir_map.insert(Vec::new(), remote_dest_dir.clone());

    let mut dirs_ok = 0usize;
    let mut aborted_forbidden = false;

    for rel in &dirs_to_create {
        let Some((name, parent_rel)) = rel.split_last() else {
            continue;
        };
        let Some(parent_remote) = remote_dir_map.get(parent_rel).cloned() else {
            continue;
        };
        progress_cb(TransferProgress {
            direction: TransferDirection::LocalToRemote,
            total_files: total_files.max(1),
            completed_files: 0,
            bytes_done: 0,
            bytes_total: total_bytes,
            current_item: format!("폴더 생성: {name}"),
        });
        match create_remote_folder_opts(
            base_url.clone(),
            token.clone(),
            parent_remote,
            name.clone(),
            true,
        )
        .await
        {
            Ok(created_path) if !created_path.is_empty() => {
                remote_dir_map.insert(rel.clone(), created_path);
                dirs_ok += 1;
            }
            Ok(_) => {
                dirs_ok += 1;
            }
            Err(e) => {
                let msg = e.to_string();
                let is_forbidden =
                    msg.contains("File modification disabled by host") || msg.contains("403");
                errors.push(msg);
                if is_forbidden {
                    aborted_forbidden = true;
                    break;
                }
            }
        }
    }

    let mut files_ok = 0usize;
    let mut bytes_done = 0u64;

    if !aborted_forbidden {
        for task in files_to_upload {
            let Some(target_remote_dir) = remote_dir_map.get(&task.rel_dir).cloned() else {
                continue;
            };
            progress_cb(TransferProgress {
                direction: TransferDirection::LocalToRemote,
                total_files: total_files.max(1),
                completed_files: files_ok,
                bytes_done,
                bytes_total: total_bytes,
                current_item: task.name.clone(),
            });
            match upload_local_file_streaming(
                base_url.clone(),
                token.clone(),
                target_remote_dir,
                task.local_path,
            )
            .await
            {
                Ok((_, sent)) => {
                    files_ok += 1;
                    bytes_done = bytes_done.saturating_add(sent.max(task.size));
                }
                Err(e) => {
                    let msg = e.to_string();
                    let is_forbidden =
                        msg.contains("File modification disabled by host") || msg.contains("403");
                    errors.push(format!("{}: {msg}", task.name));
                    if is_forbidden {
                        break;
                    }
                }
            }
        }
    }

    TransferSummary {
        direction: TransferDirection::LocalToRemote,
        files_ok,
        dirs_ok,
        bytes: bytes_done,
        errors,
        dest_dir: remote_dest_dir,
    }
}

pub async fn transfer_remote_to_local(
    base_url: String,
    token: String,
    items: Vec<super::file_commander::TransferSourceItem>,
    local_dest_dir: PathBuf,
    progress_cb: impl Fn(super::file_commander::TransferProgress) + Send + Sync,
) -> super::file_commander::TransferSummary {
    use super::file_commander::{TransferDirection, TransferProgress, TransferSummary};

    struct RemoteFileTask {
        remote_path: String,
        filename: String,
        target_dir: PathBuf,
    }

    let mut local_dirs: Vec<PathBuf> = Vec::new();
    let mut files_to_download: Vec<RemoteFileTask> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut total_bytes: u64 = 0;

    // BFS traversal of selected remote items (max depth 32)
    let mut queue: Vec<(String, PathBuf, usize)> = Vec::new();
    for item in items {
        if item.is_dir {
            let safe = sanitize_download_name(&item.name);
            let sub = local_dest_dir.join(safe);
            local_dirs.push(sub.clone());
            queue.push((item.path, sub, 0));
        } else {
            files_to_download.push(RemoteFileTask {
                remote_path: item.path,
                filename: item.name,
                target_dir: local_dest_dir.clone(),
            });
        }
    }

    while let Some((remote_dir, local_dir, depth)) = queue.pop() {
        if depth > 32 {
            errors.push(format!("최대 폴더 깊이 초과: {remote_dir}"));
            continue;
        }
        match fetch_remote_dir(
            base_url.clone(),
            token.clone(),
            Some(remote_dir.clone()),
            None,
            None,
        )
        .await
        {
            Ok(list) => {
                for entry in list.entries {
                    if entry.is_dir {
                        let safe = sanitize_download_name(&entry.name);
                        let sub = local_dir.join(safe);
                        local_dirs.push(sub.clone());
                        queue.push((entry.path, sub, depth + 1));
                    } else {
                        total_bytes = total_bytes.saturating_add(entry.size);
                        files_to_download.push(RemoteFileTask {
                            remote_path: entry.path,
                            filename: entry.name,
                            target_dir: local_dir.clone(),
                        });
                    }
                }
            }
            Err(e) => errors.push(format!("원격 폴더 조회 실패 ({remote_dir}): {e}")),
        }
    }

    let mut dirs_ok = 0usize;
    for d in &local_dirs {
        match tokio::fs::create_dir_all(d).await {
            Ok(()) => dirs_ok += 1,
            Err(e) => errors.push(format!("로컬 폴더 생성 실패 ({}): {e}", d.display())),
        }
    }

    let total_files = files_to_download.len();
    let mut files_ok = 0usize;
    let mut bytes_done = 0u64;

    for task in files_to_download {
        let cur_name = task.filename.clone();
        progress_cb(TransferProgress {
            direction: TransferDirection::RemoteToLocal,
            total_files: total_files.max(1),
            completed_files: files_ok,
            bytes_done,
            bytes_total: total_bytes,
            current_item: cur_name.clone(),
        });

        let base_bytes = bytes_done;
        let mut file_bytes = 0u64;
        match download_remote_file_to_dir(
            base_url.clone(),
            token.clone(),
            task.remote_path,
            task.filename,
            task.target_dir,
            false,
            |chunk_len| {
                file_bytes = file_bytes.saturating_add(chunk_len);
                progress_cb(TransferProgress {
                    direction: TransferDirection::RemoteToLocal,
                    total_files: total_files.max(1),
                    completed_files: files_ok,
                    bytes_done: base_bytes.saturating_add(file_bytes),
                    bytes_total: total_bytes.max(base_bytes.saturating_add(file_bytes)),
                    current_item: cur_name.clone(),
                });
            },
        )
        .await
        {
            Ok(_) => {
                files_ok += 1;
                bytes_done = base_bytes.saturating_add(file_bytes);
            }
            Err(e) => errors.push(format!("{cur_name}: {e}")),
        }
    }

    TransferSummary {
        direction: TransferDirection::RemoteToLocal,
        files_ok,
        dirs_ok,
        bytes: bytes_done,
        errors,
        dest_dir: local_dest_dir.to_string_lossy().into_owned(),
    }
}

pub async fn rename_remote_item(
    base_url: String,
    token: String,
    path: String,
    new_name: String,
) -> Result<()> {
    let client = build_http_client(15)?;
    let resp = client
        .post(format!("{base_url}/api/files/rename"))
        .bearer_auth(&token)
        .json(&json!({ "path": path, "new_name": new_name }))
        .send()
        .await?;
    let _: serde_json::Value = parse_api_json(resp).await?;
    Ok(())
}

pub async fn delete_remote_item(base_url: String, token: String, path: String) -> Result<()> {
    let client = build_http_client(15)?;
    let resp = client
        .delete(format!("{base_url}/api/files/item"))
        .bearer_auth(&token)
        .query(&[("path", path)])
        .send()
        .await?;
    let _: serde_json::Value = parse_api_json(resp).await?;
    Ok(())
}

fn sanitize_download_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '/' && c != '\\' && c != '\0')
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "download.bin".to_string()
    } else {
        cleaned
    }
}

fn unique_destination(dir: &Path, filename: &str) -> PathBuf {
    let first = dir.join(filename);
    if !first.exists() {
        return first;
    }
    let p = Path::new(filename);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(filename);
    let ext = p.extension().and_then(|s| s.to_str());
    for i in 1..10_000 {
        let candidate_name = match ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    first
}

pub fn modifiers_from_egui(m: &egui::Modifiers) -> KeyModifiers {
    KeyModifiers {
        ctrl: m.ctrl,
        alt: m.alt,
        shift: m.shift,
        meta: m.mac_cmd,
    }
}

pub fn egui_key_to_web_code(key: egui::Key) -> Option<&'static str> {
    use egui::Key;
    Some(match key {
        Key::A => "KeyA",
        Key::B => "KeyB",
        Key::C => "KeyC",
        Key::D => "KeyD",
        Key::E => "KeyE",
        Key::F => "KeyF",
        Key::G => "KeyG",
        Key::H => "KeyH",
        Key::I => "KeyI",
        Key::J => "KeyJ",
        Key::K => "KeyK",
        Key::L => "KeyL",
        Key::M => "KeyM",
        Key::N => "KeyN",
        Key::O => "KeyO",
        Key::P => "KeyP",
        Key::Q => "KeyQ",
        Key::R => "KeyR",
        Key::S => "KeyS",
        Key::T => "KeyT",
        Key::U => "KeyU",
        Key::V => "KeyV",
        Key::W => "KeyW",
        Key::X => "KeyX",
        Key::Y => "KeyY",
        Key::Z => "KeyZ",
        Key::Num0 => "Digit0",
        Key::Num1 => "Digit1",
        Key::Num2 => "Digit2",
        Key::Num3 => "Digit3",
        Key::Num4 => "Digit4",
        Key::Num5 => "Digit5",
        Key::Num6 => "Digit6",
        Key::Num7 => "Digit7",
        Key::Num8 => "Digit8",
        Key::Num9 => "Digit9",
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        Key::Enter => "Enter",
        Key::Escape => "Escape",
        Key::Tab => "Tab",
        Key::Backspace => "Backspace",
        Key::Space => "Space",
        Key::Insert => "Insert",
        Key::Delete => "Delete",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::ArrowUp => "ArrowUp",
        Key::ArrowDown => "ArrowDown",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        Key::Minus => "Minus",
        Key::Plus | Key::Equals => "Equal",
        Key::OpenBracket | Key::OpenCurlyBracket => "BracketLeft",
        Key::CloseBracket | Key::CloseCurlyBracket => "BracketRight",
        Key::Backslash | Key::Pipe => "Backslash",
        Key::Semicolon | Key::Colon => "Semicolon",
        Key::Quote => "Quote",
        Key::Comma => "Comma",
        Key::Period => "Period",
        Key::Slash | Key::Questionmark => "Slash",
        Key::Backtick => "Backquote",
        Key::Exclamationmark => "Digit1",
        _ => return None,
    })
}

pub fn resolve_egui_key_code(
    key: egui::Key,
    physical_key: Option<egui::Key>,
) -> Option<&'static str> {
    egui_key_to_web_code(key).or_else(|| physical_key.and_then(egui_key_to_web_code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use link_capture::encoder::{OpenH264Encoder, TileDeltaEncoder};
    use link_capture::{PixelFormat, RawFrame};

    #[test]
    fn normalizes_target_urls_consistently() {
        assert_eq!(
            normalize_target_url("100.64.0.20").unwrap(),
            "http://100.64.0.20:8484"
        );
        assert_eq!(
            normalize_target_url("192.168.1.50:9000/").unwrap(),
            "http://192.168.1.50:9000"
        );
        assert_eq!(
            normalize_target_url("https://example.local:8443/").unwrap(),
            "https://example.local:8443"
        );
        assert!(normalize_target_url("   ").is_err());
    }

    #[test]
    fn alternate_scheme_url_swaps_http_and_https() {
        assert_eq!(
            alternate_scheme_url("http://100.64.0.20:8484").as_deref(),
            Some("https://100.64.0.20:8484")
        );
        assert_eq!(
            alternate_scheme_url("https://100.64.0.20:8484").as_deref(),
            Some("http://100.64.0.20:8484")
        );
        assert_eq!(alternate_scheme_url("ws://100.64.0.20:8484"), None);
    }

    #[test]
    fn maps_egui_keys_to_web_codes() {
        assert_eq!(egui_key_to_web_code(egui::Key::A), Some("KeyA"));
        assert_eq!(egui_key_to_web_code(egui::Key::Num5), Some("Digit5"));
        assert_eq!(egui_key_to_web_code(egui::Key::Enter), Some("Enter"));
        assert_eq!(egui_key_to_web_code(egui::Key::F12), Some("F12"));
        assert_eq!(egui_key_to_web_code(egui::Key::Backtick), Some("Backquote"));
        assert_eq!(egui_key_to_web_code(egui::Key::F24), None);
    }

    #[test]
    fn resolve_default_display_prefers_primary_then_first() {
        let displays = vec![
            DisplayInfo {
                id: "sec-1".into(),
                name: "Secondary".into(),
                width: 1920,
                height: 1080,
                x: -1920,
                y: 0,
                scale: 1.0,
                primary: false,
            },
            DisplayInfo {
                id: "pri-1".into(),
                name: "Primary".into(),
                width: 2560,
                height: 1440,
                x: 0,
                y: 0,
                scale: 1.0,
                primary: true,
            },
        ];

        assert_eq!(
            resolve_default_display_id(&displays, None).as_deref(),
            Some("pri-1")
        );
        assert_eq!(
            resolve_default_display_id(&displays, Some("sec-1")).as_deref(),
            Some("sec-1")
        );
        assert_eq!(
            resolve_default_display_id(&displays, Some("missing")).as_deref(),
            Some("pri-1")
        );

        let no_primary = vec![displays[0].clone()];
        assert_eq!(
            resolve_default_display_id(&no_primary, None).as_deref(),
            Some("sec-1")
        );
        assert_eq!(resolve_default_display_id(&[], None), None);
    }

    #[test]
    fn tile_delta_decoder_verifies_base_seq_and_applies_deltas() {
        let mut enc = TileDeltaEncoder::new(88, 1920);
        let mut frame = RawFrame {
            width: 128,
            height: 128,
            stride: 128 * 4,
            format: PixelFormat::Rgba,
            data: vec![30u8; 128 * 128 * 4],
            timestamp_ms: 100,
        };
        for px in frame.data.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }

        let pkt1 = enc.encode(&frame).unwrap().expect("initial full frame");
        let mut dec = TileDeltaDecoder::new();
        let img1 = dec.decode_packet(&pkt1.packet).expect("decode initial");
        assert_eq!(img1.size, [128, 128]);
        assert_eq!(dec.last_seq(), Some(1));
        assert_eq!(img1.pixels[0], egui::Color32::from_rgb(30, 30, 30));

        // Update top-left tile
        for y in 0..32 {
            for x in 0..32 {
                let off = (y * 128 + x) * 4;
                frame.data[off] = 210;
                frame.data[off + 1] = 120;
                frame.data[off + 2] = 45;
            }
        }
        let pkt2 = enc.encode(&frame).unwrap().expect("delta 2");
        assert!(!pkt2.full_frame_reset);
        assert_eq!(pkt2.base_seq, 1);

        // Corrupt base_seq -> decoder MUST reject and reset last_seq
        let mut bad_pkt2 = pkt2.packet.clone();
        bad_pkt2[6..10].copy_from_slice(&999u32.to_be_bytes());
        assert!(dec.decode_packet(&bad_pkt2).is_err());
        assert_eq!(dec.last_seq(), None);

        // Re-sync with full reset and apply valid delta
        let img1_again = dec.decode_packet(&pkt1.packet).expect("resync initial");
        assert_eq!(img1_again.pixels[0], egui::Color32::from_rgb(30, 30, 30));
        let img2 = dec.decode_packet(&pkt2.packet).expect("apply valid delta");
        assert_eq!(dec.last_seq(), Some(2));
        assert_eq!(img2.pixels[0], egui::Color32::from_rgb(210, 120, 45));
    }

    #[test]
    fn h264_stream_decoder_gates_delta_before_keyframe_and_decodes_yuv() {
        let mut enc = OpenH264Encoder::new(4000, 60, 1920).expect("encoder");
        let frame1 = RawFrame {
            width: 128,
            height: 128,
            stride: 128 * 4,
            format: PixelFormat::Bgra,
            data: vec![100u8; 128 * 128 * 4],
            timestamp_ms: 10,
        };
        let frame2 = RawFrame {
            width: 128,
            height: 128,
            stride: 128 * 4,
            format: PixelFormat::Bgra,
            data: vec![180u8; 128 * 128 * 4],
            timestamp_ms: 26,
        };

        let p1 = enc.encode_packet(&frame1).expect("encode 1");
        let p2 = enc.encode_packet(&frame2).expect("encode 2");

        let wrap_03 = |seq: u32, is_kf: bool, data: &[u8]| -> Vec<u8> {
            let mut pkt = Vec::with_capacity(18 + data.len());
            pkt.push(0x03);
            pkt.push(if is_kf { 0x01 } else { 0x00 });
            pkt.extend_from_slice(&seq.to_be_bytes());
            pkt.extend_from_slice(&128u16.to_be_bytes());
            pkt.extend_from_slice(&128u16.to_be_bytes());
            pkt.extend_from_slice(&0u64.to_be_bytes());
            pkt.extend_from_slice(data);
            pkt
        };

        let mut dec = H264StreamDecoder::new();
        assert!(dec.is_awaiting_keyframe());

        // Delta packet before keyframe must be gated out cleanly
        let ws_p2 = wrap_03(2, false, &p2.data);
        assert!(dec.decode_packet(&ws_p2).unwrap().is_none());
        assert!(dec.is_awaiting_keyframe());

        // Keyframe unlocks decoder and emits 128x128 YuvFrame
        let ws_p1 = wrap_03(1, true, &p1.data);
        let (yuv1, hw1) = dec.decode_packet(&ws_p1).unwrap().expect("decoded IDR");
        assert!(!hw1);
        assert_eq!((yuv1.width, yuv1.height), (128, 128));
        assert!(!dec.is_awaiting_keyframe());

        // Subsequent P-frame decodes cleanly
        let (yuv2, _) = dec.decode_packet(&ws_p2).unwrap().expect("decoded P");
        assert_eq!((yuv2.width, yuv2.height), (128, 128));
    }

    #[test]
    fn build_viewer_hello_preserves_auto_and_explicit_transports() {
        for mode in [
            TransportMode::Auto,
            TransportMode::WsH264,
            TransportMode::WsTile,
            TransportMode::WsMjpeg,
        ] {
            let msg = build_viewer_hello(Some("v1".into()), Some("GUI".into()), mode);
            match msg {
                ControlMessage::Hello {
                    supports_h264,
                    supports_tile,
                    preferred_transport,
                    audio_only,
                    ..
                } => {
                    assert!(supports_h264);
                    assert!(supports_tile);
                    assert!(!audio_only);
                    assert_eq!(preferred_transport, Some(mode));
                }
                other => panic!("expected Hello, got {other:?}"),
            }
        }
    }

    #[test]
    fn classifies_and_formats_tls_close_notify_errors_cleanly() {
        let eof_err = WsError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "peer closed connection without sending TLS close_notify: https://docs.rs/rustls/latest/rustls/manual/_03_howto/index.html#unexpected-eof",
        ));
        assert!(is_recoverable_ws_error(&eof_err));
        let formatted = format_ws_stream_error(&eof_err);
        assert!(
            !formatted.contains("docs.rs/rustls"),
            "should not leak raw rustls doc URL: {formatted}"
        );
        assert!(formatted.contains("예기치 않게 종료"));

        let reset_err = WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake);
        assert!(is_recoverable_ws_error(&reset_err));

        let conn_reset = WsError::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "connection reset by peer",
        ));
        assert!(is_recoverable_ws_error(&conn_reset));

        let non_recov = WsError::Utf8;
        assert!(!is_recoverable_ws_error(&non_recov));
        assert!(format_ws_stream_error(&non_recov).starts_with("스트림 오류:"));
    }
}
