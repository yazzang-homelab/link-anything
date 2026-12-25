use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use link_protocol::{normalize_pairing_code, SignalingMessage};
use serde::Serialize;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct RelayConfig {
    pub stun_urls: Vec<String>,
    pub turn_urls: Vec<String>,
    pub turn_username: Option<String>,
    pub turn_credential: Option<String>,
    pub room_ttl: Duration,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            stun_urls: vec!["stun:stun.l.google.com:19302".into()],
            turn_urls: Vec::new(),
            turn_username: None,
            turn_credential: None,
            room_ttl: Duration::from_secs(900),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IceServerConfig {
    pub urls: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

pub struct RoomEntry {
    pub code: String,
    pub host_id: String,
    pub host_name: String,
    pub host_public_key: String,
    pub host_tx: mpsc::UnboundedSender<String>,
    pub viewers: HashMap<String, mpsc::UnboundedSender<String>>,
    pub last_activity: Instant,
}

struct RateWindow {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

pub struct RelayState {
    pub config: RelayConfig,
    rooms: Mutex<HashMap<String, RoomEntry>>,
    rate_limits: Mutex<HashMap<IpAddr, RateWindow>>,
}

impl RelayState {
    pub fn new(config: RelayConfig) -> Self {
        Self {
            config,
            rooms: Mutex::new(HashMap::new()),
            rate_limits: Mutex::new(HashMap::new()),
        }
    }

    pub fn room_count(&self) -> usize {
        self.rooms.lock().map(|r| r.len()).unwrap_or(0)
    }

    pub fn ice_servers(&self) -> Vec<IceServerConfig> {
        let mut servers = Vec::new();
        if !self.config.stun_urls.is_empty() {
            servers.push(IceServerConfig {
                urls: self.config.stun_urls.clone(),
                username: None,
                credential: None,
            });
        }
        if !self.config.turn_urls.is_empty() {
            servers.push(IceServerConfig {
                urls: self.config.turn_urls.clone(),
                username: self.config.turn_username.clone(),
                credential: self.config.turn_credential.clone(),
            });
        }
        servers
    }

    pub fn register_host(
        &self,
        raw_code: &str,
        host_id: String,
        host_name: String,
        host_public_key: String,
        host_tx: mpsc::UnboundedSender<String>,
    ) -> Result<String, SignalingMessage> {
        let Some(code) = normalize_pairing_code(raw_code) else {
            return Err(SignalingMessage::RelayError {
                code: "invalid_code".into(),
                message: "Pairing code must be 10 digits".into(),
            });
        };

        let mut rooms = self
            .rooms
            .lock()
            .map_err(|_| SignalingMessage::RelayError {
                code: "internal_error".into(),
                message: "relay state poisoned".into(),
            })?;

        // Someone else's room must not be taken over by registering the same code.
        if rooms
            .get(&code)
            .is_some_and(|room| room.host_id != host_id && !room.host_tx.is_closed())
        {
            return Err(SignalingMessage::RelayError {
                code: "code_in_use".into(),
                message: "Another host already uses that pairing code".into(),
            });
        }

        rooms.insert(
            code.clone(),
            RoomEntry {
                code: code.clone(),
                host_id,
                host_name,
                host_public_key,
                host_tx,
                viewers: HashMap::new(),
                last_activity: Instant::now(),
            },
        );
        Ok(code)
    }

    pub fn remove_host(&self, code: &str, host_id: &str) {
        if let Ok(mut rooms) = self.rooms.lock() {
            if let Some(room) = rooms.get(code) {
                if room.host_id == host_id {
                    if let Some(removed) = rooms.remove(code) {
                        let msg = serde_json::to_string(&SignalingMessage::RelayError {
                            code: "host_offline".into(),
                            message: "Host disconnected from relay".into(),
                        })
                        .unwrap_or_default();
                        for tx in removed.viewers.values() {
                            let _ = tx.send(msg.clone());
                        }
                    }
                }
            }
        }
    }

    pub fn join_viewer(
        &self,
        ip: IpAddr,
        raw_code: &str,
        viewer_id: String,
        viewer_name: String,
        public_key: String,
        viewer_tx: mpsc::UnboundedSender<String>,
    ) -> Result<String, SignalingMessage> {
        if self.is_rate_limited(ip) {
            return Err(SignalingMessage::RelayError {
                code: "rate_limited".into(),
                message: "Too many failed pairing attempts; try again later".into(),
            });
        }

        let Some(code) = normalize_pairing_code(raw_code) else {
            self.record_failure(ip);
            return Err(SignalingMessage::RelayError {
                code: "invalid_code".into(),
                message: "Pairing code must be 10 digits".into(),
            });
        };

        let mut rooms = self
            .rooms
            .lock()
            .map_err(|_| SignalingMessage::RelayError {
                code: "internal_error".into(),
                message: "relay state poisoned".into(),
            })?;

        let Some(room) = rooms.get_mut(&code) else {
            drop(rooms);
            self.record_failure(ip);
            return Err(SignalingMessage::RelayError {
                code: "room_not_found".into(),
                message: "No active host matches that pairing code".into(),
            });
        };

        room.last_activity = Instant::now();
        room.viewers.insert(viewer_id.clone(), viewer_tx);
        let notify = SignalingMessage::PeerJoined {
            room_code: code.clone(),
            peer_id: viewer_id,
            viewer_name,
            public_key,
        };
        if let Ok(json) = serde_json::to_string(&notify) {
            let _ = room.host_tx.send(json);
        }
        Ok(code)
    }

    /// Keeps the room of a connected but idle host from expiring.
    pub fn touch(&self, code: &str) {
        if let Ok(mut rooms) = self.rooms.lock() {
            if let Some(room) = rooms.get_mut(code) {
                room.last_activity = Instant::now();
            }
        }
    }

    pub fn remove_viewer(&self, code: &str, viewer_id: &str) {
        if let Ok(mut rooms) = self.rooms.lock() {
            if let Some(room) = rooms.get_mut(code) {
                room.viewers.remove(viewer_id);
            }
        }
    }

    pub fn forward_from_host(&self, code: &str, target_viewer_id: Option<&str>, payload: &str) {
        if let Ok(mut rooms) = self.rooms.lock() {
            if let Some(room) = rooms.get_mut(code) {
                room.last_activity = Instant::now();
                if let Some(target) = target_viewer_id {
                    if let Some(tx) = room.viewers.get(target) {
                        let _ = tx.send(payload.to_string());
                    }
                } else {
                    for tx in room.viewers.values() {
                        let _ = tx.send(payload.to_string());
                    }
                }
            }
        }
    }

    pub fn forward_from_viewer(&self, code: &str, payload: &str) {
        if let Ok(mut rooms) = self.rooms.lock() {
            if let Some(room) = rooms.get_mut(code) {
                room.last_activity = Instant::now();
                let _ = room.host_tx.send(payload.to_string());
            }
        }
    }

    pub fn cleanup_expired(&self) {
        let ttl = self.config.room_ttl;
        if let Ok(mut rooms) = self.rooms.lock() {
            rooms.retain(|_, room| room.last_activity.elapsed() <= ttl);
        }
        if let Ok(mut rates) = self.rate_limits.lock() {
            rates.retain(|_, w| w.window_start.elapsed() <= Duration::from_secs(120));
        }
    }

    fn is_rate_limited(&self, ip: IpAddr) -> bool {
        let Ok(mut rates) = self.rate_limits.lock() else {
            return false;
        };
        if let Some(win) = rates.get_mut(&ip) {
            if let Some(until) = win.locked_until {
                if Instant::now() < until {
                    return true;
                }
                win.locked_until = None;
                win.failures = 0;
                win.window_start = Instant::now();
            }
        }
        false
    }

    fn record_failure(&self, ip: IpAddr) {
        let Ok(mut rates) = self.rate_limits.lock() else {
            return;
        };
        let now = Instant::now();
        let entry = rates.entry(ip).or_insert_with(|| RateWindow {
            failures: 0,
            window_start: now,
            locked_until: None,
        });
        if now.duration_since(entry.window_start) > Duration::from_secs(60) {
            entry.failures = 0;
            entry.window_start = now;
            entry.locked_until = None;
        }
        entry.failures += 1;
        if entry.failures >= 5 {
            entry.locked_until = Some(now + Duration::from_secs(60));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_cannot_be_taken_over_and_stays_while_its_host_pings() {
        const CODE: &str = "1234567890";
        let state = RelayState::new(RelayConfig {
            room_ttl: Duration::from_secs(1),
            ..RelayConfig::default()
        });
        let register = |host: &str| {
            let (tx, rx) = mpsc::unbounded_channel();
            let res = state.register_host(CODE, host.into(), "n".into(), "k".into(), tx);
            (res.is_ok(), rx)
        };
        let let_time_pass = || {
            let mut rooms = state.rooms.lock().unwrap();
            rooms.get_mut(CODE).unwrap().last_activity -= Duration::from_secs(2);
        };
        let (ok, first_rx) = register("host-1");
        assert!(ok);
        assert!(!register("host-2").0);

        let_time_pass();
        state.touch(CODE);
        state.cleanup_expired();
        assert_eq!(state.room_count(), 1);

        drop(first_rx);
        let (ok, _second_rx) = register("host-2");
        assert!(ok, "a dead host frees its code");
        let_time_pass();
        state.cleanup_expired();
        assert_eq!(state.room_count(), 0);
    }
}
