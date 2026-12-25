use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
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
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::config::{load_json_or_set_aside, now_unix_secs, write_atomic, HostStore};

const SESSIONS_FILE: &str = "sessions.json";

/// Sessions renew themselves while a device keeps connecting and end this long after its last use.
/// Browser and phone viewers have no key pair, so without this they would need someone at the host
/// computer to pair again.
const SESSION_TTL_SECS: i64 = 30 * 24 * 60 * 60;
/// Renewals are written to disk at most this often.
const SESSION_RENEW_EVERY_SECS: i64 = 24 * 60 * 60;
/// Unanswered and answered pairing requests are forgotten after this.
const APPROVAL_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_PENDING_APPROVALS: usize = 20;
const FAILURE_WINDOW: Duration = Duration::from_secs(60);
const LOCKOUT: Duration = Duration::from_secs(60);
const MAX_FAILURES_PER_IP: u32 = 5;
/// Across all addresses, so switching addresses does not buy unlimited guesses.
const MAX_FAILURES_TOTAL: u32 = 60;

#[derive(Debug, Clone)]
pub struct AuthContext {
    pub device_id: String,
    pub device_name: String,
    /// The host limited this device to watching.
    pub view_only: bool,
    /// The `link-anything` command line on the host computer itself.
    pub local_admin: bool,
}

/// A login, stored by the SHA-256 of its token so the file alone does not grant access.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionEntry {
    device_id: String,
    device_name: String,
    /// Unix seconds.
    expires_at: i64,
}

fn hash_token(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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

struct ApprovalEntry {
    status: ApprovalStatus,
    created: Instant,
}

/// Failed attempts within [`FAILURE_WINDOW`]; reaching the limit locks for [`LOCKOUT`].
struct RateEntry {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

impl RateEntry {
    fn new(now: Instant) -> Self {
        Self {
            failures: 0,
            window_start: now,
            locked_until: None,
        }
    }

    fn is_locked(&self, now: Instant) -> bool {
        self.locked_until.is_some_and(|until| now < until)
    }

    fn record_failure(&mut self, now: Instant, limit: u32) {
        let lock_over = self.locked_until.is_some_and(|until| now >= until);
        if lock_over || now.duration_since(self.window_start) > FAILURE_WINDOW {
            *self = Self::new(now);
        }
        self.failures += 1;
        if self.failures >= limit {
            self.locked_until = Some(now + LOCKOUT);
        }
    }

    fn is_stale(&self, now: Instant) -> bool {
        !self.is_locked(now) && now.duration_since(self.window_start) > FAILURE_WINDOW
    }
}

pub struct AuthManager {
    store: Arc<HostStore>,
    pairing_code: Mutex<String>,
    /// Keyed by [`hash_token`].
    sessions: Mutex<HashMap<String, SessionEntry>>,
    local_admin_token: Mutex<Option<String>>,
    challenges: Mutex<HashMap<String, ChallengeEntry>>,
    approvals: Mutex<HashMap<String, ApprovalEntry>>,
    rate_limits: Mutex<HashMap<IpAddr, RateEntry>>,
    total_failures: Mutex<RateEntry>,
}

impl AuthManager {
    pub fn new(store: Arc<HostStore>) -> Self {
        let mut sessions: HashMap<String, SessionEntry> =
            load_json_or_set_aside(&store.config_dir.join(SESSIONS_FILE));
        let now = now_unix_secs() as i64;
        sessions
            .retain(|_, s| now < s.expires_at && store.device_is_view_only(&s.device_id).is_some());
        Self {
            store,
            pairing_code: Mutex::new(generate_pairing_code()),
            sessions: Mutex::new(sessions),
            local_admin_token: Mutex::new(None),
            challenges: Mutex::new(HashMap::new()),
            approvals: Mutex::new(HashMap::new()),
            rate_limits: Mutex::new(HashMap::new()),
            total_failures: Mutex::new(RateEntry::new(Instant::now())),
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
        let token = random_token();
        let mut sessions = self.sessions.lock().expect("sessions lock");
        sessions.insert(
            hash_token(&token),
            SessionEntry {
                device_id,
                device_name,
                expires_at: now_unix_secs() as i64 + SESSION_TTL_SECS,
            },
        );
        self.save_sessions(&mut sessions);
        token
    }

    fn save_sessions(&self, sessions: &mut HashMap<String, SessionEntry>) {
        let now = now_unix_secs() as i64;
        sessions.retain(|_, s| now < s.expires_at);
        let saved = serde_json::to_string_pretty(&*sessions)
            .map_err(anyhow::Error::from)
            .and_then(|json| write_atomic(&self.store.config_dir.join(SESSIONS_FILE), &json, true));
        if let Err(e) = saved {
            tracing::error!("logins will not survive a restart: {e:#}");
        }
    }

    /// Issues the token `link-anything devices …` uses to manage this running host.
    pub fn issue_local_admin_token(&self) -> String {
        let token = random_token();
        *self.local_admin_token.lock().expect("admin lock") = Some(hash_token(&token));
        token
    }

    /// A token is valid only while its device is still trusted, so removing a device from the
    /// trusted list (from the GUI, the CLI or the API) ends its access at once.
    pub fn validate_token(&self, candidate: &str) -> Option<AuthContext> {
        let hash = hash_token(candidate);
        if self
            .local_admin_token
            .lock()
            .expect("admin lock")
            .as_deref()
            .is_some_and(|t| t.as_bytes().ct_eq(hash.as_bytes()).into())
        {
            return Some(AuthContext {
                device_id: "local-admin".into(),
                device_name: "Host command line".into(),
                view_only: false,
                local_admin: true,
            });
        }

        let mut sessions = self.sessions.lock().expect("sessions lock");
        let entry = sessions.get_mut(&hash)?;
        let now = now_unix_secs() as i64;
        if now >= entry.expires_at {
            return None;
        }
        let view_only = self.store.device_is_view_only(&entry.device_id)?;
        let ctx = AuthContext {
            device_id: entry.device_id.clone(),
            device_name: entry.device_name.clone(),
            view_only,
            local_admin: false,
        };
        if entry.expires_at - now < SESSION_TTL_SECS - SESSION_RENEW_EVERY_SECS {
            entry.expires_at = now + SESSION_TTL_SECS;
            self.save_sessions(&mut sessions);
        }
        Some(ctx)
    }

    /// Forgets a device and its logins. Use [`crate::server::AppState::revoke_device`] on a running
    /// host: it also closes the sessions the device has open.
    pub fn revoke_device(&self, device_id: &str) -> bool {
        let removed = {
            let mut list = self.store.trusted_devices.write().expect("trusted lock");
            let before = list.len();
            list.retain(|d| d.device_id != device_id);
            list.len() != before
        };
        if let Err(e) = self.store.save_trusted() {
            tracing::error!("cannot save the trusted device list: {e:#}");
        }
        let mut sessions = self.sessions.lock().expect("sessions lock");
        sessions.retain(|_, s| s.device_id != device_id);
        self.save_sessions(&mut sessions);
        removed
    }

    pub fn pending_approvals(&self) -> Vec<PendingApproval> {
        let mut pending: Vec<PendingApproval> = self
            .approvals
            .lock()
            .expect("approvals lock")
            .values()
            .filter(|e| e.created.elapsed() < APPROVAL_TTL)
            .filter_map(|e| match &e.status {
                ApprovalStatus::Pending { req, .. } => Some(req.clone()),
                _ => None,
            })
            .collect();
        pending.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.request_id.cmp(&b.request_id))
        });
        pending
    }

    pub fn decide_approval(
        &self,
        request_id: &str,
        approved: bool,
    ) -> Result<(), (StatusCode, String)> {
        let mut approvals = self.approvals.lock().expect("approvals lock");
        let Some(entry) = approvals
            .get_mut(request_id)
            .filter(|e| e.created.elapsed() < APPROVAL_TTL)
        else {
            return Err((StatusCode::NOT_FOUND, "Approval request not found".into()));
        };
        let ApprovalStatus::Pending {
            req,
            public_key_b64,
        } = entry.status.clone()
        else {
            return Err((StatusCode::BAD_REQUEST, "Approval already decided".into()));
        };
        entry.status = if approved {
            self.upsert_trusted_device(
                req.device_id.clone(),
                req.device_name.clone(),
                req.os,
                public_key_b64,
            );
            ApprovalStatus::Approved {
                token: self.issue_session(req.device_id, req.device_name),
            }
        } else {
            ApprovalStatus::Denied
        };
        Ok(())
    }

    pub fn check_approval_status(
        &self,
        request_id: &str,
    ) -> Result<Option<String>, (StatusCode, String)> {
        let approvals = self.approvals.lock().expect("approvals lock");
        match approvals
            .get(request_id)
            .filter(|e| e.created.elapsed() < APPROVAL_TTL)
            .map(|e| &e.status)
        {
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
        // One-time code: whoever saw it over a shoulder or in a log cannot use it again.
        self.rotate_code();
        tracing::info!(
            "Pairing code used by {device_name}; the next code is {}",
            format_pairing_code(&self.current_code())
        );

        let auto_approve = {
            let cfg = self.store.config.read().expect("cfg lock");
            cfg.auto_approve || cfg.auto_approve_this_run
        };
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
        {
            let mut approvals = self.approvals.lock().expect("approvals lock");
            approvals.retain(|_, e| e.created.elapsed() < APPROVAL_TTL);
            if approvals.len() >= MAX_PENDING_APPROVALS {
                return Err((
                    StatusCode::TOO_MANY_REQUESTS,
                    "Too many devices are waiting for approval; try again later".into(),
                ));
            }
            approvals.insert(
                request_id.clone(),
                ApprovalEntry {
                    status: ApprovalStatus::Pending {
                        req,
                        public_key_b64: public_key_b64.unwrap_or_default(),
                    },
                    created: Instant::now(),
                },
            );
        }

        tracing::warn!(
            "{device_name} ({ip}) is waiting for approval. Allow it in the host app, or on this \
             computer run: link-anything devices --approve {}",
            &request_id[..8]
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
                    view_only: false,
                });
            }
        }
        let _ = self.store.save_trusted();
    }

    fn is_rate_limited(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        self.total_failures
            .lock()
            .expect("rate lock")
            .is_locked(now)
            || self
                .rate_limits
                .lock()
                .expect("rate lock")
                .get(&rate_key(ip))
                .is_some_and(|r| r.is_locked(now))
    }

    fn record_failure(&self, ip: IpAddr) {
        let now = Instant::now();
        self.total_failures
            .lock()
            .expect("rate lock")
            .record_failure(now, MAX_FAILURES_TOTAL);
        let mut rates = self.rate_limits.lock().expect("rate lock");
        rates.retain(|_, r| !r.is_stale(now));
        rates
            .entry(rate_key(ip))
            .or_insert_with(|| RateEntry::new(now))
            .record_failure(now, MAX_FAILURES_PER_IP);
    }
}

/// One household or server usually owns a whole IPv6 /64, so it counts as one address.
fn rate_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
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

/// Lets devices the host limited to watching through to nothing that changes or copies data.
pub async fn require_controller_middleware(req: Request, next: Next) -> Response {
    match req.extensions().get::<AuthContext>() {
        Some(ctx) if ctx.local_admin || !ctx.view_only => next.run(req).await,
        _ => forbidden("This device is view-only"),
    }
}

/// Host administration: approving devices, permissions, other people's sessions.
///
/// A device that may drive the keyboard and mouse can already change all of this on the host's own
/// screen. Any other device must not be able to raise its own access this way.
pub async fn require_admin_middleware(
    State(store): State<Arc<HostStore>>,
    req: Request,
    next: Next,
) -> Response {
    match req.extensions().get::<AuthContext>() {
        Some(ctx) if ctx.local_admin || (!ctx.view_only && store.permissions().allow_remote) => {
            next.run(req).await
        }
        _ => forbidden("Only the host computer can change this"),
    }
}

fn forbidden(msg: &str) -> Response {
    (StatusCode::FORBIDDEN, Json(json!({ "error": msg }))).into_response()
}

/// Address used for rate limiting. `X-Forwarded-For` is believed only from a reverse proxy on this
/// computer, and only the entry that proxy added itself (the last one); clients can send any value.
pub fn extract_ip(
    headers: &HeaderMap,
    peer: Option<&Extension<ConnectInfo<SocketAddr>>>,
) -> IpAddr {
    let peer_ip = peer
        .map(|e| e.0 .0.ip().to_canonical())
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

#[derive(Debug, Serialize)]
pub struct CodePayload {
    pub code: String,
}

pub fn formatted_code(code: &str) -> String {
    format_pairing_code(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager(auto_approve: bool) -> (tempfile::TempDir, Arc<HostStore>, AuthManager) {
        let dir = tempfile::tempdir().unwrap();
        let store = HostStore::load_or_init(Some(dir.path().to_path_buf())).unwrap();
        store.config.write().unwrap().auto_approve = auto_approve;
        let auth = AuthManager::new(Arc::clone(&store));
        (dir, store, auth)
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn pair(
        auth: &AuthManager,
        from: &str,
        code: &str,
    ) -> Result<PairOutcome, (StatusCode, String)> {
        auth.pair_with_code(
            ip(from),
            code,
            "phone-1".into(),
            "Phone".into(),
            OsKind::Android,
            None,
        )
    }

    fn token(outcome: PairOutcome) -> String {
        match outcome {
            PairOutcome::Approved { token } => token,
            PairOutcome::Pending { .. } => panic!("expected an approved pairing"),
        }
    }

    #[test]
    fn login_survives_a_host_restart_and_is_not_stored_in_clear() {
        let (dir, store, auth) = manager(true);
        let tok = token(
            pair(&auth, "192.168.0.9", &auth.current_code())
                .ok()
                .unwrap(),
        );
        drop(auth);

        let restarted = AuthManager::new(store);
        assert_eq!(restarted.validate_token(&tok).unwrap().device_id, "phone-1");
        let on_disk = std::fs::read_to_string(dir.path().join(SESSIONS_FILE)).unwrap();
        assert!(!on_disk.contains(&tok));
    }

    #[test]
    fn revoking_ends_the_login_now_and_after_a_restart() {
        let (_dir, store, auth) = manager(true);
        let tok = token(
            pair(&auth, "192.168.0.9", &auth.current_code())
                .ok()
                .unwrap(),
        );
        assert!(auth.revoke_device("phone-1"));
        assert!(auth.validate_token(&tok).is_none());
        assert!(AuthManager::new(store).validate_token(&tok).is_none());
    }

    #[test]
    fn removing_a_device_from_the_list_is_enough_to_end_its_login() {
        let (_dir, store, auth) = manager(true);
        let tok = token(
            pair(&auth, "192.168.0.9", &auth.current_code())
                .ok()
                .unwrap(),
        );
        store.trusted_devices.write().unwrap().clear();
        assert!(auth.validate_token(&tok).is_none());
    }

    #[test]
    fn pairing_code_works_once() {
        let (_dir, _store, auth) = manager(true);
        let code = auth.current_code();
        assert!(pair(&auth, "192.168.0.9", &code).is_ok());
        assert_ne!(auth.current_code(), code);
        assert_eq!(
            pair(&auth, "192.168.0.10", &code).err().unwrap().0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn changing_address_does_not_buy_unlimited_guesses() {
        let (_dir, _store, auth) = manager(true);
        let mut locked = false;
        for i in 0..200u32 {
            let from = format!("10.{}.{}.1", i / 250, i % 250);
            // Never the real code: that one is 10 digits, this is rejected as malformed.
            if pair(&auth, &from, "12345").err().unwrap().0 == StatusCode::TOO_MANY_REQUESTS {
                locked = true;
                break;
            }
        }
        assert!(locked);
    }

    #[test]
    fn a_whole_ipv6_network_counts_as_one_address() {
        let (_dir, _store, auth) = manager(true);
        for i in 1..=MAX_FAILURES_PER_IP {
            let from = format!("2001:db8:1:2::{i}");
            assert_eq!(
                pair(&auth, &from, "12345").err().unwrap().0,
                StatusCode::UNAUTHORIZED
            );
        }
        assert_eq!(
            pair(&auth, "2001:db8:1:2::ffff", "12345").err().unwrap().0,
            StatusCode::TOO_MANY_REQUESTS
        );
    }

    #[test]
    fn forwarded_header_is_ignored_from_remote_clients() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "1.1.1.1, 2.2.2.2".parse().unwrap());
        let remote = Extension(ConnectInfo(
            "203.0.113.5:999".parse::<SocketAddr>().unwrap(),
        ));
        assert_eq!(extract_ip(&headers, Some(&remote)), ip("203.0.113.5"));
        let proxy = Extension(ConnectInfo("127.0.0.1:999".parse::<SocketAddr>().unwrap()));
        assert_eq!(extract_ip(&headers, Some(&proxy)), ip("2.2.2.2"));
    }

    #[test]
    fn approval_is_required_and_yields_a_working_login() {
        let (_dir, _store, auth) = manager(false);
        let Ok(PairOutcome::Pending { request_id }) =
            pair(&auth, "192.168.0.9", &auth.current_code())
        else {
            panic!("expected a pending request");
        };
        assert_eq!(auth.pending_approvals().len(), 1);
        assert_eq!(auth.check_approval_status(&request_id), Ok(None));
        auth.decide_approval(&request_id, true).unwrap();
        let tok = auth.check_approval_status(&request_id).unwrap().unwrap();
        assert!(auth.validate_token(&tok).is_some());
        assert!(auth.pending_approvals().is_empty());
    }
}
