use serde::{Deserialize, Serialize};

/// Operating system or viewer platform identifier.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OsKind {
    Linux,
    MacOs,
    Windows,
    Ios,
    Android,
    Web,
    Other,
}

impl OsKind {
    pub fn current_host() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Other
        }
    }
}

/// Metadata describing an individual monitor/display on the host.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub scale: f32,
    pub primary: bool,
}

/// Runtime capabilities detected on the host machine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostCapabilities {
    pub os: OsKind,
    pub capture_backend: String,
    pub input_backend: String,
    pub audio_available: bool,
    pub clipboard_available: bool,
    pub webrtc_h264: bool,
    pub ffmpeg_available: bool,
    pub hw_encoders: Vec<String>,
}

/// Host-side feature permission flags editable by the host owner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostPermissions {
    pub allow_remote: bool,
    pub allow_files: bool,
    pub allow_file_write: bool,
    pub allow_clipboard: bool,
    pub allow_audio: bool,
}

impl Default for HostPermissions {
    fn default() -> Self {
        Self {
            allow_remote: true,
            allow_files: true,
            allow_file_write: false,
            allow_clipboard: true,
            allow_audio: true,
        }
    }
}

/// Public summary of a host returned after authentication or discovery.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostInfo {
    pub host_id: String,
    pub name: String,
    pub version: String,
    pub os: OsKind,
    pub displays: Vec<DisplayInfo>,
    pub capabilities: HostCapabilities,
    pub permissions: HostPermissions,
    /// The device asking may watch and read, but not control the computer or change anything.
    #[serde(default)]
    pub view_only: bool,
}

/// Stream quality preset selectable from any viewer.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum QualityPreset {
    #[default]
    Auto,
    Crisp,
    Balanced,
    Low,
}

/// Active media transport mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum TransportMode {
    #[default]
    Auto,
    WebRtc,
    WsMjpeg,
    WsH264,
    WsTile,
}

/// Input control role assigned to a connected viewer session.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum InputRole {
    #[default]
    Controller,
    ViewOnly,
}

/// Multi-viewer input arbitration policy enforced by the host.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ArbitrationPolicy {
    #[default]
    Shared,
    SingleLock,
    HostPriority,
}

/// Live telemetry and input state for a single connected viewer session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ViewerSessionInfo {
    pub session_id: String,
    pub device_id: String,
    pub device_name: String,
    pub os: OsKind,
    pub transport: String,
    pub display_id: String,
    pub role: InputRole,
    pub has_input_lock: bool,
    pub fps: f32,
    pub bitrate_kbps: u32,
    pub rtt_ms: Option<u32>,
    pub dropped_frames: u64,
    pub connected_at: i64,
    pub last_input_at: Option<i64>,
}

/// Host-wide summary of active viewer sessions, arbitration policy, and media backends.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HostSessionSummary {
    pub policy: ArbitrationPolicy,
    pub lock_holder_session_id: Option<String>,
    pub encoder_backend: String,
    pub capture_backend: String,
    pub viewers: Vec<ViewerSessionInfo>,
}

/// WebSocket signaling protocol exchanged directly or via `link-relay`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SignalingMessage {
    RegisterHost {
        code: String,
        host_id: String,
        host_name: String,
        public_key: String,
    },
    HostRegistered {
        code: String,
        session_id: String,
    },
    JoinRoom {
        code: String,
        viewer_id: String,
        viewer_name: String,
        public_key: String,
    },
    PeerJoined {
        room_code: String,
        peer_id: String,
        viewer_name: String,
        public_key: String,
    },
    Offer {
        room_code: String,
        target_id: Option<String>,
        sdp: String,
        /// Trusted device making the offer. Hosts refuse relayed offers that are not signed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device_id: Option<String>,
        /// Ed25519 signature over [`crate::auth::relay_offer_challenge`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature_b64: Option<String>,
    },
    Answer {
        room_code: String,
        target_id: Option<String>,
        sdp: String,
    },
    IceCandidate {
        room_code: String,
        target_id: Option<String>,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_m_line_index: Option<u16>,
    },
    RelayError {
        code: String,
        message: String,
    },
    Ping {
        ts: u64,
    },
    Pong {
        ts: u64,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MouseBtn {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct KeyModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// Input event forwarded from viewer to host.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InputEvent {
    /// Normalized absolute pointer position (`0.0..=1.0`) relative to `display_id`.
    MouseMoveAbs {
        x: f64,
        y: f64,
        display_id: Option<String>,
    },
    /// Relative mouse delta in logical pixels.
    MouseMoveRel {
        dx: f64,
        dy: f64,
    },
    MouseButton {
        button: MouseBtn,
        down: bool,
    },
    MouseScroll {
        dx: f64,
        dy: f64,
    },
    Key {
        code: String,
        key: String,
        down: bool,
        #[serde(default)]
        modifiers: KeyModifiers,
    },
    Text {
        text: String,
    },
    /// Explicitly toggles Han/Yeong (Korean/English IME).
    ImeToggle,
}

/// Live stream telemetry sent from host to viewer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StreamStats {
    pub transport: String,
    pub fps: f32,
    pub bitrate_kbps: u32,
    pub width: u32,
    pub height: u32,
    pub rtt_ms: Option<u32>,
    pub dropped_frames: u64,
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default)]
    pub encoder_backend: Option<String>,
    #[serde(default)]
    pub encode_ms: Option<f32>,
}

/// Whether the host can show its screen right now, and if not, why.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureState {
    #[default]
    Live,
    /// The computer is locked. Its screen can be captured only after someone unlocks it.
    Locked,
    /// Someone at the computer has to answer its screen-sharing question.
    AwaitingPermission,
    /// Screen sharing was refused at the computer.
    Denied,
    /// Capturing failed for another reason; the host keeps trying.
    Unavailable,
}

/// Why the host closed a viewer's session. The viewer must not reconnect on its own after these.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionEndReason {
    /// The owner disconnected this viewer.
    Kicked,
    /// The device was removed from the trusted list and has to pair again.
    Revoked,
    /// Remote control was turned off on the host.
    RemoteDisabled,
}

/// Control messages sent over WebRTC DataChannel (`control`) or WebSocket text frames.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMessage {
    /// Host -> viewer, right before the host closes the connection on purpose.
    SessionEnded {
        reason: SessionEndReason,
    },
    /// Host -> viewer: sent after `Hello` and whenever it changes.
    CaptureState {
        state: CaptureState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Hello {
        #[serde(default)]
        viewer_id: Option<String>,
        #[serde(default)]
        device_name: Option<String>,
        #[serde(default)]
        os: Option<OsKind>,
        #[serde(default)]
        supports_h264: bool,
        #[serde(default)]
        supports_tile: bool,
        /// Whether tiles may tell the viewer to move a part of the picture.
        #[serde(default)]
        supports_tile_moves: bool,
        #[serde(default)]
        preferred_transport: Option<TransportMode>,
        #[serde(default)]
        audio_only: bool,
    },
    Input(InputEvent),
    SelectDisplay {
        id: String,
    },
    DisplaySelected {
        id: String,
        width: u32,
        height: u32,
    },
    SetQuality {
        preset: QualityPreset,
        fps: Option<u32>,
        max_edge: Option<u32>,
        bitrate_kbps: Option<u32>,
    },
    RequestKeyframe,
    ClipboardSet {
        text: String,
    },
    ClipboardGet,
    ClipboardData {
        text: String,
    },
    SetAudio {
        enabled: bool,
    },
    ToggleIme,
    Stats(StreamStats),
    Ping {
        ts: u64,
    },
    Pong {
        ts: u64,
    },
    SwitchTransport {
        mode: TransportMode,
        #[serde(default)]
        audio_only: bool,
    },
    DisplaysUpdated {
        displays: Vec<DisplayInfo>,
    },
    SessionState {
        session_id: String,
        role: InputRole,
        policy: ArbitrationPolicy,
        lock_holder: Option<String>,
        active_display: String,
        encoder_backend: String,
        capture_backend: String,
        viewer_count: usize,
    },
    ViewersUpdated {
        summary: HostSessionSummary,
    },
    RequestInputControl,
    ReleaseInputControl,
}

/// File metadata returned by the File Explorer API.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ts: Option<i64>,
    pub mime: String,
    pub is_image: bool,
    pub is_video: bool,
    pub is_pdf: bool,
    pub is_text: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileListResponse {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FileEntry>,
    pub writable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FavoriteEntry {
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubtitleTrack {
    pub id: String,
    pub label: String,
    pub lang: String,
    pub path: String,
    pub format: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ResumeState {
    pub path: String,
    pub position_sec: f64,
    pub duration_sec: Option<f64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoItem {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub modified_ts: Option<i64>,
    pub extension: String,
    pub native_playable: bool,
    pub transmux_available: bool,
    pub subtitles: Vec<SubtitleTrack>,
    pub resume: Option<ResumeState>,
}

/// Trusted viewer device record persisted by the host.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustedDevice {
    pub device_id: String,
    pub name: String,
    pub os: OsKind,
    pub public_key_b64: String,
    pub fingerprint: String,
    pub created_at: i64,
    pub last_seen: i64,
    /// Set by the host: this device may watch, but not control, copy, change files or administer.
    #[serde(default)]
    pub view_only: bool,
}

/// Pending manual pairing approval request waiting on the host owner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingApproval {
    pub request_id: String,
    pub device_id: String,
    pub device_name: String,
    pub os: OsKind,
    pub remote_addr: String,
    pub created_at: i64,
}

/// LAN peer discovered via mDNS.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredHost {
    pub host_id: String,
    pub name: String,
    pub os: OsKind,
    pub addresses: Vec<String>,
    pub port: u16,
    pub tls: bool,
    pub version: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_message_serde_roundtrip() {
        let msgs = vec![
            ControlMessage::Input(InputEvent::MouseMoveAbs {
                x: 0.42,
                y: 0.75,
                display_id: Some("disp-0".into()),
            }),
            ControlMessage::Input(InputEvent::Key {
                code: "KeyA".into(),
                key: "a".into(),
                down: true,
                modifiers: KeyModifiers {
                    ctrl: true,
                    alt: false,
                    shift: false,
                    meta: false,
                },
            }),
            ControlMessage::Input(InputEvent::ImeToggle),
            ControlMessage::SetQuality {
                preset: QualityPreset::Crisp,
                fps: Some(60),
                max_edge: Some(1920),
                bitrate_kbps: Some(6000),
            },
            ControlMessage::SwitchTransport {
                mode: TransportMode::WebRtc,
                audio_only: false,
            },
            ControlMessage::SwitchTransport {
                mode: TransportMode::WsH264,
                audio_only: true,
            },
            ControlMessage::Hello {
                viewer_id: Some("viewer-1".into()),
                device_name: Some("Desktop Viewer".into()),
                os: Some(OsKind::Linux),
                supports_h264: true,
                supports_tile: true,
                supports_tile_moves: true,
                preferred_transport: Some(TransportMode::WsH264),
                audio_only: false,
            },
            ControlMessage::SessionState {
                session_id: "sess-1".into(),
                role: InputRole::Controller,
                policy: ArbitrationPolicy::SingleLock,
                lock_holder: Some("sess-1".into()),
                active_display: "disp-0".into(),
                encoder_backend: "openh264".into(),
                capture_backend: "x11-shm".into(),
                viewer_count: 2,
            },
            ControlMessage::ViewersUpdated {
                summary: HostSessionSummary {
                    policy: ArbitrationPolicy::HostPriority,
                    lock_holder_session_id: Some("sess-1".into()),
                    encoder_backend: "h264_nvenc".into(),
                    capture_backend: "windows-dxgi".into(),
                    viewers: vec![ViewerSessionInfo {
                        session_id: "sess-1".into(),
                        device_id: "dev-abc".into(),
                        device_name: "Laptop".into(),
                        os: OsKind::MacOs,
                        transport: "ws-h264".into(),
                        display_id: "disp-0".into(),
                        role: InputRole::ViewOnly,
                        has_input_lock: false,
                        fps: 60.0,
                        bitrate_kbps: 6000,
                        rtt_ms: Some(4),
                        dropped_frames: 0,
                        connected_at: 1_700_000_000,
                        last_input_at: Some(1_700_000_010),
                    }],
                },
            },
            ControlMessage::RequestInputControl,
            ControlMessage::ReleaseInputControl,
            ControlMessage::DisplaySelected {
                id: "disp-1".into(),
                width: 2560,
                height: 1440,
            },
            ControlMessage::Stats(StreamStats {
                transport: "ws-h264".into(),
                fps: 60.0,
                bitrate_kbps: 5800,
                width: 1920,
                height: 1080,
                rtt_ms: Some(3),
                dropped_frames: 1,
                codec: Some("h264".into()),
                encoder_backend: Some("h264_nvenc".into()),
                encode_ms: Some(1.8),
            }),
        ];

        for msg in msgs {
            let json = serde_json::to_string(&msg).expect("serialize");
            let parsed: ControlMessage = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(msg, parsed);
        }
    }

    #[test]
    fn transport_mode_and_arbitration_serde() {
        let modes = [
            (TransportMode::Auto, "\"auto\""),
            (TransportMode::WebRtc, "\"web-rtc\""),
            (TransportMode::WsMjpeg, "\"ws-mjpeg\""),
            (TransportMode::WsH264, "\"ws-h264\""),
            (TransportMode::WsTile, "\"ws-tile\""),
        ];
        for (mode, expected) in modes {
            let json = serde_json::to_string(&mode).expect("serialize mode");
            assert_eq!(json, expected);
            let parsed: TransportMode = serde_json::from_str(&json).expect("deserialize mode");
            assert_eq!(parsed, mode);
        }

        let roles = [
            (InputRole::Controller, "\"controller\""),
            (InputRole::ViewOnly, "\"view_only\""),
        ];
        for (role, expected) in roles {
            let json = serde_json::to_string(&role).expect("serialize role");
            assert_eq!(json, expected);
            let parsed: InputRole = serde_json::from_str(&json).expect("deserialize role");
            assert_eq!(parsed, role);
        }

        let policies = [
            (ArbitrationPolicy::Shared, "\"shared\""),
            (ArbitrationPolicy::SingleLock, "\"single_lock\""),
            (ArbitrationPolicy::HostPriority, "\"host_priority\""),
        ];
        for (policy, expected) in policies {
            let json = serde_json::to_string(&policy).expect("serialize policy");
            assert_eq!(json, expected);
            let parsed: ArbitrationPolicy =
                serde_json::from_str(&json).expect("deserialize policy");
            assert_eq!(parsed, policy);
        }
    }

    #[test]
    fn v0_1_1_backward_compatibility() {
        // SwitchTransport without audio_only field
        let legacy_switch = r#"{"type":"switch_transport","mode":"web-rtc"}"#;
        let parsed: ControlMessage =
            serde_json::from_str(legacy_switch).expect("deserialize legacy switch_transport");
        assert_eq!(
            parsed,
            ControlMessage::SwitchTransport {
                mode: TransportMode::WebRtc,
                audio_only: false,
            }
        );

        // StreamStats without codec, encoder_backend, encode_ms
        let legacy_stats = r#"{
            "transport": "ws-mjpeg",
            "fps": 29.5,
            "bitrate_kbps": 12400,
            "width": 1920,
            "height": 1080,
            "rtt_ms": 12,
            "dropped_frames": 3
        }"#;
        let parsed_stats: StreamStats =
            serde_json::from_str(legacy_stats).expect("deserialize legacy StreamStats");
        assert_eq!(
            parsed_stats,
            StreamStats {
                transport: "ws-mjpeg".into(),
                fps: 29.5,
                bitrate_kbps: 12400,
                width: 1920,
                height: 1080,
                rtt_ms: Some(12),
                dropped_frames: 3,
                codec: None,
                encoder_backend: None,
                encode_ms: None,
            }
        );

        // ControlMessage::Stats wrapping legacy StreamStats JSON
        let legacy_stats_msg = r#"{
            "type": "stats",
            "transport": "webrtc",
            "fps": 30.0,
            "bitrate_kbps": 4000,
            "width": 1280,
            "height": 720,
            "rtt_ms": null,
            "dropped_frames": 0
        }"#;
        let parsed_stats_msg: ControlMessage =
            serde_json::from_str(legacy_stats_msg).expect("deserialize legacy stats msg");
        assert_eq!(
            parsed_stats_msg,
            ControlMessage::Stats(StreamStats {
                transport: "webrtc".into(),
                fps: 30.0,
                bitrate_kbps: 4000,
                width: 1280,
                height: 720,
                rtt_ms: None,
                dropped_frames: 0,
                codec: None,
                encoder_backend: None,
                encode_ms: None,
            })
        );

        // Hello with minimal/defaulted fields
        let minimal_hello = r#"{"type":"hello"}"#;
        let parsed_hello: ControlMessage =
            serde_json::from_str(minimal_hello).expect("deserialize minimal hello");
        assert_eq!(
            parsed_hello,
            ControlMessage::Hello {
                viewer_id: None,
                device_name: None,
                os: None,
                supports_h264: false,
                supports_tile: false,
                supports_tile_moves: false,
                preferred_transport: None,
                audio_only: false,
            }
        );

        // Legacy DisplaysUpdated & SelectDisplay
        let legacy_select = r#"{"type":"select_display","id":"disp-0"}"#;
        let parsed_select: ControlMessage =
            serde_json::from_str(legacy_select).expect("deserialize select_display");
        assert_eq!(
            parsed_select,
            ControlMessage::SelectDisplay {
                id: "disp-0".into()
            }
        );
    }

    #[test]
    fn signaling_message_serde_roundtrip() {
        let msg = SignalingMessage::Offer {
            room_code: "1234567890".into(),
            target_id: Some("viewer-1".into()),
            sdp: "v=0\r\n".into(),
            device_id: None,
            signature_b64: None,
        };
        let json = serde_json::to_string(&msg).expect("serialize");
        let back: SignalingMessage = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(msg, back);
    }
}
