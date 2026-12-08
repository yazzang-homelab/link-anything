use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use link_capture::encoder::{JpegEncoder, OpenH264Encoder};
use link_capture::{
    create_audio_capturer, create_capturer, create_clipboard, create_input_injector,
    detect_capabilities, AudioCapturer, CaptureBackend, ClipboardProvider, InputInjector,
    ScreenCapturer,
};
use link_protocol::{
    ControlMessage, DisplayInfo, HostCapabilities, QualityPreset, SignalingMessage, StreamStats,
    TransportMode,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::{connect_async, tungstenite::Message as TMsg};
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MediaEngine, MIME_TYPE_H264};
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice_transport::ice_connection_state::RTCIceConnectionState;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::media::Sample;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::rtp_transceiver::rtp_codec::RTCRtpCodecCapability;
use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;
use webrtc::track::track_local::TrackLocal;

use crate::config::HostStore;
use crate::files::{err, ApiErr};
use crate::server::AppState;

#[derive(Debug, Clone)]
pub struct StreamQualitySettings {
    pub preset: QualityPreset,
    pub fps: u32,
    pub max_edge: u32,
    pub bitrate_kbps: u32,
    pub jpeg_quality: u8,
}

impl Default for StreamQualitySettings {
    fn default() -> Self {
        Self {
            preset: QualityPreset::Auto,
            fps: 30,
            max_edge: 1600,
            bitrate_kbps: 3000,
            jpeg_quality: 72,
        }
    }
}

impl StreamQualitySettings {
    pub fn apply(
        &mut self,
        preset: QualityPreset,
        fps: Option<u32>,
        max_edge: Option<u32>,
        bitrate_kbps: Option<u32>,
    ) {
        self.preset = preset;
        let (def_fps, def_edge, def_kbps, def_jq) = match preset {
            QualityPreset::Auto => (30, 1600, 3000, 72),
            QualityPreset::Crisp => (60, 2560, 7500, 84),
            QualityPreset::Balanced => (30, 1280, 2200, 68),
            QualityPreset::Low => (15, 960, 900, 54),
        };
        self.fps = fps.unwrap_or(def_fps).clamp(5, 60);
        self.max_edge = max_edge.unwrap_or(def_edge).clamp(320, 3840);
        self.bitrate_kbps = bitrate_kbps.unwrap_or(def_kbps).clamp(250, 25_000);
        self.jpeg_quality = def_jq;
    }
}

pub struct RemoteHub {
    store: Arc<HostStore>,
    backend: CaptureBackend,
    capturer: Mutex<Option<Box<dyn ScreenCapturer>>>,
    injector: Mutex<Box<dyn InputInjector>>,
    audio: Option<Arc<dyn AudioCapturer>>,
    clipboard: Arc<dyn ClipboardProvider>,
}

impl RemoteHub {
    pub fn new(store: Arc<HostStore>) -> Self {
        let backend = store.capture_backend();
        let injector = create_input_injector(backend);
        let audio = create_audio_capturer(backend);
        let clipboard = create_clipboard(backend);

        // Eagerly initialize non-interactive backends (headless, x11, macos, windows);
        // keep Wayland Portal lazy so opening Files/Video doesn't trigger a premature OS prompt.
        let initial_cap = if backend == CaptureBackend::Headless || cfg!(not(target_os = "linux")) {
            create_capturer(backend).ok()
        } else if backend == CaptureBackend::X11 {
            create_capturer(CaptureBackend::X11).ok()
        } else {
            None
        };

        Self {
            store,
            backend,
            capturer: Mutex::new(initial_cap),
            injector: Mutex::new(injector),
            audio,
            clipboard,
        }
    }

    pub fn displays(&self) -> Vec<DisplayInfo> {
        if let Ok(guard) = self.capturer.lock() {
            if let Some(cap) = guard.as_ref() {
                return cap.displays();
            }
        }
        #[cfg(target_os = "linux")]
        if self.backend != CaptureBackend::Headless {
            if let Ok(x11) = link_capture::linux::x11::X11Capturer::connect() {
                return link_capture::ScreenCapturer::displays(&x11);
            }
        }
        vec![DisplayInfo {
            id: "default".into(),
            name: "Primary Display".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            scale: 1.0,
            primary: true,
        }]
    }

    pub fn capabilities(&self) -> HostCapabilities {
        let cap_name = if let Ok(guard) = self.capturer.lock() {
            if let Some(cap) = guard.as_ref() {
                cap.backend_name()
            } else if self.backend == CaptureBackend::Headless {
                "headless"
            } else {
                "auto"
            }
        } else {
            "auto"
        };
        let inp_name = self
            .injector
            .lock()
            .map(|i| i.backend_name())
            .unwrap_or("disabled");
        detect_capabilities(cap_name, inp_name, self.audio.is_some(), true)
    }

    pub fn capture_frame(
        &self,
        display_id: Option<&str>,
    ) -> anyhow::Result<link_capture::RawFrame> {
        let mut guard = self
            .capturer
            .lock()
            .map_err(|_| anyhow::anyhow!("capture lock poisoned"))?;
        if guard.is_none() {
            *guard = Some(create_capturer(self.backend)?);
        }
        let cap = guard.as_mut().expect("initialized");
        Ok(cap.capture_frame(display_id)?)
    }

    pub fn inject_input(&self, ev: &link_protocol::InputEvent) {
        if !self.store.permissions().allow_remote {
            return;
        }
        if let Ok(mut inj) = self.injector.lock() {
            let _ = inj.inject(ev);
        }
    }

    pub fn get_clipboard(&self) -> String {
        if !self.store.permissions().allow_clipboard {
            return String::new();
        }
        self.clipboard.get_text().unwrap_or_default()
    }

    pub fn set_clipboard(&self, text: &str) {
        if !self.store.permissions().allow_clipboard {
            return;
        }
        let _ = self.clipboard.set_text(text);
    }

    pub fn subscribe_audio(&self) -> Option<(u32, u16, broadcast::Receiver<Vec<u8>>)> {
        if !self.store.permissions().allow_audio {
            return None;
        }
        self.audio
            .as_ref()
            .map(|a| (a.sample_rate(), a.channels(), a.subscribe()))
    }
}

pub async fn get_displays(State(state): State<AppState>) -> Json<Vec<DisplayInfo>> {
    Json(state.remote.displays())
}

pub async fn get_ice_config(State(state): State<AppState>) -> Json<serde_json::Value> {
    let cfg = state.store.config.read().expect("cfg lock").clone();
    let mut servers = Vec::new();
    if !cfg.stun_servers.is_empty() {
        servers.push(json!({ "urls": cfg.stun_servers }));
    }
    if !cfg.turn_servers.is_empty() {
        servers.push(json!({ "urls": cfg.turn_servers }));
    }
    Json(json!({ "iceServers": servers }))
}

#[derive(Debug, Deserialize)]
pub struct ClipboardBody {
    pub text: String,
}

pub async fn get_clipboard(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    if !state.store.permissions().allow_clipboard {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Clipboard sync disabled by host",
        ));
    }
    Ok(Json(json!({ "text": state.remote.get_clipboard() })))
}

pub async fn set_clipboard(
    State(state): State<AppState>,
    Json(body): Json<ClipboardBody>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    if !state.store.permissions().allow_clipboard {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Clipboard sync disabled by host",
        ));
    }
    state.remote.set_clipboard(&body.text);
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
pub struct WebRtcOfferReq {
    #[allow(dead_code)]
    pub viewer_id: Option<String>,
    pub sdp: String,
}

#[derive(Debug, Serialize)]
pub struct WebRtcAnswerResp {
    pub sdp: String,
}

pub async fn webrtc_offer(
    State(state): State<AppState>,
    Json(req): Json<WebRtcOfferReq>,
) -> Result<Json<WebRtcAnswerResp>, ApiErr> {
    if !state.store.permissions().allow_remote {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Remote desktop disabled by host",
        ));
    }
    let answer_sdp =
        handle_webrtc_offer(Arc::clone(&state.remote), Arc::clone(&state.store), req.sdp)
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(WebRtcAnswerResp { sdp: answer_sdp }))
}

/// Negotiates a WebRTC `RTCPeerConnection` serving H.264 video + `control` DataChannel.
pub async fn handle_webrtc_offer(
    hub: Arc<RemoteHub>,
    store: Arc<HostStore>,
    offer_sdp: String,
) -> anyhow::Result<String> {
    let mut media_engine = MediaEngine::default();
    media_engine.register_default_codecs()?;
    let mut registry = Registry::new();
    registry = register_default_interceptors(registry, &mut media_engine)?;

    let api = APIBuilder::new()
        .with_media_engine(media_engine)
        .with_interceptor_registry(registry)
        .build();

    let cfg = store.config.read().expect("cfg lock").clone();
    let mut ice_servers = Vec::new();
    if !cfg.stun_servers.is_empty() {
        ice_servers.push(RTCIceServer {
            urls: cfg.stun_servers,
            ..Default::default()
        });
    }
    if !cfg.turn_servers.is_empty() {
        ice_servers.push(RTCIceServer {
            urls: cfg.turn_servers,
            ..Default::default()
        });
    }

    let pc = Arc::new(
        api.new_peer_connection(RTCConfiguration {
            ice_servers,
            ..Default::default()
        })
        .await?,
    );

    let video_track = Arc::new(TrackLocalStaticSample::new(
        RTCRtpCodecCapability {
            mime_type: MIME_TYPE_H264.to_owned(),
            clock_rate: 90000,
            channels: 0,
            sdp_fmtp_line: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
                .to_owned(),
            rtcp_feedback: vec![],
        },
        "video".to_owned(),
        "link-anything-desktop".to_owned(),
    ));

    pc.add_track(Arc::clone(&video_track) as Arc<dyn TrackLocal + Send + Sync>)
        .await?;

    let selected_display = Arc::new(Mutex::new(None::<String>));
    let quality = Arc::new(Mutex::new(StreamQualitySettings::default()));
    let keyframe_req = Arc::new(AtomicBool::new(true));
    let stopped = Arc::new(AtomicBool::new(false));
    let active_dc: Arc<Mutex<Option<Arc<RTCDataChannel>>>> = Arc::new(Mutex::new(None));

    // Handle viewer control DataChannel
    {
        let hub_dc = Arc::clone(&hub);
        let disp_dc = Arc::clone(&selected_display);
        let qual_dc = Arc::clone(&quality);
        let kf_dc = Arc::clone(&keyframe_req);
        let active_dc_ref = Arc::clone(&active_dc);

        pc.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
            let hub = Arc::clone(&hub_dc);
            let disp = Arc::clone(&disp_dc);
            let qual = Arc::clone(&qual_dc);
            let kf = Arc::clone(&kf_dc);
            let slot = Arc::clone(&active_dc_ref);

            Box::pin(async move {
                let dc_open = Arc::clone(&dc);
                let slot_open = Arc::clone(&slot);
                dc.on_open(Box::new(move || {
                    if let Ok(mut g) = slot_open.lock() {
                        *g = Some(Arc::clone(&dc_open));
                    }
                    Box::pin(async {})
                }));

                let dc_reply = Arc::clone(&dc);
                dc.on_message(Box::new(move |msg: DataChannelMessage| {
                    let hub = Arc::clone(&hub);
                    let disp = Arc::clone(&disp);
                    let qual = Arc::clone(&qual);
                    let kf = Arc::clone(&kf);
                    let dc_reply = Arc::clone(&dc_reply);
                    Box::pin(async move {
                        if msg.is_string {
                            if let Ok(txt) = std::str::from_utf8(&msg.data) {
                                if let Ok(ctrl) = serde_json::from_str::<ControlMessage>(txt) {
                                    if let Some(reply) =
                                        apply_control_message(&hub, &disp, &qual, &kf, None, ctrl)
                                    {
                                        if let Ok(json) = serde_json::to_string(&reply) {
                                            let _ = dc_reply.send_text(json).await;
                                        }
                                    }
                                }
                            }
                        }
                    })
                }));
            })
        }));
    }

    let pc_state = Arc::clone(&pc);
    let stop_flag = Arc::clone(&stopped);
    pc.on_ice_connection_state_change(Box::new(move |state: RTCIceConnectionState| {
        if matches!(
            state,
            RTCIceConnectionState::Failed
                | RTCIceConnectionState::Closed
                | RTCIceConnectionState::Disconnected
        ) {
            stop_flag.store(true, Ordering::SeqCst);
            let pc_close = Arc::clone(&pc_state);
            tokio::spawn(async move {
                let _ = pc_close.close().await;
            });
        }
        Box::pin(async {})
    }));

    // Start H.264 capture & write_sample loop once connection initializes
    {
        let hub_vid = Arc::clone(&hub);
        let disp_vid = Arc::clone(&selected_display);
        let qual_vid = Arc::clone(&quality);
        let kf_vid = Arc::clone(&keyframe_req);
        let stop_vid = Arc::clone(&stopped);
        let dc_stats = Arc::clone(&active_dc);
        let track = Arc::clone(&video_track);

        tokio::spawn(async move {
            let mut encoder = match OpenH264Encoder::new(3000, 30, 1600) {
                Ok(e) => e,
                Err(e) => {
                    tracing::error!("OpenH264 init failed: {e}");
                    return;
                }
            };
            let mut last_stats = Instant::now();
            let mut frames = 0u64;
            let mut bytes_sent = 0u64;

            while !stop_vid.load(Ordering::Relaxed) {
                let q = qual_vid.lock().expect("q lock").clone();
                let target_dur = Duration::from_millis((1000 / q.fps.max(1)) as u64);
                let start = Instant::now();

                let _ = encoder.reconfigure(q.bitrate_kbps, q.fps, q.max_edge);
                if kf_vid.swap(false, Ordering::AcqRel) {
                    encoder.force_keyframe();
                }

                let disp_id = disp_vid.lock().expect("d lock").clone();
                let hub_cap = Arc::clone(&hub_vid);
                let frame_res =
                    tokio::task::spawn_blocking(move || hub_cap.capture_frame(disp_id.as_deref()))
                        .await;

                if let Ok(Ok(raw)) = frame_res {
                    if let Ok((h264, w, h)) = encoder.encode(&raw) {
                        bytes_sent += h264.len() as u64;
                        frames += 1;
                        let sample = Sample {
                            data: Bytes::from(h264),
                            duration: target_dur,
                            ..Default::default()
                        };
                        if track.write_sample(&sample).await.is_err() {
                            break;
                        }
                        if last_stats.elapsed() >= Duration::from_secs(1) {
                            let secs = last_stats.elapsed().as_secs_f32().max(0.1);
                            let stats = ControlMessage::Stats(StreamStats {
                                transport: "webrtc".into(),
                                fps: frames as f32 / secs,
                                bitrate_kbps: ((bytes_sent * 8) as f32 / (secs * 1000.0)) as u32,
                                width: w,
                                height: h,
                                rtt_ms: None,
                                dropped_frames: 0,
                            });
                            if let Some(dc) = dc_stats.lock().ok().and_then(|g| g.clone()) {
                                if let Ok(txt) = serde_json::to_string(&stats) {
                                    let _ = dc.send_text(txt).await;
                                }
                            }
                            last_stats = Instant::now();
                            frames = 0;
                            bytes_sent = 0;
                        }
                    }
                }

                let elapsed = start.elapsed();
                if elapsed < target_dur {
                    tokio::time::sleep(target_dur - elapsed).await;
                }
            }
        });
    }

    let offer = RTCSessionDescription::offer(offer_sdp)?;
    pc.set_remote_description(offer).await?;

    let mut gather_rx = pc.gathering_complete_promise().await;
    let answer = pc.create_answer(None).await?;
    pc.set_local_description(answer).await?;

    let _ = tokio::time::timeout(Duration::from_millis(1500), gather_rx.recv()).await;
    let local = pc
        .local_description()
        .await
        .ok_or_else(|| anyhow::anyhow!("missing local SDP answer"))?;
    Ok(local.sdp)
}

pub async fn ws_remote_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws_remote(socket, state))
}

async fn handle_ws_remote(socket: WebSocket, state: AppState) {
    if !state.store.permissions().allow_remote {
        return;
    }

    let (mut ws_tx, mut ws_rx) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Message>(16);

    let writer = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if ws_tx.send(msg).await.is_err() {
                break;
            }
        }
    });

    let selected_display = Arc::new(Mutex::new(None::<String>));
    let quality = Arc::new(Mutex::new(StreamQualitySettings::default()));
    let keyframe_req = Arc::new(AtomicBool::new(false));
    let video_enabled = Arc::new(AtomicBool::new(true));
    let audio_enabled = Arc::new(AtomicBool::new(false));
    let stopped = Arc::new(AtomicBool::new(false));

    // Video JPEG streaming loop (paused if viewer switched to audio-only sidecar on WebRTC)
    {
        let hub_vid = Arc::clone(&state.remote);
        let out_vid = out_tx.clone();
        let disp_vid = Arc::clone(&selected_display);
        let qual_vid = Arc::clone(&quality);
        let vid_on = Arc::clone(&video_enabled);
        let stop_vid = Arc::clone(&stopped);

        tokio::spawn(async move {
            let mut jpeg_enc = JpegEncoder::new(72, 1600);
            let mut last_stats = Instant::now();
            let mut frames = 0u64;
            let mut bytes_sent = 0u64;

            while !stop_vid.load(Ordering::Relaxed) {
                let q = qual_vid.lock().expect("q lock").clone();
                let target_dur = Duration::from_millis((1000 / q.fps.max(1)) as u64);
                let start = Instant::now();

                if vid_on.load(Ordering::Relaxed) {
                    jpeg_enc.set_quality(q.jpeg_quality, q.max_edge);
                    let disp_id = disp_vid.lock().expect("d lock").clone();
                    let hub_cap = Arc::clone(&hub_vid);
                    let frame_res = tokio::task::spawn_blocking(move || {
                        hub_cap.capture_frame(disp_id.as_deref())
                    })
                    .await;

                    if let Ok(Ok(raw)) = frame_res {
                        if let Ok((jpeg, w, h)) = jpeg_enc.encode(&raw) {
                            let mut pkt = Vec::with_capacity(13 + jpeg.len());
                            pkt.push(0x01);
                            pkt.extend_from_slice(&(w as u16).to_be_bytes());
                            pkt.extend_from_slice(&(h as u16).to_be_bytes());
                            pkt.extend_from_slice(&raw.timestamp_ms.to_be_bytes());
                            pkt.extend_from_slice(&jpeg);

                            bytes_sent += pkt.len() as u64;
                            frames += 1;
                            if out_vid.try_send(Message::Binary(pkt)).is_err() {
                                // Drop frame gracefully if backpressured
                            }

                            if last_stats.elapsed() >= Duration::from_secs(1) {
                                let secs = last_stats.elapsed().as_secs_f32().max(0.1);
                                let stats = ControlMessage::Stats(StreamStats {
                                    transport: "ws-mjpeg".into(),
                                    fps: frames as f32 / secs,
                                    bitrate_kbps: ((bytes_sent * 8) as f32 / (secs * 1000.0))
                                        as u32,
                                    width: w,
                                    height: h,
                                    rtt_ms: None,
                                    dropped_frames: 0,
                                });
                                if let Ok(txt) = serde_json::to_string(&stats) {
                                    let _ = out_vid.try_send(Message::Text(txt));
                                }
                                last_stats = Instant::now();
                                frames = 0;
                                bytes_sent = 0;
                            }
                        }
                    }
                }

                let elapsed = start.elapsed();
                if elapsed < target_dur {
                    tokio::time::sleep(target_dur - elapsed).await;
                }
            }
        });
    }

    // Audio streaming loop when audio loopback is active
    if let Some((rate, ch, mut rx)) = state.remote.subscribe_audio() {
        let out_aud = out_tx.clone();
        let aud_on = Arc::clone(&audio_enabled);
        let stop_aud = Arc::clone(&stopped);
        tokio::spawn(async move {
            while !stop_aud.load(Ordering::Relaxed) {
                match rx.recv().await {
                    Ok(pcm) => {
                        if aud_on.load(Ordering::Relaxed) {
                            let mut pkt = Vec::with_capacity(6 + pcm.len());
                            pkt.push(0x02);
                            pkt.extend_from_slice(&rate.to_be_bytes());
                            pkt.push(ch as u8);
                            pkt.extend_from_slice(&pcm);
                            let _ = out_aud.try_send(Message::Binary(pkt));
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        });
    }

    while let Some(Ok(frame)) = ws_rx.next().await {
        match frame {
            Message::Text(txt) => {
                if let Ok(ctrl) = serde_json::from_str::<ControlMessage>(&txt) {
                    if let ControlMessage::SetAudio { enabled } = &ctrl {
                        audio_enabled.store(*enabled, Ordering::Relaxed);
                    }
                    if let Some(reply) = apply_control_message(
                        &state.remote,
                        &selected_display,
                        &quality,
                        &keyframe_req,
                        Some(&video_enabled),
                        ctrl,
                    ) {
                        if let Ok(json) = serde_json::to_string(&reply) {
                            let _ = out_tx.send(Message::Text(json)).await;
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    stopped.store(true, Ordering::SeqCst);
    writer.abort();
}

fn apply_control_message(
    hub: &RemoteHub,
    selected_display: &Mutex<Option<String>>,
    quality: &Mutex<StreamQualitySettings>,
    keyframe_req: &AtomicBool,
    video_enabled: Option<&AtomicBool>,
    ctrl: ControlMessage,
) -> Option<ControlMessage> {
    match ctrl {
        ControlMessage::Input(ev) => {
            hub.inject_input(&ev);
            None
        }
        ControlMessage::SelectDisplay { id } => {
            *selected_display.lock().expect("disp lock") = Some(id);
            keyframe_req.store(true, Ordering::Release);
            None
        }
        ControlMessage::SetQuality {
            preset,
            fps,
            max_edge,
            bitrate_kbps,
        } => {
            quality
                .lock()
                .expect("qual lock")
                .apply(preset, fps, max_edge, bitrate_kbps);
            keyframe_req.store(true, Ordering::Release);
            None
        }
        ControlMessage::RequestKeyframe => {
            keyframe_req.store(true, Ordering::Release);
            None
        }
        ControlMessage::ClipboardSet { text } => {
            hub.set_clipboard(&text);
            None
        }
        ControlMessage::ClipboardGet => Some(ControlMessage::ClipboardData {
            text: hub.get_clipboard(),
        }),
        ControlMessage::ToggleIme => {
            hub.inject_input(&link_protocol::InputEvent::ImeToggle);
            None
        }
        ControlMessage::Ping { ts } => Some(ControlMessage::Pong { ts }),
        ControlMessage::SwitchTransport { mode } => {
            if let Some(flag) = video_enabled {
                flag.store(mode != TransportMode::WebRtc, Ordering::Relaxed);
            }
            None
        }
        ControlMessage::SetAudio { .. }
        | ControlMessage::ClipboardData { .. }
        | ControlMessage::Stats(_)
        | ControlMessage::Pong { .. }
        | ControlMessage::DisplaysUpdated { .. } => None,
    }
}

/// Connects outbound to a `link-relay` server and answers incoming WebRTC offers for this host.
pub async fn run_relay_bridge(
    relay_url: String,
    code: String,
    store: Arc<HostStore>,
    hub: Arc<RemoteHub>,
) {
    let mut backoff = 2u64;
    loop {
        tracing::info!(relay = %relay_url, "Connecting host to signaling relay");
        match connect_async(&relay_url).await {
            Ok((ws, _)) => {
                backoff = 2;
                let (mut tx, mut rx) = ws.split();
                let reg = SignalingMessage::RegisterHost {
                    code: code.clone(),
                    host_id: store.identity.device_id.clone(),
                    host_name: store.config.read().expect("cfg").host_name.clone(),
                    public_key: store.identity.public_key_b64.clone(),
                };
                if tx
                    .send(TMsg::Text(serde_json::to_string(&reg).unwrap_or_default()))
                    .await
                    .is_err()
                {
                    continue;
                }

                while let Some(Ok(frame)) = rx.next().await {
                    if let TMsg::Text(txt) = frame {
                        if let Ok(SignalingMessage::Offer {
                            room_code,
                            target_id,
                            sdp,
                        }) = serde_json::from_str::<SignalingMessage>(&txt)
                        {
                            if let Ok(answer_sdp) =
                                handle_webrtc_offer(Arc::clone(&hub), Arc::clone(&store), sdp).await
                            {
                                let ans = SignalingMessage::Answer {
                                    room_code,
                                    target_id,
                                    sdp: answer_sdp,
                                };
                                let _ = tx
                                    .send(TMsg::Text(
                                        serde_json::to_string(&ans).unwrap_or_default(),
                                    ))
                                    .await;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                tracing::warn!("Relay connection failed ({e}); retrying in {backoff}s");
            }
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(30);
    }
}
