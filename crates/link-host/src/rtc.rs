use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use axum::extract::ws::{close_code, CloseFrame, Message, WebSocket};
use axum::extract::{Extension, Path, Query, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use bytes::Bytes;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use link_capture::displays::select_display;
use link_capture::encoder::{
    probe_working_hw_encoder, quality_preset_spec, AdaptiveH264Encoder, EncodedTileFrame,
    JpegEncoder, TileDeltaEncoder, VideoEncoder,
};
use link_capture::{
    create_audio_capturer, create_capturer_with_progress, create_clipboard, create_input_injector,
    detect_capabilities, merge_dirty_rects, AudioCapturer, CaptureArcStatus, CaptureBackend,
    CaptureError, ClipboardProvider, DirtyRect, InputInjector, RawFrame, ScreenCapturer,
    SetupProgress,
};
use link_protocol::{
    auth::{relay_offer_challenge, verify_challenge},
    decode_binary_input, encode_binary_input_ack, ArbitrationPolicy, BinaryInputAck,
    BinaryInputPayload, CaptureState, ControlMessage, DisplayInfo, HostCapabilities,
    HostSessionSummary, InputEvent, InputRole, KeyModifiers, MouseBtn, OsKind, QualityPreset,
    SessionEndReason, SignalingMessage, StreamStats, TransportMode, ViewerSessionInfo,
    INPUT_ACK_DENIED, INPUT_ACK_FAILED, INPUT_WIRE_MAGIC,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{broadcast, mpsc, Notify};
use tokio_tungstenite::{connect_async, tungstenite::Message as TMsg};
use uuid::Uuid;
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
use webrtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtp_transceiver::rtp_codec::RTCRtpCodecCapability;
use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;
use webrtc::track::track_local::TrackLocal;

use crate::auth::{AuthContext, AuthManager};
use crate::codec_choice::CodecChoice;
use crate::config::{now_unix_secs, HostStore};
use crate::files::{err, ApiErr};
use crate::host_priority;
use crate::input_executor::{ClipboardReplyFn, ExecutorPayload, InputExecutor};
use crate::refine_pace::RefinePace;
use crate::server::AppState;
use crate::video_backlog::{Pushed, VideoBacklog};
use crate::video_budget::{BudgetAction, VideoBudgetGovernor};

const WORKER_IDLE_TEARDOWN: Duration = Duration::from_secs(2);
const CONTROL_PING_EVERY: Duration = Duration::from_secs(5);
/// A viewer that vanished (no signal, app frozen) must not keep keys held down on the host.
const CONTROL_SILENCE_LIMIT: Duration = Duration::from_secs(15);
/// Longer than for control: pings share this connection with video and queue behind it.
const VIDEO_SILENCE_LIMIT: Duration = Duration::from_secs(40);
/// Encoded packets a viewer task may fall behind before it loses some and needs a keyframe.
/// Roughly one second at 60 fps. A short ring turned every brief stall into "lost packets, send a
/// full keyframe", and the time spent on that keyframe caused the next loss. What to do about a slow
/// link is decided by [`VideoBacklog`], not here.
const VIEWER_BROADCAST_CAP: usize = 64;
const WS_VIDEO_QUEUE_CAP: usize = 1;
/// More than the longest keyframe distance of any encoder (30 frames), and fewer packets than a
/// viewer can fall behind.
const MAX_KEYFRAME_REPEATS: u32 = 45;
/// How long the screen must be still before an encoder that lags gets the last picture again.
const FLUSH_AFTER: Duration = Duration::from_millis(25);
/// A capturer that fails for this long is replaced.
const CAPTURE_PATIENCE: Duration = Duration::from_secs(3);
const MAX_CAPTURE_RETRY_DELAY: Duration = Duration::from_secs(15);
/// Queued video for less than this is a normal hiccup, not a link that is too slow.
const CONGESTED_AFTER: Duration = Duration::from_millis(150);
const HOST_PRIORITY_WINDOW: Duration = Duration::from_secs(5);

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
        let spec = quality_preset_spec(QualityPreset::Auto);
        Self {
            preset: QualityPreset::Auto,
            fps: spec.fps,
            max_edge: spec.max_edge,
            bitrate_kbps: spec.bitrate_kbps,
            jpeg_quality: spec.jpeg_quality,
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
        let spec = quality_preset_spec(preset);
        self.fps = fps.unwrap_or(spec.fps).clamp(5, 60);
        self.max_edge = max_edge.unwrap_or(spec.max_edge).clamp(320, 3840);
        self.bitrate_kbps = bitrate_kbps.unwrap_or(spec.bitrate_kbps).clamp(250, 25_000);
        self.jpeg_quality = spec.jpeg_quality;
    }

    pub fn bucket_for(&self, codec: CodecKind) -> QualityBucket {
        match codec {
            CodecKind::H264 => QualityBucket {
                fps: self.fps,
                max_edge: self.max_edge,
                bitrate_kbps: self.bitrate_kbps,
                jpeg_quality: 0,
            },
            CodecKind::TileDelta | CodecKind::Jpeg => QualityBucket {
                fps: self.fps,
                max_edge: self.max_edge,
                bitrate_kbps: match codec {
                    CodecKind::TileDelta => self.bitrate_kbps,
                    _ => 0,
                },
                jpeg_quality: self.jpeg_quality,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodecKind {
    H264,
    TileDelta,
    Jpeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QualityBucket {
    pub fps: u32,
    pub max_edge: u32,
    pub bitrate_kbps: u32,
    pub jpeg_quality: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct EncoderKey {
    display_id: String,
    codec: CodecKind,
    bucket: QualityBucket,
    /// Tiles may tell the viewers to move a part of the picture. Older ones cannot do that.
    moves: bool,
}

#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub display_id: String,
    pub frame: Arc<RawFrame>,
    pub dirty_rects: Vec<DirtyRect>,
    pub seq: u64,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone)]
pub enum EncodedPayload {
    H264 {
        annex_b: Bytes,
        ws_packet: Bytes,
        hw_encoded: bool,
    },
    Tile {
        packet: Bytes,
        seq: u32,
        base_seq: u32,
        full_frame_reset: bool,
    },
    Jpeg {
        ws_packet: Bytes,
    },
}

#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub seq: u64,
    pub is_keyframe: bool,
    pub width: u32,
    pub height: u32,
    pub encode_ms: f32,
    pub backend: String,
    pub payload: EncodedPayload,
}

impl EncodedPacket {
    /// It shows nothing new, only parts of the picture in better quality. No later packet needs it.
    fn only_refines(&self) -> bool {
        matches!(
            self.payload,
            EncodedPayload::Tile { seq, base_seq, full_frame_reset: false, .. } if seq == base_seq
        )
    }
}

#[derive(Debug, Clone)]
pub enum HostHubEvent {
    DisplaysMigrated {
        displays: Vec<DisplayInfo>,
        fallback: DisplayInfo,
    },
    ViewersUpdated(HostSessionSummary),
    CaptureState {
        state: CaptureState,
        detail: Option<String>,
    },
}

#[derive(Debug, Default)]
struct DisplayDemand {
    subscribers: HashMap<u64, u32>,
    idle_since: Option<Instant>,
    force_emit: bool,
}

struct EncoderWorkerInner {
    key: EncoderKey,
    latest_raw: Mutex<Option<Arc<CapturedFrame>>>,
    condvar: Condvar,
    encoded_tx: broadcast::Sender<Arc<EncodedPacket>>,
    subscriber_count: AtomicUsize,
    idle_since: Mutex<Option<Instant>>,
    keyframe_needed: AtomicBool,
    /// Frames per second each subscription can take right now. The fastest one counts, so that a
    /// viewer on a slow link does not slow down the others.
    pacing: Mutex<HashMap<u64, u32>>,
    refining: Mutex<RefinePace>,
    shutdown: AtomicBool,
}

impl EncoderWorkerInner {
    fn push_frame(&self, frame: Arc<CapturedFrame>) {
        if let Ok(mut guard) = self.latest_raw.lock() {
            *guard = Some(match guard.take() {
                Some(unseen) => with_damage_of(&unseen, frame),
                None => frame,
            });
        }
        self.condvar.notify_one();
    }

    /// Shortest time between two encoded frames; zero at full speed, which capturing already limits.
    fn frame_gap(&self) -> Duration {
        let limit = self.key.bucket.fps;
        let wanted = self
            .pacing
            .lock()
            .ok()
            .and_then(|p| p.values().copied().max())
            .unwrap_or(limit)
            .min(limit);
        if wanted >= 60 {
            Duration::ZERO
        } else {
            Duration::from_millis(u64::from(1000 / wanted.max(5)))
        }
    }

    fn expect_refinement_to_arrive(&self) {
        let viewers = self.pacing.lock().expect("pacing lock");
        let mut pace = self.refining.lock().expect("refine lock");
        pace.sent(viewers.keys().copied(), Instant::now());
    }

    fn request_keyframe(&self, coordinator: &CoordinatorCore) {
        self.keyframe_needed.store(true, Ordering::Release);
        coordinator.mark_display_force_emit(&self.key.display_id);
        self.condvar.notify_one();
    }
}

struct EncoderSubscription {
    worker: Arc<EncoderWorkerInner>,
    coordinator: Arc<CoordinatorCore>,
    display_sub_id: u64,
    rx: broadcast::Receiver<Arc<EncodedPacket>>,
}

impl EncoderSubscription {
    fn request_keyframe(&self) {
        self.worker.request_keyframe(&self.coordinator);
    }

    fn set_pacing_fps(&self, fps: u32) {
        if let Ok(mut pacing) = self.worker.pacing.lock() {
            pacing.insert(self.display_sub_id, fps.clamp(5, 60));
        }
    }

    /// The viewer has got everything that was sent before the last packet that only refines.
    fn refinement_arrived(&self) {
        let mut pace = self.worker.refining.lock().expect("refine lock");
        pace.arrived(self.display_sub_id, Instant::now());
        drop(pace);
        self.worker.condvar.notify_one();
    }
}

impl Drop for EncoderSubscription {
    fn drop(&mut self) {
        if let Ok(mut pacing) = self.worker.pacing.lock() {
            pacing.remove(&self.display_sub_id);
        }
        if let Ok(mut pace) = self.worker.refining.lock() {
            pace.left(self.display_sub_id);
        }
        let prev = self.worker.subscriber_count.fetch_sub(1, Ordering::AcqRel);
        if prev <= 1 {
            if let Ok(mut g) = self.worker.idle_since.lock() {
                *g = Some(Instant::now());
            }
            self.worker.condvar.notify_one();
        }
        self.coordinator
            .remove_display_subscriber(&self.key_display_id(), self.display_sub_id);
    }
}

impl EncoderSubscription {
    fn key_display_id(&self) -> String {
        self.worker.key.display_id.clone()
    }
}

struct CoordinatorState {
    demands: HashMap<String, DisplayDemand>,
    workers: HashMap<EncoderKey, Arc<EncoderWorkerInner>>,
    last_captured: HashMap<String, Arc<CapturedFrame>>,
    next_sub_id: u64,
}

struct CoordinatorCore {
    backend: CaptureBackend,
    capturer: Mutex<Option<Box<dyn ScreenCapturer>>>,
    input_executor: InputExecutor,
    control_epoch: Arc<AtomicU64>,
    input_backend_name: &'static str,
    cached_displays: Mutex<Vec<DisplayInfo>>,
    state: Mutex<CoordinatorState>,
    capture_condvar: Condvar,
    input_wake: AtomicBool,
    frame_wake: AtomicBool,
    shutdown: AtomicBool,
    capture_thread: Mutex<Option<JoinHandle<()>>>,
    capture_count: AtomicU64,
    encode_count: AtomicU64,
    injected_input_count: AtomicU64,
    active_encoder_backend: Mutex<String>,
    active_capture_backend: Mutex<String>,
    hub_events_tx: broadcast::Sender<HostHubEvent>,
    sessions_ref: Mutex<Weak<Mutex<HashMap<String, ViewerSessionInternal>>>>,
    health: Mutex<CaptureHealth>,
    make_capturer: Mutex<Arc<CapturerFactory>>,
}

/// Creates the screen capturer; tests replace it.
type CapturerFactory = dyn Fn(CaptureBackend, SetupProgress) -> Result<Box<dyn ScreenCapturer>, CaptureError>
    + Send
    + Sync;

/// What viewers are told about the picture, and when to try again after a failure.
#[derive(Debug, Default)]
struct CaptureHealth {
    state: CaptureState,
    detail: Option<String>,
    failures: u32,
    retry_at: Option<Instant>,
    /// Someone declined screen sharing. The question comes back only when a viewer connects.
    refused: bool,
    /// Since when the current capturer has delivered nothing but errors.
    failing_since: Option<Instant>,
}

impl CoordinatorCore {
    fn has_subscribers(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|st| st.demands.values().any(|d| !d.subscribers.is_empty()))
    }

    fn set_capture_state(&self, state: CaptureState, detail: Option<String>) {
        {
            let mut h = self.health.lock().expect("health lock");
            if h.state == state && h.detail == detail {
                return;
            }
            h.state = state;
            h.detail = detail.clone();
        }
        tracing::info!(?state, ?detail, "screen capture state changed");
        let _ = self
            .hub_events_tx
            .send(HostHubEvent::CaptureState { state, detail });
    }

    fn capture_state_message(&self) -> ControlMessage {
        let h = self.health.lock().expect("health lock");
        ControlMessage::CaptureState {
            state: h.state,
            detail: h.detail.clone(),
        }
    }

    /// A viewer connected: try now, even if sharing was refused or the last attempt failed.
    fn allow_capture_retry(&self) {
        {
            let mut h = self.health.lock().expect("health lock");
            h.refused = false;
            h.retry_at = None;
        }
        self.capture_condvar.notify_all();
    }

    fn capture_may_start(&self) -> bool {
        let h = self.health.lock().expect("health lock");
        !h.refused && h.retry_at.is_none_or(|at| Instant::now() >= at)
    }

    fn capture_works(&self) {
        {
            let mut h = self.health.lock().expect("health lock");
            h.failures = 0;
            h.retry_at = None;
            h.failing_since = None;
        }
        self.set_capture_state(CaptureState::Live, None);
    }

    /// The capturer is gone or could not be created. The next attempt waits longer each time.
    fn capture_failed(&self, error: &CaptureError) {
        let refused = matches!(error, CaptureError::PermissionDenied(_));
        {
            let mut h = self.health.lock().expect("health lock");
            let delay =
                Duration::from_millis(500 << h.failures.min(5)).min(MAX_CAPTURE_RETRY_DELAY);
            h.failures = h.failures.saturating_add(1);
            h.retry_at = Some(Instant::now() + delay);
            h.refused = refused;
            h.failing_since = None;
        }
        let state = if refused {
            CaptureState::Denied
        } else {
            CaptureState::Unavailable
        };
        self.set_capture_state(state, Some(error.to_string()));
    }

    /// Whether this error means that the current capturer has to be replaced.
    fn capturer_is_broken(&self, error: &CaptureError) -> bool {
        if matches!(error, CaptureError::Lost(_)) {
            return true;
        }
        let mut h = self.health.lock().expect("health lock");
        h.failing_since.get_or_insert_with(Instant::now).elapsed() >= CAPTURE_PATIENCE
    }

    fn notify_input_activity(&self) {
        self.input_wake.store(true, Ordering::Release);
        self.capture_condvar.notify_all();
    }

    fn register_capturer_wakeup(self: &Arc<Self>, cap: &mut dyn ScreenCapturer) {
        let weak = Arc::downgrade(self);
        cap.set_frame_wakeup(Arc::new(move || {
            if let Some(c) = weak.upgrade() {
                c.frame_wake.store(true, Ordering::Release);
                c.capture_condvar.notify_all();
            }
        }));
    }

    fn mark_display_force_emit(&self, display_id: &str) {
        if let Ok(mut st) = self.state.lock() {
            if let Some(d) = st.demands.get_mut(display_id) {
                d.force_emit = true;
            }
        }
        self.capture_condvar.notify_all();
    }

    fn remove_display_subscriber(&self, display_id: &str, sub_id: u64) {
        if let Ok(mut st) = self.state.lock() {
            if let Some(d) = st.demands.get_mut(display_id) {
                d.subscribers.remove(&sub_id);
                if d.subscribers.is_empty() {
                    d.idle_since = Some(Instant::now());
                }
            }
        }
        self.capture_condvar.notify_all();
    }

    fn subscribe(
        self: &Arc<Self>,
        display_id: String,
        codec: CodecKind,
        bucket: QualityBucket,
    ) -> EncoderSubscription {
        self.subscribe_with(display_id, codec, bucket, false)
    }

    fn subscribe_with(
        self: &Arc<Self>,
        display_id: String,
        codec: CodecKind,
        bucket: QualityBucket,
        moves: bool,
    ) -> EncoderSubscription {
        self.ensure_capture_thread();

        let key = EncoderKey {
            display_id: display_id.clone(),
            codec,
            bucket,
            moves: moves && codec == CodecKind::TileDelta,
        };

        let (worker, display_sub_id, cached_to_push, rx) = {
            let mut st = self.state.lock().expect("coord lock");
            st.next_sub_id += 1;
            let sub_id = st.next_sub_id;

            let demand = st.demands.entry(display_id.clone()).or_default();
            demand.subscribers.insert(sub_id, bucket.fps);
            demand.idle_since = None;
            demand.force_emit = true;

            let worker = if let Some(existing) = st.workers.get(&key) {
                existing.subscriber_count.fetch_add(1, Ordering::AcqRel);
                if let Ok(mut idle) = existing.idle_since.lock() {
                    *idle = None;
                }
                existing.keyframe_needed.store(true, Ordering::Release);
                Arc::clone(existing)
            } else {
                let (encoded_tx, _) = broadcast::channel(VIEWER_BROADCAST_CAP);
                let w = Arc::new(EncoderWorkerInner {
                    key: key.clone(),
                    latest_raw: Mutex::new(None),
                    condvar: Condvar::new(),
                    encoded_tx,
                    subscriber_count: AtomicUsize::new(1),
                    idle_since: Mutex::new(None),
                    keyframe_needed: AtomicBool::new(true),
                    pacing: Mutex::new(HashMap::new()),
                    refining: Mutex::default(),
                    shutdown: AtomicBool::new(false),
                });
                st.workers.insert(key.clone(), Arc::clone(&w));
                spawn_encoder_worker(Arc::clone(self), Arc::clone(&w));
                w
            };

            if let Ok(mut pacing) = worker.pacing.lock() {
                pacing.insert(sub_id, bucket.fps);
            }
            let rx = worker.encoded_tx.subscribe();
            let cached = st.last_captured.get(&display_id).cloned();
            (worker, sub_id, cached, rx)
        };

        if let Some(frame) = cached_to_push {
            worker.push_frame(frame);
        }
        self.capture_condvar.notify_all();

        EncoderSubscription {
            worker,
            coordinator: Arc::clone(self),
            display_sub_id,
            rx,
        }
    }

    fn ensure_capture_thread(self: &Arc<Self>) {
        let mut thread_slot = self.capture_thread.lock().expect("cap thread lock");
        if thread_slot.is_some() {
            return;
        }
        let weak = Arc::downgrade(self);
        if let Ok(handle) = std::thread::Builder::new()
            .name("link-capture-hub".into())
            .spawn(move || {
                capture_coordinator_loop(weak);
            })
        {
            *thread_slot = Some(handle);
        }
    }

    fn active_worker_count(&self) -> usize {
        self.state.lock().map(|s| s.workers.len()).unwrap_or(0)
    }

    fn active_subscribed_worker_count(&self) -> usize {
        self.state
            .lock()
            .map(|s| {
                s.workers
                    .values()
                    .filter(|w| w.subscriber_count.load(Ordering::Acquire) > 0)
                    .count()
            })
            .unwrap_or(0)
    }

    fn refresh_displays(&self) -> Vec<DisplayInfo> {
        let displays = {
            let mut guard = self.capturer.lock().expect("capturer lock");
            if let Some(cap) = guard.as_mut() {
                cap.refresh_displays()
            } else {
                drop(guard);
                return self.current_displays_nonblocking();
            }
        };
        if !displays.is_empty() {
            if let Ok(mut cached) = self.cached_displays.lock() {
                *cached = displays.clone();
            }
            self.input_executor.update_displays(displays.clone());
        }
        displays
    }

    fn current_displays_nonblocking(&self) -> Vec<DisplayInfo> {
        if let Ok(guard) = self.capturer.try_lock() {
            if let Some(cap) = guard.as_ref() {
                let d = cap.displays();
                if !d.is_empty() {
                    if let Ok(mut cached) = self.cached_displays.lock() {
                        *cached = d.clone();
                    }
                    return d;
                }
            }
        }
        if let Ok(cached) = self.cached_displays.lock() {
            if !cached.is_empty() {
                return cached.clone();
            }
        }
        // On Wayland, X11 knows other displays than the portal will offer.
        #[cfg(target_os = "linux")]
        if self.backend == CaptureBackend::X11
            || (self.backend == CaptureBackend::Auto && !link_capture::linux::is_wayland_session())
        {
            if let Ok(x11) = link_capture::linux::x11::X11Capturer::connect() {
                let d = ScreenCapturer::displays(&x11);
                if !d.is_empty() {
                    return d;
                }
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
}

fn spawn_encoder_worker(coord: Arc<CoordinatorCore>, worker: Arc<EncoderWorkerInner>) {
    let label = format!("link-enc-{}-{:?}", worker.key.display_id, worker.key.codec);
    let _ = std::thread::Builder::new().name(label).spawn(move || {
        match WorkerEncoder::new(&worker.key) {
            Ok(enc) => encoder_worker_loop(&coord, &worker, enc),
            Err(e) => {
                tracing::error!("Failed to start the {:?} encoder: {e}", worker.key.codec);
                remove_worker_from_map(&coord, &worker.key);
            }
        }
    });
}

/// Numbers and time stamps of the packets of one stream; both only ever grow.
#[derive(Default)]
struct PacketClock {
    seq: u64,
    timestamp_ms: u64,
}

impl PacketClock {
    fn next(&mut self, captured_at_ms: u64) -> (u64, u64) {
        self.seq = self.seq.wrapping_add(1).max(1);
        self.timestamp_ms = captured_at_ms.max(self.timestamp_ms + 1);
        (self.seq, self.timestamp_ms)
    }
}

fn tile_packet(out: EncodedTileFrame, seq: u64, began: Instant) -> EncodedPacket {
    EncodedPacket {
        seq,
        is_keyframe: out.full_frame_reset,
        width: out.width,
        height: out.height,
        encode_ms: began.elapsed().as_secs_f32() * 1000.0,
        backend: "tile-delta".into(),
        payload: EncodedPayload::Tile {
            packet: Bytes::from(out.packet),
            seq: out.seq,
            base_seq: out.base_seq,
            full_frame_reset: out.full_frame_reset,
        },
    }
}

enum WorkerEncoder {
    H264(Box<dyn VideoEncoder>),
    Tile(Box<TileDeltaEncoder>),
    Jpeg(JpegEncoder),
}

impl WorkerEncoder {
    fn new(key: &EncoderKey) -> Result<Self, CaptureError> {
        let b = key.bucket;
        Ok(match key.codec {
            CodecKind::H264 => Self::H264(Box::new(AdaptiveH264Encoder::new(
                b.bitrate_kbps,
                b.fps,
                b.max_edge,
            )?)),
            CodecKind::TileDelta => {
                let enc = TileDeltaEncoder::new(b.jpeg_quality, b.max_edge)
                    .with_data_rate(b.bitrate_kbps)
                    .with_moves(key.moves);
                Self::Tile(Box::new(enc))
            }
            CodecKind::Jpeg => Self::Jpeg(JpegEncoder::new(b.jpeg_quality, b.max_edge)),
        })
    }

    fn force_keyframe(&mut self) {
        match self {
            Self::H264(enc) => enc.force_keyframe(),
            Self::Tile(enc) => enc.force_keyframe(),
            Self::Jpeg(_) => {}
        }
    }

    fn frames_behind(&self) -> u32 {
        match self {
            Self::H264(enc) => enc.frames_behind(),
            _ => 0,
        }
    }

    /// How long to rest after encoding took `spent`. Tiles keep many processors busy, but are not
    /// worth more than a third of all.
    fn rest_after(&self, spent: Duration) -> Duration {
        match self {
            Self::Tile(_) => spent.mul_f32(2.0 * link_capture::parallel::busy_share()),
            Self::H264(_) | Self::Jpeg(_) => Duration::ZERO,
        }
    }

    /// When [`Self::refine`] will have something to do.
    fn refine_at(&self) -> Option<Instant> {
        match self {
            Self::Tile(enc) => enc.refine_at(),
            Self::H264(_) | Self::Jpeg(_) => None,
        }
    }

    /// Encodes up to `tiles` tiles again in better quality.
    fn refine(
        &mut self,
        tiles: usize,
        clock: &mut PacketClock,
    ) -> Result<Option<EncodedPacket>, CaptureError> {
        let Self::Tile(enc) = self else {
            return Ok(None);
        };
        let t0 = Instant::now();
        let (seq, timestamp_ms) = clock.next(0);
        let refined = enc.refine(tiles, timestamp_ms)?;
        Ok(refined.map(|out| tile_packet(out, seq, t0)))
    }

    /// `None` means that nothing changed on the screen.
    fn encode(
        &mut self,
        captured: &CapturedFrame,
        clock: &mut PacketClock,
    ) -> Result<Option<EncodedPacket>, CaptureError> {
        let t0 = Instant::now();
        let packet = match self {
            Self::H264(enc) => {
                let out = enc.encode_h264_with_damage(&captured.frame, &captured.dirty_rects)?;
                let (seq, timestamp_ms) = clock.next(captured.timestamp_ms);
                let annex_b = Bytes::from(out.data);
                let mut ws = Vec::with_capacity(18 + annex_b.len());
                ws.push(0x03);
                ws.push(u8::from(out.is_keyframe) | (u8::from(out.hw_encoded) << 1));
                ws.extend_from_slice(&(seq as u32).to_be_bytes());
                ws.extend_from_slice(&(out.width as u16).to_be_bytes());
                ws.extend_from_slice(&(out.height as u16).to_be_bytes());
                ws.extend_from_slice(&timestamp_ms.to_be_bytes());
                ws.extend_from_slice(&annex_b);
                EncodedPacket {
                    seq,
                    is_keyframe: out.is_keyframe,
                    width: out.width,
                    height: out.height,
                    encode_ms: t0.elapsed().as_secs_f32() * 1000.0,
                    backend: out.backend,
                    payload: EncodedPayload::H264 {
                        annex_b,
                        ws_packet: Bytes::from(ws),
                        hw_encoded: out.hw_encoded,
                    },
                }
            }
            Self::Tile(enc) => {
                let Some(out) = enc.encode_with_damage(&captured.frame, &captured.dirty_rects)?
                else {
                    return Ok(None);
                };
                tile_packet(out, clock.next(captured.timestamp_ms).0, t0)
            }
            Self::Jpeg(enc) => {
                let (jpeg, width, height) = enc.encode(&captured.frame)?;
                let (seq, timestamp_ms) = clock.next(captured.timestamp_ms);
                let mut ws = Vec::with_capacity(13 + jpeg.len());
                ws.push(0x01);
                ws.extend_from_slice(&(width as u16).to_be_bytes());
                ws.extend_from_slice(&(height as u16).to_be_bytes());
                ws.extend_from_slice(&timestamp_ms.to_be_bytes());
                ws.extend_from_slice(&jpeg);
                EncodedPacket {
                    seq,
                    is_keyframe: true,
                    width,
                    height,
                    encode_ms: t0.elapsed().as_secs_f32() * 1000.0,
                    backend: "jpeg".into(),
                    payload: EncodedPayload::Jpeg {
                        ws_packet: Bytes::from(ws),
                    },
                }
            }
        };
        Ok(Some(packet))
    }

    /// Encodes `captured` as a keyframe and hands every packet to `publish`. Returns `false` if no
    /// keyframe came out.
    ///
    /// An ffmpeg encoder cannot be told to make a keyframe; it makes one every so many frames.
    /// Giving it the same picture again gets there within milliseconds, and those packets are tiny.
    fn encode_keyframe(
        &mut self,
        captured: &CapturedFrame,
        clock: &mut PacketClock,
        mut publish: impl FnMut(EncodedPacket),
    ) -> Result<bool, CaptureError> {
        self.force_keyframe();
        for _ in 0..=MAX_KEYFRAME_REPEATS {
            let Some(packet) = self.encode(captured, clock)? else {
                break;
            };
            let done = packet.is_keyframe;
            publish(packet);
            if done {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn encoder_worker_loop(
    coord: &CoordinatorCore,
    worker: &EncoderWorkerInner,
    mut enc: WorkerEncoder,
) {
    let mut clock = PacketClock::default();
    // When the last frame was started, and how soon after that the next one may follow.
    let mut last_began: Option<(Instant, Duration)> = None;
    // A frame that came too early at the current pace. It is encoded once its turn comes, or the
    // last change before a pause would never be seen.
    let mut held: Option<Arc<CapturedFrame>> = None;
    let mut last_frame: Option<Arc<CapturedFrame>> = None;
    let mut to_flush = 0u32;

    let stopping =
        || coord.shutdown.load(Ordering::Acquire) || worker.shutdown.load(Ordering::Acquire);
    let publish = |pkt: EncodedPacket| {
        if let Ok(mut b) = coord.active_encoder_backend.lock() {
            if worker.key.codec == CodecKind::H264 && *b != pkt.backend {
                b.clone_from(&pkt.backend);
            }
        }
        coord.encode_count.fetch_add(1, Ordering::Relaxed);
        let _ = worker.encoded_tx.send(Arc::new(pkt));
    };

    while !stopping() {
        let now = Instant::now();
        let turn = last_began.map_or(now, |(t, least)| t + worker.frame_gap().max(least));
        let mut wait = if held.is_some() {
            turn.saturating_duration_since(now)
        } else if to_flush > 0 {
            FLUSH_AFTER
        } else {
            Duration::from_millis(250)
        };
        let refine_at = enc.refine_at().filter(|_| {
            let pace = worker.refining.lock().expect("refine lock");
            pace.next(now).is_some()
        });
        if let Some(at) = refine_at {
            wait = wait.min(at.saturating_duration_since(now));
        }
        let next_frame = {
            let mut guard = worker.latest_raw.lock().expect("raw slot lock");
            if guard.is_none() && !wait.is_zero() {
                guard = worker
                    .condvar
                    .wait_timeout(guard, wait)
                    .expect("worker condvar")
                    .0;
            }
            guard.take()
        };
        if stopping() {
            break;
        }

        if worker.subscriber_count.load(Ordering::Acquire) == 0 {
            // Whoever subscribes next starts with a keyframe, so nothing has to be encoded now.
            held = None;
            to_flush = 0;
            let expired = worker
                .idle_since
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_some_and(|t| t.elapsed() >= WORKER_IDLE_TEARDOWN);
            if expired {
                let mut st = coord.state.lock().expect("coord lock");
                if worker.subscriber_count.load(Ordering::Acquire) == 0 {
                    st.workers.remove(&worker.key);
                    break;
                }
            }
            continue;
        }

        if next_frame.is_none() && refine_at.is_some_and(|at| at <= Instant::now()) {
            let tiles = worker.refining.lock().expect("refine lock").next(now);
            match enc.refine(tiles.unwrap_or_default(), &mut clock) {
                Ok(Some(pkt)) => {
                    worker.expect_refinement_to_arrive();
                    publish(pkt);
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("refining tiles failed: {e}"),
            }
            continue;
        }

        let frame = match (held.take(), next_frame) {
            (Some(old), Some(new)) => with_damage_of(&old, new),
            (Some(frame), None) | (None, Some(frame)) => frame,
            (None, None) => {
                if to_flush > 0 {
                    to_flush -= 1;
                    if let Some(Ok(Some(pkt))) =
                        last_frame.as_ref().map(|f| enc.encode(f, &mut clock))
                    {
                        publish(pkt);
                    }
                }
                continue;
            }
        };

        let force_keyframe = worker.keyframe_needed.swap(false, Ordering::AcqRel);
        if !force_keyframe && Instant::now() < turn {
            held = Some(frame);
            continue;
        }

        let began = Instant::now();
        let encoded = if force_keyframe {
            enc.encode_keyframe(&frame, &mut clock, publish)
        } else {
            enc.encode(&frame, &mut clock).map(|pkt| {
                if let Some(pkt) = pkt {
                    publish(pkt);
                }
                true
            })
        };
        match encoded {
            Ok(true) => {}
            Ok(false) => worker.keyframe_needed.store(true, Ordering::Release),
            Err(e) => {
                tracing::warn!("{:?} encode failed: {e}", worker.key.codec);
                worker.keyframe_needed.store(true, Ordering::Release);
            }
        }
        let spent = began.elapsed();
        last_began = Some((began, spent + enc.rest_after(spent)));
        to_flush = enc.frames_behind();
        last_frame = Some(frame);
    }
}

/// `newer` with the damage of `older` added, for when `older` is never encoded.
/// No rectangles at all mean that the whole picture changed.
fn with_damage_of(older: &CapturedFrame, mut newer: Arc<CapturedFrame>) -> Arc<CapturedFrame> {
    let (w, h) = (newer.frame.width, newer.frame.height);
    let resized = (older.frame.width, older.frame.height) != (w, h);
    let damage = if resized || older.dirty_rects.is_empty() || newer.dirty_rects.is_empty() {
        Vec::new()
    } else {
        let mut merged = older.dirty_rects.clone();
        merge_dirty_rects(&mut merged, &newer.dirty_rects, w, h);
        merged
    };
    Arc::make_mut(&mut newer).dirty_rects = damage;
    newer
}

fn remove_worker_from_map(coord: &CoordinatorCore, key: &EncoderKey) {
    if let Ok(mut st) = coord.state.lock() {
        st.workers.remove(key);
    }
}

fn capture_coordinator_loop(weak_coord: Weak<CoordinatorCore>) {
    let mut buffers: HashMap<String, RawFrame> = HashMap::new();
    let mut next_due: HashMap<String, Instant> = HashMap::new();
    let mut last_emit_at: HashMap<String, Instant> = HashMap::new();
    let mut last_frame_at: HashMap<String, Instant> = HashMap::new();
    let mut seq_counter: u64 = 0;

    loop {
        let Some(coord) = weak_coord.upgrade() else {
            break;
        };
        if coord.shutdown.load(Ordering::Acquire) {
            break;
        }

        let woken_by_event = coord.frame_wake.swap(false, Ordering::AcqRel)
            || coord.input_wake.swap(false, Ordering::AcqRel);

        let active_displays: Vec<(String, u32, bool)> = {
            let mut st = coord.state.lock().expect("coord lock");
            let now = Instant::now();
            let mut expired_displays = Vec::new();
            for (disp_id, demand) in &st.demands {
                if demand.subscribers.is_empty() {
                    if let Some(idle_at) = demand.idle_since {
                        if now.duration_since(idle_at) >= WORKER_IDLE_TEARDOWN {
                            expired_displays.push(disp_id.clone());
                        }
                    }
                }
            }
            for disp_id in expired_displays {
                st.demands.remove(&disp_id);
                st.last_captured.remove(&disp_id);
                buffers.remove(&disp_id);
                next_due.remove(&disp_id);
                last_emit_at.remove(&disp_id);
                last_frame_at.remove(&disp_id);
            }

            let mut list: Vec<(String, u32, bool)> = Vec::new();
            for (disp_id, demand) in &mut st.demands {
                if !demand.subscribers.is_empty() {
                    let max_fps = demand.subscribers.values().copied().max().unwrap_or(30);
                    let force = demand.force_emit;
                    demand.force_emit = false;
                    list.push((disp_id.clone(), max_fps.clamp(5, 60), force));
                }
            }

            if list.is_empty() {
                let _ = coord
                    .capture_condvar
                    .wait_timeout(st, Duration::from_millis(250));
                continue;
            }
            list
        };

        let now = Instant::now();
        let mut any_due = false;
        let mut soonest = now + Duration::from_millis(100);

        for (disp_id, max_fps, force_emit) in active_displays {
            if coord.shutdown.load(Ordering::Acquire) {
                break;
            }

            let interval = Duration::from_millis((1000 / max_fps.max(1)).max(1) as u64);
            let due_at = next_due.get(&disp_id).copied().unwrap_or(now);
            // News from the screen need not wait for the next poll, but must not exceed the rate.
            let start_at = if woken_by_event {
                let earliest = last_frame_at.get(&disp_id).map_or(now, |t| *t + interval);
                due_at.min(earliest)
            } else {
                due_at
            };
            if !force_emit && now < start_at {
                soonest = soonest.min(start_at);
                continue;
            }
            any_due = true;

            let next_target = (due_at + interval).max(Instant::now() + Duration::from_millis(1));
            next_due.insert(disp_id.clone(), next_target);
            if next_target < soonest {
                soonest = next_target;
            }

            let buf = buffers.entry(disp_id.clone()).or_default();
            let capture_outcome = capture_for_display(&coord, &disp_id, buf);

            match capture_outcome {
                CaptureIteration::Captured {
                    effective_display_id,
                    frame,
                    dirty_rects,
                } => {
                    coord.capture_count.fetch_add(1, Ordering::Relaxed);
                    seq_counter = seq_counter.wrapping_add(1).max(1);
                    let timestamp_ms = frame.timestamp_ms;
                    let captured = Arc::new(CapturedFrame {
                        display_id: effective_display_id.clone(),
                        frame,
                        dirty_rects,
                        seq: seq_counter,
                        timestamp_ms,
                    });
                    last_emit_at.insert(effective_display_id.clone(), Instant::now());
                    last_frame_at.insert(effective_display_id.clone(), now);
                    dispatch_captured_to_workers(&coord, &effective_display_id, captured);
                }
                CaptureIteration::Unchanged {
                    effective_display_id,
                } => {
                    let heartbeat_due = last_emit_at
                        .get(&effective_display_id)
                        .map(|t| t.elapsed() >= Duration::from_secs(1))
                        .unwrap_or(true);

                    if force_emit || heartbeat_due {
                        let cached = {
                            let st = coord.state.lock().expect("coord lock");
                            st.last_captured.get(&effective_display_id).cloned()
                        };
                        if let Some(frame) = cached {
                            if force_emit {
                                last_emit_at.insert(effective_display_id.clone(), Instant::now());
                                dispatch_captured_to_workers(&coord, &effective_display_id, frame);
                            } else {
                                last_emit_at.insert(effective_display_id.clone(), Instant::now());
                                dispatch_if_keyframe_needed(&coord, &effective_display_id, frame);
                            }
                        }
                    }
                }
                CaptureIteration::NotReady => {
                    let again = Instant::now() + Duration::from_millis(100);
                    next_due.insert(disp_id, again);
                    soonest = soonest.max(again);
                }
            }
        }

        if (!any_due || soonest > Instant::now())
            && !coord.frame_wake.load(Ordering::Acquire)
            && !coord.input_wake.load(Ordering::Acquire)
        {
            let wait_dur = soonest
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));
            if !wait_dur.is_zero() {
                let st = coord.state.lock().expect("coord lock");
                if !coord.frame_wake.load(Ordering::Acquire)
                    && !coord.input_wake.load(Ordering::Acquire)
                {
                    let _ = coord.capture_condvar.wait_timeout(st, wait_dur);
                }
            }
        }
    }
}

enum CaptureIteration {
    Captured {
        effective_display_id: String,
        frame: Arc<RawFrame>,
        dirty_rects: Vec<DirtyRect>,
    },
    Unchanged {
        effective_display_id: String,
    },
    NotReady,
}

/// Makes sure there is a capturer. Returns whether it is new, or `None` if there is none for now.
///
/// Waiting for someone to unlock the computer or to allow screen sharing can take minutes, so this
/// runs without holding the capturer lock.
fn ensure_capturer(coord: &Arc<CoordinatorCore>) -> Option<bool> {
    if coord.capturer.lock().expect("capturer lock").is_some() {
        return Some(false);
    }
    if !coord.capture_may_start() {
        return None;
    }
    let weak = Arc::downgrade(coord);
    let progress: SetupProgress = Arc::new(move |state| {
        let Some(coord) = weak.upgrade() else {
            return false;
        };
        coord.set_capture_state(state, None);
        !coord.shutdown.load(Ordering::Acquire) && coord.has_subscribers()
    });
    let make = Arc::clone(&*coord.make_capturer.lock().expect("factory lock"));
    match make(coord.backend, progress) {
        Ok(mut cap) => {
            coord.register_capturer_wakeup(cap.as_mut());
            *coord.capturer.lock().expect("capturer lock") = Some(cap);
            Some(true)
        }
        Err(e) => {
            if coord.has_subscribers() {
                tracing::warn!("screen capture is not available: {e}");
                coord.capture_failed(&e);
            }
            None
        }
    }
}

fn capture_for_display(
    coord: &Arc<CoordinatorCore>,
    requested_display_id: &str,
    buf: &mut RawFrame,
) -> CaptureIteration {
    let Some(just_initialized) = ensure_capturer(coord) else {
        return CaptureIteration::NotReady;
    };
    match capture_with_current(coord, requested_display_id, buf, just_initialized) {
        Ok(outcome) => {
            if matches!(outcome, CaptureIteration::Captured { .. }) {
                coord.capture_works();
            }
            outcome
        }
        Err(e) => {
            tracing::debug!(display = %requested_display_id, "Capture error: {e}");
            if coord.capturer_is_broken(&e) {
                tracing::warn!("screen capture stopped ({e}); starting it again");
                let broken = coord.capturer.lock().expect("capturer lock").take();
                drop(broken);
                coord.capture_failed(&e);
            }
            CaptureIteration::NotReady
        }
    }
}

fn capture_with_current(
    coord: &Arc<CoordinatorCore>,
    requested_display_id: &str,
    buf: &mut RawFrame,
    just_initialized: bool,
) -> Result<CaptureIteration, CaptureError> {
    let mut cap_guard = coord.capturer.lock().expect("capturer lock");
    let Some(cap) = cap_guard.as_mut() else {
        return Ok(CaptureIteration::NotReady);
    };
    if let Ok(mut b) = coord.active_capture_backend.lock() {
        if *b != cap.backend_name() {
            *b = cap.backend_name().to_string();
        }
    }

    let mut effective_id = requested_display_id.to_string();
    if just_initialized {
        let displays = cap.displays();
        if !displays.is_empty() {
            if let Ok(mut cached) = coord.cached_displays.lock() {
                *cached = displays.clone();
            }
            coord.input_executor.update_displays(displays.clone());
            if let Some(matched) = select_display(&displays, Some(&effective_id)).cloned() {
                let _ = coord.hub_events_tx.send(HostHubEvent::DisplaysMigrated {
                    displays,
                    fallback: matched,
                });
            } else if let Some(fallback) = select_display(&displays, None).cloned() {
                effective_id = fallback.id.clone();
                migrate_display_subscriptions(coord, requested_display_id, displays, fallback);
            }
        }
    }

    let captured = match cap.capture_arc(Some(&effective_id), buf) {
        Err(CaptureError::InvalidDisplay(id)) => {
            let displays = cap.refresh_displays();
            let Some(fallback) = select_display(&displays, None).cloned() else {
                return Err(CaptureError::InvalidDisplay(id));
            };
            if let Ok(mut cached) = coord.cached_displays.lock() {
                cached.clone_from(&displays);
            }
            coord.input_executor.update_displays(displays.clone());
            let previous = std::mem::replace(&mut effective_id, fallback.id.clone());
            migrate_display_subscriptions(coord, &previous, displays, fallback);
            cap.capture_arc(Some(&effective_id), buf)?
        }
        other => other?,
    };
    notice_changed_displays(coord, cap.displays(), &effective_id);
    Ok(match captured {
        CaptureArcStatus::Captured {
            frame, dirty_rects, ..
        } => CaptureIteration::Captured {
            effective_display_id: effective_id,
            frame,
            dirty_rects,
        },
        CaptureArcStatus::Unchanged => CaptureIteration::Unchanged {
            effective_display_id: effective_id,
        },
    })
}

/// Tells the viewers and the input when a monitor came or went, or has another size or place.
fn notice_changed_displays(coord: &CoordinatorCore, displays: Vec<DisplayInfo>, shown: &str) {
    {
        let mut known = coord.cached_displays.lock().expect("displays lock");
        if *known == displays {
            return;
        }
        known.clone_from(&displays);
    }
    coord.input_executor.update_displays(displays.clone());
    let shown = select_display(&displays, Some(shown)).or_else(|| select_display(&displays, None));
    if let Some(fallback) = shown.cloned() {
        let _ = coord
            .hub_events_tx
            .send(HostHubEvent::DisplaysMigrated { displays, fallback });
    }
}

fn migrate_display_subscriptions(
    coord: &CoordinatorCore,
    old_id: &str,
    displays: Vec<DisplayInfo>,
    fallback: DisplayInfo,
) {
    {
        let mut st = coord.state.lock().expect("coord lock");
        if let Some(old_demand) = st.demands.remove(old_id) {
            let entry = st.demands.entry(fallback.id.clone()).or_default();
            for (sub_id, fps) in old_demand.subscribers {
                entry.subscribers.insert(sub_id, fps);
            }
            entry.idle_since = None;
            entry.force_emit = true;
        }
    }
    if let Ok(weak_guard) = coord.sessions_ref.lock() {
        if let Some(sessions_arc) = weak_guard.upgrade() {
            if let Ok(mut sessions) = sessions_arc.lock() {
                for sess in sessions.values_mut() {
                    if sess.info.display_id == old_id {
                        sess.info.display_id = fallback.id.clone();
                    }
                }
            }
        }
    }
    let _ = coord
        .hub_events_tx
        .send(HostHubEvent::DisplaysMigrated { displays, fallback });
}

fn dispatch_captured_to_workers(
    coord: &CoordinatorCore,
    display_id: &str,
    captured: Arc<CapturedFrame>,
) {
    let targets: Vec<Arc<EncoderWorkerInner>> = {
        let mut st = coord.state.lock().expect("coord lock");
        st.last_captured
            .insert(display_id.to_string(), Arc::clone(&captured));
        st.workers
            .iter()
            .filter(|(k, _)| k.display_id == display_id)
            .map(|(_, w)| Arc::clone(w))
            .collect()
    };

    for w in targets {
        w.push_frame(Arc::clone(&captured));
    }
}

fn dispatch_if_keyframe_needed(
    coord: &CoordinatorCore,
    display_id: &str,
    captured: Arc<CapturedFrame>,
) {
    let targets: Vec<Arc<EncoderWorkerInner>> = {
        let st = coord.state.lock().expect("coord lock");
        st.workers
            .iter()
            .filter(|(k, w)| {
                k.display_id == display_id && w.keyframe_needed.load(Ordering::Acquire)
            })
            .map(|(_, w)| Arc::clone(w))
            .collect()
    };

    for w in targets {
        w.push_frame(Arc::clone(&captured));
    }
}

#[derive(Debug, Clone)]
struct RegisterSessionParams {
    session_id: String,
    /// Shown in the viewer list; viewers may replace it in `Hello`.
    device_id: String,
    /// Who the session was authenticated as. Roles and revocation go by this one.
    auth_device_id: Option<String>,
    device_name: String,
    os: OsKind,
    transport: String,
    display_id: String,
    ctrl_tx: Option<mpsc::UnboundedSender<ControlMessage>>,
    abort_notify: Arc<Notify>,
    stopped: Arc<AtomicBool>,
    negotiated: bool,
}

#[derive(Debug, Clone)]
struct ViewerSessionInternal {
    info: ViewerSessionInfo,
    auth_device_id: Option<String>,
    held_keys: HashMap<String, (String, KeyModifiers)>,
    held_buttons: Vec<MouseBtn>,
    ctrl_tx: Option<mpsc::UnboundedSender<ControlMessage>>,
    abort_notify: Arc<Notify>,
    stopped: Arc<AtomicBool>,
    negotiated: bool,
}

#[derive(Debug)]
struct PolicyState {
    policy: ArbitrationPolicy,
    lock_holder: Option<String>,
    host_priority_until: Option<Instant>,
}

pub struct RemoteHub {
    store: Arc<HostStore>,
    coord: Arc<CoordinatorCore>,
    audio: Option<Arc<dyn AudioCapturer>>,
    clipboard: Arc<dyn ClipboardProvider>,
    sessions: Arc<Mutex<HashMap<String, ViewerSessionInternal>>>,
    policy_state: Mutex<PolicyState>,
    shutdown_notify: Arc<Notify>,
    shutting_down: Arc<AtomicBool>,
}

impl Drop for RemoteHub {
    fn drop(&mut self) {
        self.coord.shutdown.store(true, Ordering::Release);
        {
            if let Ok(st) = self.coord.state.lock() {
                for w in st.workers.values() {
                    w.shutdown.store(true, Ordering::Release);
                    w.condvar.notify_all();
                }
            }
        }
        self.coord.capture_condvar.notify_all();
        if let Ok(mut guard) = self.coord.capture_thread.lock() {
            if let Some(h) = guard.take() {
                let _ = h.join();
            }
        }
    }
}

impl RemoteHub {
    pub fn new(store: Arc<HostStore>) -> Self {
        let backend = store.capture_backend();
        let injector = create_input_injector(backend);
        let audio = create_audio_capturer(backend);
        let clipboard = create_clipboard(backend);

        // Eagerly initialize non-interactive backends (headless, x11, macos, windows);
        // keep Wayland Portal lazy so opening Files/Video doesn't trigger a premature OS prompt.
        let interactive = cfg!(target_os = "linux")
            && !matches!(backend, CaptureBackend::Headless | CaptureBackend::X11);
        let initial_cap = if interactive {
            None
        } else {
            // While the computer is locked or a permission is missing, the first viewer waits for it.
            create_capturer_with_progress(backend, Arc::new(|_| false)).ok()
        };

        if backend != CaptureBackend::Headless {
            // Takes seconds with some drivers; without this the first viewer would wait for it.
            std::thread::spawn(probe_working_hw_encoder);
        }

        Self::build_with_parts(store, backend, initial_cap, injector, audio, clipboard)
    }

    pub fn with_components(
        store: Arc<HostStore>,
        capturer: Option<Box<dyn ScreenCapturer>>,
        injector: Box<dyn InputInjector>,
    ) -> Self {
        let backend = store.capture_backend();
        let audio = create_audio_capturer(backend);
        let clipboard = create_clipboard(backend);
        Self::build_with_parts(store, backend, capturer, injector, audio, clipboard)
    }

    /// Like [`Self::with_components`] with an explicit clipboard provider.
    pub fn with_clipboard(
        store: Arc<HostStore>,
        capturer: Option<Box<dyn ScreenCapturer>>,
        injector: Box<dyn InputInjector>,
        clipboard: Arc<dyn ClipboardProvider>,
    ) -> Self {
        let backend = store.capture_backend();
        let audio = create_audio_capturer(backend);
        Self::build_with_parts(store, backend, capturer, injector, audio, clipboard)
    }

    fn build_with_parts(
        store: Arc<HostStore>,
        backend: CaptureBackend,
        initial_cap: Option<Box<dyn ScreenCapturer>>,
        mut injector: Box<dyn InputInjector>,
        audio: Option<Arc<dyn AudioCapturer>>,
        clipboard: Arc<dyn ClipboardProvider>,
    ) -> Self {
        let initial_cap_name = initial_cap
            .as_ref()
            .map(|c| c.backend_name().to_string())
            .unwrap_or_else(|| {
                if backend == CaptureBackend::Headless {
                    "headless".into()
                } else {
                    "auto".into()
                }
            });
        let initial_displays = initial_cap
            .as_ref()
            .map(|c| c.displays())
            .unwrap_or_default();
        if !initial_displays.is_empty() {
            injector.update_displays(&initial_displays);
        }

        let initial_policy = store
            .config
            .read()
            .map(|c| c.arbitration_policy)
            .unwrap_or_default();
        let (hub_events_tx, _) = broadcast::channel(64);
        let sessions = Arc::new(Mutex::new(HashMap::new()));
        let control_epoch = Arc::new(AtomicU64::new(1));
        let input_backend_name = injector.backend_name();
        let input_executor =
            InputExecutor::new(injector, Arc::clone(&clipboard), Arc::clone(&control_epoch));

        let coord = Arc::new(CoordinatorCore {
            backend,
            capturer: Mutex::new(initial_cap),
            input_executor,
            control_epoch,
            input_backend_name,
            cached_displays: Mutex::new(initial_displays),
            state: Mutex::new(CoordinatorState {
                demands: HashMap::new(),
                workers: HashMap::new(),
                last_captured: HashMap::new(),
                next_sub_id: 0,
            }),
            capture_condvar: Condvar::new(),
            input_wake: AtomicBool::new(false),
            frame_wake: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            capture_thread: Mutex::new(None),
            capture_count: AtomicU64::new(0),
            encode_count: AtomicU64::new(0),
            injected_input_count: AtomicU64::new(0),
            active_encoder_backend: Mutex::new("openh264".into()),
            active_capture_backend: Mutex::new(initial_cap_name),
            hub_events_tx,
            sessions_ref: Mutex::new(Arc::downgrade(&sessions)),
            health: Mutex::default(),
            make_capturer: Mutex::new(Arc::new(create_capturer_with_progress)),
        });

        if let Ok(mut guard) = coord.capturer.lock() {
            if let Some(cap) = guard.as_mut() {
                coord.register_capturer_wakeup(cap.as_mut());
            }
        }

        Self {
            store,
            coord,
            audio,
            clipboard,
            sessions,
            policy_state: Mutex::new(PolicyState {
                policy: initial_policy,
                lock_holder: None,
                host_priority_until: None,
            }),
            shutdown_notify: Arc::new(Notify::new()),
            shutting_down: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn displays(&self) -> Vec<DisplayInfo> {
        self.coord.current_displays_nonblocking()
    }

    pub fn refresh_displays(&self) -> Vec<DisplayInfo> {
        self.coord.refresh_displays()
    }

    pub fn capabilities(&self) -> HostCapabilities {
        let cap_name = self
            .coord
            .active_capture_backend
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "auto".into());
        let inp_name = self.coord.input_backend_name;
        detect_capabilities(&cap_name, inp_name, self.audio.is_some(), true)
    }

    pub fn inject_input(&self, ev: &InputEvent) {
        if !self.store.permissions().allow_remote {
            return;
        }
        self.coord
            .injected_input_count
            .fetch_add(1, Ordering::Relaxed);
        self.coord.input_executor.submit_sync_event(ev);
    }

    pub fn bump_control_epoch(&self) -> u64 {
        self.coord
            .control_epoch
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1)
    }

    pub fn control_epoch(&self) -> u64 {
        self.coord.control_epoch.load(Ordering::Acquire)
    }

    /// Whether `session_id` exists and was opened by the same authenticated device.
    fn session_belongs_to(&self, session_id: &str, auth_device_id: Option<&str>) -> bool {
        self.sessions
            .lock()
            .expect("sessions lock")
            .get(session_id)
            .is_some_and(|s| s.auth_device_id.as_deref() == auth_device_id)
    }

    pub fn authorize_and_record_binary_input(
        &self,
        session_id: &str,
        payload: &BinaryInputPayload,
    ) -> Option<u64> {
        if !self.store.permissions().allow_remote {
            return None;
        }
        let mut sessions = self.sessions.lock().expect("sessions lock");
        let ps = self.policy_state.lock().expect("policy lock");
        if ps.policy == ArbitrationPolicy::HostPriority {
            if let Some(until) = ps.host_priority_until {
                if Instant::now() < until {
                    return None;
                }
            }
        }
        let sess = sessions.get_mut(session_id)?;
        if sess.info.role == InputRole::ViewOnly {
            return None;
        }
        if ps.policy == ArbitrationPolicy::SingleLock
            && ps.lock_holder.as_deref() != Some(session_id)
        {
            return None;
        }
        sess.info.last_input_at = Some(Utc::now().timestamp());
        match payload {
            BinaryInputPayload::Key {
                code,
                down,
                modifiers,
            } => {
                if *down {
                    sess.held_keys
                        .insert(code.clone(), (code.clone(), *modifiers));
                } else {
                    sess.held_keys.remove(code);
                }
            }
            BinaryInputPayload::MouseButtonWithPos { button, down, .. } => {
                if *down {
                    if !sess.held_buttons.contains(button) {
                        sess.held_buttons.push(*button);
                    }
                } else {
                    sess.held_buttons.retain(|b| b != button);
                }
            }
            _ => {}
        }
        self.coord
            .injected_input_count
            .fetch_add(1, Ordering::Relaxed);
        Some(self.coord.control_epoch.load(Ordering::Acquire))
    }

    pub(crate) fn has_viewers(&self) -> bool {
        !self.sessions.lock().expect("sessions lock").is_empty()
    }

    pub(crate) fn last_injection(&self) -> Option<Instant> {
        self.coord.input_executor.last_injection()
    }

    pub(crate) fn is_headless(&self) -> bool {
        self.coord.backend == CaptureBackend::Headless
    }

    /// Whether this computer can notice that someone is using it. A host without a screen has nobody
    /// who could.
    fn can_give_host_priority(&self) -> bool {
        self.is_headless() || host_priority::is_supported()
    }

    /// The person at this computer is using it: viewers have to wait for a while.
    pub fn notify_host_activity(&self) {
        let should_release = {
            let mut ps = self.policy_state.lock().expect("policy lock");
            ps.host_priority_until = Some(Instant::now() + HOST_PRIORITY_WINDOW);
            ps.policy == ArbitrationPolicy::HostPriority
        };
        if should_release {
            let released = {
                let mut sessions = self.sessions.lock().expect("sessions lock");
                let mut all = Vec::new();
                for sess in sessions.values_mut() {
                    all.extend(drain_session_held_inputs(sess));
                }
                all
            };
            self.inject_release_events(&released);
        }
    }

    pub fn policy(&self) -> ArbitrationPolicy {
        self.policy_state.lock().expect("policy lock").policy
    }

    pub fn set_policy(&self, policy: ArbitrationPolicy) -> HostSessionSummary {
        self.bump_control_epoch();
        let mut to_release = Vec::new();
        let mut state_updates: Vec<(mpsc::UnboundedSender<ControlMessage>, ControlMessage)> =
            Vec::new();

        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut ps = self.policy_state.lock().expect("policy lock");
            ps.policy = policy;

            match policy {
                ArbitrationPolicy::Shared | ArbitrationPolicy::HostPriority => {
                    ps.lock_holder = None;
                    for sess in sessions.values_mut() {
                        sess.info.has_input_lock = false;
                    }
                    if policy == ArbitrationPolicy::HostPriority
                        && ps
                            .host_priority_until
                            .map(|t| Instant::now() < t)
                            .unwrap_or(false)
                    {
                        for sess in sessions.values_mut() {
                            to_release.extend(drain_session_held_inputs(sess));
                        }
                    }
                }
                ArbitrationPolicy::SingleLock => {
                    let holder_valid = ps
                        .lock_holder
                        .as_ref()
                        .and_then(|id| sessions.get(id))
                        .map(|s| s.info.role == InputRole::Controller)
                        .unwrap_or(false);
                    if !holder_valid {
                        ps.lock_holder = sessions
                            .values()
                            .filter(|s| s.info.role == InputRole::Controller)
                            .min_by_key(|s| s.info.connected_at)
                            .map(|s| s.info.session_id.clone());
                    }
                    let holder = ps.lock_holder.clone();
                    for sess in sessions.values_mut() {
                        let has_lock = holder.as_deref() == Some(sess.info.session_id.as_str());
                        sess.info.has_input_lock = has_lock;
                        if !has_lock {
                            to_release.extend(drain_session_held_inputs(sess));
                        }
                    }
                }
            }
        }

        self.inject_release_events(&to_release);
        if let Ok(mut cfg) = self.store.config.write() {
            cfg.arbitration_policy = policy;
        }
        let _ = self.store.save_config();

        let summary = self.sessions_summary();
        self.collect_session_state_updates(&summary, &mut state_updates);
        for (tx, msg) in state_updates {
            let _ = tx.send(msg);
        }
        self.broadcast_viewers_updated(&summary);
        summary
    }

    pub fn set_viewer_role(
        &self,
        session_id: &str,
        role: InputRole,
        grant_lock: Option<bool>,
    ) -> Result<HostSessionSummary, (StatusCode, String)> {
        self.change_viewer_role(session_id, role, grant_lock, None)
    }

    /// `requested_by` is the device that asks for the change, `None` for the host computer itself.
    fn change_viewer_role(
        &self,
        session_id: &str,
        role: InputRole,
        grant_lock: Option<bool>,
        requested_by: Option<&str>,
    ) -> Result<HostSessionSummary, (StatusCode, String)> {
        let mut to_release = Vec::new();
        let device;
        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut ps = self.policy_state.lock().expect("policy lock");
            let Some(target) = sessions.get(session_id) else {
                return Err((StatusCode::NOT_FOUND, "Viewer session not found".into()));
            };
            // The limit belongs to the device: its other connections get it too, and it is
            // remembered below so that reconnecting does not lift it. A device that limits itself
            // does so for this session only, or it could not undo that without the host computer.
            device = target
                .auth_device_id
                .clone()
                .filter(|d| requested_by != Some(d));

            for (id, sess) in sessions.iter_mut() {
                if id != session_id && (device.is_none() || sess.auth_device_id != device) {
                    continue;
                }
                sess.info.role = role;
                if role == InputRole::ViewOnly {
                    sess.info.has_input_lock = false;
                    to_release.extend(drain_session_held_inputs(sess));
                    if ps.lock_holder.as_deref() == Some(id) {
                        ps.lock_holder = None;
                    }
                }
            }

            if grant_lock == Some(true)
                && role == InputRole::Controller
                && ps.policy == ArbitrationPolicy::SingleLock
            {
                if let Some(prev_id) = ps.lock_holder.clone() {
                    if prev_id != session_id {
                        if let Some(prev) = sessions.get_mut(&prev_id) {
                            prev.info.has_input_lock = false;
                            to_release.extend(drain_session_held_inputs(prev));
                        }
                    }
                }
                ps.lock_holder = Some(session_id.to_string());
                if let Some(sess) = sessions.get_mut(session_id) {
                    sess.info.has_input_lock = true;
                }
            } else if grant_lock == Some(false) && ps.lock_holder.as_deref() == Some(session_id) {
                ps.lock_holder = None;
                if let Some(sess) = sessions.get_mut(session_id) {
                    sess.info.has_input_lock = false;
                    to_release.extend(drain_session_held_inputs(sess));
                }
            }
        }

        self.inject_release_events(&to_release);
        if let Some(device) = device {
            self.store
                .set_device_view_only(&device, role == InputRole::ViewOnly);
        }
        let summary = self.sessions_summary();
        let mut state_updates = Vec::new();
        self.collect_session_state_updates(&summary, &mut state_updates);
        for (tx, msg) in state_updates {
            let _ = tx.send(msg);
        }
        self.broadcast_viewers_updated(&summary);
        Ok(summary)
    }

    pub fn kick_viewer(&self, session_id: &str) -> bool {
        self.end_session(session_id, SessionEndReason::Kicked)
    }

    /// Closes every session a device has open (its trust was withdrawn).
    pub fn kick_device(&self, device_id: &str) {
        self.end_sessions_where(SessionEndReason::Revoked, |s| {
            s.auth_device_id.as_deref() == Some(device_id)
        });
    }

    /// Closes all sessions (remote control was turned off).
    pub fn kick_all_viewers(&self) {
        self.end_sessions_where(SessionEndReason::RemoteDisabled, |_| true);
    }

    fn end_sessions_where(
        &self,
        reason: SessionEndReason,
        matches: impl Fn(&ViewerSessionInternal) -> bool,
    ) {
        let ids: Vec<String> = self
            .sessions
            .lock()
            .expect("sessions lock")
            .iter()
            .filter(|(_, s)| matches(s))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.end_session(&id, reason);
        }
    }

    fn end_session(&self, session_id: &str, reason: SessionEndReason) -> bool {
        let target = {
            let sessions = self.sessions.lock().expect("sessions lock");
            sessions.get(session_id).map(|s| {
                (
                    Arc::clone(&s.stopped),
                    Arc::clone(&s.abort_notify),
                    s.ctrl_tx.clone(),
                )
            })
        };
        let Some((stopped, abort_notify, ctrl_tx)) = target else {
            return false;
        };
        if let Some(tx) = ctrl_tx {
            let _ = tx.send(ControlMessage::SessionEnded { reason });
        }
        stopped.store(true, Ordering::SeqCst);
        // `notify_one` leaves a permit behind, so a session busy handling a message still sees it.
        abort_notify.notify_waiters();
        abort_notify.notify_one();
        self.unregister_session(session_id);
        true
    }

    /// Gracefully signals all active remote/control WebSocket sessions to flush close frames
    /// and release any held remote inputs before the HTTP/TLS server shuts down.
    pub fn shutdown_all_sessions(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        self.shutdown_notify.notify_waiters();

        let (handles, to_release) = {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut handles = Vec::with_capacity(sessions.len());
            let mut release = Vec::new();
            for sess in sessions.values_mut() {
                handles.push((Arc::clone(&sess.stopped), Arc::clone(&sess.abort_notify)));
                release.extend(drain_session_held_inputs(sess));
            }
            (handles, release)
        };

        for (stopped, abort_notify) in handles {
            stopped.store(true, Ordering::SeqCst);
            abort_notify.notify_waiters();
        }
        self.inject_release_events(&to_release);
    }

    pub fn sessions_summary(&self) -> HostSessionSummary {
        // Same order as everywhere else (sessions, then policy); the reverse can deadlock the host.
        let sessions = self.sessions.lock().expect("sessions lock");
        let ps = self.policy_state.lock().expect("policy lock");
        let mut viewers: Vec<ViewerSessionInfo> =
            sessions.values().map(|s| s.info.clone()).collect();
        viewers.sort_by(|a, b| {
            a.connected_at
                .cmp(&b.connected_at)
                .then(a.session_id.cmp(&b.session_id))
        });

        let encoder_backend = self
            .coord
            .active_encoder_backend
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "openh264".into());
        let capture_backend = self
            .coord
            .active_capture_backend
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "auto".into());

        HostSessionSummary {
            policy: ps.policy,
            lock_holder_session_id: ps.lock_holder.clone(),
            encoder_backend,
            capture_backend,
            viewers,
        }
    }

    pub fn capture_count(&self) -> u64 {
        self.coord.capture_count.load(Ordering::Relaxed)
    }

    pub fn encode_count(&self) -> u64 {
        self.coord.encode_count.load(Ordering::Relaxed)
    }

    pub fn active_worker_count(&self) -> usize {
        self.coord.active_worker_count()
    }

    pub fn active_subscribed_worker_count(&self) -> usize {
        self.coord.active_subscribed_worker_count()
    }

    pub fn injected_input_count(&self) -> u64 {
        self.coord.injected_input_count.load(Ordering::Relaxed)
    }

    fn authorize_and_record_input(&self, session_id: &str, ev: &InputEvent) -> Option<u64> {
        if !self.store.permissions().allow_remote {
            return None;
        }

        let mut sessions = self.sessions.lock().expect("sessions lock");
        let ps = self.policy_state.lock().expect("policy lock");

        if ps.policy == ArbitrationPolicy::HostPriority {
            if let Some(until) = ps.host_priority_until {
                if Instant::now() < until {
                    return None;
                }
            }
        }

        let sess = sessions.get_mut(session_id)?;
        if sess.info.role == InputRole::ViewOnly {
            return None;
        }
        if ps.policy == ArbitrationPolicy::SingleLock
            && ps.lock_holder.as_deref() != Some(session_id)
        {
            return None;
        }

        sess.info.last_input_at = Some(Utc::now().timestamp());
        match ev {
            InputEvent::Key {
                code,
                key,
                down,
                modifiers,
            } => {
                if *down {
                    sess.held_keys
                        .insert(code.clone(), (key.clone(), *modifiers));
                } else {
                    sess.held_keys.remove(code);
                }
            }
            InputEvent::MouseButton { button, down } => {
                if *down {
                    if !sess.held_buttons.contains(button) {
                        sess.held_buttons.push(*button);
                    }
                } else {
                    sess.held_buttons.retain(|b| b != button);
                }
            }
            _ => {}
        }
        Some(self.coord.control_epoch.load(Ordering::Acquire))
    }

    pub fn inject_input_for(&self, session_id: &str, ev: &InputEvent) -> bool {
        if self.authorize_and_record_input(session_id, ev).is_none() {
            return false;
        }

        self.coord
            .injected_input_count
            .fetch_add(1, Ordering::Relaxed);
        self.coord.input_executor.submit_sync_event(ev);
        true
    }

    pub fn inject_input_async(&self, session_id: &str, ev: &InputEvent) -> bool {
        let Some(epoch) = self.authorize_and_record_input(session_id, ev) else {
            return false;
        };

        self.coord
            .injected_input_count
            .fetch_add(1, Ordering::Relaxed);
        match ev {
            InputEvent::MouseMoveAbs { x, y, display_id } => {
                self.coord.input_executor.submit_move(
                    epoch,
                    0,
                    0,
                    *x,
                    *y,
                    display_id.clone(),
                    None,
                );
            }
            InputEvent::MouseMoveRel { dx, dy } => {
                let _ = self.coord.input_executor.submit_reliable(
                    epoch,
                    0,
                    0,
                    ExecutorPayload::MouseMoveRel { dx: *dx, dy: *dy },
                    None,
                );
            }
            InputEvent::MouseButton { button, down } => {
                let _ = self.coord.input_executor.submit_reliable(
                    epoch,
                    0,
                    0,
                    ExecutorPayload::MouseButtonWithPos {
                        button: *button,
                        down: *down,
                        pos: None,
                        display_id: None,
                    },
                    None,
                );
            }
            InputEvent::MouseScroll { dx, dy } => {
                let _ = self.coord.input_executor.submit_reliable(
                    epoch,
                    0,
                    0,
                    ExecutorPayload::MouseScroll { dx: *dx, dy: *dy },
                    None,
                );
            }
            InputEvent::Key {
                code,
                key,
                down,
                modifiers,
            } => {
                let _ = self.coord.input_executor.submit_reliable(
                    epoch,
                    0,
                    0,
                    ExecutorPayload::Key {
                        code: code.clone(),
                        key: key.clone(),
                        down: *down,
                        modifiers: *modifiers,
                    },
                    None,
                );
            }
            InputEvent::Text { text } => {
                let _ = self.coord.input_executor.submit_reliable(
                    epoch,
                    0,
                    0,
                    ExecutorPayload::Text { text: text.clone() },
                    None,
                );
            }
            InputEvent::ImeToggle => {
                let _ = self.coord.input_executor.submit_reliable(
                    epoch,
                    0,
                    0,
                    ExecutorPayload::ImeToggle,
                    None,
                );
            }
        }
        self.coord.notify_input_activity();
        true
    }

    fn register_session(&self, params: RegisterSessionParams) {
        let RegisterSessionParams {
            session_id,
            device_id,
            auth_device_id,
            device_name,
            os,
            transport,
            display_id,
            ctrl_tx,
            abort_notify,
            stopped,
            negotiated,
        } = params;
        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut ps = self.policy_state.lock().expect("policy lock");

            let view_only = auth_device_id
                .as_deref()
                .and_then(|id| self.store.device_is_view_only(id))
                .unwrap_or(false);
            let role = if view_only {
                InputRole::ViewOnly
            } else {
                InputRole::Controller
            };
            let has_lock = match ps.policy {
                ArbitrationPolicy::SingleLock => {
                    if ps.lock_holder.is_none() && !view_only {
                        ps.lock_holder = Some(session_id.clone());
                        true
                    } else {
                        false
                    }
                }
                ArbitrationPolicy::Shared | ArbitrationPolicy::HostPriority => false,
            };

            sessions.insert(
                session_id.clone(),
                ViewerSessionInternal {
                    info: ViewerSessionInfo {
                        session_id,
                        device_id,
                        device_name,
                        os,
                        transport,
                        display_id,
                        role,
                        has_input_lock: has_lock,
                        fps: 0.0,
                        bitrate_kbps: 0,
                        rtt_ms: None,
                        dropped_frames: 0,
                        connected_at: Utc::now().timestamp(),
                        last_input_at: None,
                    },
                    auth_device_id,
                    held_keys: HashMap::new(),
                    held_buttons: Vec::new(),
                    ctrl_tx,
                    abort_notify,
                    stopped,
                    negotiated,
                },
            );
        }

        if negotiated {
            let summary = self.sessions_summary();
            self.broadcast_viewers_updated(&summary);
        }
    }

    fn detach_session_as_audio_only(&self, session_id: &str) {
        let mut to_release = Vec::new();
        let mut state_updates = Vec::new();
        let removed;
        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut ps = self.policy_state.lock().expect("policy lock");
            removed = sessions.remove(session_id);
            if let Some(mut old) = removed.clone() {
                to_release.extend(drain_session_held_inputs(&mut old));
            }
            if ps.lock_holder.as_deref() == Some(session_id) {
                ps.lock_holder = if ps.policy == ArbitrationPolicy::SingleLock {
                    sessions
                        .values()
                        .filter(|s| s.info.role == InputRole::Controller)
                        .min_by_key(|s| s.info.connected_at)
                        .map(|s| s.info.session_id.clone())
                } else {
                    None
                };
                let new_holder = ps.lock_holder.clone();
                for sess in sessions.values_mut() {
                    sess.info.has_input_lock =
                        new_holder.as_deref() == Some(sess.info.session_id.as_str());
                }
            }
        }
        self.inject_release_events(&to_release);
        if removed.is_some() {
            let summary = self.sessions_summary();
            self.collect_session_state_updates(&summary, &mut state_updates);
            for (tx, msg) in state_updates {
                let _ = tx.send(msg);
            }
            self.broadcast_viewers_updated(&summary);
        }
    }

    fn unregister_session(&self, session_id: &str) {
        self.bump_control_epoch();
        let mut to_release = Vec::new();
        let mut state_updates = Vec::new();
        let was_present;
        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut ps = self.policy_state.lock().expect("policy lock");
            let removed = sessions.remove(session_id);
            was_present = removed.is_some();
            if let Some(mut sess) = removed {
                to_release.extend(drain_session_held_inputs(&mut sess));
            }
            if ps.lock_holder.as_deref() == Some(session_id) {
                ps.lock_holder = None;
                for sess in sessions.values_mut() {
                    sess.info.has_input_lock = false;
                }
            }
        }
        self.inject_release_events(&to_release);
        if was_present {
            let summary = self.sessions_summary();
            self.collect_session_state_updates(&summary, &mut state_updates);
            for (tx, msg) in state_updates {
                let _ = tx.send(msg);
            }
            self.broadcast_viewers_updated(&summary);
        }
    }

    fn request_input_lock(&self, session_id: &str) -> bool {
        self.bump_control_epoch();
        let mut to_release = Vec::new();
        let granted = {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut ps = self.policy_state.lock().expect("policy lock");
            let Some(req) = sessions.get(session_id) else {
                return false;
            };
            if req.info.role == InputRole::ViewOnly {
                return false;
            }
            if ps.policy != ArbitrationPolicy::SingleLock {
                return true;
            }
            if let Some(prev_id) = ps.lock_holder.clone() {
                if prev_id != session_id {
                    if let Some(prev) = sessions.get_mut(&prev_id) {
                        prev.info.has_input_lock = false;
                        to_release.extend(drain_session_held_inputs(prev));
                    }
                }
            }
            ps.lock_holder = Some(session_id.to_string());
            if let Some(sess) = sessions.get_mut(session_id) {
                sess.info.has_input_lock = true;
            }
            true
        };
        self.inject_release_events(&to_release);
        if granted {
            let summary = self.sessions_summary();
            let mut state_updates = Vec::new();
            self.collect_session_state_updates(&summary, &mut state_updates);
            for (tx, msg) in state_updates {
                let _ = tx.send(msg);
            }
            self.broadcast_viewers_updated(&summary);
        }
        granted
    }

    fn release_input_lock(&self, session_id: &str) {
        self.bump_control_epoch();
        let mut to_release = Vec::new();
        let mut changed = false;
        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut ps = self.policy_state.lock().expect("policy lock");
            if ps.lock_holder.as_deref() == Some(session_id) {
                ps.lock_holder = None;
                changed = true;
            }
            if let Some(sess) = sessions.get_mut(session_id) {
                if sess.info.has_input_lock {
                    sess.info.has_input_lock = false;
                    changed = true;
                }
                to_release.extend(drain_session_held_inputs(sess));
            }
        }
        self.inject_release_events(&to_release);
        if changed {
            let summary = self.sessions_summary();
            let mut state_updates = Vec::new();
            self.collect_session_state_updates(&summary, &mut state_updates);
            for (tx, msg) in state_updates {
                let _ = tx.send(msg);
            }
            self.broadcast_viewers_updated(&summary);
        }
    }

    fn update_session_hello(
        &self,
        session_id: &str,
        viewer_id: Option<String>,
        device_name: Option<String>,
        os: Option<OsKind>,
        transport: &str,
    ) {
        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            if let Some(sess) = sessions.get_mut(session_id) {
                if let Some(vid) = viewer_id.filter(|s| !s.is_empty()) {
                    sess.info.device_id = vid;
                }
                if let Some(name) = device_name.filter(|s| !s.is_empty()) {
                    sess.info.device_name = name;
                }
                if let Some(o) = os {
                    sess.info.os = o;
                }
                sess.info.transport = transport.to_string();
                sess.negotiated = true;
            }
        }
        let summary = self.sessions_summary();
        self.broadcast_viewers_updated(&summary);
    }

    fn update_session_transport(&self, session_id: &str, transport: &str, negotiated: bool) {
        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            if let Some(sess) = sessions.get_mut(session_id) {
                sess.info.transport = transport.to_string();
                if negotiated {
                    sess.negotiated = true;
                }
            }
        }
        if negotiated {
            let summary = self.sessions_summary();
            self.broadcast_viewers_updated(&summary);
        }
    }

    fn update_session_display(&self, session_id: &str, display_id: &str) {
        {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            if let Some(sess) = sessions.get_mut(session_id) {
                sess.info.display_id = display_id.to_string();
            }
        }
        let summary = self.sessions_summary();
        self.broadcast_viewers_updated(&summary);
    }

    fn update_session_telemetry(
        &self,
        session_id: &str,
        fps: f32,
        bitrate_kbps: u32,
        dropped_frames: u64,
    ) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(sess) = sessions.get_mut(session_id) {
                sess.info.fps = fps;
                sess.info.bitrate_kbps = bitrate_kbps;
                sess.info.dropped_frames = dropped_frames;
            }
        }
    }

    fn update_session_rtt(&self, session_id: &str, rtt_ms: u32) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(sess) = sessions.get_mut(session_id) {
                sess.info.rtt_ms = Some(rtt_ms);
            }
        }
    }

    fn get_session_rtt(&self, session_id: &str) -> Option<u32> {
        self.sessions
            .lock()
            .ok()
            .and_then(|s| s.get(session_id).and_then(|v| v.info.rtt_ms))
    }

    fn set_session_ctrl_tx(&self, session_id: &str, tx: mpsc::UnboundedSender<ControlMessage>) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(sess) = sessions.get_mut(session_id) {
                sess.ctrl_tx = Some(tx);
            }
        }
    }

    fn build_session_state(&self, session_id: &str) -> Option<ControlMessage> {
        let summary = self.sessions_summary();
        let viewer = summary
            .viewers
            .iter()
            .find(|v| v.session_id == session_id)?;
        Some(ControlMessage::SessionState {
            session_id: viewer.session_id.clone(),
            role: viewer.role,
            policy: summary.policy,
            lock_holder: summary.lock_holder_session_id,
            active_display: viewer.display_id.clone(),
            encoder_backend: summary.encoder_backend,
            capture_backend: summary.capture_backend,
            viewer_count: summary.viewers.len(),
        })
    }

    fn collect_session_state_updates(
        &self,
        summary: &HostSessionSummary,
        out: &mut Vec<(mpsc::UnboundedSender<ControlMessage>, ControlMessage)>,
    ) {
        if let Ok(sessions) = self.sessions.lock() {
            for sess in sessions.values() {
                if !sess.negotiated {
                    continue;
                }
                if let Some(tx) = &sess.ctrl_tx {
                    out.push((
                        tx.clone(),
                        ControlMessage::SessionState {
                            session_id: sess.info.session_id.clone(),
                            role: sess.info.role,
                            policy: summary.policy,
                            lock_holder: summary.lock_holder_session_id.clone(),
                            active_display: sess.info.display_id.clone(),
                            encoder_backend: summary.encoder_backend.clone(),
                            capture_backend: summary.capture_backend.clone(),
                            viewer_count: summary.viewers.len(),
                        },
                    ));
                }
            }
        }
    }

    fn broadcast_viewers_updated(&self, summary: &HostSessionSummary) {
        let txs: Vec<mpsc::UnboundedSender<ControlMessage>> = {
            let Ok(sessions) = self.sessions.lock() else {
                return;
            };
            sessions
                .values()
                .filter(|s| s.negotiated)
                .filter_map(|s| s.ctrl_tx.clone())
                .collect()
        };
        let msg = ControlMessage::ViewersUpdated {
            summary: summary.clone(),
        };
        for tx in txs {
            let _ = tx.send(msg.clone());
        }
        let _ = self
            .coord
            .hub_events_tx
            .send(HostHubEvent::ViewersUpdated(summary.clone()));
    }

    fn inject_release_events(&self, events: &[InputEvent]) {
        self.bump_control_epoch();
        // Releasing keys is always allowed, above all when remote control was just turned off.
        if events.is_empty() {
            return;
        }
        self.coord
            .injected_input_count
            .fetch_add(events.len() as u64, Ordering::Relaxed);
        for ev in events {
            self.coord.input_executor.submit_sync_event(ev);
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

    /// JSON `clipboard_set`: ordered after every input this viewer already sent, so a manual
    /// "send clipboard" followed by a forwarded paste shortcut pastes the new text.
    pub fn queue_clipboard_set(&self, session_id: &str, text: String) {
        let Some(epoch) = self.authorize_clipboard_session(session_id) else {
            return;
        };
        let _ = self.submit_clipboard_set(epoch, text, 0, 0, None);
    }

    /// JSON `clipboard_get`: replies with `clipboard_data` once earlier input was injected.
    pub fn queue_clipboard_readback(
        &self,
        session_id: &str,
        reply_tx: mpsc::UnboundedSender<ControlMessage>,
    ) {
        let Some(epoch) = self.authorize_clipboard_session(session_id) else {
            return;
        };
        let _ = self.submit_clipboard_readback(epoch, reply_tx, 0, 0, None);
    }

    /// Clipboard sync requires clipboard permission and a session that may drive input
    /// (view-only viewers and non-lock-holders must not read or replace the host clipboard).
    fn authorize_clipboard_session(&self, session_id: &str) -> Option<u64> {
        if !self.store.permissions().allow_clipboard {
            return None;
        }
        self.authorize_and_record_binary_input(session_id, &BinaryInputPayload::ClipboardReadback)
    }

    /// Queues a clipboard write on the input executor so it completes before any input that
    /// arrives later on the same control stream (e.g. the forwarded paste shortcut).
    /// `epoch` must come from [`Self::authorize_and_record_binary_input`].
    pub fn submit_clipboard_set(
        &self,
        epoch: u64,
        text: String,
        seq: u32,
        client_ts_ms: u32,
        ack_tx: Option<mpsc::Sender<BinaryInputAck>>,
    ) -> bool {
        if !self.store.permissions().allow_clipboard {
            return false;
        }
        self.coord.input_executor.submit_reliable(
            epoch,
            seq,
            client_ts_ms,
            ExecutorPayload::ClipboardSet { text },
            ack_tx,
        )
    }

    /// Queues a clipboard read after every input already queued (e.g. a forwarded copy
    /// shortcut) and replies with `clipboard_data` on `reply_tx`.
    /// `epoch` must come from [`Self::authorize_and_record_binary_input`].
    pub fn submit_clipboard_readback(
        &self,
        epoch: u64,
        reply_tx: mpsc::UnboundedSender<ControlMessage>,
        seq: u32,
        client_ts_ms: u32,
        ack_tx: Option<mpsc::Sender<BinaryInputAck>>,
    ) -> bool {
        if !self.store.permissions().allow_clipboard {
            return false;
        }
        let reply: ClipboardReplyFn = Box::new(move |text| {
            let _ = reply_tx.send(ControlMessage::ClipboardData { text });
        });
        self.coord.input_executor.submit_reliable(
            epoch,
            seq,
            client_ts_ms,
            ExecutorPayload::ClipboardReadback { reply },
            ack_tx,
        )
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

fn drain_session_held_inputs(sess: &mut ViewerSessionInternal) -> Vec<InputEvent> {
    let mut out = Vec::new();
    for (code, (key, modifiers)) in sess.held_keys.drain() {
        out.push(InputEvent::Key {
            code,
            key,
            down: false,
            modifiers,
        });
    }
    for button in sess.held_buttons.drain(..) {
        out.push(InputEvent::MouseButton {
            button,
            down: false,
        });
    }
    out
}

pub async fn get_displays(State(state): State<AppState>) -> Json<Vec<DisplayInfo>> {
    let remote = Arc::clone(&state.remote);
    let displays = tokio::task::spawn_blocking(move || remote.refresh_displays())
        .await
        .unwrap_or_default();
    Json(displays)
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
    // Clipboard helpers spawn processes with a multi-second deadline; keep them off the
    // async workers.
    let remote = Arc::clone(&state.remote);
    let text = tokio::task::spawn_blocking(move || remote.get_clipboard())
        .await
        .unwrap_or_default();
    Ok(Json(json!({ "text": text })))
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
    let remote = Arc::clone(&state.remote);
    let _ = tokio::task::spawn_blocking(move || remote.set_clipboard(&body.text)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn get_remote_sessions(State(state): State<AppState>) -> Json<HostSessionSummary> {
    Json(state.remote.sessions_summary())
}

#[derive(Debug, Deserialize)]
pub struct PolicyBody {
    pub policy: ArbitrationPolicy,
}

pub async fn set_remote_policy(
    State(state): State<AppState>,
    Json(body): Json<PolicyBody>,
) -> Result<Json<HostSessionSummary>, ApiErr> {
    let remote = Arc::clone(&state.remote);
    let result = tokio::task::spawn_blocking(move || {
        if body.policy == ArbitrationPolicy::HostPriority && !remote.can_give_host_priority() {
            return None;
        }
        Some(remote.set_policy(body.policy))
    })
    .await;
    match result {
        Ok(Some(summary)) => Ok(Json(summary)),
        _ => Err(err(
            StatusCode::CONFLICT,
            "This computer does not report when it is being used, so host priority cannot work",
        )),
    }
}

#[derive(Debug, Deserialize)]
pub struct RoleBody {
    pub role: InputRole,
    #[serde(default)]
    pub grant_lock: Option<bool>,
}

pub async fn set_remote_session_role(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(session_id): Path<String>,
    Json(body): Json<RoleBody>,
) -> Result<Json<HostSessionSummary>, ApiErr> {
    let requested_by = (!ctx.local_admin).then_some(ctx.device_id.as_str());
    state
        .remote
        .change_viewer_role(&session_id, body.role, body.grant_lock, requested_by)
        .map(Json)
        .map_err(|(st, msg)| err(st, msg))
}

pub async fn kick_remote_session(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    if state.remote.kick_viewer(&session_id) {
        Ok(Json(json!({ "kicked": session_id })))
    } else {
        Err(err(StatusCode::NOT_FOUND, "Viewer session not found"))
    }
}

#[derive(Debug, Deserialize)]
pub struct WebRtcOfferReq {
    pub viewer_id: Option<String>,
    pub sdp: String,
}

#[derive(Debug, Serialize)]
pub struct WebRtcAnswerResp {
    pub sdp: String,
}

pub async fn webrtc_offer(
    State(state): State<AppState>,
    auth_ctx: Option<Extension<AuthContext>>,
    Json(req): Json<WebRtcOfferReq>,
) -> Result<Json<WebRtcAnswerResp>, ApiErr> {
    if !state.store.permissions().allow_remote {
        return Err(err(
            StatusCode::FORBIDDEN,
            "Remote desktop disabled by host",
        ));
    }
    let answer_sdp = handle_webrtc_offer_with_auth(
        Arc::clone(&state.remote),
        Arc::clone(&state.store),
        req.sdp,
        auth_ctx.map(|e| e.0),
        req.viewer_id,
    )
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
    handle_webrtc_offer_with_auth(hub, store, offer_sdp, None, None).await
}

pub async fn handle_webrtc_offer_with_auth(
    hub: Arc<RemoteHub>,
    store: Arc<HostStore>,
    offer_sdp: String,
    auth_ctx: Option<AuthContext>,
    viewer_id: Option<String>,
) -> anyhow::Result<String> {
    anyhow::ensure!(
        store.permissions().allow_remote,
        "Remote desktop disabled by host"
    );
    // Reject nonsense before a session and an encoder exist for it.
    let offer = RTCSessionDescription::offer(offer_sdp)?;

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

    let rtp_sender = pc
        .add_track(Arc::clone(&video_track) as Arc<dyn TrackLocal + Send + Sync>)
        .await?;

    let session_id = Uuid::new_v4().to_string();
    let initial_displays = hub.displays();
    let initial_display = select_display(&initial_displays, None)
        .map(|d| d.id.clone())
        .unwrap_or_else(|| "default".into());
    let auth_device_id = auth_ctx.as_ref().map(|c| c.device_id.clone());
    let device_id = auth_device_id
        .clone()
        .or_else(|| viewer_id.filter(|s| !s.is_empty()))
        .unwrap_or_else(|| format!("webrtc-{}", &session_id[..8]));
    let device_name = auth_ctx
        .as_ref()
        .map(|c| c.device_name.clone())
        .unwrap_or_else(|| "WebRTC Viewer".into());

    let stopped = Arc::new(AtomicBool::new(false));
    let abort_notify = Arc::new(Notify::new());
    let reconfig_notify = Arc::new(Notify::new());
    let (dc_out_tx, dc_out_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let dc_out_rx_slot = Arc::new(Mutex::new(Some(dc_out_rx)));

    hub.register_session(RegisterSessionParams {
        session_id: session_id.clone(),
        device_id,
        auth_device_id,
        device_name,
        os: OsKind::Web,
        transport: "webrtc".into(),
        display_id: initial_display.clone(),
        ctrl_tx: Some(dc_out_tx.clone()),
        abort_notify: Arc::clone(&abort_notify),
        stopped: Arc::clone(&stopped),
        negotiated: true,
    });

    let selected_display = Arc::new(Mutex::new(initial_display));
    let quality = Arc::new(Mutex::new(StreamQualitySettings::default()));
    let pending_ping: Arc<Mutex<Option<(u64, Instant)>>> = Arc::new(Mutex::new(None));
    let active_sub: Arc<Mutex<Option<Arc<EncoderWorkerInner>>>> = Arc::new(Mutex::new(None));

    // Handle viewer control DataChannel
    {
        let hub_dc = Arc::clone(&hub);
        let sess_dc = session_id.clone();
        let disp_dc = Arc::clone(&selected_display);
        let qual_dc = Arc::clone(&quality);
        let reconf_dc = Arc::clone(&reconfig_notify);
        let ping_dc = Arc::clone(&pending_ping);
        let tx_dc = dc_out_tx.clone();
        let stop_dc = Arc::clone(&stopped);
        let abort_dc = Arc::clone(&abort_notify);
        let worker_dc = Arc::clone(&active_sub);
        let rx_slot_dc = Arc::clone(&dc_out_rx_slot);

        pc.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
            let hub = Arc::clone(&hub_dc);
            let sess_id = sess_dc.clone();
            let disp = Arc::clone(&disp_dc);
            let qual = Arc::clone(&qual_dc);
            let reconf = Arc::clone(&reconf_dc);
            let pending_p = Arc::clone(&ping_dc);
            let out_tx = tx_dc.clone();
            let stop_flag = Arc::clone(&stop_dc);
            let abort_n = Arc::clone(&abort_dc);
            let worker_slot = Arc::clone(&worker_dc);
            let rx_slot = Arc::clone(&rx_slot_dc);

            Box::pin(async move {
                let dc_open = Arc::clone(&dc);
                let hub_open = Arc::clone(&hub);
                let sess_open = sess_id.clone();
                let out_tx_open = out_tx.clone();
                let stop_open = Arc::clone(&stop_flag);
                let abort_open = Arc::clone(&abort_n);
                let rx_slot_open = Arc::clone(&rx_slot);

                dc.on_open(Box::new(move || {
                    hub_open.set_session_ctrl_tx(&sess_open, out_tx_open.clone());
                    if let Some(st) = hub_open.build_session_state(&sess_open) {
                        let _ = out_tx_open.send(st);
                    }
                    let _ = out_tx_open.send(hub_open.coord.capture_state_message());
                    let summary = hub_open.sessions_summary();
                    let _ = out_tx_open.send(ControlMessage::ViewersUpdated { summary });

                    if let Some(mut dc_out_rx) = rx_slot_open.lock().ok().and_then(|mut g| g.take())
                    {
                        tokio::spawn(async move {
                            while !stop_open.load(Ordering::Relaxed) {
                                tokio::select! {
                                    _ = abort_open.notified() => break,
                                    maybe = dc_out_rx.recv() => {
                                        let Some(msg) = maybe else { break };
                                        if let Ok(txt) = serde_json::to_string(&msg) {
                                            if dc_open.send_text(txt).await.is_err() {
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        });
                    }
                    Box::pin(async {})
                }));

                dc.on_message(Box::new(move |msg: DataChannelMessage| {
                    let hub = Arc::clone(&hub);
                    let sess_id = sess_id.clone();
                    let disp = Arc::clone(&disp);
                    let qual = Arc::clone(&qual);
                    let reconf = Arc::clone(&reconf);
                    let pending_p = Arc::clone(&pending_p);
                    let out_tx = out_tx.clone();
                    let worker_slot = Arc::clone(&worker_slot);

                    Box::pin(async move {
                        if !msg.is_string {
                            return;
                        }
                        let Ok(txt) = std::str::from_utf8(&msg.data) else {
                            return;
                        };
                        let Ok(ctrl) = serde_json::from_str::<ControlMessage>(txt) else {
                            return;
                        };
                        let mut ctx = ControlCtx {
                            hub: &hub,
                            session_id: &sess_id,
                            selected_display: &disp,
                            quality: &qual,
                            pending_ping: &pending_p,
                            reply_tx: &out_tx,
                            is_webrtc: true,
                        };
                        let outcome = handle_control_message(&mut ctx, ctrl);
                        for reply in outcome.replies {
                            let _ = out_tx.send(reply);
                        }
                        if outcome.request_keyframe {
                            if let Ok(g) = worker_slot.lock() {
                                if let Some(w) = g.as_ref() {
                                    w.request_keyframe(&hub.coord);
                                }
                            }
                        }
                        if outcome.resubscribe {
                            reconf.notify_one();
                        }
                    })
                }));
            })
        }));
    }

    // Monitor ICE state for disconnect cleanup
    {
        let pc_state = Arc::clone(&pc);
        let stop_flag = Arc::clone(&stopped);
        let abort_flag = Arc::clone(&abort_notify);
        let hub_ice = Arc::clone(&hub);
        let sess_ice = session_id.clone();
        pc.on_ice_connection_state_change(Box::new(move |state: RTCIceConnectionState| {
            if matches!(
                state,
                RTCIceConnectionState::Failed
                    | RTCIceConnectionState::Closed
                    | RTCIceConnectionState::Disconnected
            ) {
                stop_flag.store(true, Ordering::SeqCst);
                abort_flag.notify_waiters();
                hub_ice.unregister_session(&sess_ice);
                let pc_close = Arc::clone(&pc_state);
                tokio::spawn(async move {
                    let _ = pc_close.close().await;
                });
            }
            Box::pin(async {})
        }));
    }

    // Spawn RTCP PLI / FIR feedback reader loop on RTCRtpSender
    {
        let stop_rtcp = Arc::clone(&stopped);
        let abort_rtcp = Arc::clone(&abort_notify);
        let worker_rtcp = Arc::clone(&active_sub);
        let coord_rtcp = Arc::clone(&hub.coord);
        tokio::spawn(async move {
            while !stop_rtcp.load(Ordering::Relaxed) {
                tokio::select! {
                    _ = abort_rtcp.notified() => break,
                    res = rtp_sender.read_rtcp() => {
                        match res {
                            Ok((pkts, _)) => {
                                let needs_kf = pkts.iter().any(|p| {
                                    let any = p.as_any();
                                    any.is::<PictureLossIndication>() || any.is::<FullIntraRequest>()
                                });
                                if needs_kf {
                                    if let Ok(g) = worker_rtcp.lock() {
                                        if let Some(w) = g.as_ref() {
                                            w.request_keyframe(&coord_rtcp);
                                        }
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        });
    }

    // Start shared H.264 fan-out & sample writer loop
    {
        let hub_vid = Arc::clone(&hub);
        let sess_vid = session_id.clone();
        let disp_vid = Arc::clone(&selected_display);
        let qual_vid = Arc::clone(&quality);
        let stop_vid = Arc::clone(&stopped);
        let abort_vid = Arc::clone(&abort_notify);
        let reconf_vid = Arc::clone(&reconfig_notify);
        let out_vid = dc_out_tx.clone();
        let track = Arc::clone(&video_track);
        let worker_slot = Arc::clone(&active_sub);
        let pc_vid = Arc::clone(&pc);
        let ping_vid = Arc::clone(&pending_ping);

        tokio::spawn(async move {
            let mut hub_events = hub_vid.coord.hub_events_tx.subscribe();
            hub_vid.coord.allow_capture_retry();
            let mut sub = {
                let d = disp_vid.lock().expect("disp lock").clone();
                let b = qual_vid
                    .lock()
                    .expect("qual lock")
                    .bucket_for(CodecKind::H264);
                hub_vid.coord.subscribe(d, CodecKind::H264, b)
            };
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some(Arc::clone(&sub.worker));
            }

            let mut resync_keyframe = true;
            let mut stats_interval = tokio::time::interval(Duration::from_secs(1));
            stats_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut ping_interval = tokio::time::interval_at(
                tokio::time::Instant::now() + Duration::from_millis(1500),
                Duration::from_secs(2),
            );
            ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            let mut last_stats = Instant::now();
            // Whether the viewer knows that nothing is sent any more.
            let mut told_quiet = true;
            let mut frames = 0u64;
            let mut bytes_sent = 0u64;
            let mut dropped_frames = 0u64;
            let mut last_w = 0u32;
            let mut last_h = 0u32;
            let mut last_encode_ms = 0.0f32;
            let mut last_backend = String::from("openh264");
            let mut ping_seq = 1u64;
            let mut last_sample_at: Option<Instant> = None;

            while !stop_vid.load(Ordering::Relaxed) {
                tokio::select! {
                    _ = abort_vid.notified() => break,
                    _ = reconf_vid.notified() => {
                        let d = disp_vid.lock().expect("disp lock").clone();
                        let b = qual_vid.lock().expect("qual lock").bucket_for(CodecKind::H264);
                        sub = hub_vid.coord.subscribe(d, CodecKind::H264, b);
                        if let Ok(mut g) = worker_slot.lock() {
                            *g = Some(Arc::clone(&sub.worker));
                        }
                        resync_keyframe = true;
                    }
                    ev_res = hub_events.recv() => {
                        if let Ok(HostHubEvent::CaptureState { state, detail }) = ev_res {
                            let _ = out_vid.send(ControlMessage::CaptureState { state, detail });
                        } else if let Ok(HostHubEvent::DisplaysMigrated { displays, fallback }) = ev_res {
                            let need_migrate = {
                                let mut d = disp_vid.lock().expect("disp lock");
                                if select_display(&displays, Some(&d)).is_none() {
                                    *d = fallback.id.clone();
                                    true
                                } else {
                                    false
                                }
                            };
                            let _ = out_vid.send(ControlMessage::DisplaysUpdated { displays });
                            if need_migrate {
                                let b = qual_vid.lock().expect("qual lock").bucket_for(CodecKind::H264);
                                sub = hub_vid.coord.subscribe(fallback.id.clone(), CodecKind::H264, b);
                                if let Ok(mut g) = worker_slot.lock() {
                                    *g = Some(Arc::clone(&sub.worker));
                                }
                                resync_keyframe = true;
                                let _ = out_vid.send(ControlMessage::DisplaySelected {
                                    id: fallback.id,
                                    width: fallback.width,
                                    height: fallback.height,
                                });
                            }
                        }
                    }
                    pkt_res = sub.rx.recv() => {
                        match pkt_res {
                            Ok(pkt) => {
                                if resync_keyframe {
                                    if !pkt.is_keyframe {
                                        continue;
                                    }
                                    resync_keyframe = false;
                                }
                                if let EncodedPayload::H264 { annex_b, .. } = &pkt.payload {
                                    let fps = qual_vid.lock().map(|q| q.fps.max(1)).unwrap_or(60);
                                    let now = Instant::now();
                                    let duration = last_sample_at
                                        .map(|t| {
                                            now.duration_since(t).clamp(
                                                Duration::from_millis(1),
                                                Duration::from_millis(500),
                                            )
                                        })
                                        .unwrap_or_else(|| {
                                            Duration::from_millis((1000 / fps) as u64)
                                        });
                                    last_sample_at = Some(now);
                                    let sample = Sample {
                                        data: annex_b.clone(),
                                        duration,
                                        ..Default::default()
                                    };
                                    if track.write_sample(&sample).await.is_err() {
                                        break;
                                    }
                                    bytes_sent += annex_b.len() as u64;
                                    frames += 1;
                                    last_w = pkt.width;
                                    last_h = pkt.height;
                                    last_encode_ms = pkt.encode_ms;
                                    last_backend = pkt.backend.clone();
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                dropped_frames = dropped_frames.saturating_add(skipped);
                                resync_keyframe = true;
                                sub.request_keyframe();
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    _ = stats_interval.tick() => {
                        if resync_keyframe {
                            sub.request_keyframe();
                        }
                        let secs = last_stats.elapsed().as_secs_f32().max(0.1);
                        let fps = frames as f32 / secs;
                        let bitrate_kbps = ((bytes_sent * 8) as f32 / (secs * 1000.0)) as u32;
                        hub_vid.update_session_telemetry(&sess_vid, fps, bitrate_kbps, dropped_frames);
                        let quiet = bytes_sent == 0;
                        if !quiet || !told_quiet {
                            told_quiet = quiet;
                            let _ = out_vid.send(ControlMessage::Stats(StreamStats {
                                transport: "webrtc".into(),
                                fps,
                                bitrate_kbps,
                                width: last_w,
                                height: last_h,
                                rtt_ms: hub_vid.get_session_rtt(&sess_vid),
                                dropped_frames,
                                codec: Some("h264".into()),
                                encoder_backend: Some(last_backend.clone()),
                                encode_ms: Some(last_encode_ms),
                            }));
                        }
                        last_stats = Instant::now();
                        frames = 0;
                        bytes_sent = 0;
                    }
                    _ = ping_interval.tick() => {
                        ping_seq = ping_seq.wrapping_add(1);
                        if let Ok(mut g) = ping_vid.lock() {
                            *g = Some((ping_seq, Instant::now()));
                        }
                        let _ = out_vid.send(ControlMessage::Ping { ts: ping_seq });
                    }
                }
            }

            drop(sub);
            if let Ok(mut g) = worker_slot.lock() {
                *g = None;
            }
            hub_vid.unregister_session(&sess_vid);
            let _ = pc_vid.close().await;
        });
    }

    let negotiated = async {
        pc.set_remote_description(offer).await?;
        let mut gather_rx = pc.gathering_complete_promise().await;
        let answer = pc.create_answer(None).await?;
        pc.set_local_description(answer).await?;
        let _ = tokio::time::timeout(Duration::from_millis(1500), gather_rx.recv()).await;
        pc.local_description()
            .await
            .map(|local| local.sdp)
            .ok_or_else(|| anyhow::anyhow!("missing local SDP answer"))
    }
    .await;
    if negotiated.is_err() {
        // No connection will ever arrive to end this session.
        stopped.store(true, Ordering::SeqCst);
        abort_notify.notify_waiters();
        abort_notify.notify_one();
        hub.unregister_session(&session_id);
        let _ = pc.close().await;
    }
    negotiated
}

#[derive(Debug, Deserialize)]
pub struct ControlWsQuery {
    #[serde(default)]
    pub session_id: Option<String>,
}

/// Dedicated ultra-low-latency control WebSocket (`/ws/control`), physically decoupled from
/// bulk video streams on `/ws/remote`. Accepts compact `0x05` binary input frames (returning
/// `0x06` binary ACKs with `host_exec_us`) as well as JSON `ControlMessage` text frames.
pub async fn ws_control_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<ControlWsQuery>,
    State(state): State<AppState>,
    auth_ctx: Option<Extension<AuthContext>>,
) -> Response {
    if !state.store.permissions().allow_remote {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Remote control is disabled by host permissions" })),
        )
            .into_response();
    }
    let ctx = auth_ctx.map(|e| e.0);
    ws.on_upgrade(move |socket| handle_ws_control(socket, state, ctx, query.session_id))
        .into_response()
}

async fn handle_ws_control(
    socket: WebSocket,
    state: AppState,
    auth_ctx: Option<AuthContext>,
    requested_session_id: Option<String>,
) {
    if !state.store.permissions().allow_remote {
        return;
    }

    let hub = Arc::clone(&state.remote);
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (ack_tx, mut ack_rx) = mpsc::channel::<BinaryInputAck>(256);
    let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let (ws_raw_tx, mut ws_raw_rx) = mpsc::unbounded_channel::<Message>();

    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                maybe_raw = ws_raw_rx.recv() => {
                    match maybe_raw {
                        Some(msg) => {
                            if ws_tx.send(msg).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                maybe_ack = ack_rx.recv() => {
                    match maybe_ack {
                        Some(ack) => {
                            let bytes = encode_binary_input_ack(&ack);
                            if ws_tx.send(Message::Binary(bytes.to_vec())).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                maybe_ctrl = ctrl_rx.recv() => {
                    match maybe_ctrl {
                        Some(msg) => {
                            if let Ok(txt) = serde_json::to_string(&msg) {
                                if ws_tx.send(Message::Text(txt)).await.is_err() {
                                    break;
                                }
                            }
                        }
                        None => break,
                    }
                }
            }
        }
        // Whatever is still queued may say why the session ends.
        while let Ok(msg) = ctrl_rx.try_recv() {
            let Ok(txt) = serde_json::to_string(&msg) else {
                continue;
            };
            if ws_tx.send(Message::Text(txt)).await.is_err() {
                break;
            }
        }
        let _ = ws_tx
            .send(Message::Close(Some(CloseFrame {
                code: close_code::AWAY,
                reason: Cow::Borrowed("session closed"),
            })))
            .await;
        let _ = ws_tx.close().await;
    });

    // Bind to an existing video session_id if present; otherwise register a lightweight
    // control-only session that cleans up held inputs on disconnect.
    let auth_device_id = auth_ctx.as_ref().map(|c| c.device_id.clone());
    let control_device_id = auth_device_id.clone();
    let abort_notify = Arc::new(Notify::new());
    let (session_id, owns_session) = match requested_session_id {
        Some(sid) if hub.session_belongs_to(&sid, auth_device_id.as_deref()) => (sid, false),
        _ => {
            let sid = Uuid::new_v4().to_string();
            let device_id = auth_device_id
                .clone()
                .unwrap_or_else(|| format!("ctrl-{}", &sid[..8]));
            let device_name = auth_ctx
                .as_ref()
                .map(|c| c.device_name.clone())
                .unwrap_or_else(|| "Control Viewer".into());
            let initial_display = select_display(&hub.displays(), None)
                .map(|d| d.id.clone())
                .unwrap_or_else(|| "default".into());
            hub.register_session(RegisterSessionParams {
                session_id: sid.clone(),
                device_id,
                auth_device_id,
                device_name,
                os: OsKind::Web,
                transport: "ws-control".into(),
                display_id: initial_display,
                ctrl_tx: Some(ctrl_tx.clone()),
                abort_notify: Arc::clone(&abort_notify),
                stopped: Arc::new(AtomicBool::new(false)),
                negotiated: true,
            });
            (sid, true)
        }
    };

    let mut ws_ping_interval = tokio::time::interval_at(
        tokio::time::Instant::now() + CONTROL_PING_EVERY,
        CONTROL_PING_EVERY,
    );
    ws_ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_heard = Instant::now();

    loop {
        if hub.shutting_down.load(Ordering::Relaxed) {
            break;
        }
        let msg = tokio::select! {
            biased;
            _ = hub.shutdown_notify.notified() => break,
            _ = abort_notify.notified() => break,
            _ = ws_ping_interval.tick() => {
                if last_heard.elapsed() > CONTROL_SILENCE_LIMIT {
                    tracing::info!(session_id = %session_id, "viewer stopped answering; releasing its input");
                    break;
                }
                let _ = ws_raw_tx.send(Message::Ping(Vec::new()));
                continue;
            }
            maybe_msg = ws_rx.next() => {
                match maybe_msg {
                    Some(Ok(m)) => m,
                    Some(Err(e)) => {
                        tracing::warn!(session_id = %session_id, error = %e, "ws/control stream read error");
                        break;
                    }
                    None => break,
                }
            }
        };
        last_heard = Instant::now();
        // The video session this link belongs to was closed (kicked, revoked, remote off).
        if !owns_session && !hub.session_belongs_to(&session_id, control_device_id.as_deref()) {
            break;
        }
        match msg {
            Message::Binary(bin) if bin.first() == Some(&INPUT_WIRE_MAGIC) => {
                let Some(frame) = decode_binary_input(&bin) else {
                    continue;
                };
                let Some(epoch) =
                    hub.authorize_and_record_binary_input(&session_id, &frame.payload)
                else {
                    let _ = ack_tx.try_send(BinaryInputAck {
                        status: INPUT_ACK_DENIED,
                        seq: frame.seq,
                        client_ts_ms: frame.client_ts_ms,
                        host_exec_us: 0,
                    });
                    continue;
                };

                match frame.payload {
                    BinaryInputPayload::MouseMoveAbs { x, y, display_id } => {
                        hub.coord.input_executor.submit_move(
                            epoch,
                            frame.seq,
                            frame.client_ts_ms,
                            x,
                            y,
                            display_id,
                            Some(ack_tx.clone()),
                        );
                    }
                    BinaryInputPayload::MouseButtonWithPos {
                        button,
                        down,
                        pos,
                        display_id,
                    } => {
                        let ok = hub.coord.input_executor.submit_reliable(
                            epoch,
                            frame.seq,
                            frame.client_ts_ms,
                            ExecutorPayload::MouseButtonWithPos {
                                button,
                                down,
                                pos,
                                display_id,
                            },
                            Some(ack_tx.clone()),
                        );
                        if !ok {
                            let _ = ack_tx.try_send(BinaryInputAck {
                                status: INPUT_ACK_FAILED,
                                seq: frame.seq,
                                client_ts_ms: frame.client_ts_ms,
                                host_exec_us: 0,
                            });
                        }
                    }
                    BinaryInputPayload::MouseMoveRel { dx, dy } => {
                        let _ = hub.coord.input_executor.submit_reliable(
                            epoch,
                            frame.seq,
                            frame.client_ts_ms,
                            ExecutorPayload::MouseMoveRel { dx, dy },
                            Some(ack_tx.clone()),
                        );
                    }
                    BinaryInputPayload::MouseScroll { dx, dy } => {
                        let _ = hub.coord.input_executor.submit_reliable(
                            epoch,
                            frame.seq,
                            frame.client_ts_ms,
                            ExecutorPayload::MouseScroll { dx, dy },
                            Some(ack_tx.clone()),
                        );
                    }
                    BinaryInputPayload::Key {
                        code,
                        down,
                        modifiers,
                    } => {
                        let _ = hub.coord.input_executor.submit_reliable(
                            epoch,
                            frame.seq,
                            frame.client_ts_ms,
                            ExecutorPayload::Key {
                                key: code.clone(),
                                code,
                                down,
                                modifiers,
                            },
                            Some(ack_tx.clone()),
                        );
                    }
                    BinaryInputPayload::ImeToggle => {
                        let _ = hub.coord.input_executor.submit_reliable(
                            epoch,
                            frame.seq,
                            frame.client_ts_ms,
                            ExecutorPayload::ImeToggle,
                            Some(ack_tx.clone()),
                        );
                    }
                    BinaryInputPayload::Text { text } => {
                        let _ = hub.coord.input_executor.submit_reliable(
                            epoch,
                            frame.seq,
                            frame.client_ts_ms,
                            ExecutorPayload::Text { text },
                            Some(ack_tx.clone()),
                        );
                    }
                    BinaryInputPayload::ClipboardSet { text } => {
                        if !hub.submit_clipboard_set(
                            epoch,
                            text,
                            frame.seq,
                            frame.client_ts_ms,
                            Some(ack_tx.clone()),
                        ) {
                            let _ = ack_tx.try_send(BinaryInputAck {
                                status: INPUT_ACK_DENIED,
                                seq: frame.seq,
                                client_ts_ms: frame.client_ts_ms,
                                host_exec_us: 0,
                            });
                        }
                    }
                    BinaryInputPayload::ClipboardReadback => {
                        if !hub.submit_clipboard_readback(
                            epoch,
                            ctrl_tx.clone(),
                            frame.seq,
                            frame.client_ts_ms,
                            Some(ack_tx.clone()),
                        ) {
                            let _ = ack_tx.try_send(BinaryInputAck {
                                status: INPUT_ACK_DENIED,
                                seq: frame.seq,
                                client_ts_ms: frame.client_ts_ms,
                                host_exec_us: 0,
                            });
                        }
                    }
                }
                hub.coord.notify_input_activity();
            }
            Message::Text(txt) => {
                let Ok(ctrl) = serde_json::from_str::<ControlMessage>(&txt) else {
                    continue;
                };
                match ctrl {
                    ControlMessage::Ping { ts } => {
                        let _ = ctrl_tx.send(ControlMessage::Pong { ts });
                    }
                    ControlMessage::Input(ev) => {
                        hub.inject_input_async(&session_id, &ev);
                    }
                    ControlMessage::ToggleIme => {
                        hub.inject_input_async(&session_id, &InputEvent::ImeToggle);
                    }
                    ControlMessage::ClipboardSet { text } => {
                        hub.queue_clipboard_set(&session_id, text);
                    }
                    ControlMessage::ClipboardGet => {
                        hub.queue_clipboard_readback(&session_id, ctrl_tx.clone());
                    }
                    ControlMessage::RequestInputControl => {
                        hub.request_input_lock(&session_id);
                    }
                    ControlMessage::ReleaseInputControl => {
                        hub.release_input_lock(&session_id);
                    }
                    _ => {}
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    if owns_session {
        hub.unregister_session(&session_id);
    } else {
        // Release any held keys/buttons for this session when its dedicated control link drops.
        let release = {
            let mut sessions = hub.sessions.lock().expect("sessions lock");
            sessions
                .get_mut(&session_id)
                .map(drain_session_held_inputs)
                .unwrap_or_default()
        };
        hub.inject_release_events(&release);
    }
    drop(ws_raw_tx);
    drop(ack_tx);
    drop(ctrl_tx);
    let _ = tokio::time::timeout(Duration::from_millis(150), writer).await;
    let _ = tokio::time::timeout(Duration::from_millis(100), async {
        while let Some(Ok(msg)) = ws_rx.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    })
    .await;
}

pub async fn ws_remote_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    auth_ctx: Option<Extension<AuthContext>>,
) -> Response {
    if !state.store.permissions().allow_remote {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Remote control is disabled by host permissions" })),
        )
            .into_response();
    }
    let ctx = auth_ctx.map(|e| e.0);
    ws.on_upgrade(move |socket| handle_ws_remote(socket, state, ctx))
        .into_response()
}

/// An encoded packet waiting for room in the viewer's WebSocket writer.
struct QueuedVideo {
    payload: Vec<u8>,
    width: u32,
    height: u32,
    encode_ms: f32,
    backend: String,
    only_refines: bool,
}

/// Payload of the WebSocket ping behind a packet that only refines. The viewer's answer, which every
/// browser gives by itself, tells that the packet has arrived.
const ARRIVED: &[u8] = b"arrived";

/// The picture for one viewer: where it comes from, and what has to come next.
struct VideoFeed {
    codec: CodecKind,
    tile_moves: bool,
    enabled: bool,
    sub: Option<EncoderSubscription>,
    /// Nothing is of use until a keyframe comes.
    resync: bool,
    last_tile_seq: Option<u32>,
    last_keyframe_request: Instant,
}

impl VideoFeed {
    const KEYFRAME_COOLDOWN: Duration = Duration::from_millis(150);

    /// Starts over with what the viewer chose and what the link takes right now.
    fn restart(
        &mut self,
        hub: &RemoteHub,
        display: &Mutex<String>,
        quality: &Mutex<StreamQualitySettings>,
        link: &VideoBudgetGovernor,
    ) {
        if !self.enabled {
            self.sub = None;
            return;
        }
        let display = display.lock().expect("disp lock").clone();
        let quality = quality.lock().expect("qual lock").clone();
        let mut bucket = quality.bucket_for(self.codec);
        let auto = quality.preset == QualityPreset::Auto;
        if auto {
            bucket = link.effective_bucket(bucket);
        }
        // The first packet is a keyframe.
        let coord = &hub.coord;
        let sub = coord.subscribe_with(display, self.codec, bucket, self.tile_moves);
        if auto {
            sub.set_pacing_fps(link.target_fps());
        }
        self.sub = Some(sub);
        self.resync = true;
        self.last_tile_seq = None;
        self.last_keyframe_request = Instant::now();
    }

    fn request_keyframe(&mut self) {
        if self.last_keyframe_request.elapsed() < Self::KEYFRAME_COOLDOWN {
            return;
        }
        if let Some(sub) = &self.sub {
            sub.request_keyframe();
        }
        self.last_keyframe_request = Instant::now();
    }

    fn set_pacing_fps(&self, fps: u32) {
        if let Some(sub) = &self.sub {
            sub.set_pacing_fps(fps);
        }
    }
}

async fn recv_optional_pkt(
    sub: &mut Option<EncoderSubscription>,
) -> Option<Result<Arc<EncodedPacket>, broadcast::error::RecvError>> {
    match sub {
        Some(s) => Some(s.rx.recv().await),
        None => std::future::pending().await,
    }
}

async fn recv_optional_audio(
    rx: &mut Option<broadcast::Receiver<Vec<u8>>>,
) -> Option<Result<Vec<u8>, broadcast::error::RecvError>> {
    match rx {
        Some(r) => Some(r.recv().await),
        None => std::future::pending().await,
    }
}

async fn handle_ws_remote(socket: WebSocket, state: AppState, auth_ctx: Option<AuthContext>) {
    if !state.store.permissions().allow_remote {
        return;
    }

    let (mut ws_tx, mut ws_rx) = socket.split();
    let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let (ws_raw_tx, mut ws_raw_rx) = mpsc::unbounded_channel::<Message>();
    let (audio_pkt_tx, mut audio_pkt_rx) = mpsc::channel::<Message>(8);
    let (video_tx, mut video_rx) = mpsc::channel::<Message>(WS_VIDEO_QUEUE_CAP);

    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                maybe_raw = ws_raw_rx.recv() => {
                    match maybe_raw {
                        Some(msg) => {
                            if ws_tx.send(msg).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                maybe_ctrl = ctrl_rx.recv() => {
                    match maybe_ctrl {
                        Some(msg) => {
                            if let Ok(txt) = serde_json::to_string(&msg) {
                                if ws_tx.send(Message::Text(txt)).await.is_err() {
                                    break;
                                }
                            }
                        }
                        None => break,
                    }
                }
                maybe_aud = audio_pkt_rx.recv() => {
                    match maybe_aud {
                        Some(msg) => {
                            if ws_tx.send(msg).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                maybe_vid = video_rx.recv() => {
                    match maybe_vid {
                        Some(msg) => {
                            if ws_tx.send(msg).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
            }
        }
        // Whatever is still queued may say why the session ends.
        while let Ok(msg) = ctrl_rx.try_recv() {
            let Ok(txt) = serde_json::to_string(&msg) else {
                continue;
            };
            if ws_tx.send(Message::Text(txt)).await.is_err() {
                break;
            }
        }
        let _ = ws_tx
            .send(Message::Close(Some(CloseFrame {
                code: close_code::AWAY,
                reason: Cow::Borrowed("session closed"),
            })))
            .await;
        let _ = ws_tx.close().await;
    });

    let hub = Arc::clone(&state.remote);
    let session_id = Uuid::new_v4().to_string();
    let initial_displays = hub.displays();
    let initial_display = select_display(&initial_displays, None)
        .map(|d| d.id.clone())
        .unwrap_or_else(|| "default".into());
    let auth_device_id = auth_ctx.as_ref().map(|c| c.device_id.clone());
    let device_id = auth_device_id
        .clone()
        .unwrap_or_else(|| format!("ws-{}", &session_id[..8]));
    let device_name = auth_ctx
        .as_ref()
        .map(|c| c.device_name.clone())
        .unwrap_or_else(|| "WebSocket Viewer".into());

    let stopped = Arc::new(AtomicBool::new(false));
    let abort_notify = Arc::new(Notify::new());

    // Legacy WS clients stay on 0x01 JPEG until Hello / SwitchTransport is received.
    hub.register_session(RegisterSessionParams {
        session_id: session_id.clone(),
        device_id,
        auth_device_id,
        device_name,
        os: OsKind::Web,
        transport: "ws-mjpeg".into(),
        display_id: initial_display.clone(),
        ctrl_tx: Some(ctrl_tx.clone()),
        abort_notify: Arc::clone(&abort_notify),
        stopped: Arc::clone(&stopped),
        negotiated: false,
    });

    let selected_display = Arc::new(Mutex::new(initial_display.clone()));
    let quality = Arc::new(Mutex::new(StreamQualitySettings::default()));
    let pending_ping: Arc<Mutex<Option<(u64, Instant)>>> = Arc::new(Mutex::new(None));

    let mut feed = VideoFeed {
        codec: CodecKind::Jpeg,
        tile_moves: false,
        enabled: true,
        sub: None,
        resync: false,
        last_tile_seq: None,
        last_keyframe_request: Instant::now() - Duration::from_secs(5),
    };
    // Only for viewers that can play both, if the PC has no hardware encoder.
    let mut choice: Option<CodecChoice> = None;
    let mut audio_enabled = false;
    let mut audio_only_conn = false;
    let mut negotiated = false;
    let mut supports_h264 = false;
    let mut supports_tile = false;
    let mut first_frame_sent = false;
    // A ping has to follow what is queued now.
    let mut ask_arrived = false;
    let mut backlog: VideoBacklog<QueuedVideo> = VideoBacklog::default();
    // Since when more than one packet has been waiting. One is a normal hand-over.
    let mut behind_since: Option<Instant> = None;

    let mut legacy_armed = true;
    let legacy_fallback = tokio::time::sleep(Duration::from_millis(200));
    tokio::pin!(legacy_fallback);

    let audio_info = hub.subscribe_audio();
    let (audio_rate, audio_ch, mut audio_rx) = match audio_info {
        Some((r, c, rx)) => (r, c, Some(rx)),
        None => (48_000, 2, None),
    };
    let mut hub_events = hub.coord.hub_events_tx.subscribe();

    let mut stats_interval = tokio::time::interval(Duration::from_secs(1));
    stats_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ping_interval = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_millis(1500),
        Duration::from_secs(2),
    );
    ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ws_ping_interval = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(10),
        Duration::from_secs(10),
    );
    ws_ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut last_heard = Instant::now();
    let mut last_stats = Instant::now();
    // Whether the viewer knows that nothing is sent any more.
    let mut told_quiet = true;
    let mut frames = 0u64;
    let mut bytes_sent = 0u64;
    let mut dropped_frames = 0u64;
    let mut last_w = 0u32;
    let mut last_h = 0u32;
    let mut last_encode_ms = 0.0f32;
    let mut last_backend = String::from("jpeg");
    let mut ping_seq = 1u64;
    let mut budget_gov = VideoBudgetGovernor::new(StreamQualitySettings::default().fps);

    loop {
        if stopped.load(Ordering::Relaxed) || hub.shutting_down.load(Ordering::Relaxed) {
            break;
        }

        tokio::select! {
            biased;
            _ = abort_notify.notified() => break,
            _ = hub.shutdown_notify.notified() => break,
            _ = ws_ping_interval.tick() => {
                if last_heard.elapsed() > VIDEO_SILENCE_LIMIT {
                    tracing::info!(session_id = %session_id, "viewer stopped answering; closing its session");
                    break;
                }
                let _ = ws_raw_tx.send(Message::Ping(Vec::new()));
            }
            maybe_msg = ws_rx.next() => {
                last_heard = Instant::now();
                match maybe_msg {
                    Some(Ok(Message::Text(txt))) => {
                        let Ok(ctrl) = serde_json::from_str::<ControlMessage>(&txt) else {
                            continue;
                        };
                        match ctrl {
                            ControlMessage::SetAudio { enabled } => {
                                audio_enabled = enabled;
                            }
                            ControlMessage::Hello {
                                viewer_id,
                                device_name,
                                os,
                                supports_h264: h264_cap,
                                supports_tile: tile_cap,
                                supports_tile_moves,
                                preferred_transport,
                                audio_only,
                            } => {
                                supports_h264 = h264_cap;
                                supports_tile = tile_cap;
                                feed.tile_moves = supports_tile_moves;
                                if audio_only {
                                    audio_only_conn = true;
                                    feed.enabled = false;
                                    feed.sub = None;
                                    hub.detach_session_as_audio_only(&session_id);
                                    continue;
                                }
                                negotiated = true;
                                legacy_armed = false;
                                hub.coord.allow_capture_retry();
                                let has_hw_h264 = tokio::task::spawn_blocking(|| {
                                    probe_working_hw_encoder().is_some()
                                })
                                .await
                                .unwrap_or(false);
                                let mode = preferred_transport.unwrap_or(TransportMode::Auto);
                                let (new_vid, new_codec, transport_name) =
                                    resolve_ws_transport_with_hw(
                                        mode,
                                        supports_h264,
                                        supports_tile,
                                        has_hw_h264,
                                    );
                                choice = may_change_codec(
                                    mode,
                                    supports_h264,
                                    supports_tile,
                                    has_hw_h264,
                                );
                                hub.update_session_hello(
                                    &session_id,
                                    viewer_id,
                                    device_name,
                                    os,
                                    transport_name,
                                );
                                if new_vid != feed.enabled
                                    || new_codec != feed.codec
                                    || (new_vid && feed.sub.is_none())
                                {
                                    feed.enabled = new_vid;
                                    feed.codec = new_codec;
                                    feed.restart(&hub, &selected_display, &quality, &budget_gov);
                                }
                                if let Some(st) = hub.build_session_state(&session_id) {
                                    let _ = ctrl_tx.send(st);
                                }
                                let _ = ctrl_tx.send(hub.coord.capture_state_message());
                                let current_displays = hub.displays();
                                if !current_displays.is_empty() {
                                    let _ = ctrl_tx.send(ControlMessage::DisplaysUpdated {
                                        displays: current_displays,
                                    });
                                }
                                let summary = hub.sessions_summary();
                                let _ = ctrl_tx.send(ControlMessage::ViewersUpdated { summary });
                            }
                            ControlMessage::SwitchTransport { mode, audio_only } => {
                                if audio_only {
                                    audio_only_conn = true;
                                    feed.enabled = false;
                                    feed.sub = None;
                                    hub.detach_session_as_audio_only(&session_id);
                                    continue;
                                }
                                negotiated = true;
                                legacy_armed = false;
                                let has_hw_h264 = tokio::task::spawn_blocking(|| {
                                    probe_working_hw_encoder().is_some()
                                })
                                .await
                                .unwrap_or(false);
                                let (new_vid, new_codec, transport_name) =
                                    resolve_ws_transport_with_hw(
                                        mode,
                                        supports_h264,
                                        supports_tile,
                                        has_hw_h264,
                                    );
                                choice = may_change_codec(
                                    mode,
                                    supports_h264,
                                    supports_tile,
                                    has_hw_h264,
                                );
                                hub.update_session_transport(&session_id, transport_name, true);
                                if new_vid != feed.enabled
                                    || new_codec != feed.codec
                                    || (new_vid && feed.sub.is_none())
                                {
                                    feed.enabled = new_vid;
                                    feed.codec = new_codec;
                                    feed.restart(&hub, &selected_display, &quality, &budget_gov);
                                }
                                if let Some(st) = hub.build_session_state(&session_id) {
                                    let _ = ctrl_tx.send(st);
                                }
                            }
                            other => {
                                let is_pong = matches!(other, ControlMessage::Pong { .. });
                                let mut ctx = ControlCtx {
                                    hub: &hub,
                                    session_id: &session_id,
                                    selected_display: &selected_display,
                                    quality: &quality,
                                    pending_ping: &pending_ping,
                                    reply_tx: &ctrl_tx,
                                    is_webrtc: false,
                                };
                                let outcome = handle_control_message(&mut ctx, other);
                                for reply in outcome.replies {
                                    let _ = ctrl_tx.send(reply);
                                }
                                if is_pong {
                                    if let Some(rtt_ms) = hub.get_session_rtt(&session_id) {
                                        let is_auto = quality
                                            .lock()
                                            .map(|q| q.preset == QualityPreset::Auto)
                                            .unwrap_or(false);
                                        if is_auto {
                                            match budget_gov.on_rtt_sample(rtt_ms, Instant::now()) {
                                                BudgetAction::BucketChanged => feed.restart(
                                                    &hub,
                                                    &selected_display,
                                                    &quality,
                                                    &budget_gov,
                                                ),
                                                BudgetAction::PacingAdjusted => {
                                                    feed.set_pacing_fps(budget_gov.target_fps());
                                                }
                                                BudgetAction::None => {}
                                            }
                                        }
                                    }
                                }
                                if outcome.resubscribe && feed.enabled {
                                    let fps = quality.lock().expect("qual lock").fps;
                                    budget_gov.set_base_fps(fps);
                                    feed.restart(&hub, &selected_display, &quality, &budget_gov);
                                } else if outcome.request_keyframe {
                                    if let Some(sub) = &feed.sub {
                                        sub.request_keyframe();
                                    }
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(e)) => {
                        tracing::warn!(session_id = %session_id, error = %e, "ws/remote stream read error");
                        break;
                    }
                    Some(Ok(Message::Pong(data))) if data == ARRIVED => {
                        if let Some(sub) = &feed.sub {
                            sub.refinement_arrived();
                        }
                    }
                    Some(Ok(Message::Ping(_)))
                    | Some(Ok(Message::Pong(_)))
                    | Some(Ok(Message::Binary(_))) => {}
                }
            }
            _ = &mut legacy_fallback, if legacy_armed => {
                legacy_armed = false;
                if !negotiated && feed.sub.is_none() {
                    feed.restart(&hub, &selected_display, &quality, &budget_gov);
                }
            }
            ev_res = hub_events.recv() => {
                if let Ok(HostHubEvent::CaptureState { state, detail }) = ev_res {
                    if negotiated && !audio_only_conn {
                        let _ = ctrl_tx.send(ControlMessage::CaptureState { state, detail });
                    }
                } else if let Ok(HostHubEvent::DisplaysMigrated { displays, fallback }) = ev_res {
                    if !audio_only_conn {
                        let need_migrate = {
                            let mut d = selected_display.lock().expect("disp lock");
                            if select_display(&displays, Some(&d)).is_none() {
                                *d = fallback.id.clone();
                                true
                            } else {
                                false
                            }
                        };
                        if negotiated {
                            let _ = ctrl_tx.send(ControlMessage::DisplaysUpdated { displays });
                        }
                        if need_migrate && feed.enabled {
                            feed.restart(&hub, &selected_display, &quality, &budget_gov);
                            if negotiated {
                                let _ = ctrl_tx.send(ControlMessage::DisplaySelected {
                                    id: fallback.id,
                                    width: fallback.width,
                                    height: fallback.height,
                                });
                            }
                        }
                    }
                }
            }
            permit = video_tx.reserve(), if ask_arrived || !backlog.is_empty() => {
                let Ok(permit) = permit else { break };
                if !feed.enabled {
                    backlog.discard();
                    ask_arrived = false;
                    continue;
                }
                if backlog.is_empty() {
                    ask_arrived = false;
                    permit.send(Message::Ping(ARRIVED.to_vec()));
                } else if let Some(v) = backlog.pop() {
                    if backlog.len() < 2 {
                        behind_since = None;
                    }
                    first_frame_sent = true;
                    bytes_sent += v.payload.len() as u64;
                    frames += u64::from(!v.only_refines);
                    last_w = v.width;
                    last_h = v.height;
                    last_encode_ms = v.encode_ms;
                    last_backend = v.backend;
                    permit.send(Message::Binary(v.payload));
                }
            }
            maybe_pkt = recv_optional_pkt(&mut feed.sub) => {
                match maybe_pkt {
                    Some(Ok(pkt)) => {
                        let only_refines = pkt.only_refines();
                        if only_refines {
                            ask_arrived = true;
                            // It does no harm to miss it, but it must not hold up anything.
                            if feed.resync || !backlog.is_empty() {
                                continue;
                            }
                        }
                        if feed.resync {
                            if !pkt.is_keyframe {
                                feed.request_keyframe();
                                continue;
                            }
                            feed.resync = false;
                        }

                        let binary_msg = match &pkt.payload {
                            EncodedPayload::H264 { ws_packet, .. } => {
                                Some((ws_packet.to_vec(), None))
                            }
                            EncodedPayload::Tile {
                                packet,
                                seq,
                                base_seq,
                                full_frame_reset,
                                ..
                            } => {
                                if !*full_frame_reset && feed.last_tile_seq != Some(*base_seq) {
                                    feed.resync = true;
                                    dropped_frames = dropped_frames.saturating_add(1);
                                    feed.request_keyframe();
                                    None
                                } else {
                                    Some((packet.to_vec(), Some(*seq)))
                                }
                            }
                            EncodedPayload::Jpeg { ws_packet } => {
                                Some((ws_packet.to_vec(), None))
                            }
                        };

                        let is_auto_preset = quality
                            .lock()
                            .map(|q| q.preset == QualityPreset::Auto)
                            .unwrap_or(false);

                        if let Some((payload, next_tile_seq)) = binary_msg {
                            let len = payload.len();
                            let queued = QueuedVideo {
                                payload,
                                width: pkt.width,
                                height: pkt.height,
                                encode_ms: pkt.encode_ms,
                                backend: pkt.backend.clone(),
                                only_refines,
                            };
                            let pushed = backlog.push(queued, len, pkt.is_keyframe);
                            let skipped = backlog.take_dropped();
                            dropped_frames = dropped_frames.saturating_add(skipped);
                            if pushed == Pushed::Overflow {
                                feed.resync = true;
                            } else if next_tile_seq.is_some() {
                                feed.last_tile_seq = next_tile_seq;
                            }
                            if backlog.len() >= 2 {
                                behind_since.get_or_insert_with(Instant::now);
                            }
                            // Complete pictures never queue up; the newest replaces the others.
                            let congested = skipped > 0
                                || behind_since.is_some_and(|t| t.elapsed() >= CONGESTED_AFTER);
                            let now = Instant::now();
                            let better_as_h264 = choice.as_mut().is_some_and(|c| {
                                let bytes = match &pkt.payload {
                                    EncodedPayload::Tile { packet, .. } => packet.len(),
                                    _ => 0,
                                };
                                (congested && c.on_congestion(now)) || c.on_tiles(bytes, now)
                            });
                            if better_as_h264 {
                                feed.codec = CodecKind::H264;
                                feed.restart(&hub, &selected_display, &quality, &budget_gov);
                                continue;
                            }
                            if congested && is_auto_preset {
                                match budget_gov.on_video_drop(now) {
                                    BudgetAction::BucketChanged => {
                                        feed.restart(&hub, &selected_display, &quality, &budget_gov);
                                    }
                                    BudgetAction::PacingAdjusted => {
                                        feed.set_pacing_fps(budget_gov.target_fps());
                                    }
                                    BudgetAction::None => {}
                                }
                            }
                            if pushed == Pushed::Overflow {
                                feed.request_keyframe();
                            }
                        }
                    }
                    Some(Err(broadcast::error::RecvError::Lagged(skipped))) => {
                        dropped_frames = dropped_frames.saturating_add(skipped);
                        feed.resync = true;
                        feed.request_keyframe();
                    }
                    Some(Err(broadcast::error::RecvError::Closed)) => {
                        feed.sub = None;
                    }
                    None => {}
                }
            }
            maybe_aud = recv_optional_audio(&mut audio_rx) => {
                match maybe_aud {
                    Some(Ok(pcm)) => {
                        if audio_enabled {
                            let mut pkt = Vec::with_capacity(5 + pcm.len());
                            pkt.push(0x02);
                            pkt.extend_from_slice(&audio_rate.to_be_bytes());
                            pkt.push(audio_ch as u8);
                            pkt.extend_from_slice(&pcm);
                            let _ = audio_pkt_tx.try_send(Message::Binary(pkt));
                        }
                    }
                    Some(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                    Some(Err(broadcast::error::RecvError::Closed)) => audio_rx = None,
                    None => {}
                }
            }
            _ = stats_interval.tick() => {
                // A request can get lost in the cooldown, and a still screen sends nothing that would
                // trigger another one.
                if feed.resync && feed.last_keyframe_request.elapsed() >= Duration::from_millis(500) {
                    feed.request_keyframe();
                }
                let secs = last_stats.elapsed().as_secs_f32().max(0.1);
                let better_as_tiles = choice
                    .as_mut()
                    .is_some_and(|c| c.on_traffic(bytes_sent as f32 / secs, Instant::now()));
                if better_as_tiles {
                    feed.codec = CodecKind::TileDelta;
                    feed.restart(&hub, &selected_display, &quality, &budget_gov);
                }
                if !audio_only_conn && first_frame_sent {
                    let fps = frames as f32 / secs;
                    let bitrate_kbps = ((bytes_sent * 8) as f32 / (secs * 1000.0)) as u32;
                    hub.update_session_telemetry(&session_id, fps, bitrate_kbps, dropped_frames);
                    let quiet = bytes_sent == 0;
                    if !quiet || !told_quiet {
                        told_quiet = quiet;
                        let (transport_str, codec_str) = match (feed.enabled, feed.codec) {
                            (false, _) => ("webrtc", "h264"),
                            (true, CodecKind::H264) => ("ws-h264", "h264"),
                            (true, CodecKind::TileDelta) => ("ws-tile", "tile"),
                            (true, CodecKind::Jpeg) => ("ws-mjpeg", "mjpeg"),
                        };
                        let _ = ctrl_tx.send(ControlMessage::Stats(StreamStats {
                            transport: transport_str.into(),
                            fps,
                            bitrate_kbps,
                            width: last_w,
                            height: last_h,
                            rtt_ms: hub.get_session_rtt(&session_id),
                            dropped_frames,
                            codec: Some(codec_str.into()),
                            encoder_backend: Some(last_backend.clone()),
                            encode_ms: Some(last_encode_ms),
                        }));
                    }
                }
                last_stats = Instant::now();
                frames = 0;
                bytes_sent = 0;
            }
            _ = ping_interval.tick() => {
                if !audio_only_conn && (negotiated || first_frame_sent) {
                    ping_seq = ping_seq.wrapping_add(1);
                    if let Ok(mut g) = pending_ping.lock() {
                        *g = Some((ping_seq, Instant::now()));
                    }
                    let _ = ctrl_tx.send(ControlMessage::Ping { ts: ping_seq });
                }
            }
        }
    }

    drop(feed);
    stopped.store(true, Ordering::SeqCst);
    hub.unregister_session(&session_id);
    drop(ws_raw_tx);
    drop(ctrl_tx);
    drop(audio_pkt_tx);
    drop(video_tx);
    let _ = tokio::time::timeout(Duration::from_millis(250), writer).await;
    let _ = tokio::time::timeout(Duration::from_millis(150), async {
        while let Some(Ok(msg)) = ws_rx.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    })
    .await;
}

/// Whether the codec may follow what is on the screen; see [`CodecChoice`].
fn may_change_codec(
    mode: TransportMode,
    supports_h264: bool,
    supports_tile: bool,
    has_hw_h264: bool,
) -> Option<CodecChoice> {
    let both = supports_h264 && supports_tile && !has_hw_h264;
    (mode == TransportMode::Auto && both).then(CodecChoice::default)
}

fn resolve_ws_transport_with_hw(
    mode: TransportMode,
    supports_h264: bool,
    supports_tile: bool,
    has_hw_h264: bool,
) -> (bool, CodecKind, &'static str) {
    match mode {
        TransportMode::WebRtc => (false, CodecKind::H264, "webrtc"),
        TransportMode::WsH264 => {
            if supports_h264 {
                (true, CodecKind::H264, "ws-h264")
            } else if supports_tile {
                (true, CodecKind::TileDelta, "ws-tile")
            } else {
                (true, CodecKind::Jpeg, "ws-mjpeg")
            }
        }
        TransportMode::WsTile => (true, CodecKind::TileDelta, "ws-tile"),
        TransportMode::WsMjpeg => (true, CodecKind::Jpeg, "ws-mjpeg"),
        TransportMode::Auto => {
            if has_hw_h264 && supports_h264 {
                (true, CodecKind::H264, "ws-h264")
            } else if supports_tile {
                (true, CodecKind::TileDelta, "ws-tile")
            } else if supports_h264 {
                (true, CodecKind::H264, "ws-h264")
            } else {
                (true, CodecKind::Jpeg, "ws-mjpeg")
            }
        }
    }
}

struct ControlCtx<'a> {
    hub: &'a RemoteHub,
    session_id: &'a str,
    selected_display: &'a Mutex<String>,
    quality: &'a Mutex<StreamQualitySettings>,
    pending_ping: &'a Mutex<Option<(u64, Instant)>>,
    /// Channel back to the viewer that sent the message (asynchronous replies such as
    /// ordered clipboard readbacks).
    reply_tx: &'a mpsc::UnboundedSender<ControlMessage>,
    is_webrtc: bool,
}

struct ControlOutcome {
    replies: Vec<ControlMessage>,
    resubscribe: bool,
    request_keyframe: bool,
}

fn handle_control_message(ctx: &mut ControlCtx<'_>, ctrl: ControlMessage) -> ControlOutcome {
    let mut out = ControlOutcome {
        replies: Vec::new(),
        resubscribe: false,
        request_keyframe: false,
    };

    match ctrl {
        ControlMessage::Hello {
            viewer_id,
            device_name,
            os,
            audio_only,
            ..
        } => {
            if !audio_only {
                let transport = if ctx.is_webrtc { "webrtc" } else { "ws-mjpeg" };
                ctx.hub
                    .update_session_hello(ctx.session_id, viewer_id, device_name, os, transport);
                if let Some(st) = ctx.hub.build_session_state(ctx.session_id) {
                    out.replies.push(st);
                }
            }
        }
        ControlMessage::Input(ev) => {
            ctx.hub.inject_input_async(ctx.session_id, &ev);
        }
        ControlMessage::SelectDisplay { id } => {
            let displays = ctx.hub.refresh_displays();
            if let Some(disp) = select_display(&displays, Some(&id)).cloned() {
                let mut cur = ctx.selected_display.lock().expect("disp lock");
                *cur = disp.id.clone();
                drop(cur);
                ctx.hub.update_session_display(ctx.session_id, &disp.id);
                out.resubscribe = true;
                out.request_keyframe = true;
                out.replies.push(ControlMessage::DisplaySelected {
                    id: disp.id,
                    width: disp.width,
                    height: disp.height,
                });
            } else {
                // Requested display does not exist: push updated list and keep a valid display.
                out.replies.push(ControlMessage::DisplaysUpdated {
                    displays: displays.clone(),
                });
                let current_id = ctx.selected_display.lock().expect("disp lock").clone();
                if select_display(&displays, Some(&current_id)).is_none() {
                    if let Some(fallback) = select_display(&displays, None).cloned() {
                        *ctx.selected_display.lock().expect("disp lock") = fallback.id.clone();
                        ctx.hub.update_session_display(ctx.session_id, &fallback.id);
                        out.resubscribe = true;
                        out.request_keyframe = true;
                        out.replies.push(ControlMessage::DisplaySelected {
                            id: fallback.id,
                            width: fallback.width,
                            height: fallback.height,
                        });
                    }
                }
            }
        }
        ControlMessage::SetQuality {
            preset,
            fps,
            max_edge,
            bitrate_kbps,
        } => {
            ctx.quality
                .lock()
                .expect("qual lock")
                .apply(preset, fps, max_edge, bitrate_kbps);
            out.resubscribe = true;
            out.request_keyframe = true;
        }
        ControlMessage::RequestKeyframe => {
            out.request_keyframe = true;
        }
        ControlMessage::ClipboardSet { text } => {
            ctx.hub.queue_clipboard_set(ctx.session_id, text);
        }
        ControlMessage::ClipboardGet => {
            ctx.hub
                .queue_clipboard_readback(ctx.session_id, ctx.reply_tx.clone());
        }
        ControlMessage::ToggleIme => {
            ctx.hub
                .inject_input_async(ctx.session_id, &InputEvent::ImeToggle);
        }
        ControlMessage::Ping { ts } => {
            out.replies.push(ControlMessage::Pong { ts });
        }
        ControlMessage::Pong { ts } => {
            if let Ok(mut g) = ctx.pending_ping.lock() {
                if let Some((expected_ts, sent_at)) = *g {
                    if expected_ts == ts {
                        let rtt = sent_at.elapsed().as_millis().min(u32::MAX as u128) as u32;
                        ctx.hub.update_session_rtt(ctx.session_id, rtt);
                        *g = None;
                    }
                }
            }
        }
        ControlMessage::RequestInputControl => {
            let _ = ctx.hub.request_input_lock(ctx.session_id);
        }
        ControlMessage::ReleaseInputControl => {
            ctx.hub.release_input_lock(ctx.session_id);
        }
        ControlMessage::SwitchTransport { .. }
        | ControlMessage::SetAudio { .. }
        | ControlMessage::ClipboardData { .. }
        | ControlMessage::Stats(_)
        | ControlMessage::DisplaysUpdated { .. }
        | ControlMessage::SessionState { .. }
        | ControlMessage::ViewersUpdated { .. }
        | ControlMessage::DisplaySelected { .. }
        | ControlMessage::SessionEnded { .. }
        | ControlMessage::CaptureState { .. } => {}
    }

    out
}

/// Anyone who knows the relay address can send offers, so only one signed by a trusted device (for
/// this host and this exact offer) opens a session.
fn authenticate_relay_offer(
    store: &HostStore,
    sdp: &str,
    device_id: Option<&str>,
    signature_b64: Option<&str>,
) -> Option<AuthContext> {
    let (device_id, signature_b64) = (device_id?, signature_b64?);
    let device = store
        .trusted_devices
        .read()
        .expect("trusted lock")
        .iter()
        .find(|d| d.device_id == device_id && !d.public_key_b64.is_empty())
        .cloned()?;
    let challenge = relay_offer_challenge(&store.identity.device_id, sdp);
    verify_challenge(&device.public_key_b64, &challenge, signature_b64)
        .unwrap_or(false)
        .then_some(AuthContext {
            device_id: device.device_id,
            device_name: device.name,
            view_only: device.view_only,
            local_admin: false,
        })
}

/// Keeps this host reachable through a `link-relay` server under its current pairing code, and
/// answers the WebRTC offers that arrive there.
pub async fn run_relay_bridge(
    relay_url: String,
    auth: Arc<AuthManager>,
    store: Arc<HostStore>,
    hub: Arc<RemoteHub>,
) {
    const PING_EVERY: Duration = Duration::from_secs(60);
    let mut backoff = 2u64;
    loop {
        tracing::info!(relay = %relay_url, "Connecting host to signaling relay");
        let connected_at = Instant::now();
        // The room is found by the pairing code, which changes after each use.
        let code = auth.current_code();
        let mut code_changed = false;
        match connect_async(&relay_url).await {
            Ok((ws, _)) => {
                let (mut tx, mut rx) = ws.split();
                let reg = SignalingMessage::RegisterHost {
                    code: code.clone(),
                    host_id: store.identity.device_id.clone(),
                    host_name: store.config.read().expect("cfg").host_name.clone(),
                    public_key: store.identity.public_key_b64.clone(),
                };
                let mut outgoing = Some(reg);
                let mut last_ping = Instant::now();
                let mut tick = tokio::time::interval(Duration::from_secs(2));
                loop {
                    if let Some(msg) = outgoing.take() {
                        let txt = serde_json::to_string(&msg).unwrap_or_default();
                        if tx.send(TMsg::Text(txt)).await.is_err() {
                            break;
                        }
                    }
                    tokio::select! {
                        _ = tick.tick() => {
                            if auth.current_code() != code {
                                code_changed = true;
                                break;
                            }
                            if last_ping.elapsed() >= PING_EVERY {
                                last_ping = Instant::now();
                                outgoing = Some(SignalingMessage::Ping { ts: now_unix_secs() });
                            }
                        }
                        frame = rx.next() => {
                            let Some(Ok(frame)) = frame else { break };
                            if let TMsg::Text(txt) = frame {
                                outgoing = answer_relay_message(&hub, &store, &txt).await;
                            }
                        }
                    }
                }
                let _ = tx.close().await;
            }
            Err(e) => {
                tracing::warn!("Relay connection failed ({e}); retrying in {backoff}s");
            }
        }
        if code_changed {
            continue;
        }
        if connected_at.elapsed() >= Duration::from_secs(60) {
            backoff = 2;
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(30);
    }
}

async fn answer_relay_message(
    hub: &Arc<RemoteHub>,
    store: &Arc<HostStore>,
    txt: &str,
) -> Option<SignalingMessage> {
    let Ok(SignalingMessage::Offer {
        room_code,
        target_id,
        sdp,
        device_id,
        signature_b64,
    }) = serde_json::from_str::<SignalingMessage>(txt)
    else {
        return None;
    };
    let Some(ctx) =
        authenticate_relay_offer(store, &sdp, device_id.as_deref(), signature_b64.as_deref())
    else {
        tracing::warn!("Refused a relayed connection from an unknown device");
        return None;
    };
    let answer = handle_webrtc_offer_with_auth(
        Arc::clone(hub),
        Arc::clone(store),
        sdp,
        Some(ctx),
        target_id.clone(),
    )
    .await;
    match answer {
        Ok(sdp) => Some(SignalingMessage::Answer {
            room_code,
            target_id,
            sdp,
        }),
        Err(e) => {
            tracing::warn!("Relayed connection failed: {e:#}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use link_capture::headless::{HeadlessCapturer, MockInputInjector};
    use link_capture::{CaptureStatus, PixelFormat};

    fn captured_with(rects: Vec<DirtyRect>) -> CapturedFrame {
        CapturedFrame {
            display_id: "d".into(),
            frame: Arc::new(RawFrame {
                width: 640,
                height: 480,
                stride: 640 * 4,
                format: PixelFormat::Bgra,
                data: Vec::new(),
                timestamp_ms: 0,
            }),
            dirty_rects: rects,
            seq: 1,
            timestamp_ms: 0,
        }
    }

    #[test]
    fn damage_of_frames_that_are_never_encoded_is_kept() {
        let rect = |x: u32| DirtyRect {
            x,
            y: 0,
            width: 10,
            height: 10,
        };
        let merged = |old: Vec<DirtyRect>, new: Vec<DirtyRect>| {
            with_damage_of(&captured_with(old), Arc::new(captured_with(new)))
                .dirty_rects
                .clone()
        };
        assert_eq!(
            merged(vec![rect(0)], vec![rect(100)]),
            vec![rect(0), rect(100)]
        );
        // No rectangles mean the whole picture, whichever side they are on.
        assert!(merged(Vec::new(), vec![rect(0)]).is_empty());
        assert!(merged(vec![rect(0)], Vec::new()).is_empty());
        // Regions of a picture with another size say nothing about the new one.
        let mut resized = captured_with(vec![rect(0)]);
        Arc::make_mut(&mut resized.frame).width = 800;
        let after = with_damage_of(&captured_with(vec![rect(0)]), Arc::new(resized));
        assert!(after.dirty_rects.is_empty());
    }

    /// A screen in one flat colour, controlled by the test.
    #[derive(Clone, Default)]
    struct FakeScreen(Arc<Mutex<FakeScreenState>>);

    #[derive(Default)]
    struct FakeScreenState {
        gray: u8,
        version: u64,
        lost: bool,
        wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    }

    impl FakeScreen {
        fn show(&self, gray: u8) {
            let wakeup = {
                let mut st = self.0.lock().unwrap();
                st.gray = gray;
                st.version += 1;
                st.wakeup.clone()
            };
            if let Some(wake) = wakeup {
                wake();
            }
        }
    }

    struct FakeCapturer {
        screen: FakeScreen,
        seen: u64,
    }

    impl ScreenCapturer for FakeCapturer {
        fn displays(&self) -> Vec<DisplayInfo> {
            vec![DisplayInfo {
                id: "fake".into(),
                name: "Fake".into(),
                width: 320,
                height: 240,
                x: 0,
                y: 0,
                scale: 1.0,
                primary: true,
            }]
        }
        fn capture_frame(&mut self, _: Option<&str>) -> Result<RawFrame, CaptureError> {
            unreachable!("the hub uses capture_arc")
        }
        fn set_frame_wakeup(&mut self, wakeup: Arc<dyn Fn() + Send + Sync>) {
            self.screen.0.lock().unwrap().wakeup = Some(wakeup);
        }
        fn capture_arc(
            &mut self,
            _: Option<&str>,
            _: &mut RawFrame,
        ) -> Result<CaptureArcStatus, CaptureError> {
            let st = self.screen.0.lock().unwrap();
            if st.lost {
                return Err(CaptureError::Lost("sharing was stopped".into()));
            }
            if st.version == self.seen {
                return Ok(CaptureArcStatus::Unchanged);
            }
            self.seen = st.version;
            Ok(CaptureArcStatus::Captured {
                frame: Arc::new(RawFrame {
                    width: 320,
                    height: 240,
                    stride: 320 * 4,
                    format: PixelFormat::Bgra,
                    data: vec![st.gray; 320 * 240 * 4],
                    timestamp_ms: st.version,
                }),
                dirty_rects: Vec::new(),
                frame_seq: st.version,
            })
        }
        fn backend_name(&self) -> &'static str {
            "fake"
        }
    }

    type Attempt = Box<
        dyn Fn(&FakeScreen, SetupProgress) -> Result<Box<dyn ScreenCapturer>, CaptureError>
            + Send
            + Sync,
    >;

    /// A hub whose screen is created by `attempt`; also returns how often that was tried.
    fn hub_with_fake_screen(
        attempt: Attempt,
    ) -> (
        tempfile::TempDir,
        Arc<RemoteHub>,
        FakeScreen,
        Arc<AtomicUsize>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store =
            HostStore::for_testing(dir.path().to_path_buf(), vec![dir.path().to_path_buf()]);
        let hub = Arc::new(RemoteHub::with_components(
            store,
            None,
            Box::new(MockInputInjector::default()),
        ));
        let screen = FakeScreen::default();
        screen.show(10);
        let attempts = Arc::new(AtomicUsize::new(0));
        let (screen_c, attempts_c) = (screen.clone(), Arc::clone(&attempts));
        *hub.coord.make_capturer.lock().unwrap() = Arc::new(move |_, progress| {
            attempts_c.fetch_add(1, Ordering::SeqCst);
            attempt(&screen_c, progress)
        });
        (dir, hub, screen, attempts)
    }

    fn working(screen: &FakeScreen) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
        Ok(Box::new(FakeCapturer {
            screen: screen.clone(),
            seen: 0,
        }))
    }

    fn jpeg_bucket(fps: u32) -> QualityBucket {
        QualityBucket {
            fps,
            max_edge: 1920,
            bitrate_kbps: 0,
            jpeg_quality: 80,
        }
    }

    fn next_gray(sub: &mut EncoderSubscription, within: Duration) -> Option<u8> {
        let deadline = Instant::now() + within;
        loop {
            match sub.rx.try_recv() {
                Ok(pkt) => {
                    let EncodedPayload::Jpeg { ws_packet } = &pkt.payload else {
                        panic!("expected a JPEG packet");
                    };
                    let img = image::load_from_memory(&ws_packet[13..])
                        .unwrap()
                        .to_luma8();
                    return Some(img.get_pixel(160, 120).0[0]);
                }
                Err(broadcast::error::TryRecvError::Empty) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                _ => return None,
            }
        }
    }

    fn wait_until(what: &str, within: Duration, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + within;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn capture_state(hub: &RemoteHub) -> CaptureState {
        hub.coord.health.lock().unwrap().state
    }

    #[test]
    fn the_last_change_before_a_pause_reaches_a_paced_viewer() {
        let (_dir, hub, screen, _) = hub_with_fake_screen(Box::new(|s, _| working(s)));
        let mut sub = hub
            .coord
            .subscribe("fake".into(), CodecKind::Jpeg, jpeg_bucket(60));
        let wait = Duration::from_secs(3);
        assert!(next_gray(&mut sub, wait).is_some());
        sub.set_pacing_fps(5);

        // Faster than the paced rate, then nothing more, like the last letter of a word.
        let started = Instant::now();
        for gray in [60, 120, 200] {
            screen.show(gray);
            std::thread::sleep(Duration::from_millis(25));
        }
        let mut shown = 0;
        let mut packets = 0;
        while shown < 195 {
            shown = next_gray(&mut sub, wait).expect("the last change was never sent");
            packets += 1;
        }
        assert!(packets <= 3, "{packets} packets at 5 fps");
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_slow_viewer_does_not_slow_down_the_others() {
        let (_dir, hub, _screen, _) = hub_with_fake_screen(Box::new(|s, _| working(s)));
        let subscribe = || {
            hub.coord
                .subscribe("fake".into(), CodecKind::Jpeg, jpeg_bucket(60))
        };
        let slow = subscribe();
        slow.set_pacing_fps(10);
        assert_eq!(slow.worker.frame_gap(), Duration::from_millis(100));

        let fast = subscribe();
        assert!(Arc::ptr_eq(&slow.worker, &fast.worker));
        assert_eq!(fast.worker.frame_gap(), Duration::ZERO);
        drop(slow);
        assert_eq!(fast.worker.frame_gap(), Duration::ZERO);
    }

    #[test]
    fn viewers_with_a_low_rate_get_that_rate_next_to_a_fast_viewer() {
        let (_dir, hub, screen, _) = hub_with_fake_screen(Box::new(|s, _| working(s)));
        let _fast = hub
            .coord
            .subscribe("fake".into(), CodecKind::Jpeg, jpeg_bucket(60));
        let mut slow = hub
            .coord
            .subscribe("fake".into(), CodecKind::Jpeg, jpeg_bucket(10));
        assert!(next_gray(&mut slow, Duration::from_secs(3)).is_some());

        // The screen changes all the time. A busy machine may take longer, but never less.
        let started = Instant::now();
        let mut packets = 0;
        while packets < 6 {
            assert!(started.elapsed() < Duration::from_secs(20), "starved");
            screen.show(started.elapsed().as_millis() as u8);
            while slow.rx.try_recv().is_ok() {
                packets += 1;
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(400), "{took:?} for 6 packets");
    }

    #[test]
    fn capture_starts_again_after_it_was_lost() {
        let (_dir, hub, screen, attempts) = hub_with_fake_screen(Box::new(|s, _| working(s)));
        let mut events = hub.coord.hub_events_tx.subscribe();
        let mut sub = hub
            .coord
            .subscribe("fake".into(), CodecKind::Jpeg, jpeg_bucket(60));
        assert!(next_gray(&mut sub, Duration::from_secs(3)).is_some());

        screen.0.lock().unwrap().lost = true;
        wait_until("the loss is noticed", Duration::from_secs(3), || {
            capture_state(&hub) == CaptureState::Unavailable
        });
        screen.0.lock().unwrap().lost = false;
        screen.show(200);
        wait_until("the picture is back", Duration::from_secs(5), || {
            capture_state(&hub) == CaptureState::Live
        });
        while next_gray(&mut sub, Duration::from_secs(3)).expect("no picture after recovery") < 195
        {
        }
        assert!(attempts.load(Ordering::SeqCst) >= 2);

        let mut states = Vec::new();
        while let Ok(ev) = events.try_recv() {
            if let HostHubEvent::CaptureState { state, .. } = ev {
                states.push(state);
            }
        }
        assert_eq!(states.first(), Some(&CaptureState::Unavailable));
        assert_eq!(states.last(), Some(&CaptureState::Live));
    }

    #[test]
    fn refused_sharing_is_asked_again_only_for_a_new_viewer() {
        let (_dir, hub, _screen, attempts) = hub_with_fake_screen(Box::new(|_, _| {
            Err(CaptureError::PermissionDenied("declined".into()))
        }));
        let _sub = hub
            .coord
            .subscribe("fake".into(), CodecKind::Jpeg, jpeg_bucket(60));
        wait_until("the refusal is known", Duration::from_secs(3), || {
            capture_state(&hub) == CaptureState::Denied
        });
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        hub.coord.allow_capture_retry();
        wait_until("it is asked again", Duration::from_secs(3), || {
            attempts.load(Ordering::SeqCst) == 2
        });
    }

    #[test]
    fn waiting_for_permission_blocks_nobody_and_ends_with_the_last_viewer() {
        let waiting = Arc::new(AtomicBool::new(false));
        let waiting_c = Arc::clone(&waiting);
        let (_dir, hub, _screen, _) = hub_with_fake_screen(Box::new(move |_, progress| {
            waiting_c.store(true, Ordering::SeqCst);
            while progress(CaptureState::AwaitingPermission) {
                std::thread::sleep(Duration::from_millis(20));
            }
            waiting_c.store(false, Ordering::SeqCst);
            Err(CaptureError::Unavailable("gave up".into()))
        }));
        let sub = hub
            .coord
            .subscribe("fake".into(), CodecKind::Jpeg, jpeg_bucket(60));
        wait_until("the question is open", Duration::from_secs(3), || {
            capture_state(&hub) == CaptureState::AwaitingPermission
        });
        let asked = Instant::now();
        let _ = hub.refresh_displays();
        assert!(asked.elapsed() < Duration::from_millis(300));

        drop(sub);
        wait_until("the wait ends", Duration::from_secs(3), || {
            !waiting.load(Ordering::SeqCst)
        });
    }

    /// Makes a keyframe every `gop` frames whatever it is asked for, and returns each picture
    /// `lag` frames late, like a hardware encoder behind an ffmpeg pipe.
    struct PipelinedEncoder {
        gop: u64,
        lag: u32,
        count: u64,
        pipeline: std::collections::VecDeque<u8>,
    }

    impl VideoEncoder for PipelinedEncoder {
        fn encode_h264(
            &mut self,
            frame: &RawFrame,
        ) -> Result<link_capture::encoder::EncodedH264Frame, CaptureError> {
            self.pipeline.push_back(frame.data[0]);
            while self.pipeline.len() <= self.lag as usize {
                self.pipeline.push_back(frame.data[0]);
            }
            self.count += 1;
            Ok(link_capture::encoder::EncodedH264Frame {
                data: vec![self.pipeline.pop_front().unwrap()],
                width: frame.width,
                height: frame.height,
                is_keyframe: self.count % self.gop == 1,
                hw_encoded: true,
                backend: "pipelined".into(),
            })
        }
        fn reconfigure(&mut self, _: u32, _: u32, _: u32) -> Result<(), CaptureError> {
            Ok(())
        }
        fn force_keyframe(&mut self) {}
        fn backend_name(&self) -> &str {
            "pipelined"
        }
        fn is_hardware(&self) -> bool {
            true
        }
        fn frames_behind(&self) -> u32 {
            self.lag
        }
    }

    fn pipelined(gop: u64, lag: u32) -> WorkerEncoder {
        WorkerEncoder::H264(Box::new(PipelinedEncoder {
            gop,
            lag,
            count: 0,
            pipeline: Default::default(),
        }))
    }

    fn flat_frame(gray: u8) -> CapturedFrame {
        let mut captured = captured_with(Vec::new());
        Arc::make_mut(&mut captured.frame).data = vec![gray; 4];
        captured
    }

    #[test]
    fn a_keyframe_is_reached_by_repeating_the_picture() {
        let mut enc = pipelined(30, 0);
        let mut clock = PacketClock::default();
        let frame = flat_frame(1);
        for _ in 0..3 {
            enc.encode(&frame, &mut clock).unwrap();
        }
        let mut sent = Vec::new();
        assert!(enc
            .encode_keyframe(&frame, &mut clock, |p| sent.push(p))
            .unwrap());
        assert_eq!(sent.len(), 28);
        assert!(sent.last().unwrap().is_keyframe);
        assert!(sent.windows(2).all(|w| w[0].seq + 1 == w[1].seq));

        // An encoder that never makes one must not keep the worker busy for ever.
        let mut stuck = pipelined(u64::MAX, 0);
        stuck.encode(&frame, &mut clock).unwrap();
        let mut count = 0;
        assert!(!stuck
            .encode_keyframe(&frame, &mut clock, |_| count += 1)
            .unwrap());
        assert_eq!(count, MAX_KEYFRAME_REPEATS + 1);
    }

    #[test]
    fn a_lagging_encoder_still_shows_the_last_picture() {
        let (_dir, hub, _) = test_hub_with_mock_injector();
        let (encoded_tx, mut rx) = broadcast::channel(64);
        let worker = Arc::new(EncoderWorkerInner {
            key: EncoderKey {
                display_id: "d".into(),
                codec: CodecKind::H264,
                bucket: QualityBucket {
                    fps: 60,
                    max_edge: 1920,
                    bitrate_kbps: 6000,
                    jpeg_quality: 0,
                },
                moves: false,
            },
            latest_raw: Mutex::new(None),
            condvar: Condvar::new(),
            encoded_tx,
            subscriber_count: AtomicUsize::new(1),
            idle_since: Mutex::new(None),
            keyframe_needed: AtomicBool::new(false),
            pacing: Mutex::default(),
            refining: Mutex::default(),
            shutdown: AtomicBool::new(false),
        });
        let (coord, w) = (Arc::clone(&hub.coord), Arc::clone(&worker));
        let thread = std::thread::spawn(move || encoder_worker_loop(&coord, &w, pipelined(1, 2)));

        for gray in [1, 2, 3] {
            worker.push_frame(Arc::new(flat_frame(gray)));
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(200));
        worker.shutdown.store(true, Ordering::Release);
        worker.condvar.notify_all();
        thread.join().unwrap();

        let mut pictures = Vec::new();
        while let Ok(pkt) = rx.try_recv() {
            if let EncodedPayload::H264 { annex_b, .. } = &pkt.payload {
                pictures.push(annex_b[0]);
            }
        }
        assert_eq!(pictures.last(), Some(&3), "{pictures:?}");
        assert!(pictures.len() <= 5, "a still screen must not keep encoding");
    }

    fn test_hub_with_mock_injector() -> (
        tempfile::TempDir,
        Arc<RemoteHub>,
        Arc<Mutex<Vec<InputEvent>>>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store =
            HostStore::for_testing(dir.path().to_path_buf(), vec![dir.path().to_path_buf()]);
        let mock_inj = MockInputInjector::default();
        let events = Arc::clone(&mock_inj.events);
        let cap = HeadlessCapturer::default();
        let hub = Arc::new(RemoteHub::with_components(
            store,
            Some(Box::new(cap)),
            Box::new(mock_inj),
        ));
        (dir, hub, events)
    }

    #[tokio::test]
    async fn single_lock_view_only_and_stuck_key_release_on_downgrade_and_disconnect() {
        let (_dir, hub, events) = test_hub_with_mock_injector();
        hub.set_policy(ArbitrationPolicy::SingleLock);

        let n1 = Arc::new(Notify::new());
        let s1 = Arc::new(AtomicBool::new(false));
        hub.register_session(RegisterSessionParams {
            session_id: "sess-1".into(),
            device_id: "dev-1".into(),
            auth_device_id: None,
            device_name: "Viewer 1".into(),
            os: OsKind::Linux,
            transport: "ws-h264".into(),
            display_id: "headless-1".into(),
            ctrl_tx: None,
            abort_notify: n1,
            stopped: s1,
            negotiated: true,
        });

        let n2 = Arc::new(Notify::new());
        let s2 = Arc::new(AtomicBool::new(false));
        hub.register_session(RegisterSessionParams {
            session_id: "sess-2".into(),
            device_id: "dev-2".into(),
            auth_device_id: None,
            device_name: "Viewer 2".into(),
            os: OsKind::Linux,
            transport: "ws-h264".into(),
            display_id: "headless-1".into(),
            ctrl_tx: None,
            abort_notify: n2,
            stopped: s2,
            negotiated: true,
        });

        let summary = hub.sessions_summary();
        assert_eq!(summary.policy, ArbitrationPolicy::SingleLock);
        assert_eq!(summary.lock_holder_session_id.as_deref(), Some("sess-1"));
        assert!(
            summary
                .viewers
                .iter()
                .find(|v| v.session_id == "sess-1")
                .unwrap()
                .has_input_lock
        );
        assert!(
            !summary
                .viewers
                .iter()
                .find(|v| v.session_id == "sess-2")
                .unwrap()
                .has_input_lock
        );

        // sess-1 holds KeyA and MouseBtn::Left; sess-2 is rejected
        assert!(hub.inject_input_for(
            "sess-1",
            &InputEvent::Key {
                code: "KeyA".into(),
                key: "a".into(),
                down: true,
                modifiers: KeyModifiers::default(),
            }
        ));
        assert!(hub.inject_input_for(
            "sess-1",
            &InputEvent::MouseButton {
                button: MouseBtn::Left,
                down: true,
            }
        ));
        assert!(!hub.inject_input_for(
            "sess-2",
            &InputEvent::Key {
                code: "KeyB".into(),
                key: "b".into(),
                down: true,
                modifiers: KeyModifiers::default(),
            }
        ));

        // Grant lock to sess-2 -> sess-1's held KeyA & MouseBtn::Left are synthesized as down: false!
        hub.set_viewer_role("sess-2", InputRole::Controller, Some(true))
            .unwrap();
        {
            let recorded = events.lock().unwrap();
            assert!(recorded.iter().any(|e| matches!(
                e,
                InputEvent::Key { code, down: false, .. } if code == "KeyA"
            )));
            assert!(recorded.iter().any(|e| matches!(
                e,
                InputEvent::MouseButton {
                    button: MouseBtn::Left,
                    down: false
                }
            )));
        }

        // Now sess-2 can inject, sess-1 cannot
        assert!(!hub.inject_input_for(
            "sess-1",
            &InputEvent::Key {
                code: "KeyC".into(),
                key: "c".into(),
                down: true,
                modifiers: KeyModifiers::default(),
            }
        ));
        assert!(hub.inject_input_for(
            "sess-2",
            &InputEvent::Key {
                code: "KeyZ".into(),
                key: "z".into(),
                down: true,
                modifiers: KeyModifiers::default(),
            }
        ));

        // Downgrading sess-2 to ViewOnly releases KeyZ
        hub.set_viewer_role("sess-2", InputRole::ViewOnly, None)
            .unwrap();
        {
            let recorded = events.lock().unwrap();
            assert!(recorded.iter().any(|e| matches!(
                e,
                InputEvent::Key { code, down: false, .. } if code == "KeyZ"
            )));
        }
        assert!(!hub.inject_input_for(
            "sess-2",
            &InputEvent::Key {
                code: "KeyX".into(),
                key: "x".into(),
                down: true,
                modifiers: KeyModifiers::default(),
            }
        ));

        // Re-promote sess-1 with lock, hold KeyM, and unregister -> KeyM released on disconnect
        hub.set_viewer_role("sess-1", InputRole::Controller, Some(true))
            .unwrap();
        assert!(hub.inject_input_for(
            "sess-1",
            &InputEvent::Key {
                code: "KeyM".into(),
                key: "m".into(),
                down: true,
                modifiers: KeyModifiers::default(),
            }
        ));
        hub.unregister_session("sess-1");
        let recorded = events.lock().unwrap();
        assert!(recorded.iter().any(|e| matches!(
            e,
            InputEvent::Key { code, down: false, .. } if code == "KeyM"
        )));
    }

    #[tokio::test]
    async fn host_priority_suppresses_remote_inputs_for_5s_window() {
        let (_dir, hub, _events) = test_hub_with_mock_injector();
        hub.set_policy(ArbitrationPolicy::HostPriority);

        hub.register_session(RegisterSessionParams {
            session_id: "sess-hp".into(),
            device_id: "dev-1".into(),
            auth_device_id: None,
            device_name: "Viewer".into(),
            os: OsKind::Linux,
            transport: "ws-h264".into(),
            display_id: "headless-1".into(),
            ctrl_tx: None,
            abort_notify: Arc::new(Notify::new()),
            stopped: Arc::new(AtomicBool::new(false)),
            negotiated: true,
        });

        assert!(hub.inject_input_for("sess-hp", &InputEvent::ImeToggle));
        hub.notify_host_activity();
        assert!(!hub.inject_input_for("sess-hp", &InputEvent::ImeToggle));

        // Simulate expired window
        {
            let mut ps = hub.policy_state.lock().unwrap();
            ps.host_priority_until = Some(Instant::now() - Duration::from_secs(1));
        }
        assert!(hub.inject_input_for("sess-hp", &InputEvent::ImeToggle));
    }

    #[tokio::test]
    async fn shared_fanout_worker_and_idle_teardown() {
        let (_dir, hub, _events) = test_hub_with_mock_injector();
        let bucket = StreamQualitySettings::default().bucket_for(CodecKind::H264);

        let mut sub1 = hub
            .coord
            .subscribe("headless-1".into(), CodecKind::H264, bucket);
        let mut sub2 = hub
            .coord
            .subscribe("headless-1".into(), CodecKind::H264, bucket);
        assert_eq!(hub.active_worker_count(), 1);

        let pkt1 = tokio::time::timeout(Duration::from_secs(3), sub1.rx.recv())
            .await
            .unwrap()
            .unwrap();
        let pkt2 = tokio::time::timeout(Duration::from_secs(3), sub2.rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pkt1.width, 1280);
        assert_eq!(pkt2.width, 1280);
        assert!(pkt1.is_keyframe);
        assert_eq!(hub.active_worker_count(), 1);

        drop(sub1);
        drop(sub2);
        tokio::time::sleep(Duration::from_millis(2400)).await;
        assert_eq!(hub.active_worker_count(), 0);
    }

    struct WaylandTransitionCapturer {
        calls: usize,
    }

    impl ScreenCapturer for WaylandTransitionCapturer {
        fn displays(&self) -> Vec<DisplayInfo> {
            vec![DisplayInfo {
                id: "pw-42".into(),
                name: "Wayland Portal Stream".into(),
                width: 640,
                height: 360,
                x: 0,
                y: 0,
                scale: 1.0,
                primary: true,
            }]
        }

        fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
            let mut f = RawFrame::default();
            self.capture_into(display_id, &mut f)?;
            Ok(f)
        }

        fn capture_into(
            &mut self,
            display_id: Option<&str>,
            out: &mut RawFrame,
        ) -> Result<CaptureStatus, CaptureError> {
            if display_id != Some("pw-42") {
                return Err(CaptureError::InvalidDisplay(
                    display_id.unwrap_or_default().to_string(),
                ));
            }
            self.calls += 1;
            out.width = 640;
            out.height = 360;
            out.stride = 640 * 4;
            out.format = PixelFormat::Bgra;
            out.data.resize(640 * 360 * 4, (self.calls & 0xFF) as u8);
            out.timestamp_ms = self.calls as u64 * 16;
            Ok(CaptureStatus::Captured {
                dirty_rects: vec![DirtyRect {
                    x: 0,
                    y: 0,
                    width: 640,
                    height: 360,
                }],
                frame_seq: self.calls as u64,
            })
        }

        fn backend_name(&self) -> &'static str {
            "wayland-portal"
        }
    }

    #[tokio::test]
    async fn lazy_wayland_display_transition_migrates_sessions_and_notifies() {
        let dir = tempfile::tempdir().unwrap();
        let store =
            HostStore::for_testing(dir.path().to_path_buf(), vec![dir.path().to_path_buf()]);
        let hub = Arc::new(RemoteHub::with_components(
            store,
            Some(Box::new(WaylandTransitionCapturer { calls: 0 })),
            Box::new(MockInputInjector::default()),
        ));

        let mut ev_rx = hub.coord.hub_events_tx.subscribe();
        let (tx, _rx) = mpsc::unbounded_channel();
        hub.register_session(RegisterSessionParams {
            session_id: "sess-wl".into(),
            device_id: "dev-wl".into(),
            auth_device_id: None,
            device_name: "Wayland Viewer".into(),
            os: OsKind::Web,
            transport: "ws-tile".into(),
            display_id: "default".into(),
            ctrl_tx: Some(tx),
            abort_notify: Arc::new(Notify::new()),
            stopped: Arc::new(AtomicBool::new(false)),
            negotiated: true,
        });

        let bucket = StreamQualitySettings::default().bucket_for(CodecKind::TileDelta);
        let _sub = hub
            .coord
            .subscribe("default".into(), CodecKind::TileDelta, bucket);

        let mut migrated = false;
        for _ in 0..10 {
            if let Ok(Ok(HostHubEvent::DisplaysMigrated { displays, fallback })) =
                tokio::time::timeout(Duration::from_secs(2), ev_rx.recv()).await
            {
                assert_eq!(fallback.id, "pw-42");
                assert_eq!(displays[0].id, "pw-42");
                migrated = true;
                break;
            }
        }
        assert!(migrated, "expected DisplaysMigrated event for pw-42");

        let summary = hub.sessions_summary();
        assert_eq!(summary.viewers[0].display_id, "pw-42");
    }

    /// A monitor that is switched to a smaller mode after a few pictures.
    struct ModeChangingCapturer {
        calls: u32,
    }

    impl ScreenCapturer for ModeChangingCapturer {
        fn displays(&self) -> Vec<DisplayInfo> {
            let (width, height) = if self.calls < 3 {
                (640, 360)
            } else {
                (320, 180)
            };
            vec![DisplayInfo {
                id: "m-1".into(),
                name: "Display 1".into(),
                width,
                height,
                x: 0,
                y: 0,
                scale: 1.0,
                primary: true,
            }]
        }

        fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
            let mut f = RawFrame::default();
            self.capture_into(display_id, &mut f)?;
            Ok(f)
        }

        fn capture_into(
            &mut self,
            _display_id: Option<&str>,
            out: &mut RawFrame,
        ) -> Result<CaptureStatus, CaptureError> {
            self.calls += 1;
            let DisplayInfo { width, height, .. } = self.displays()[0];
            *out = RawFrame {
                width,
                height,
                stride: width * 4,
                format: PixelFormat::Bgra,
                data: vec![self.calls as u8; (width * height * 4) as usize],
                timestamp_ms: u64::from(self.calls) * 16,
            };
            Ok(CaptureStatus::Captured {
                dirty_rects: Vec::new(),
                frame_seq: self.calls.into(),
            })
        }

        fn backend_name(&self) -> &'static str {
            "mode-changing"
        }
    }

    /// Remembers what it was told about the displays.
    struct DisplayAwareInjector(Arc<Mutex<Vec<DisplayInfo>>>);

    impl InputInjector for DisplayAwareInjector {
        fn inject(&mut self, _event: &InputEvent) -> Result<(), CaptureError> {
            Ok(())
        }

        fn update_displays(&mut self, displays: &[DisplayInfo]) {
            *self.0.lock().unwrap() = displays.to_vec();
        }

        fn backend_name(&self) -> &'static str {
            "display-aware"
        }
    }

    #[tokio::test]
    async fn viewers_and_input_learn_about_another_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let store =
            HostStore::for_testing(dir.path().to_path_buf(), vec![dir.path().to_path_buf()]);
        let input_displays = Arc::new(Mutex::new(Vec::new()));
        let hub = RemoteHub::with_components(
            store,
            Some(Box::new(ModeChangingCapturer { calls: 0 })),
            Box::new(DisplayAwareInjector(Arc::clone(&input_displays))),
        );
        let mut events = hub.coord.hub_events_tx.subscribe();
        let bucket = StreamQualitySettings::default().bucket_for(CodecKind::TileDelta);
        let _sub = hub
            .coord
            .subscribe("m-1".into(), CodecKind::TileDelta, bucket);

        let told = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(HostHubEvent::DisplaysMigrated { displays, fallback }) =
                    events.recv().await
                {
                    if displays[0].width == 320 {
                        return fallback;
                    }
                }
            }
        })
        .await
        .expect("viewers are told");
        assert_eq!((told.id.as_str(), told.height), ("m-1", 180));
        assert_eq!(hub.displays()[0].width, 320);
        for _ in 0..100 {
            if input_displays.lock().unwrap().first().map(|d| d.width) == Some(320) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the input still has the old size");
    }

    #[tokio::test]
    async fn host_pong_populates_rtt_ms_and_audio_sidecar_exempts_single_lock() {
        let (_dir, hub, _events) = test_hub_with_mock_injector();
        hub.set_policy(ArbitrationPolicy::SingleLock);

        // Register an audio-only connection temporarily, then detach as audio_only
        hub.register_session(RegisterSessionParams {
            session_id: "aud-1".into(),
            device_id: "dev-aud".into(),
            auth_device_id: None,
            device_name: "Audio Sidecar".into(),
            os: OsKind::Web,
            transport: "ws-mjpeg".into(),
            display_id: "headless-1".into(),
            ctrl_tx: None,
            abort_notify: Arc::new(Notify::new()),
            stopped: Arc::new(AtomicBool::new(false)),
            negotiated: false,
        });
        hub.detach_session_as_audio_only("aud-1");
        assert!(hub.sessions_summary().viewers.is_empty());
        assert!(hub.sessions_summary().lock_holder_session_id.is_none());

        // Real viewer joins -> gets lock
        hub.register_session(RegisterSessionParams {
            session_id: "v-1".into(),
            device_id: "dev-1".into(),
            auth_device_id: None,
            device_name: "Main Viewer".into(),
            os: OsKind::Web,
            transport: "ws-h264".into(),
            display_id: "headless-1".into(),
            ctrl_tx: None,
            abort_notify: Arc::new(Notify::new()),
            stopped: Arc::new(AtomicBool::new(false)),
            negotiated: true,
        });
        assert_eq!(
            hub.sessions_summary().lock_holder_session_id.as_deref(),
            Some("v-1")
        );

        let disp = Mutex::new("headless-1".to_string());
        let qual = Mutex::new(StreamQualitySettings::default());
        let pending_ping = Mutex::new(Some((99u64, Instant::now() - Duration::from_millis(12))));
        let (reply_tx, _reply_rx) = mpsc::unbounded_channel();
        let mut ctx = ControlCtx {
            hub: &hub,
            session_id: "v-1",
            selected_display: &disp,
            quality: &qual,
            pending_ping: &pending_ping,
            reply_tx: &reply_tx,
            is_webrtc: false,
        };
        let _ = handle_control_message(&mut ctx, ControlMessage::Pong { ts: 99 });
        let rtt = hub.get_session_rtt("v-1").expect("rtt_ms populated");
        assert!(rtt >= 10, "expected rtt >= 10ms, got {rtt}");
    }

    struct StaticCapturer {
        captured_once: bool,
    }

    impl ScreenCapturer for StaticCapturer {
        fn displays(&self) -> Vec<DisplayInfo> {
            vec![DisplayInfo {
                id: "static-1".into(),
                name: "Static Display".into(),
                width: 320,
                height: 240,
                x: 0,
                y: 0,
                scale: 1.0,
                primary: true,
            }]
        }

        fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
            let mut f = RawFrame::default();
            self.capture_into(display_id, &mut f)?;
            Ok(f)
        }

        fn capture_into(
            &mut self,
            _display_id: Option<&str>,
            out: &mut RawFrame,
        ) -> Result<CaptureStatus, CaptureError> {
            if !self.captured_once {
                self.captured_once = true;
                out.width = 320;
                out.height = 240;
                out.stride = 320 * 4;
                out.format = PixelFormat::Bgra;
                out.data = vec![99u8; 320 * 240 * 4];
                out.timestamp_ms = 1;
                Ok(CaptureStatus::Captured {
                    dirty_rects: vec![DirtyRect {
                        x: 0,
                        y: 0,
                        width: 320,
                        height: 240,
                    }],
                    frame_seq: 1,
                })
            } else {
                Ok(CaptureStatus::Unchanged)
            }
        }

        fn backend_name(&self) -> &'static str {
            "static-mock"
        }
    }

    #[tokio::test]
    async fn static_screen_new_subscriber_receives_initial_frame_without_race() {
        let dir = tempfile::tempdir().unwrap();
        let store =
            HostStore::for_testing(dir.path().to_path_buf(), vec![dir.path().to_path_buf()]);
        let hub = Arc::new(RemoteHub::with_components(
            store,
            Some(Box::new(StaticCapturer {
                captured_once: false,
            })),
            Box::new(MockInputInjector::default()),
        ));

        let bucket = StreamQualitySettings::default().bucket_for(CodecKind::TileDelta);
        let mut sub1 = hub
            .coord
            .subscribe("static-1".into(), CodecKind::TileDelta, bucket);
        let pkt1 = tokio::time::timeout(Duration::from_secs(2), sub1.rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(pkt1.is_keyframe);

        // Screen is now completely static (CaptureStatus::Unchanged); 2nd viewer joins same worker.
        for _ in 0..5 {
            let mut sub2 = hub
                .coord
                .subscribe("static-1".into(), CodecKind::TileDelta, bucket);
            let pkt2 = tokio::time::timeout(Duration::from_secs(2), sub2.rx.recv())
                .await
                .expect("2nd viewer must receive initial keyframe on static screen")
                .unwrap();
            assert!(pkt2.is_keyframe);
        }
    }

    #[tokio::test]
    async fn set_viewer_role_only_grants_lock_in_single_lock_policy() {
        let (_dir, hub, _events) = test_hub_with_mock_injector();
        hub.set_policy(ArbitrationPolicy::Shared);
        hub.register_session(RegisterSessionParams {
            session_id: "s-shared".into(),
            device_id: "d-1".into(),
            auth_device_id: None,
            device_name: "Shared Viewer".into(),
            os: OsKind::Linux,
            transport: "ws-tile".into(),
            display_id: "headless-1".into(),
            ctrl_tx: None,
            abort_notify: Arc::new(Notify::new()),
            stopped: Arc::new(AtomicBool::new(false)),
            negotiated: true,
        });

        let summary = hub
            .set_viewer_role("s-shared", InputRole::Controller, Some(true))
            .unwrap();
        assert!(summary.lock_holder_session_id.is_none());
        assert!(!summary.viewers[0].has_input_lock);
    }

    #[test]
    fn smart_auto_transport_prefers_hw_h264_or_tile_on_sw_cpu() {
        // Auto + HW H.264 -> WsH264
        assert_eq!(
            resolve_ws_transport_with_hw(TransportMode::Auto, true, true, true),
            (true, CodecKind::H264, "ws-h264")
        );
        // Auto + SW-only CPU + supports_tile -> WsTile (20x faster & lossless 4:4:4)
        assert_eq!(
            resolve_ws_transport_with_hw(TransportMode::Auto, true, true, false),
            (true, CodecKind::TileDelta, "ws-tile")
        );
        // Auto + SW-only CPU + no tile -> WsH264
        assert_eq!(
            resolve_ws_transport_with_hw(TransportMode::Auto, true, false, false),
            (true, CodecKind::H264, "ws-h264")
        );
        // Auto + neither -> WsMjpeg
        assert_eq!(
            resolve_ws_transport_with_hw(TransportMode::Auto, false, false, false),
            (true, CodecKind::Jpeg, "ws-mjpeg")
        );
        // Explicit modes honored strictly even without HW H.264
        assert_eq!(
            resolve_ws_transport_with_hw(TransportMode::WsH264, true, true, false),
            (true, CodecKind::H264, "ws-h264")
        );
        assert_eq!(
            resolve_ws_transport_with_hw(TransportMode::WsTile, true, true, true),
            (true, CodecKind::TileDelta, "ws-tile")
        );
        assert_eq!(
            resolve_ws_transport_with_hw(TransportMode::WsMjpeg, true, true, true),
            (true, CodecKind::Jpeg, "ws-mjpeg")
        );
    }

    #[test]
    fn relayed_offers_need_a_trusted_signature_for_this_host_and_offer() {
        use link_protocol::{DeviceIdentity, TrustedDevice};
        let dir = tempfile::tempdir().unwrap();
        let store = HostStore::load_or_init(Some(dir.path().to_path_buf())).unwrap();
        let phone = DeviceIdentity::generate();
        store.trusted_devices.write().unwrap().push(TrustedDevice {
            device_id: phone.device_id.clone(),
            name: "Phone".into(),
            os: OsKind::Android,
            public_key_b64: phone.public_key_b64.clone(),
            fingerprint: String::new(),
            created_at: 0,
            last_seen: 0,
            view_only: true,
        });
        let host = store.identity.device_id.clone();
        let sign = |who: &DeviceIdentity, host: &str, sdp: &str| {
            who.sign_challenge(&relay_offer_challenge(host, sdp))
                .unwrap()
        };
        let check = |sdp: &str, id: Option<&str>, sig: Option<&str>| {
            authenticate_relay_offer(&store, sdp, id, sig)
        };
        let id = Some(phone.device_id.as_str());

        let good = sign(&phone, &host, "sdp-1");
        assert!(check("sdp-1", id, Some(&good)).unwrap().view_only);
        assert!(check("sdp-1", None, None).is_none(), "unsigned");
        assert!(check("sdp-1", id, None).is_none(), "id only");
        assert!(check("sdp-2", id, Some(&good)).is_none(), "other offer");
        let elsewhere = sign(&phone, "dev-other-host", "sdp-1");
        assert!(check("sdp-1", id, Some(&elsewhere)).is_none(), "other host");
        let stranger = sign(&DeviceIdentity::generate(), &host, "sdp-1");
        assert!(check("sdp-1", id, Some(&stranger)).is_none(), "other key");
    }
}
