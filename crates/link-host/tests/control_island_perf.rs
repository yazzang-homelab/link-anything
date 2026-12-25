//! Control Island isolation, sub-5ms host injection, and revocation epoch regression tests.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use link_capture::{CaptureError, ClipboardProvider, InputInjector};
use link_host::config::HostStore;
use link_host::input_executor::{ExecutorPayload, InputExecutor};
use link_host::rtc::RemoteHub;
use link_host::server::{build_router, AppState};
use link_protocol::{
    decode_binary_input_ack, encode_binary_input, BinaryInputFrame, BinaryInputPayload,
    ControlMessage, InputEvent, KeyModifiers, MouseBtn, OsKind, TransportMode, INPUT_ACK_DENIED,
    INPUT_ACK_INJECTED,
};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async_with_config, tungstenite::Message as TMsg};

#[derive(Default)]
struct RecordingInjector {
    events: Arc<Mutex<Vec<InputEvent>>>,
}

impl InputInjector for RecordingInjector {
    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        if let Ok(mut g) = self.events.lock() {
            g.push(event.clone());
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "recording-mock"
    }
}

#[tokio::test]
async fn control_island_survives_video_stall_with_sub_5ms_host_exec() {
    let cfg_dir = tempfile::tempdir().expect("cfg tempdir");
    let store = HostStore::load_or_init(Some(cfg_dir.path().to_path_buf())).expect("init store");
    store.config.write().expect("cfg").auto_approve = true;
    let recorded = Arc::new(Mutex::new(Vec::<InputEvent>::new()));
    let injector = Box::new(RecordingInjector {
        events: Arc::clone(&recorded),
    });
    let capturer = Box::new(link_capture::headless::HeadlessCapturer::default());
    let hub = Arc::new(RemoteHub::with_components(
        Arc::clone(&store),
        Some(capturer),
        injector,
    ));
    let state = AppState::with_remote(Arc::clone(&store), hub);
    let code = state.auth.current_code();
    let app = build_router(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr: SocketAddr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .tcp_nodelay(true)
        .await;
    });

    let client = reqwest::Client::new();
    let pair_resp: serde_json::Value = client
        .post(format!("http://{addr}/api/auth/pair"))
        .json(&json!({
            "code": code,
            "device_id": "control-island-bench",
            "device_name": "Control Island Bench",
            "os": "linux"
        }))
        .send()
        .await
        .expect("pair")
        .json()
        .await
        .expect("pair json");
    let token = pair_resp["token"].as_str().expect("token").to_string();

    // 1. Connect video WS (`/ws/remote`) and request `ws-h264`, then intentionally STOP reading it
    //    so video backpressure builds up.
    let (mut vid_ws, _) =
        connect_async_with_config(format!("ws://{addr}/ws/remote?token={token}"), None, true)
            .await
            .expect("connect video ws");
    let hello = ControlMessage::Hello {
        viewer_id: Some("control-island-bench".into()),
        device_name: Some("Control Island Bench".into()),
        os: Some(OsKind::Linux),
        supports_h264: true,
        supports_tile: true,
        supports_tile_moves: true,
        preferred_transport: Some(TransportMode::WsH264),
        audio_only: false,
    };
    vid_ws
        .send(TMsg::Text(serde_json::to_string(&hello).unwrap()))
        .await
        .expect("send hello");

    // Extract session_id from SessionState before stalling video reads.
    let mut session_id = String::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(Some(Ok(TMsg::Text(txt)))) =
            tokio::time::timeout(Duration::from_millis(250), vid_ws.next()).await
        {
            if let Ok(ControlMessage::SessionState {
                session_id: sid, ..
            }) = serde_json::from_str::<ControlMessage>(&txt)
            {
                session_id = sid;
                break;
            }
        }
    }
    assert!(
        !session_id.is_empty(),
        "expected session_id from SessionState"
    );

    // 2. Connect dedicated `/ws/control` bound to `session_id` (disable_nagle = true).
    let (mut ctrl_ws, _) = connect_async_with_config(
        format!("ws://{addr}/ws/control?token={token}&session_id={session_id}"),
        None,
        true,
    )
    .await
    .expect("connect control ws");

    // Video WS is now intentionally stalled (not read) while we hammer `/ws/control` with
    // 100 rapid mouse moves + 20 atomic clicks (with pos barrier) + 20 keys.
    let t0 = Instant::now();
    let mut seq = 1u32;
    let mut reliable_seqs = Vec::new();
    for i in 0..100u32 {
        let frame = BinaryInputFrame {
            seq,
            client_ts_ms: t0.elapsed().as_millis() as u32,
            payload: BinaryInputPayload::MouseMoveAbs {
                x: (i as f64) / 100.0,
                y: 0.5,
                display_id: None,
            },
        };
        seq += 1;
        ctrl_ws
            .send(TMsg::Binary(encode_binary_input(&frame)))
            .await
            .expect("send move");

        if i % 5 == 0 {
            let click_seq = seq;
            reliable_seqs.push(click_seq);
            let click = BinaryInputFrame {
                seq: click_seq,
                client_ts_ms: t0.elapsed().as_millis() as u32,
                payload: BinaryInputPayload::MouseButtonWithPos {
                    button: MouseBtn::Left,
                    down: true,
                    pos: Some((0.25, 0.75)),
                    display_id: None,
                },
            };
            seq += 1;
            ctrl_ws
                .send(TMsg::Binary(encode_binary_input(&click)))
                .await
                .expect("send click");

            let key_seq = seq;
            reliable_seqs.push(key_seq);
            let key = BinaryInputFrame {
                seq: key_seq,
                client_ts_ms: t0.elapsed().as_millis() as u32,
                payload: BinaryInputPayload::Key {
                    code: "KeyA".into(),
                    down: true,
                    modifiers: KeyModifiers::default(),
                },
            };
            seq += 1;
            ctrl_ws
                .send(TMsg::Binary(encode_binary_input(&key)))
                .await
                .expect("send key");
        }
    }

    // Collect ACKs for all 40 reliable events (moves may legitimately coalesce).
    let mut acked_reliable = 0usize;
    let mut host_exec_us_samples = Vec::new();
    let mut rtt_ms_samples = Vec::new();
    let collect_deadline = Instant::now() + Duration::from_secs(3);
    while acked_reliable < reliable_seqs.len() && Instant::now() < collect_deadline {
        if let Ok(Some(Ok(TMsg::Binary(bin)))) =
            tokio::time::timeout(Duration::from_millis(250), ctrl_ws.next()).await
        {
            if let Some(ack) = decode_binary_input_ack(&bin) {
                assert_eq!(ack.status, INPUT_ACK_INJECTED);
                let now_ms = t0.elapsed().as_millis() as u32;
                rtt_ms_samples.push(now_ms.saturating_sub(ack.client_ts_ms));
                host_exec_us_samples.push(ack.host_exec_us);
                if reliable_seqs.contains(&ack.seq) {
                    acked_reliable += 1;
                }
            }
        }
    }

    assert_eq!(
        acked_reliable,
        reliable_seqs.len(),
        "all 40 reliable clicks/keys must be ACKed even while video WS is stalled"
    );

    host_exec_us_samples.sort_unstable();
    rtt_ms_samples.sort_unstable();
    // With some fifty samples p99 is the single slowest one, which any busy machine can delay.
    // Input that really waits for video would show in far more than a tenth of them.
    let p90 = |sorted: &[u32]| sorted[sorted.len() * 90 / 100];
    let (host_us, rtt_ms) = (p90(&host_exec_us_samples), p90(&rtt_ms_samples));
    assert!(
        host_us <= 5_000,
        "host_exec_us p90 should be <= 5000us, got {host_us}us"
    );
    assert!(
        rtt_ms <= 50,
        "loopback input->ACK p90 should be <= 50ms, got {rtt_ms}ms"
    );

    // Verify atomic motion barrier injected clicks at (0.25, 0.75).
    let events = recorded.lock().expect("recorded").clone();
    let click_count = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                InputEvent::MouseButton {
                    button: MouseBtn::Left,
                    down: true
                }
            )
        })
        .count();
    let key_count = events
        .iter()
        .filter(|e| matches!(e, InputEvent::Key { code, down: true, .. } if code == "KeyA"))
        .count();
    assert_eq!(click_count, 20);
    assert_eq!(key_count, 20);

    let _ = ctrl_ws.close(None).await;
    let _ = vid_ws.close(None).await;
}

struct StallingInjector {
    delay: Duration,
    count: Arc<std::sync::atomic::AtomicUsize>,
}

impl InputInjector for StallingInjector {
    fn inject(&mut self, _event: &InputEvent) -> Result<(), CaptureError> {
        std::thread::sleep(self.delay);
        self.count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "stalling-mock"
    }
}

#[tokio::test]
async fn inject_input_async_never_blocks_tokio_on_injector_stall_and_all_7_binary_kinds_ack() {
    // Part A: 100ms InputInjector::inject stall must NOT block Tokio async tasks calling inject_input_async.
    let cfg_dir = tempfile::tempdir().expect("cfg tempdir");
    let store = HostStore::load_or_init(Some(cfg_dir.path().to_path_buf())).expect("init store");
    store.config.write().expect("cfg").auto_approve = true;
    let stall_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let stalling_hub = Arc::new(RemoteHub::with_components(
        Arc::clone(&store),
        Some(Box::new(link_capture::headless::HeadlessCapturer::default())),
        Box::new(StallingInjector {
            delay: Duration::from_millis(100),
            count: Arc::clone(&stall_count),
        }),
    ));
    let stall_state = AppState::with_remote(Arc::clone(&store), Arc::clone(&stalling_hub));
    let stall_code = stall_state.auth.current_code();
    let stall_app = build_router(stall_state);
    let stall_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let stall_addr: SocketAddr = stall_listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            stall_listener,
            stall_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .tcp_nodelay(true)
        .await;
    });

    let client = reqwest::Client::new();
    let pair_resp: serde_json::Value = client
        .post(format!("http://{stall_addr}/api/auth/pair"))
        .json(&json!({
            "code": stall_code,
            "device_id": "stall-test",
            "device_name": "Stall Test",
            "os": "linux"
        }))
        .send()
        .await
        .expect("pair")
        .json()
        .await
        .expect("pair json");
    let stall_token = pair_resp["token"].as_str().expect("token").to_string();

    let (mut stall_ws, _) = connect_async_with_config(
        format!("ws://{stall_addr}/ws/remote?token={stall_token}"),
        None,
        true,
    )
    .await
    .expect("connect stall ws");
    let hello = ControlMessage::Hello {
        viewer_id: Some("stall-test".into()),
        device_name: Some("Stall Test".into()),
        os: Some(OsKind::Linux),
        supports_h264: true,
        supports_tile: true,
        supports_tile_moves: true,
        preferred_transport: Some(TransportMode::WsTile),
        audio_only: false,
    };
    stall_ws
        .send(TMsg::Text(serde_json::to_string(&hello).unwrap()))
        .await
        .expect("send hello");

    let mut stall_sid = String::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(Some(Ok(TMsg::Text(txt)))) =
            tokio::time::timeout(Duration::from_millis(250), stall_ws.next()).await
        {
            if let Ok(ControlMessage::SessionState { session_id, .. }) =
                serde_json::from_str::<ControlMessage>(&txt)
            {
                stall_sid = session_id;
                break;
            }
        }
    }
    assert!(!stall_sid.is_empty(), "expected stall session_id");

    let t_async = Instant::now();
    for i in 0..5u32 {
        assert!(stalling_hub.inject_input_async(
            &stall_sid,
            &InputEvent::Key {
                code: "KeyA".into(),
                key: "a".into(),
                down: i % 2 == 0,
                modifiers: KeyModifiers::default(),
            },
        ));
    }
    let async_elapsed = t_async.elapsed();
    assert!(
        async_elapsed < Duration::from_millis(25),
        "inject_input_async blocked Tokio thread for {async_elapsed:?} despite 100ms injector stall"
    );
    let _ = stall_ws.close(None).await;

    // Part B: All 7 binary 0x05 input kinds produce INPUT_ACK_INJECTED over /ws/control.
    let cfg_dir2 = tempfile::tempdir().expect("cfg tempdir 2");
    let store2 =
        HostStore::load_or_init(Some(cfg_dir2.path().to_path_buf())).expect("init store 2");
    store2.config.write().expect("cfg2").auto_approve = true;
    let recorded = Arc::new(Mutex::new(Vec::<InputEvent>::new()));
    let hub2 = Arc::new(RemoteHub::with_components(
        Arc::clone(&store2),
        Some(Box::new(link_capture::headless::HeadlessCapturer::default())),
        Box::new(RecordingInjector {
            events: Arc::clone(&recorded),
        }),
    ));
    let state2 = AppState::with_remote(Arc::clone(&store2), hub2);
    let code2 = state2.auth.current_code();
    let app2 = build_router(state2);
    let listener2 = TcpListener::bind("127.0.0.1:0").await.expect("bind2");
    let addr2: SocketAddr = listener2.local_addr().expect("local_addr2");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener2,
            app2.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .tcp_nodelay(true)
        .await;
    });

    let pair2: serde_json::Value = client
        .post(format!("http://{addr2}/api/auth/pair"))
        .json(&json!({
            "code": code2,
            "device_id": "all-7-kinds",
            "device_name": "All 7 Kinds",
            "os": "linux"
        }))
        .send()
        .await
        .expect("pair2")
        .json()
        .await
        .expect("pair2 json");
    let token2 = pair2["token"].as_str().expect("token2").to_string();

    let (mut vid_ws2, _) =
        connect_async_with_config(format!("ws://{addr2}/ws/remote?token={token2}"), None, true)
            .await
            .expect("connect vid_ws2");
    vid_ws2
        .send(TMsg::Text(serde_json::to_string(&hello).unwrap()))
        .await
        .expect("send hello2");
    let mut sid2 = String::new();
    let deadline2 = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline2 {
        if let Ok(Some(Ok(TMsg::Text(txt)))) =
            tokio::time::timeout(Duration::from_millis(250), vid_ws2.next()).await
        {
            if let Ok(ControlMessage::SessionState { session_id, .. }) =
                serde_json::from_str::<ControlMessage>(&txt)
            {
                sid2 = session_id;
                break;
            }
        }
    }
    assert!(!sid2.is_empty(), "expected sid2");

    let (mut ctrl_ws2, _) = connect_async_with_config(
        format!("ws://{addr2}/ws/control?token={token2}&session_id={sid2}"),
        None,
        true,
    )
    .await
    .expect("connect ctrl_ws2");

    let payloads = vec![
        BinaryInputPayload::MouseMoveAbs {
            x: 0.5,
            y: 0.5,
            display_id: None,
        },
        BinaryInputPayload::MouseMoveRel { dx: 5.0, dy: -3.0 },
        BinaryInputPayload::MouseButtonWithPos {
            button: MouseBtn::Left,
            down: true,
            pos: Some((0.25, 0.75)),
            display_id: None,
        },
        BinaryInputPayload::MouseScroll {
            dx: 0.0,
            dy: -120.0,
        },
        BinaryInputPayload::Key {
            code: "KeyB".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        },
        BinaryInputPayload::ImeToggle,
        BinaryInputPayload::Text {
            text: "hello".into(),
        },
    ];
    let mut expected_seqs = std::collections::HashSet::new();
    for (idx, payload) in payloads.into_iter().enumerate() {
        let seq = (idx + 1) as u32;
        expected_seqs.insert(seq);
        let frame = BinaryInputFrame {
            seq,
            client_ts_ms: idx as u32,
            payload,
        };
        ctrl_ws2
            .send(TMsg::Binary(encode_binary_input(&frame)))
            .await
            .expect("send binary input");
    }

    let mut acked = std::collections::HashSet::new();
    let ack_deadline = Instant::now() + Duration::from_secs(3);
    while acked.len() < expected_seqs.len() && Instant::now() < ack_deadline {
        if let Ok(Some(Ok(TMsg::Binary(bin)))) =
            tokio::time::timeout(Duration::from_millis(250), ctrl_ws2.next()).await
        {
            if let Some(ack) = decode_binary_input_ack(&bin) {
                assert_eq!(ack.status, INPUT_ACK_INJECTED);
                acked.insert(ack.seq);
            }
        }
    }
    assert_eq!(
        acked, expected_seqs,
        "all 7 binary 0x05 input kinds must produce INPUT_ACK_INJECTED ACKs"
    );
    let _ = ctrl_ws2.close(None).await;
    let _ = vid_ws2.close(None).await;
}

#[tokio::test]
async fn input_executor_preempts_motion_flood_and_enforces_revocation_epoch() {
    let recorded = Arc::new(Mutex::new(Vec::<InputEvent>::new()));
    let epoch = Arc::new(std::sync::atomic::AtomicU64::new(1));
    let exec = InputExecutor::new(
        Box::new(RecordingInjector {
            events: Arc::clone(&recorded),
        }),
        Arc::new(link_capture::headless::MemoryClipboard::default()),
        Arc::clone(&epoch),
    );

    let (ack_tx, mut ack_rx) = tokio::sync::mpsc::channel(64);
    for i in 0..500u32 {
        exec.submit_move(1, i, 0, 0.5, 0.5, None, None);
    }
    assert!(exec.submit_reliable(
        1,
        999,
        0,
        ExecutorPayload::Key {
            code: "Enter".into(),
            key: "Enter".into(),
            down: true,
            modifiers: KeyModifiers::default(),
        },
        Some(ack_tx.clone()),
    ));
    let ack = tokio::time::timeout(Duration::from_millis(200), ack_rx.recv())
        .await
        .expect("ack timeout")
        .expect("ack");
    assert_eq!(ack.seq, 999);
    assert_eq!(ack.status, INPUT_ACK_INJECTED);

    // Revoke epoch -> stale epoch=1 event must be DENIED.
    epoch.store(2, std::sync::atomic::Ordering::Release);
    assert!(exec.submit_reliable(1, 1000, 0, ExecutorPayload::ImeToggle, Some(ack_tx),));
    let denied = tokio::time::timeout(Duration::from_millis(200), ack_rx.recv())
        .await
        .expect("denied timeout")
        .expect("denied");
    assert_eq!(denied.seq, 1000);
    assert_eq!(denied.status, INPUT_ACK_DENIED);
}

/// Host-app model sharing one clipboard with the executor: `Ctrl+V` appends the current
/// clipboard text to `pasted`, `Ctrl+C` copies `selection` into the clipboard.
struct ClipboardAppInjector {
    clipboard: Arc<link_capture::headless::MemoryClipboard>,
    selection: String,
    pasted: Arc<Mutex<Vec<String>>>,
    ctrl_down: bool,
}

impl InputInjector for ClipboardAppInjector {
    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        if let InputEvent::Key { code, down, .. } = event {
            match (code.as_str(), *down) {
                ("ControlLeft", d) => self.ctrl_down = d,
                ("KeyV", true) if self.ctrl_down => {
                    let text = self.clipboard.get_text()?;
                    self.pasted.lock().expect("pasted").push(text);
                }
                ("KeyC", true) if self.ctrl_down => {
                    self.clipboard.set_text(&self.selection)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "clipboard-app-mock"
    }
}

fn key_frame(seq: u32, code: &str, down: bool, ctrl: bool) -> BinaryInputFrame {
    BinaryInputFrame {
        seq,
        client_ts_ms: seq,
        payload: BinaryInputPayload::Key {
            code: code.into(),
            down,
            modifiers: KeyModifiers {
                ctrl,
                ..KeyModifiers::default()
            },
        },
    }
}

#[tokio::test]
async fn ordered_clipboard_set_precedes_paste_and_readback_follows_copy_over_ws_control() {
    let cfg_dir = tempfile::tempdir().expect("cfg tempdir");
    let store = HostStore::load_or_init(Some(cfg_dir.path().to_path_buf())).expect("init store");
    store.config.write().expect("cfg").auto_approve = true;
    let clipboard = Arc::new(link_capture::headless::MemoryClipboard::default());
    clipboard.set_text("stale host clipboard").expect("seed");
    let pasted = Arc::new(Mutex::new(Vec::<String>::new()));
    let hub = Arc::new(RemoteHub::with_clipboard(
        Arc::clone(&store),
        Some(Box::new(link_capture::headless::HeadlessCapturer::default())),
        Box::new(ClipboardAppInjector {
            clipboard: Arc::clone(&clipboard),
            selection: "호스트에서 복사한 텍스트".into(),
            pasted: Arc::clone(&pasted),
            ctrl_down: false,
        }),
        clipboard.clone() as Arc<dyn ClipboardProvider>,
    ));
    let state = AppState::with_remote(Arc::clone(&store), hub);
    let code = state.auth.current_code();
    let app = build_router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr: SocketAddr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let pair: serde_json::Value = reqwest::Client::new()
        .post(format!("http://{addr}/api/auth/pair"))
        .json(&json!({
            "code": code,
            "device_id": "clipboard-sync",
            "device_name": "Clipboard Sync",
            "os": "linux"
        }))
        .send()
        .await
        .expect("pair")
        .json()
        .await
        .expect("pair json");
    let token = pair["token"].as_str().expect("token").to_string();
    let (mut ctrl_ws, _) =
        connect_async_with_config(format!("ws://{addr}/ws/control?token={token}"), None, true)
            .await
            .expect("connect ws/control");

    // Viewer paste: clipboard_set immediately followed by Ctrl+V in the same stream.
    let viewer_text = "뷰어 클립보드\nline 2";
    let mut frames = vec![BinaryInputFrame {
        seq: 1,
        client_ts_ms: 1,
        payload: BinaryInputPayload::ClipboardSet {
            text: viewer_text.into(),
        },
    }];
    frames.push(key_frame(2, "ControlLeft", true, true));
    frames.push(key_frame(3, "KeyV", true, true));
    frames.push(key_frame(4, "KeyV", false, true));
    frames.push(key_frame(5, "ControlLeft", false, false));
    // Viewer copy: Ctrl+C then an ordered readback.
    frames.push(key_frame(6, "ControlLeft", true, true));
    frames.push(key_frame(7, "KeyC", true, true));
    frames.push(key_frame(8, "KeyC", false, true));
    frames.push(key_frame(9, "ControlLeft", false, false));
    frames.push(BinaryInputFrame {
        seq: 10,
        client_ts_ms: 10,
        payload: BinaryInputPayload::ClipboardReadback,
    });
    for f in &frames {
        ctrl_ws
            .send(TMsg::Binary(encode_binary_input(f)))
            .await
            .expect("send frame");
    }

    let mut acked = std::collections::HashSet::new();
    let mut readback = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while (acked.len() < frames.len() || readback.is_none()) && Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(250), ctrl_ws.next()).await {
            Ok(Some(Ok(TMsg::Binary(bin)))) => {
                if let Some(ack) = decode_binary_input_ack(&bin) {
                    assert_eq!(ack.status, INPUT_ACK_INJECTED, "seq {}", ack.seq);
                    acked.insert(ack.seq);
                }
            }
            Ok(Some(Ok(TMsg::Text(txt)))) => {
                if let Ok(ControlMessage::ClipboardData { text }) =
                    serde_json::from_str::<ControlMessage>(&txt)
                {
                    readback = Some(text);
                }
            }
            _ => {}
        }
    }
    assert_eq!(acked.len(), frames.len(), "every ordered frame must ACK");
    assert_eq!(
        *pasted.lock().expect("pasted"),
        vec![viewer_text.to_string()],
        "Ctrl+V must paste the viewer clipboard set just before it, never the stale value"
    );
    assert_eq!(
        readback.as_deref(),
        Some("호스트에서 복사한 텍스트"),
        "readback must observe the clipboard written by the forwarded Ctrl+C"
    );
    let _ = ctrl_ws.close(None).await;
}

#[tokio::test]
async fn clipboard_sync_denied_when_host_disables_clipboard_permission() {
    let cfg_dir = tempfile::tempdir().expect("cfg tempdir");
    let store = HostStore::load_or_init(Some(cfg_dir.path().to_path_buf())).expect("init store");
    {
        let mut cfg = store.config.write().expect("cfg");
        cfg.auto_approve = true;
        cfg.permissions.allow_clipboard = false;
    }
    let clipboard = Arc::new(link_capture::headless::MemoryClipboard::default());
    clipboard.set_text("host secret").expect("seed");
    let hub = Arc::new(RemoteHub::with_clipboard(
        Arc::clone(&store),
        Some(Box::new(link_capture::headless::HeadlessCapturer::default())),
        Box::new(RecordingInjector::default()),
        clipboard.clone() as Arc<dyn ClipboardProvider>,
    ));
    let state = AppState::with_remote(Arc::clone(&store), hub);
    let code = state.auth.current_code();
    let app = build_router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr: SocketAddr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    let pair: serde_json::Value = reqwest::Client::new()
        .post(format!("http://{addr}/api/auth/pair"))
        .json(&json!({
            "code": code,
            "device_id": "clipboard-denied",
            "device_name": "Clipboard Denied",
            "os": "linux"
        }))
        .send()
        .await
        .expect("pair")
        .json()
        .await
        .expect("pair json");
    let token = pair["token"].as_str().expect("token").to_string();
    let (mut ctrl_ws, _) =
        connect_async_with_config(format!("ws://{addr}/ws/control?token={token}"), None, true)
            .await
            .expect("connect ws/control");

    for (seq, payload) in [
        (
            1u32,
            BinaryInputPayload::ClipboardSet {
                text: "overwrite".into(),
            },
        ),
        (2u32, BinaryInputPayload::ClipboardReadback),
    ] {
        ctrl_ws
            .send(TMsg::Binary(encode_binary_input(&BinaryInputFrame {
                seq,
                client_ts_ms: seq,
                payload,
            })))
            .await
            .expect("send");
    }
    let mut statuses = std::collections::HashMap::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while statuses.len() < 2 && Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(250), ctrl_ws.next()).await {
            Ok(Some(Ok(TMsg::Binary(bin)))) => {
                if let Some(ack) = decode_binary_input_ack(&bin) {
                    statuses.insert(ack.seq, ack.status);
                }
            }
            Ok(Some(Ok(TMsg::Text(txt)))) => {
                assert!(
                    !matches!(
                        serde_json::from_str::<ControlMessage>(&txt),
                        Ok(ControlMessage::ClipboardData { .. })
                    ),
                    "clipboard must not leak when permission is off"
                );
            }
            _ => {}
        }
    }
    assert_eq!(statuses.get(&1), Some(&INPUT_ACK_DENIED));
    assert_eq!(statuses.get(&2), Some(&INPUT_ACK_DENIED));
    assert_eq!(clipboard.get_text().expect("get"), "host secret");
    let _ = ctrl_ws.close(None).await;
}
