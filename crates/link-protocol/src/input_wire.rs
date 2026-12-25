//! Compact binary input wire format (`0x05` Client→Host input frames, `0x06` Host→Client ACKs).
//!
//! Designed for ultra-low-latency control over dedicated `/ws/control` (or WebRTC DataChannels):
//! - Fixed 10-byte header: `[magic=0x05, kind, seq_be: u32, client_ts_ms_be: u32]`
//! - Quantized `u16` normalized coordinates (`0..=65535`) for 15-byte moves & 17-byte atomic clicks
//! - `MouseButtonWithPos` carries exact click coordinates (Motion Barrier) so clicks never land
//!   at a stale pointer position even under aggressive motion coalescing.
//! - `ClipboardSet` / `ClipboardReadback` travel in the same ordered stream as keys, so a viewer-side
//!   paste lands on the host clipboard before the forwarded `Ctrl+V`, and a host clipboard
//!   readback is only scheduled after the forwarded `Ctrl+C` was injected.

use crate::messages::{InputEvent, KeyModifiers, MouseBtn};

pub const INPUT_WIRE_MAGIC: u8 = 0x05;
pub const INPUT_ACK_MAGIC: u8 = 0x06;

pub const INPUT_ACK_INJECTED: u8 = 0;
pub const INPUT_ACK_DENIED: u8 = 1;
pub const INPUT_ACK_FAILED: u8 = 2;

const KIND_MOUSE_MOVE_ABS: u8 = 1;
const KIND_MOUSE_MOVE_REL: u8 = 2;
const KIND_MOUSE_BUTTON_WITH_POS: u8 = 3;
const KIND_MOUSE_SCROLL: u8 = 4;
const KIND_KEY: u8 = 5;
const KIND_IME_TOGGLE: u8 = 6;
const KIND_TEXT: u8 = 7;
const KIND_CLIPBOARD_SET: u8 = 8;
const KIND_CLIPBOARD_READBACK: u8 = 9;

/// Upper bound for clipboard text carried in one binary `ClipboardSet` frame.
pub const MAX_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum BinaryInputPayload {
    MouseMoveAbs {
        x: f64,
        y: f64,
        display_id: Option<String>,
    },
    MouseMoveRel {
        dx: f64,
        dy: f64,
    },
    MouseButtonWithPos {
        button: MouseBtn,
        down: bool,
        pos: Option<(f64, f64)>,
        display_id: Option<String>,
    },
    MouseScroll {
        dx: f64,
        dy: f64,
    },
    Key {
        code: String,
        down: bool,
        modifiers: KeyModifiers,
    },
    ImeToggle,
    Text {
        text: String,
    },
    /// Replace the host clipboard text before any later input in this stream is injected.
    ClipboardSet {
        text: String,
    },
    /// Read the host clipboard back once every earlier input in this stream (typically a
    /// forwarded copy/cut shortcut) was injected; the host replies with `clipboard_data`.
    ClipboardReadback,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BinaryInputFrame {
    pub seq: u32,
    pub client_ts_ms: u32,
    pub payload: BinaryInputPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BinaryInputAck {
    pub status: u8,
    pub seq: u32,
    pub client_ts_ms: u32,
    pub host_exec_us: u32,
}

#[inline]
fn quantize_norm(v: f64) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

#[inline]
fn dequantize_norm(v: u16) -> f64 {
    f64::from(v) / 65535.0
}

#[inline]
fn encode_btn(b: MouseBtn) -> u8 {
    match b {
        MouseBtn::Left => 0,
        MouseBtn::Right => 1,
        MouseBtn::Middle => 2,
    }
}

#[inline]
fn decode_btn(b: u8) -> Option<MouseBtn> {
    match b {
        0 => Some(MouseBtn::Left),
        1 => Some(MouseBtn::Right),
        2 => Some(MouseBtn::Middle),
        _ => None,
    }
}

#[inline]
fn encode_mods(m: KeyModifiers) -> u8 {
    let mut bits = 0u8;
    if m.ctrl {
        bits |= 0x01;
    }
    if m.alt {
        bits |= 0x02;
    }
    if m.shift {
        bits |= 0x04;
    }
    if m.meta {
        bits |= 0x08;
    }
    bits
}

#[inline]
fn decode_mods(bits: u8) -> KeyModifiers {
    KeyModifiers {
        ctrl: (bits & 0x01) != 0,
        alt: (bits & 0x02) != 0,
        shift: (bits & 0x04) != 0,
        meta: (bits & 0x08) != 0,
    }
}

pub fn encode_binary_input(frame: &BinaryInputFrame) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    out.push(INPUT_WIRE_MAGIC);
    let kind = match &frame.payload {
        BinaryInputPayload::MouseMoveAbs { .. } => KIND_MOUSE_MOVE_ABS,
        BinaryInputPayload::MouseMoveRel { .. } => KIND_MOUSE_MOVE_REL,
        BinaryInputPayload::MouseButtonWithPos { .. } => KIND_MOUSE_BUTTON_WITH_POS,
        BinaryInputPayload::MouseScroll { .. } => KIND_MOUSE_SCROLL,
        BinaryInputPayload::Key { .. } => KIND_KEY,
        BinaryInputPayload::ImeToggle => KIND_IME_TOGGLE,
        BinaryInputPayload::Text { .. } => KIND_TEXT,
        BinaryInputPayload::ClipboardSet { .. } => KIND_CLIPBOARD_SET,
        BinaryInputPayload::ClipboardReadback => KIND_CLIPBOARD_READBACK,
    };
    out.push(kind);
    out.extend_from_slice(&frame.seq.to_be_bytes());
    out.extend_from_slice(&frame.client_ts_ms.to_be_bytes());

    match &frame.payload {
        BinaryInputPayload::MouseMoveAbs { x, y, display_id } => {
            out.extend_from_slice(&quantize_norm(*x).to_be_bytes());
            out.extend_from_slice(&quantize_norm(*y).to_be_bytes());
            if let Some(id) = display_id.as_deref() {
                let b = id.as_bytes();
                let len = b.len().min(255);
                out.push(len as u8);
                out.extend_from_slice(&b[..len]);
            } else {
                out.push(0);
            }
        }
        BinaryInputPayload::MouseMoveRel { dx, dy } => {
            out.extend_from_slice(&(*dx as f32).to_be_bytes());
            out.extend_from_slice(&(*dy as f32).to_be_bytes());
        }
        BinaryInputPayload::MouseButtonWithPos {
            button,
            down,
            pos,
            display_id,
        } => {
            out.push(encode_btn(*button));
            out.push(u8::from(*down));
            if let Some((x, y)) = pos {
                out.push(1);
                out.extend_from_slice(&quantize_norm(*x).to_be_bytes());
                out.extend_from_slice(&quantize_norm(*y).to_be_bytes());
            } else {
                out.push(0);
                out.extend_from_slice(&0u16.to_be_bytes());
                out.extend_from_slice(&0u16.to_be_bytes());
            }
            if let Some(id) = display_id.as_deref() {
                let b = id.as_bytes();
                let len = b.len().min(255);
                out.push(len as u8);
                out.extend_from_slice(&b[..len]);
            } else {
                out.push(0);
            }
        }
        BinaryInputPayload::MouseScroll { dx, dy } => {
            out.extend_from_slice(&(*dx as f32).to_be_bytes());
            out.extend_from_slice(&(*dy as f32).to_be_bytes());
        }
        BinaryInputPayload::Key {
            code,
            down,
            modifiers,
        } => {
            out.push(u8::from(*down));
            out.push(encode_mods(*modifiers));
            let b = code.as_bytes();
            let len = b.len().min(255);
            out.push(len as u8);
            out.extend_from_slice(&b[..len]);
        }
        BinaryInputPayload::ImeToggle => {}
        BinaryInputPayload::Text { text } => {
            let b = text.as_bytes();
            let len = b.len().min(u16::MAX as usize);
            out.extend_from_slice(&(len as u16).to_be_bytes());
            out.extend_from_slice(&b[..len]);
        }
        BinaryInputPayload::ClipboardSet { text } => {
            let b = text.as_bytes();
            let len = b.len().min(MAX_CLIPBOARD_BYTES);
            out.extend_from_slice(&(len as u32).to_be_bytes());
            out.extend_from_slice(&b[..len]);
        }
        BinaryInputPayload::ClipboardReadback => {}
    }

    out
}

pub fn decode_binary_input(data: &[u8]) -> Option<BinaryInputFrame> {
    if data.len() < 10 || data[0] != INPUT_WIRE_MAGIC {
        return None;
    }
    let kind = data[1];
    let seq = u32::from_be_bytes(data[2..6].try_into().ok()?);
    let client_ts_ms = u32::from_be_bytes(data[6..10].try_into().ok()?);
    let body = &data[10..];

    let payload = match kind {
        KIND_MOUSE_MOVE_ABS => {
            if body.len() < 5 {
                return None;
            }
            let x = dequantize_norm(u16::from_be_bytes(body[0..2].try_into().ok()?));
            let y = dequantize_norm(u16::from_be_bytes(body[2..4].try_into().ok()?));
            let dlen = body[4] as usize;
            if body.len() < 5 + dlen {
                return None;
            }
            let display_id = if dlen > 0 {
                Some(std::str::from_utf8(&body[5..5 + dlen]).ok()?.to_string())
            } else {
                None
            };
            BinaryInputPayload::MouseMoveAbs { x, y, display_id }
        }
        KIND_MOUSE_MOVE_REL => {
            if body.len() < 8 {
                return None;
            }
            let dx = f32::from_be_bytes(body[0..4].try_into().ok()?) as f64;
            let dy = f32::from_be_bytes(body[4..8].try_into().ok()?) as f64;
            BinaryInputPayload::MouseMoveRel { dx, dy }
        }
        KIND_MOUSE_BUTTON_WITH_POS => {
            if body.len() < 8 {
                return None;
            }
            let button = decode_btn(body[0])?;
            let down = body[1] != 0;
            let has_pos = body[2] != 0;
            let x = dequantize_norm(u16::from_be_bytes(body[3..5].try_into().ok()?));
            let y = dequantize_norm(u16::from_be_bytes(body[5..7].try_into().ok()?));
            let dlen = body[7] as usize;
            if body.len() < 8 + dlen {
                return None;
            }
            let display_id = if dlen > 0 {
                Some(std::str::from_utf8(&body[8..8 + dlen]).ok()?.to_string())
            } else {
                None
            };
            BinaryInputPayload::MouseButtonWithPos {
                button,
                down,
                pos: has_pos.then_some((x, y)),
                display_id,
            }
        }
        KIND_MOUSE_SCROLL => {
            if body.len() < 8 {
                return None;
            }
            let dx = f32::from_be_bytes(body[0..4].try_into().ok()?) as f64;
            let dy = f32::from_be_bytes(body[4..8].try_into().ok()?) as f64;
            BinaryInputPayload::MouseScroll { dx, dy }
        }
        KIND_KEY => {
            if body.len() < 3 {
                return None;
            }
            let down = body[0] != 0;
            let modifiers = decode_mods(body[1]);
            let clen = body[2] as usize;
            if body.len() < 3 + clen {
                return None;
            }
            let code = std::str::from_utf8(&body[3..3 + clen]).ok()?.to_string();
            BinaryInputPayload::Key {
                code,
                down,
                modifiers,
            }
        }
        KIND_IME_TOGGLE => BinaryInputPayload::ImeToggle,
        KIND_TEXT => {
            if body.len() < 2 {
                return None;
            }
            let tlen = u16::from_be_bytes(body[0..2].try_into().ok()?) as usize;
            if body.len() < 2 + tlen {
                return None;
            }
            let text = std::str::from_utf8(&body[2..2 + tlen]).ok()?.to_string();
            BinaryInputPayload::Text { text }
        }
        KIND_CLIPBOARD_SET => {
            if body.len() < 4 {
                return None;
            }
            let tlen = u32::from_be_bytes(body[0..4].try_into().ok()?) as usize;
            if tlen > MAX_CLIPBOARD_BYTES || body.len() < 4 + tlen {
                return None;
            }
            let text = std::str::from_utf8(&body[4..4 + tlen]).ok()?.to_string();
            BinaryInputPayload::ClipboardSet { text }
        }
        KIND_CLIPBOARD_READBACK => BinaryInputPayload::ClipboardReadback,
        _ => return None,
    };

    Some(BinaryInputFrame {
        seq,
        client_ts_ms,
        payload,
    })
}

pub fn encode_binary_input_ack(ack: &BinaryInputAck) -> [u8; 14] {
    let mut out = [0u8; 14];
    out[0] = INPUT_ACK_MAGIC;
    out[1] = ack.status;
    out[2..6].copy_from_slice(&ack.seq.to_be_bytes());
    out[6..10].copy_from_slice(&ack.client_ts_ms.to_be_bytes());
    out[10..14].copy_from_slice(&ack.host_exec_us.to_be_bytes());
    out
}

pub fn decode_binary_input_ack(data: &[u8]) -> Option<BinaryInputAck> {
    if data.len() < 14 || data[0] != INPUT_ACK_MAGIC {
        return None;
    }
    Some(BinaryInputAck {
        status: data[1],
        seq: u32::from_be_bytes(data[2..6].try_into().ok()?),
        client_ts_ms: u32::from_be_bytes(data[6..10].try_into().ok()?),
        host_exec_us: u32::from_be_bytes(data[10..14].try_into().ok()?),
    })
}

impl From<&InputEvent> for BinaryInputPayload {
    fn from(ev: &InputEvent) -> Self {
        match ev {
            InputEvent::MouseMoveAbs { x, y, display_id } => Self::MouseMoveAbs {
                x: *x,
                y: *y,
                display_id: display_id.clone(),
            },
            InputEvent::MouseMoveRel { dx, dy } => Self::MouseMoveRel { dx: *dx, dy: *dy },
            InputEvent::MouseButton { button, down } => Self::MouseButtonWithPos {
                button: *button,
                down: *down,
                pos: None,
                display_id: None,
            },
            InputEvent::MouseScroll { dx, dy } => Self::MouseScroll { dx: *dx, dy: *dy },
            InputEvent::Key {
                code,
                down,
                modifiers,
                ..
            } => Self::Key {
                code: code.clone(),
                down: *down,
                modifiers: *modifiers,
            },
            InputEvent::Text { text } => Self::Text { text: text.clone() },
            InputEvent::ImeToggle => Self::ImeToggle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_input_roundtrip_all_variants_and_compact_sizes() {
        let move_frame = BinaryInputFrame {
            seq: 42,
            client_ts_ms: 123456,
            payload: BinaryInputPayload::MouseMoveAbs {
                x: 0.5,
                y: 0.25,
                display_id: None,
            },
        };
        let encoded_move = encode_binary_input(&move_frame);
        assert_eq!(encoded_move.len(), 15);
        let decoded_move = decode_binary_input(&encoded_move).expect("decode move");
        assert_eq!(decoded_move.seq, 42);
        assert_eq!(decoded_move.client_ts_ms, 123456);
        if let BinaryInputPayload::MouseMoveAbs { x, y, display_id } = decoded_move.payload {
            assert!((x - 0.5).abs() < 0.0001);
            assert!((y - 0.25).abs() < 0.0001);
            assert_eq!(display_id, None);
        } else {
            panic!("wrong payload");
        }

        let click_frame = BinaryInputFrame {
            seq: 43,
            client_ts_ms: 123460,
            payload: BinaryInputPayload::MouseButtonWithPos {
                button: MouseBtn::Right,
                down: true,
                pos: Some((0.75, 0.125)),
                display_id: Some("win-display1".into()),
            },
        };
        let encoded_click = encode_binary_input(&click_frame);
        assert_eq!(encoded_click.len(), 18 + "win-display1".len());
        let decoded_click = decode_binary_input(&encoded_click).expect("decode click");
        if let BinaryInputPayload::MouseButtonWithPos {
            button,
            down,
            pos,
            display_id,
        } = decoded_click.payload
        {
            assert_eq!(button, MouseBtn::Right);
            assert!(down);
            let (px, py) = pos.expect("pos present");
            assert!((px - 0.75).abs() < 0.0001);
            assert!((py - 0.125).abs() < 0.0001);
            assert_eq!(display_id.as_deref(), Some("win-display1"));
        } else {
            panic!("wrong click payload");
        }

        let key_frame = BinaryInputFrame {
            seq: 44,
            client_ts_ms: 123470,
            payload: BinaryInputPayload::Key {
                code: "KeyA".into(),
                down: true,
                modifiers: KeyModifiers {
                    ctrl: true,
                    alt: false,
                    shift: true,
                    meta: false,
                },
            },
        };
        let decoded_key =
            decode_binary_input(&encode_binary_input(&key_frame)).expect("decode key");
        assert_eq!(decoded_key, key_frame);

        let scroll_frame = BinaryInputFrame {
            seq: 45,
            client_ts_ms: 123480,
            payload: BinaryInputPayload::MouseScroll { dx: 0.0, dy: -3.5 },
        };
        let decoded_scroll =
            decode_binary_input(&encode_binary_input(&scroll_frame)).expect("decode scroll");
        assert_eq!(decoded_scroll, scroll_frame);

        let ime_frame = BinaryInputFrame {
            seq: 46,
            client_ts_ms: 123490,
            payload: BinaryInputPayload::ImeToggle,
        };
        assert_eq!(encode_binary_input(&ime_frame).len(), 10);
        assert_eq!(
            decode_binary_input(&encode_binary_input(&ime_frame)),
            Some(ime_frame)
        );

        let text_frame = BinaryInputFrame {
            seq: 47,
            client_ts_ms: 123500,
            payload: BinaryInputPayload::Text {
                text: "한글 입력!".into(),
            },
        };
        assert_eq!(
            decode_binary_input(&encode_binary_input(&text_frame)),
            Some(text_frame)
        );

        // Clipboard payloads use a u32 length so multi-line pastes above 64 KiB survive intact.
        let big = "클립보드 줄\n".repeat(8_000);
        assert!(big.len() > u16::MAX as usize);
        let clip_set = BinaryInputFrame {
            seq: 48,
            client_ts_ms: 123510,
            payload: BinaryInputPayload::ClipboardSet { text: big },
        };
        assert_eq!(
            decode_binary_input(&encode_binary_input(&clip_set)),
            Some(clip_set)
        );
        let clip_get = BinaryInputFrame {
            seq: 49,
            client_ts_ms: 123520,
            payload: BinaryInputPayload::ClipboardReadback,
        };
        let raw_get = encode_binary_input(&clip_get);
        assert_eq!(raw_get.len(), 10);
        assert_eq!(raw_get[1], 9);
        assert_eq!(decode_binary_input(&raw_get), Some(clip_get));
    }

    #[test]
    fn clipboard_set_rejects_truncated_and_oversized_lengths() {
        let mut raw = encode_binary_input(&BinaryInputFrame {
            seq: 1,
            client_ts_ms: 2,
            payload: BinaryInputPayload::ClipboardSet { text: "abc".into() },
        });
        assert_eq!(raw[1], 8);
        raw.pop();
        assert_eq!(decode_binary_input(&raw), None);

        let mut oversized = vec![INPUT_WIRE_MAGIC, 8, 0, 0, 0, 1, 0, 0, 0, 2];
        oversized.extend_from_slice(&((MAX_CLIPBOARD_BYTES as u32) + 1).to_be_bytes());
        assert_eq!(decode_binary_input(&oversized), None);
    }

    /// Bytes produced by the web client's `encodeBinaryClipboard` (web/src/rtc.ts); pins the shared
    /// wire contract between the TypeScript encoder and this decoder.
    #[test]
    fn decodes_web_client_clipboard_frames() {
        let set = [
            0x05, 0x08, 0, 0, 0, 7, 0, 0, 0, 42, 0, 0, 0, 4, 0xed, 0x95, 0x9c, b'a',
        ];
        assert_eq!(
            decode_binary_input(&set),
            Some(BinaryInputFrame {
                seq: 7,
                client_ts_ms: 42,
                payload: BinaryInputPayload::ClipboardSet {
                    text: "한a".into()
                },
            })
        );
        let get = [0x05, 0x09, 0, 0, 0, 8, 0, 0, 0, 43];
        assert_eq!(
            decode_binary_input(&get),
            Some(BinaryInputFrame {
                seq: 8,
                client_ts_ms: 43,
                payload: BinaryInputPayload::ClipboardReadback,
            })
        );
    }

    #[test]
    fn binary_input_ack_roundtrip_and_rejects_malformed() {
        let ack = BinaryInputAck {
            status: INPUT_ACK_INJECTED,
            seq: 99,
            client_ts_ms: 555_123,
            host_exec_us: 420,
        };
        let raw = encode_binary_input_ack(&ack);
        assert_eq!(raw.len(), 14);
        assert_eq!(decode_binary_input_ack(&raw), Some(ack));

        assert_eq!(decode_binary_input(&[]), None);
        assert_eq!(
            decode_binary_input(&[0x03, 1, 0, 0, 0, 1, 0, 0, 0, 1]),
            None
        );
        assert_eq!(decode_binary_input_ack(&[0x06, 0, 0]), None);
    }
}
