//! Self-hostable WebSocket rendezvous & WebRTC signaling relay for `link-anything`.

pub mod state;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{ConnectInfo, Extension, State, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use link_protocol::SignalingMessage;
use serde_json::json;
use tokio::sync::mpsc;
use tower_http::cors::CorsLayer;
use uuid::Uuid;

pub use state::{IceServerConfig, RelayConfig, RelayState};

/// Builds the Axum `Router` for a standalone or embedded `link-relay` server.
pub fn build_router(state: Arc<RelayState>) -> Router {
    let cleanup_state = Arc::clone(&state);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            cleanup_state.cleanup_expired();
        }
    });

    Router::new()
        .route("/health", get(health_handler))
        .route("/ice-config", get(ice_config_handler))
        .route("/ws/relay", get(ws_relay_handler))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

async fn health_handler(State(state): State<Arc<RelayState>>) -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "rooms": state.room_count(),
    }))
}

async fn ice_config_handler(State(state): State<Arc<RelayState>>) -> impl IntoResponse {
    Json(json!({
        "iceServers": state.ice_servers(),
    }))
}

async fn ws_relay_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> impl IntoResponse {
    let client_ip = extract_client_ip(&headers, connect_info.map(|c| c.0 .0));
    ws.max_message_size(MAX_SIGNALING_MESSAGE)
        .on_upgrade(move |socket| handle_relay_socket(socket, state, client_ip))
}

/// Session descriptions are a few kilobytes; the default limit is 64 MiB.
const MAX_SIGNALING_MESSAGE: usize = 256 * 1024;

/// `X-Forwarded-For` is believed only from a reverse proxy on this computer, and only the entry that
/// proxy added itself (the last one). Clients can send any value.
fn extract_client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> IpAddr {
    let peer_ip = peer
        .map(|s| s.ip().to_canonical())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    if !peer_ip.is_loopback() {
        return peer_ip;
    }
    headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .and_then(|last| last.trim().parse::<IpAddr>().ok())
        .unwrap_or(peer_ip)
}

#[derive(Clone)]
enum Role {
    Unbound,
    Host { code: String, host_id: String },
    Viewer { code: String, viewer_id: String },
}

async fn handle_relay_socket(socket: WebSocket, state: Arc<RelayState>, client_ip: IpAddr) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();

    let writer_task = tokio::spawn(async move {
        while let Some(txt) = out_rx.recv().await {
            if ws_tx.send(Message::Text(txt)).await.is_err() {
                break;
            }
        }
    });

    let mut role = Role::Unbound;

    while let Some(Ok(frame)) = ws_rx.next().await {
        let text = match frame {
            Message::Text(t) => t,
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) | Message::Binary(_) => continue,
        };

        let Ok(msg) = serde_json::from_str::<SignalingMessage>(&text) else {
            let err = SignalingMessage::RelayError {
                code: "bad_json".into(),
                message: "Invalid signaling JSON".into(),
            };
            let _ = out_tx.send(serde_json::to_string(&err).unwrap_or_default());
            continue;
        };

        match msg {
            SignalingMessage::Ping { ts } => {
                if let Role::Host { code, .. } = &role {
                    state.touch(code);
                }
                let pong = SignalingMessage::Pong { ts };
                let _ = out_tx.send(serde_json::to_string(&pong).unwrap_or_default());
            }
            SignalingMessage::RegisterHost {
                code,
                host_id,
                host_name,
                public_key,
            } => {
                match state.register_host(
                    &code,
                    host_id.clone(),
                    host_name,
                    public_key,
                    out_tx.clone(),
                ) {
                    Ok(norm_code) => {
                        role = Role::Host {
                            code: norm_code.clone(),
                            host_id,
                        };
                        let ack = SignalingMessage::HostRegistered {
                            code: norm_code,
                            session_id: Uuid::new_v4().to_string(),
                        };
                        let _ = out_tx.send(serde_json::to_string(&ack).unwrap_or_default());
                    }
                    Err(err_msg) => {
                        let _ = out_tx.send(serde_json::to_string(&err_msg).unwrap_or_default());
                    }
                }
            }
            SignalingMessage::JoinRoom {
                code,
                viewer_id,
                viewer_name,
                public_key,
            } => {
                match state.join_viewer(
                    client_ip,
                    &code,
                    viewer_id.clone(),
                    viewer_name,
                    public_key,
                    out_tx.clone(),
                ) {
                    Ok(norm_code) => {
                        role = Role::Viewer {
                            code: norm_code,
                            viewer_id,
                        };
                    }
                    Err(err_msg) => {
                        let _ = out_tx.send(serde_json::to_string(&err_msg).unwrap_or_default());
                    }
                }
            }
            SignalingMessage::Offer {
                room_code,
                target_id,
                sdp,
                device_id,
                signature_b64,
            } => {
                let norm = link_protocol::normalize_pairing_code(&room_code).unwrap_or(room_code);
                match &role {
                    Role::Host { code, .. } if *code == norm => {
                        let fwd = serde_json::to_string(&SignalingMessage::Offer {
                            room_code: norm.clone(),
                            target_id: target_id.clone(),
                            sdp,
                            device_id,
                            signature_b64,
                        })
                        .unwrap_or_default();
                        state.forward_from_host(&norm, target_id.as_deref(), &fwd);
                    }
                    Role::Viewer { code, viewer_id } if *code == norm => {
                        let fwd = serde_json::to_string(&SignalingMessage::Offer {
                            room_code: norm.clone(),
                            target_id: Some(viewer_id.clone()),
                            sdp,
                            device_id,
                            signature_b64,
                        })
                        .unwrap_or_default();
                        state.forward_from_viewer(&norm, &fwd);
                    }
                    _ => {}
                }
            }
            SignalingMessage::Answer {
                room_code,
                target_id,
                sdp,
            } => {
                let norm = link_protocol::normalize_pairing_code(&room_code).unwrap_or(room_code);
                match &role {
                    Role::Host { code, .. } if *code == norm => {
                        let fwd = serde_json::to_string(&SignalingMessage::Answer {
                            room_code: norm.clone(),
                            target_id: target_id.clone(),
                            sdp,
                        })
                        .unwrap_or_default();
                        state.forward_from_host(&norm, target_id.as_deref(), &fwd);
                    }
                    Role::Viewer { code, viewer_id } if *code == norm => {
                        let fwd = serde_json::to_string(&SignalingMessage::Answer {
                            room_code: norm.clone(),
                            target_id: Some(viewer_id.clone()),
                            sdp,
                        })
                        .unwrap_or_default();
                        state.forward_from_viewer(&norm, &fwd);
                    }
                    _ => {}
                }
            }
            SignalingMessage::IceCandidate {
                room_code,
                target_id,
                candidate,
                sdp_mid,
                sdp_m_line_index,
            } => {
                let norm = link_protocol::normalize_pairing_code(&room_code).unwrap_or(room_code);
                match &role {
                    Role::Host { code, .. } if *code == norm => {
                        let fwd = serde_json::to_string(&SignalingMessage::IceCandidate {
                            room_code: norm.clone(),
                            target_id: target_id.clone(),
                            candidate,
                            sdp_mid,
                            sdp_m_line_index,
                        })
                        .unwrap_or_default();
                        state.forward_from_host(&norm, target_id.as_deref(), &fwd);
                    }
                    Role::Viewer { code, viewer_id } if *code == norm => {
                        let fwd = serde_json::to_string(&SignalingMessage::IceCandidate {
                            room_code: norm.clone(),
                            target_id: Some(viewer_id.clone()),
                            candidate,
                            sdp_mid,
                            sdp_m_line_index,
                        })
                        .unwrap_or_default();
                        state.forward_from_viewer(&norm, &fwd);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    match role {
        Role::Host { code, host_id } => state.remove_host(&code, &host_id),
        Role::Viewer { code, viewer_id } => state.remove_viewer(&code, &viewer_id),
        Role::Unbound => {}
    }
    writer_task.abort();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_tungstenite::{connect_async, tungstenite::Message as TMsg};

    async fn spawn_test_relay() -> SocketAddr {
        let state = Arc::new(RelayState::new(RelayConfig::default()));
        let app = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        addr
    }

    #[tokio::test]
    async fn relay_routes_host_viewer_sdp_and_ice() {
        let addr = spawn_test_relay().await;
        let url = format!("ws://{addr}/ws/relay");

        let (mut host_ws, _) = connect_async(&url).await.expect("host connect");
        let (mut viewer_ws, _) = connect_async(&url).await.expect("viewer connect");

        let reg = SignalingMessage::RegisterHost {
            code: "12345-67890".into(),
            host_id: "host-1".into(),
            host_name: "Linux Box".into(),
            public_key: "pk-host".into(),
        };
        host_ws
            .send(TMsg::Text(serde_json::to_string(&reg).unwrap()))
            .await
            .unwrap();

        let ack_txt = host_ws.next().await.unwrap().unwrap().into_text().unwrap();
        let ack: SignalingMessage = serde_json::from_str(&ack_txt).unwrap();
        assert!(matches!(ack, SignalingMessage::HostRegistered { .. }));

        let join = SignalingMessage::JoinRoom {
            code: "1234567890".into(),
            viewer_id: "viewer-1".into(),
            viewer_name: "iPhone".into(),
            public_key: "pk-viewer".into(),
        };
        viewer_ws
            .send(TMsg::Text(serde_json::to_string(&join).unwrap()))
            .await
            .unwrap();

        let joined_txt = host_ws.next().await.unwrap().unwrap().into_text().unwrap();
        let joined: SignalingMessage = serde_json::from_str(&joined_txt).unwrap();
        assert!(matches!(joined, SignalingMessage::PeerJoined { .. }));

        let offer = SignalingMessage::Offer {
            room_code: "1234567890".into(),
            target_id: Some("viewer-1".into()),
            sdp: "v=0-offer".into(),
            device_id: None,
            signature_b64: None,
        };
        host_ws
            .send(TMsg::Text(serde_json::to_string(&offer).unwrap()))
            .await
            .unwrap();
        let got_offer: SignalingMessage = serde_json::from_str(
            &viewer_ws
                .next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(got_offer, offer);

        let answer = SignalingMessage::Answer {
            room_code: "1234567890".into(),
            target_id: None,
            sdp: "v=0-answer".into(),
        };
        viewer_ws
            .send(TMsg::Text(serde_json::to_string(&answer).unwrap()))
            .await
            .unwrap();
        let got_answer: SignalingMessage =
            serde_json::from_str(&host_ws.next().await.unwrap().unwrap().into_text().unwrap())
                .unwrap();
        match got_answer {
            SignalingMessage::Answer { sdp, target_id, .. } => {
                assert_eq!(sdp, "v=0-answer");
                assert_eq!(target_id.as_deref(), Some("viewer-1"));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[tokio::test]
    async fn relay_rate_limits_invalid_join_attempts() {
        let addr = spawn_test_relay().await;
        let url = format!("ws://{addr}/ws/relay");
        let (mut ws, _) = connect_async(&url).await.expect("connect");

        for attempt in 0..6 {
            let join = SignalingMessage::JoinRoom {
                code: "9999999999".into(),
                viewer_id: format!("v-{attempt}"),
                viewer_name: "tester".into(),
                public_key: "pk".into(),
            };
            ws.send(TMsg::Text(serde_json::to_string(&join).unwrap()))
                .await
                .unwrap();
            let reply_txt = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let reply: SignalingMessage = serde_json::from_str(&reply_txt).unwrap();
            match reply {
                SignalingMessage::RelayError { code, .. } => {
                    if attempt < 5 {
                        assert_eq!(code, "room_not_found");
                    } else {
                        assert_eq!(code, "rate_limited");
                    }
                }
                other => panic!("expected RelayError, got {other:?}"),
            }
        }
    }

    #[test]
    fn forwarded_address_counts_only_behind_a_local_proxy() {
        let ip = |headers: &[&str], peer: &str| {
            let mut map = HeaderMap::new();
            for h in headers {
                map.append("x-forwarded-for", h.parse().unwrap());
            }
            extract_client_ip(&map, Some(peer.parse().unwrap())).to_string()
        };
        assert_eq!(ip(&["1.2.3.4"], "203.0.113.9:1000"), "203.0.113.9");
        assert_eq!(
            ip(&["1.2.3.4, 198.51.100.7"], "127.0.0.1:1000"),
            "198.51.100.7"
        );
        assert_eq!(
            ip(&["1.2.3.4", "198.51.100.8"], "[::1]:1000"),
            "198.51.100.8"
        );
        assert_eq!(ip(&["nonsense"], "127.0.0.1:1000"), "127.0.0.1");
    }

    #[test]
    fn a_room_cannot_be_taken_over_and_stays_while_its_host_pings() {
        let state = RelayState::new(RelayConfig {
            room_ttl: std::time::Duration::from_millis(80),
            ..RelayConfig::default()
        });
        let register = |host: &str| {
            let (tx, rx) = mpsc::unbounded_channel();
            let res = state.register_host("1234567890", host.into(), "n".into(), "k".into(), tx);
            (res.is_ok(), rx)
        };
        let (ok, first_rx) = register("host-1");
        assert!(ok);
        assert!(!register("host-2").0);

        std::thread::sleep(std::time::Duration::from_millis(50));
        state.touch("1234567890");
        std::thread::sleep(std::time::Duration::from_millis(50));
        state.cleanup_expired();
        assert_eq!(state.room_count(), 1);

        drop(first_rx);
        assert!(register("host-2").0, "a dead host frees its code");
    }
}
