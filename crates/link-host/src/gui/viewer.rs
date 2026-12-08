use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use link_protocol::{ControlMessage, FileListResponse, HostInfo, KeyModifiers, StreamStats};
use serde_json::json;
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::{connect_async_tls_with_config, tungstenite::Message as TMsg};

use crate::client_cli::{
    parse_api_json, poll_pair_status_once, submit_pair_request, try_ed25519_login,
};
use crate::config::{default_home_dir, HostStore};

#[derive(Clone)]
pub struct DecodedFrame {
    pub image: egui::ColorImage,
    pub seq: u64,
}

#[derive(Debug, Clone)]
pub enum ViewerPhase {
    Disconnected,
    Connecting(String),
    WaitingApproval { request_id: String },
    Connected(HostInfo),
    Error(String),
}

pub struct RemoteSessionHandle {
    pub phase: Arc<Mutex<ViewerPhase>>,
    pub latest_frame: Arc<Mutex<Option<DecodedFrame>>>,
    pub stats: Arc<Mutex<Option<StreamStats>>>,
    pub clipboard_from_host: Arc<Mutex<Option<String>>>,
    pub control_tx: mpsc::UnboundedSender<ControlMessage>,
    pub base_url: String,
    pub token: Arc<Mutex<Option<String>>>,
    pub shutdown: Arc<AtomicBool>,
    notify_stop: Arc<Notify>,
}

impl RemoteSessionHandle {
    pub fn send_control(&self, msg: ControlMessage) {
        let _ = self.control_tx.send(msg);
    }

    pub fn disconnect(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.notify_stop.notify_waiters();
    }

    pub fn current_token(&self) -> Option<String> {
        self.token.lock().ok().and_then(|g| g.clone())
    }
}

impl Drop for RemoteSessionHandle {
    fn drop(&mut self) {
        self.disconnect();
    }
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

pub(crate) fn build_http_client(timeout_secs: u64) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .danger_accept_invalid_certs(true)
        .build()?)
}

pub fn connect_remote_session(
    rt: &tokio::runtime::Runtime,
    ctx: egui::Context,
    store: Arc<HostStore>,
    raw_target: String,
    code: String,
) -> Result<RemoteSessionHandle> {
    let base_url = normalize_target_url(&raw_target)?;
    let (control_tx, mut control_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let phase = Arc::new(Mutex::new(ViewerPhase::Connecting(base_url.clone())));
    let latest_frame = Arc::new(Mutex::new(None));
    let stats = Arc::new(Mutex::new(None));
    let clipboard_from_host = Arc::new(Mutex::new(None));
    let token_slot = Arc::new(Mutex::new(None));
    let shutdown = Arc::new(AtomicBool::new(false));
    let notify_stop = Arc::new(Notify::new());

    let handle = RemoteSessionHandle {
        phase: Arc::clone(&phase),
        latest_frame: Arc::clone(&latest_frame),
        stats: Arc::clone(&stats),
        clipboard_from_host: Arc::clone(&clipboard_from_host),
        control_tx,
        base_url: base_url.clone(),
        token: Arc::clone(&token_slot),
        shutdown: Arc::clone(&shutdown),
        notify_stop: Arc::clone(&notify_stop),
    };

    rt.spawn(async move {
        let client = match build_http_client(15) {
            Ok(c) => c,
            Err(e) => {
                set_phase(&phase, ViewerPhase::Error(e.to_string()), &ctx);
                return;
            }
        };

        let auth_res =
            authenticate_viewer(&client, &base_url, &store, &code, &phase, &shutdown, &ctx).await;

        let session_token = match auth_res {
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
            .get(format!("{base_url}/api/host"))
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

        if let Ok(mut g) = token_slot.lock() {
            *g = Some(session_token.clone());
        }
        set_phase(&phase, ViewerPhase::Connected(host_info), &ctx);

        let ws_url = to_ws_url(&base_url, &session_token);
        let connector = ws_url
            .starts_with("wss://")
            .then(crate::tls::self_signed_ws_connector);
        let ws_stream = match connect_async_tls_with_config(&ws_url, None, false, connector).await {
            Ok((ws, _)) => ws,
            Err(e) => {
                set_phase(
                    &phase,
                    ViewerPhase::Error(format!("WebSocket connection failed: {e}")),
                    &ctx,
                );
                return;
            }
        };

        let (mut ws_tx, mut ws_rx) = ws_stream.split();
        let pending_jpeg: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
        let decode_busy = Arc::new(AtomicBool::new(false));
        let frame_seq = Arc::new(AtomicU64::new(0));

        loop {
            if shutdown.load(Ordering::Relaxed) {
                let _ = ws_tx.close().await;
                break;
            }

            tokio::select! {
                _ = notify_stop.notified() => {
                    let _ = ws_tx.close().await;
                    break;
                }
                maybe_ctrl = control_rx.recv() => {
                    let Some(ctrl) = maybe_ctrl else {
                        break;
                    };
                    if let Ok(txt) = serde_json::to_string(&ctrl) {
                        if ws_tx.send(TMsg::Text(txt)).await.is_err() {
                            if !shutdown.load(Ordering::Relaxed) {
                                set_phase(&phase, ViewerPhase::Error("원격 제어 채널이 끊어졌습니다".into()), &ctx);
                            }
                            break;
                        }
                    }
                }
                maybe_msg = ws_rx.next() => {
                    match maybe_msg {
                        Some(Ok(TMsg::Binary(bin))) => {
                            if bin.len() > 13 && bin[0] == 0x01 {
                                if let Ok(mut slot) = pending_jpeg.lock() {
                                    *slot = Some(bin[13..].to_vec());
                                }
                                spawn_jpeg_decoder(
                                    &pending_jpeg,
                                    &decode_busy,
                                    &latest_frame,
                                    &frame_seq,
                                    &shutdown,
                                    &ctx,
                                );
                            }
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
                                    _ => {}
                                }
                            }
                        }
                        Some(Ok(TMsg::Close(_))) | None => {
                            if !shutdown.load(Ordering::Relaxed) {
                                set_phase(&phase, ViewerPhase::Error("호스트와의 연결이 종료되었습니다".into()), &ctx);
                            }
                            break;
                        }
                        Some(Err(e)) => {
                            if !shutdown.load(Ordering::Relaxed) {
                                set_phase(&phase, ViewerPhase::Error(format!("스트림 오류: {e}")), &ctx);
                            }
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }
    });

    Ok(handle)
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

fn spawn_jpeg_decoder(
    pending_jpeg: &Arc<Mutex<Option<Vec<u8>>>>,
    decode_busy: &Arc<AtomicBool>,
    latest_frame: &Arc<Mutex<Option<DecodedFrame>>>,
    frame_seq: &Arc<AtomicU64>,
    shutdown: &Arc<AtomicBool>,
    ctx: &egui::Context,
) {
    if decode_busy.swap(true, Ordering::AcqRel) {
        return;
    }

    let pending = Arc::clone(pending_jpeg);
    let busy = Arc::clone(decode_busy);
    let out_frame = Arc::clone(latest_frame);
    let seq_ctr = Arc::clone(frame_seq);
    let stop_flag = Arc::clone(shutdown);
    let ui_ctx = ctx.clone();

    tokio::task::spawn_blocking(move || {
        loop {
            if stop_flag.load(Ordering::Relaxed) {
                break;
            }
            let next_bytes = pending.lock().ok().and_then(|mut g| g.take());
            let Some(jpeg_bytes) = next_bytes else {
                busy.store(false, Ordering::Release);
                // Check once more to avoid racing with a producer between take() and store(false).
                let raced = pending.lock().ok().and_then(|mut g| g.take());
                if let Some(more) = raced {
                    if busy.swap(true, Ordering::AcqRel) {
                        if let Ok(mut g) = pending.lock() {
                            *g = Some(more);
                        }
                        break;
                    }
                    decode_and_publish(&more, &out_frame, &seq_ctr, &ui_ctx);
                    continue;
                }
                break;
            };
            decode_and_publish(&jpeg_bytes, &out_frame, &seq_ctr, &ui_ctx);
        }
    });
}

fn decode_and_publish(
    jpeg_bytes: &[u8],
    latest_frame: &Arc<Mutex<Option<DecodedFrame>>>,
    frame_seq: &Arc<AtomicU64>,
    ctx: &egui::Context,
) {
    let Ok(img) = image::load_from_memory_with_format(jpeg_bytes, image::ImageFormat::Jpeg) else {
        return;
    };
    let rgba = img.to_rgba8();
    let w = rgba.width();
    let h = rgba.height();
    let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
    let seq = frame_seq.fetch_add(1, Ordering::Relaxed) + 1;
    if let Ok(mut g) = latest_frame.lock() {
        *g = Some(DecodedFrame { image: color, seq });
    }
    ctx.request_repaint();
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
) -> Result<FileListResponse> {
    let client = build_http_client(20)?;
    let mut req = client
        .get(format!("{base_url}/api/files/list"))
        .bearer_auth(&token);
    if let Some(p) = path.filter(|s| !s.is_empty()) {
        req = req.query(&[("path", p)]);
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
    let client = build_http_client(300)?;
    let resp = client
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
    let bytes = resp.bytes().await?;

    let download_dir = default_home_dir().join("Downloads").join("link-anything");
    tokio::fs::create_dir_all(&download_dir).await?;
    let safe_name = sanitize_download_name(&filename);
    let target = unique_destination(&download_dir, &safe_name);
    tokio::fs::write(&target, &bytes).await?;
    Ok(target)
}

pub async fn create_remote_folder(
    base_url: String,
    token: String,
    dir: String,
    name: String,
) -> Result<()> {
    let client = build_http_client(15)?;
    let resp = client
        .post(format!("{base_url}/api/files/mkdir"))
        .bearer_auth(&token)
        .json(&json!({ "dir": dir, "name": name }))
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
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn maps_egui_keys_to_web_codes() {
        assert_eq!(egui_key_to_web_code(egui::Key::A), Some("KeyA"));
        assert_eq!(egui_key_to_web_code(egui::Key::Num5), Some("Digit5"));
        assert_eq!(egui_key_to_web_code(egui::Key::Enter), Some("Enter"));
        assert_eq!(egui_key_to_web_code(egui::Key::F12), Some("F12"));
        assert_eq!(egui_key_to_web_code(egui::Key::Backtick), Some("Backquote"));
        assert_eq!(egui_key_to_web_code(egui::Key::F24), None);
    }
}
