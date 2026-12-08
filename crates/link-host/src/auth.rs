use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Extension, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use link_protocol::auth::verify_challenge;
use link_protocol::{
    format_pairing_code, generate_challenge, generate_pairing_code, normalize_pairing_code, OsKind,
    PendingApproval, TrustedDevice,
};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::json;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::config::HostStore;

#[derive(Debug, Clone)]
pub struct AuthContext {
    pub device_id: String,
    pub device_name: String,
}

#[derive(Clone)]
struct SessionEntry {
    device_id: String,
    device_name: String,
    expires_at: Instant,
}

#[derive(Clone)]
struct ChallengeEntry {
    device_id: String,
    challenge_b64: String,
    expires_at: Instant,
}

#[derive(Clone)]
enum ApprovalStatus {
    Pending {
        req: PendingApproval,
        public_key_b64: String,
    },
    Approved {
        token: String,
    },
    Denied,
}

struct RateEntry {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

pub struct AuthManager {
    store: Arc<HostStore>,
    pairing_code: Mutex<String>,
    sessions: Mutex<HashMap<String, SessionEntry>>,
    challenges: Mutex<HashMap<String, ChallengeEntry>>,
    approvals: Mutex<HashMap<String, ApprovalStatus>>,
    rate_limits: Mutex<HashMap<IpAddr, RateEntry>>,
}

impl AuthManager {
    pub fn new(store: Arc<HostStore>) -> Self {
        Self {
            store,
            pairing_code: Mutex::new(generate_pairing_code()),
            sessions: Mutex::new(HashMap::new()),
            challenges: Mutex::new(HashMap::new()),
            approvals: Mutex::new(HashMap::new()),
            rate_limits: Mutex::new(HashMap::new()),
        }
    }

    pub fn current_code(&self) -> String {
        self.pairing_code.lock().expect("code lock").clone()
    }

    pub fn rotate_code(&self) -> String {
        let next = generate_pairing_code();
        *self.pairing_code.lock().expect("code lock") = next.clone();
        next
    }

    pub fn issue_session(&self, device_id: String, device_name: String) -> String {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let entry = SessionEntry {
            device_id,
            device_name,
            expires_at: Instant::now() + Duration::from_secs(60 * 60 * 24 * 7),
        };
        self.sessions
            .lock()
            .expect("sessions lock")
            .insert(token.clone(), entry);
        token
    }

    pub fn validate_token(&self, candidate: &str) -> Option<AuthContext> {
        let sessions = self.sessions.lock().expect("sessions lock");
        let now = Instant::now();
        for (stored, entry) in sessions.iter() {
            if stored.as_bytes().ct_eq(candidate.as_bytes()).into() && now < entry.expires_at {
                return Some(AuthContext {
                    device_id: entry.device_id.clone(),
                    device_name: entry.device_name.clone(),
                });
            }
        }
        None
    }

    pub fn revoke_device(&self, device_id: &str) -> bool {
        let mut removed = false;
        if let Ok(mut list) = self.store.trusted_devices.write() {
            let before = list.len();
            list.retain(|d| d.device_id != device_id);
            removed = list.len() != before;
        }
        let _ = self.store.save_trusted();
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.retain(|_, s| s.device_id != device_id);
        }
        removed
    }

    pub fn pending_approvals(&self) -> Vec<PendingApproval> {
        self.approvals
            .lock()
            .expect("approvals lock")
            .values()
            .filter_map(|v| match v {
                ApprovalStatus::Pending { req, .. } => Some(req.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn decide_approval(
        &self,
        request_id: &str,
        approved: bool,
    ) -> Result<(), (StatusCode, String)> {
        let mut approvals = self.approvals.lock().expect("approvals lock");
        let Some(entry) = approvals.get_mut(request_id) else {
            return Err((StatusCode::NOT_FOUND, "Approval request not found".into()));
        };
        let ApprovalStatus::Pending {
            req,
            public_key_b64,
        } = entry.clone()
        else {
            return Err((StatusCode::BAD_REQUEST, "Approval already decided".into()));
        };
        if approved {
            self.upsert_trusted_device(
                req.device_id.clone(),
                req.device_name.clone(),
                req.os,
                public_key_b64,
            );
            let token = self.issue_session(req.device_id, req.device_name);
            *entry = ApprovalStatus::Approved { token };
        } else {
            *entry = ApprovalStatus::Denied;
        }
        Ok(())
    }

    pub fn check_approval_status(
        &self,
        request_id: &str,
    ) -> Result<Option<String>, (StatusCode, String)> {
        let approvals = self.approvals.lock().expect("approvals lock");
        match approvals.get(request_id) {
            Some(ApprovalStatus::Pending { .. }) => Ok(None),
            Some(ApprovalStatus::Approved { token }) => Ok(Some(token.clone())),
            Some(ApprovalStatus::Denied) => {
                Err((StatusCode::FORBIDDEN, "Pairing denied by host".into()))
            }
            None => Err((StatusCode::NOT_FOUND, "Unknown approval request".into())),
        }
    }

    pub fn pair_with_code(
        &self,
        ip: IpAddr,
        raw_code: &str,
        device_id: String,
        device_name: String,
        os: OsKind,
        public_key_b64: Option<String>,
    ) -> Result<PairOutcome, (StatusCode, String)> {
        if self.is_rate_limited(ip) {
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                "Too many invalid pairing attempts; locked for 60s".into(),
            ));
        }

        let Some(norm_input) = normalize_pairing_code(raw_code) else {
            self.record_failure(ip);
            return Err((
                StatusCode::UNAUTHORIZED,
                "Pairing code must be 10 digits".into(),
            ));
        };

        let expected = normalize_pairing_code(&self.current_code()).unwrap_or_default();
        let matches: bool = norm_input.as_bytes().ct_eq(expected.as_bytes()).into();
        if !matches {
            self.record_failure(ip);
            return Err((StatusCode::UNAUTHORIZED, "Invalid pairing code".into()));
        }

        let auto_approve = self.store.config.read().expect("cfg lock").auto_approve;
        if auto_approve {
            self.upsert_trusted_device(
                device_id.clone(),
                device_name.clone(),
                os,
                public_key_b64.unwrap_or_default(),
            );
            let token = self.issue_session(device_id, device_name);
            return Ok(PairOutcome::Approved { token });
        }

        let request_id = Uuid::new_v4().to_string();
        let req = PendingApproval {
            request_id: request_id.clone(),
            device_id: device_id.clone(),
            device_name: device_name.clone(),
            os,
            remote_addr: ip.to_string(),
            created_at: Utc::now().timestamp(),
        };
        self.approvals.lock().expect("approvals lock").insert(
            request_id.clone(),
            ApprovalStatus::Pending {
                req,
                public_key_b64: public_key_b64.unwrap_or_default(),
            },
        );

        tracing::warn!(
            request_id = %request_id,
            device = %device_name,
            ip = %ip,
            "New viewer pairing request pending approval (approve via /api/devices/approve or pass --auto-approve)"
        );

        Ok(PairOutcome::Pending { request_id })
    }

    pub fn create_challenge(&self, device_id: &str) -> Result<String, (StatusCode, String)> {
        let trusted = self
            .store
            .trusted_devices
            .read()
            .expect("trusted lock")
            .iter()
            .any(|d| d.device_id == device_id && !d.public_key_b64.is_empty());
        if !trusted {
            return Err((
                StatusCode::UNAUTHORIZED,
                "Unknown or key-less trusted device".into(),
            ));
        }
        let challenge_b64 = generate_challenge();
        self.challenges.lock().expect("ch lock").insert(
            device_id.to_string(),
            ChallengeEntry {
                device_id: device_id.to_string(),
                challenge_b64: challenge_b64.clone(),
                expires_at: Instant::now() + Duration::from_secs(60),
            },
        );
        Ok(challenge_b64)
    }

    pub fn verify_challenge_login(
        &self,
        device_id: &str,
        challenge_b64: &str,
        signature_b64: &str,
    ) -> Result<String, (StatusCode, String)> {
        let entry = self
            .challenges
            .lock()
            .expect("ch lock")
            .remove(device_id)
            .ok_or((StatusCode::UNAUTHORIZED, "No active challenge".into()))?;
        if Instant::now() > entry.expires_at
            || entry.device_id != device_id
            || entry.challenge_b64 != challenge_b64
        {
            return Err((
                StatusCode::UNAUTHORIZED,
                "Challenge expired or mismatched".into(),
            ));
        }

        let dev = self
            .store
            .trusted_devices
            .read()
            .expect("trusted lock")
            .iter()
            .find(|d| d.device_id == device_id)
            .cloned()
            .ok_or((StatusCode::UNAUTHORIZED, "Device not trusted".into()))?;

        let ok =
            verify_challenge(&dev.public_key_b64, challenge_b64, signature_b64).map_err(|_| {
                (
                    StatusCode::UNAUTHORIZED,
                    "Signature verification failed".into(),
                )
            })?;
        if !ok {
            return Err((StatusCode::UNAUTHORIZED, "Invalid Ed25519 signature".into()));
        }

        Ok(self.issue_session(dev.device_id, dev.name))
    }

    fn upsert_trusted_device(
        &self,
        device_id: String,
        name: String,
        os: OsKind,
        public_key_b64: String,
    ) {
        let now = Utc::now().timestamp();
        let fp = link_protocol::auth::fingerprint_from_b64(&public_key_b64)
            .unwrap_or_else(|_| "browser-session".to_string());
        if let Ok(mut list) = self.store.trusted_devices.write() {
            if let Some(existing) = list.iter_mut().find(|d| d.device_id == device_id) {
                existing.name = name;
                existing.last_seen = now;
                if !public_key_b64.is_empty() {
                    existing.public_key_b64 = public_key_b64;
                    existing.fingerprint = fp;
                }
            } else {
                list.push(TrustedDevice {
                    device_id,
                    name,
                    os,
                    public_key_b64,
                    fingerprint: fp,
                    created_at: now,
                    last_seen: now,
                });
            }
        }
        let _ = self.store.save_trusted();
    }

    fn is_rate_limited(&self, ip: IpAddr) -> bool {
        let mut rates = self.rate_limits.lock().expect("rate lock");
        if let Some(r) = rates.get_mut(&ip) {
            if let Some(until) = r.locked_until {
                if Instant::now() < until {
                    return true;
                }
                r.locked_until = None;
                r.failures = 0;
                r.window_start = Instant::now();
            }
        }
        false
    }

    fn record_failure(&self, ip: IpAddr) {
        let mut rates = self.rate_limits.lock().expect("rate lock");
        let now = Instant::now();
        let entry = rates.entry(ip).or_insert_with(|| RateEntry {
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

pub enum PairOutcome {
    Approved { token: String },
    Pending { request_id: String },
}

#[derive(Debug, Deserialize)]
pub struct TokenQuery {
    pub token: Option<String>,
}

pub async fn require_auth_middleware(
    State(auth): State<Arc<AuthManager>>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    mut req: Request,
    next: Next,
) -> Response {
    let bearer = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string())
        .or(query.token);

    let Some(token) = bearer else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Authentication required" })),
        )
            .into_response();
    };

    let Some(ctx) = auth.validate_token(&token) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid or expired session token" })),
        )
            .into_response();
    };

    tracing::trace!(
        device_id = %ctx.device_id,
        device_name = %ctx.device_name,
        "authenticated request"
    );
    req.extensions_mut().insert(ctx);
    next.run(req).await
}

pub fn extract_ip(
    headers: &HeaderMap,
    peer: Option<&Extension<ConnectInfo<SocketAddr>>>,
) -> IpAddr {
    if let Some(fwd) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = fwd.split(',').next() {
            if let Ok(ip) = first.trim().parse::<IpAddr>() {
                return ip;
            }
        }
    }
    peer.map(|e| e.0 .0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

#[derive(Debug, Serialize)]
pub struct CodePayload {
    pub code: String,
}

pub fn formatted_code(code: &str) -> String {
    format_pairing_code(code)
}
