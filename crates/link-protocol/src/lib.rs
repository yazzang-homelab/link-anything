//! Shared protocol types, cryptographic identity helpers, and subtitle converters
//! for `link-anything`.

pub mod auth;
pub mod input_wire;
pub mod messages;
pub mod subtitles;

pub use auth::{
    format_pairing_code, generate_challenge, generate_pairing_code, normalize_pairing_code,
    DeviceIdentity, PublicDeviceIdentity,
};
pub use input_wire::*;
pub use messages::*;
pub use subtitles::{ass_to_vtt, convert_subtitle_to_vtt, srt_to_vtt};

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("invalid base64 payload: {0}")]
    InvalidBase64(#[from] base64::DecodeError),
    #[error("invalid ed25519 key material: {0}")]
    InvalidKey(String),
    #[error("invalid signature format: {0}")]
    InvalidSignature(String),
    #[error("unsupported subtitle format: {0}")]
    UnsupportedSubtitleFormat(String),
}
