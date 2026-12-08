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
}

/// Control messages sent over WebRTC DataChannel (`control`) or WebSocket text frames.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMessage {
    Input(InputEvent),
    SelectDisplay {
        id: String,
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
    },
    DisplaysUpdated {
        displays: Vec<DisplayInfo>,
    },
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
            },
        ];

        for msg in msgs {
            let json = serde_json::to_string(&msg).expect("serialize");
            let parsed: ControlMessage = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(msg, parsed);
        }
    }

    #[test]
    fn signaling_message_serde_roundtrip() {
        let msg = SignalingMessage::Offer {
            room_code: "1234567890".into(),
            target_id: Some("viewer-1".into()),
            sdp: "v=0\r\n".into(),
        };
        let json = serde_json::to_string(&msg).expect("serialize");
        let back: SignalingMessage = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(msg, back);
    }
}
