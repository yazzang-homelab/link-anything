use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{ConnectInfo, Extension, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use link_protocol::{HostInfo, HostPermissions, OsKind, TrustedDevice};
use qrcode::render::unicode;
use qrcode::QrCode;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower_http::cors::CorsLayer;

use crate::auth::{
    extract_ip, formatted_code, require_admin_middleware, require_auth_middleware,
    require_controller_middleware, AuthContext, AuthManager, CodePayload, PairOutcome,
};
use crate::config::HostStore;
use crate::discovery::discover_lan_hosts;
use crate::files::{self, err, ApiErr};
use crate::host_priority;
use crate::rtc::{self, RemoteHub};
use crate::stay_awake::{self, count_transfer, Transfers};
use crate::video;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct WebAssets;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<HostStore>,
    pub auth: Arc<AuthManager>,
    pub remote: Arc<RemoteHub>,
    transfers: Transfers,
}

impl AppState {
    pub fn new(store: Arc<HostStore>) -> Self {
        let auth = Arc::new(AuthManager::new(Arc::clone(&store)));
        let remote = Arc::new(RemoteHub::new(Arc::clone(&store)));
        let transfers = Transfers::default();
        host_priority::watch(&remote);
        stay_awake::watch(&remote, transfers.clone());
        Self {
            store,
            auth,
            remote,
            transfers,
        }
    }

    pub fn with_remote(store: Arc<HostStore>, remote: Arc<RemoteHub>) -> Self {
        let auth = Arc::new(AuthManager::new(Arc::clone(&store)));
        Self {
            store,
            auth,
            remote,
            transfers: Transfers::default(),
        }
    }

    /// Forgets a device, invalidates its logins and closes whatever it has open.
    pub fn revoke_device(&self, device_id: &str) -> bool {
        let removed = self.auth.revoke_device(device_id);
        self.remote.kick_device(device_id);
        removed
    }

    /// Applies new permissions to the running host. Turning remote control off also ends the
    /// screens that are already open and releases keys they hold down.
    pub fn apply_permissions(&self, next: HostPermissions) -> anyhow::Result<()> {
        let remote_off = !next.allow_remote;
        self.store.config.write().expect("cfg lock").permissions = next;
        if remote_off {
            self.remote.kick_all_viewers();
        }
        self.store.save_config()
    }
}

pub fn build_router(state: AppState) -> Router {
    let transfer = from_fn_with_state(state.transfers.clone(), count_transfer);

    // Changes files or copies the clipboard: not for view-only devices.
    let controller_only = Router::new()
        .route(
            "/api/files/upload",
            post(files::upload_files)
                .layer(axum::extract::DefaultBodyLimit::disable())
                .layer(transfer.clone()),
        )
        .route("/api/files/mkdir", post(files::mkdir))
        .route("/api/files/rename", post(files::rename_item))
        .route("/api/files/item", delete(files::delete_item))
        .route(
            "/api/files/favorites",
            post(files::add_favorite).delete(files::remove_favorite),
        )
        .route(
            "/api/remote/clipboard",
            get(rtc::get_clipboard).post(rtc::set_clipboard),
        )
        .route_layer(from_fn(require_controller_middleware));

    // Decides who may do what: see `require_admin_middleware`.
    let admin_only = Router::new()
        .route("/api/remote/sessions/policy", post(rtc::set_remote_policy))
        .route(
            "/api/remote/sessions/:session_id/role",
            post(rtc::set_remote_session_role),
        )
        .route(
            "/api/remote/sessions/:session_id",
            delete(rtc::kick_remote_session),
        )
        .route("/api/devices/:id", delete(revoke_trusted_device))
        .route("/api/devices/pending", get(list_pending_approvals))
        .route("/api/devices/approve", post(approve_pending))
        .route("/api/devices/code", get(get_pairing_code))
        .route("/api/devices/rotate-code", post(rotate_pairing_code))
        .route("/api/settings/permissions", put(update_permissions))
        .route_layer(from_fn_with_state(
            Arc::clone(&state.store),
            require_admin_middleware,
        ));

    let protected = Router::new()
        .route("/api/host", get(get_host_info))
        .route("/api/files/roots", get(files::get_roots))
        .route("/api/files/list", get(files::list_dir))
        .route(
            "/api/files/download",
            get(files::download_file).layer(transfer.clone()),
        )
        .route("/api/files/thumbnail", get(files::thumbnail))
        .route("/api/files/favorites", get(files::get_favorites))
        .route("/api/video/library", get(video::library))
        .route(
            "/api/video/stream",
            get(video::stream_video).layer(transfer),
        )
        .route("/api/video/subtitles", get(video::get_subtitles))
        .route("/api/video/subtitle", get(video::serve_subtitle_vtt))
        .route(
            "/api/video/resume",
            get(video::get_resume).put(video::put_resume),
        )
        .route("/api/remote/displays", get(rtc::get_displays))
        .route("/api/remote/ice-config", get(rtc::get_ice_config))
        .route("/api/remote/sessions", get(rtc::get_remote_sessions))
        .route("/api/remote/webrtc/offer", post(rtc::webrtc_offer))
        .route("/ws/remote", get(rtc::ws_remote_handler))
        .route("/ws/control", get(rtc::ws_control_handler))
        .route("/api/devices", get(list_trusted_devices))
        .route("/api/discovery/lan", get(scan_lan))
        .merge(controller_only)
        .merge(admin_only)
        .route_layer(from_fn_with_state(
            Arc::clone(&state.auth),
            require_auth_middleware,
        ));

    Router::new()
        .route("/api/health", get(health))
        .route("/api/auth/pair", post(pair_handler))
        .route("/api/auth/pair/status", get(pair_status_handler))
        .route("/api/auth/challenge", post(challenge_handler))
        .route("/api/auth/verify", post(verify_handler))
        .merge(protected)
        .fallback(serve_embedded_pwa)
        .layer(CorsLayer::permissive())
        .with_state(state)
}

async fn health() -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "os": OsKind::current_host(),
    }))
}

#[derive(Debug, Deserialize)]
struct PairRequest {
    code: String,
    device_id: String,
    device_name: String,
    os: Option<OsKind>,
    public_key_b64: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PairResponse {
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<HostInfo>,
}

async fn pair_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(req): Json<PairRequest>,
) -> Result<Json<PairResponse>, ApiErr> {
    let ip = extract_ip(&headers, peer.as_ref());
    let view_only = is_view_only(&state, &req.device_id);
    let outcome = state
        .auth
        .pair_with_code(
            ip,
            &req.code,
            req.device_id,
            req.device_name,
            req.os.unwrap_or(OsKind::Web),
            req.public_key_b64,
        )
        .map_err(|(st, msg)| err(st, msg))?;

    match outcome {
        PairOutcome::Approved { token } => Ok(Json(PairResponse {
            status: "approved".into(),
            token: Some(token),
            request_id: None,
            host: Some(build_host_info(&state, view_only)),
        })),
        PairOutcome::Pending { request_id } => Ok(Json(PairResponse {
            status: "pending".into(),
            token: None,
            request_id: Some(request_id),
            host: None,
        })),
    }
}

#[derive(Debug, Deserialize)]
struct PairStatusQuery {
    request_id: String,
}

async fn pair_status_handler(
    State(state): State<AppState>,
    Query(q): Query<PairStatusQuery>,
) -> Result<Json<PairResponse>, ApiErr> {
    match state
        .auth
        .check_approval_status(&q.request_id)
        .map_err(|(st, msg)| err(st, msg))?
    {
        Some(token) => Ok(Json(PairResponse {
            status: "approved".into(),
            token: Some(token),
            request_id: None,
            host: Some(build_host_info(&state, false)),
        })),
        None => Ok(Json(PairResponse {
            status: "pending".into(),
            token: None,
            request_id: Some(q.request_id),
            host: None,
        })),
    }
}

#[derive(Debug, Deserialize)]
struct ChallengeReq {
    device_id: String,
}

async fn challenge_handler(
    State(state): State<AppState>,
    Json(req): Json<ChallengeReq>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    let challenge_b64 = state
        .auth
        .create_challenge(&req.device_id)
        .map_err(|(st, msg)| err(st, msg))?;
    Ok(Json(json!({ "challenge_b64": challenge_b64 })))
}

#[derive(Debug, Deserialize)]
struct VerifyReq {
    device_id: String,
    challenge_b64: String,
    signature_b64: String,
}

async fn verify_handler(
    State(state): State<AppState>,
    Json(req): Json<VerifyReq>,
) -> Result<Json<PairResponse>, ApiErr> {
    let token = state
        .auth
        .verify_challenge_login(&req.device_id, &req.challenge_b64, &req.signature_b64)
        .map_err(|(st, msg)| err(st, msg))?;
    Ok(Json(PairResponse {
        status: "approved".into(),
        token: Some(token),
        request_id: None,
        host: Some(build_host_info(
            &state,
            is_view_only(&state, &req.device_id),
        )),
    }))
}

fn is_view_only(state: &AppState, device_id: &str) -> bool {
    state.store.device_is_view_only(device_id).unwrap_or(false)
}

fn build_host_info(state: &AppState, view_only: bool) -> HostInfo {
    let cfg = state.store.config.read().expect("cfg lock").clone();
    HostInfo {
        host_id: state.store.identity.device_id.clone(),
        name: cfg.host_name,
        version: env!("CARGO_PKG_VERSION").into(),
        os: OsKind::current_host(),
        displays: state.remote.displays(),
        capabilities: state.remote.capabilities(),
        permissions: cfg.permissions,
        view_only,
    }
}

async fn get_host_info(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
) -> Json<HostInfo> {
    Json(build_host_info(&state, ctx.view_only))
}

async fn list_trusted_devices(State(state): State<AppState>) -> Json<Vec<TrustedDevice>> {
    Json(
        state
            .store
            .trusted_devices
            .read()
            .expect("trusted lock")
            .clone(),
    )
}

async fn revoke_trusted_device(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    if state.revoke_device(&id) {
        Ok(Json(json!({ "revoked": id })))
    } else {
        Err(err(StatusCode::NOT_FOUND, "Device not found"))
    }
}

async fn list_pending_approvals(
    State(state): State<AppState>,
) -> Json<Vec<link_protocol::PendingApproval>> {
    Json(state.auth.pending_approvals())
}

#[derive(Debug, Deserialize)]
struct ApproveBody {
    request_id: String,
    approved: bool,
}

async fn approve_pending(
    State(state): State<AppState>,
    Json(body): Json<ApproveBody>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    state
        .auth
        .decide_approval(&body.request_id, body.approved)
        .map_err(|(st, msg)| err(st, msg))?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_pairing_code(State(state): State<AppState>) -> Json<CodePayload> {
    Json(CodePayload {
        code: formatted_code(&state.auth.current_code()),
    })
}

async fn rotate_pairing_code(State(state): State<AppState>) -> Json<CodePayload> {
    Json(CodePayload {
        code: formatted_code(&state.auth.rotate_code()),
    })
}

async fn scan_lan() -> Json<Vec<link_protocol::DiscoveredHost>> {
    let hosts = tokio::task::spawn_blocking(|| discover_lan_hosts(750))
        .await
        .unwrap_or_default();
    Json(hosts)
}

async fn update_permissions(
    State(state): State<AppState>,
    Json(next): Json<HostPermissions>,
) -> Result<Json<HostPermissions>, ApiErr> {
    state
        .apply_permissions(next.clone())
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    Ok(Json(next))
}

async fn serve_embedded_pwa(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let target = if path.is_empty() { "index.html" } else { path };

    let asset = WebAssets::get(target).or_else(|| WebAssets::get("index.html"));
    let Some(file) = asset else {
        return (StatusCode::NOT_FOUND, "Embedded PWA not found").into_response();
    };

    let mime = asset_mime(if WebAssets::get(target).is_some() {
        target
    } else {
        "index.html"
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .body(Body::from(file.data.into_owned()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn asset_mime(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".webmanifest") {
        "application/manifest+json"
    } else if path.ends_with(".png") {
        "image/png"
    } else {
        "application/octet-stream"
    }
}

pub fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

/// The addresses at which other devices can open a host that listens on `bind`, the most useful first.
/// The last one is for this computer itself.
pub fn collect_host_urls(bind: SocketAddr, tls: bool) -> Vec<String> {
    let interfaces = local_ip_address::list_afinet_netifas()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(name, ip)| match ip {
            IpAddr::V4(ip) => Some((name, ip)),
            IpAddr::V6(_) => None,
        });
    let scheme = if tls { "https" } else { "http" };
    reachable_ips(bind.ip(), interfaces, main_ipv4())
        .into_iter()
        .map(|ip| format!("{scheme}://{}", SocketAddr::new(ip, bind.port())))
        .collect()
}

/// The address this computer uses towards the internet. Connecting a UDP socket sends nothing.
fn main_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    let anywhere_outside = Ipv4Addr::new(192, 0, 2, 1);
    socket.connect((anywhere_outside, 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

/// Networks that exist only inside this computer, for containers and virtual machines.
fn is_internal_network(interface: &str) -> bool {
    const PREFIXES: [&str; 17] = [
        "docker",
        "br-",
        "veth",
        "virbr",
        "lxc",
        "lxd",
        "incus",
        "podman",
        "cni",
        "flannel",
        "cali",
        "waydroid",
        "vmnet",
        "vboxnet",
        "bridge1",
        "virtualbox",
        "vmware",
    ];
    let interface = interface.to_ascii_lowercase();
    PREFIXES.iter().any(|p| interface.starts_with(p))
}

fn reachable_ips(
    bind: IpAddr,
    interfaces: impl IntoIterator<Item = (String, Ipv4Addr)>,
    main: Option<Ipv4Addr>,
) -> Vec<IpAddr> {
    if !bind.is_unspecified() {
        return vec![bind];
    }
    let mut ranked: Vec<(u8, Ipv4Addr)> = interfaces
        .into_iter()
        .filter(|(name, ip)| {
            // An address in use towards the internet counts, whatever its network is called: with a
            // virtual switch of Windows, or a bridge, that is how the computer is connected.
            !ip.is_loopback()
                && !ip.is_link_local()
                && (Some(*ip) == main || !is_internal_network(name))
        })
        .map(|(_, ip)| {
            let rank = if is_tailscale_ipv4(ip) {
                0
            } else if Some(ip) == main {
                1
            } else if ip.is_private() {
                2
            } else {
                3
            };
            (rank, ip)
        })
        .collect();
    ranked.sort();
    ranked.dedup();
    ranked
        .into_iter()
        .map(|(_, ip)| IpAddr::V4(ip))
        .chain([IpAddr::V4(Ipv4Addr::LOCALHOST)])
        .collect()
}

/// Address for the QR code: scanning it opens the viewer and pairs with the one-time code.
pub fn pairing_url(base: &str, code: &str) -> String {
    let digits: String = code.chars().filter(char::is_ascii_digit).collect();
    format!("{base}/#pair={digits}")
}

/// Prints how to connect: the pairing code, the addresses and a QR code to scan.
pub fn print_host_banner(bind: SocketAddr, tls: bool, code: &str, relay_url: Option<&str>) {
    let urls = collect_host_urls(bind, tls);

    println!("\n=======================================================");
    println!("  link-anything Host Active");
    println!("  10-Digit Pairing Code : {code}  (works once)");
    for u in &urls {
        println!("  Viewer URL            : {u}");
    }
    if let Some(r) = relay_url {
        println!("  Relay Signaling       : {r}");
    }
    println!("=======================================================\n");

    let Some(base) = urls
        .iter()
        .find(|u| !u.contains("://127.0.0.1:"))
        .or_else(|| urls.first())
    else {
        return;
    };
    if let Ok(qr) = QrCode::new(pairing_url(base, code).as_bytes()) {
        let rendered = qr
            .render::<unicode::Dense1x2>()
            .dark_color(unicode::Dense1x2::Light)
            .light_color(unicode::Dense1x2::Dark)
            .build();
        println!("{rendered}");
        println!("  Scan with the phone to connect and pair in one step.\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_that_other_devices_can_open_come_first() {
        let v4 = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        let interfaces = || {
            [
                ("lo", "127.0.0.1"),
                ("docker0", "172.17.0.1"),
                ("br-1f2e", "172.18.0.1"),
                ("lxcbr0", "10.0.3.1"),
                ("vEthernet (External)", "192.168.0.20"),
                ("wg0", "10.8.0.2"),
                ("tailscale0", "100.101.1.2"),
                ("eth9", "169.254.3.4"),
            ]
            .map(|(name, ip)| (name.to_string(), v4(ip)))
        };
        let shown = |bind: &str, main: Option<&str>| -> Vec<String> {
            reachable_ips(bind.parse().unwrap(), interfaces(), main.map(v4))
                .iter()
                .map(IpAddr::to_string)
                .collect()
        };
        assert_eq!(
            shown("0.0.0.0", Some("192.168.0.20")),
            ["100.101.1.2", "192.168.0.20", "10.8.0.2", "127.0.0.1"]
        );
        // The bridge of a computer that is connected through it.
        assert_eq!(shown("0.0.0.0", Some("10.0.3.1"))[1], "10.0.3.1");
        assert_eq!(shown("127.0.0.1", None), ["127.0.0.1"]);
        assert_eq!(shown("192.168.0.20", None), ["192.168.0.20"]);
    }
    use axum::body::Body;
    use axum::http::Request;
    use futures_util::{SinkExt, StreamExt};
    use http_body_util::BodyExt;
    use link_protocol::{ControlMessage, DeviceIdentity, InputEvent};
    use tokio::net::TcpListener;
    use tokio_tungstenite::{connect_async, tungstenite::Message as TMsg};
    use tower::ServiceExt;

    fn url_encode_query(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    fn test_state() -> (tempfile::TempDir, tempfile::TempDir, AppState) {
        let cfg_dir = tempfile::tempdir().expect("cfg tempdir");
        let root_dir = tempfile::tempdir().expect("root tempdir");
        let store = HostStore::for_testing(
            cfg_dir.path().to_path_buf(),
            vec![root_dir.path().to_path_buf()],
        );
        (cfg_dir, root_dir, AppState::new(store))
    }

    async fn pair_test_token(app: &Router, code: &str) -> String {
        let req = Request::builder()
            .method("POST")
            .uri("/api/auth/pair")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "code": code,
                    "device_id": "test-viewer-1",
                    "device_name": "Test Viewer",
                    "os": "linux"
                })
                .to_string(),
            ))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let val: serde_json::Value = serde_json::from_slice(&body).unwrap();
        val["token"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn unauthenticated_routes_return_401_and_pairing_lockout_works() {
        let (_cfg, _root, state) = test_state();
        let code = state.auth.current_code();
        let app = build_router(state);

        // Protected route without token -> 401
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/files/roots")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // Public PWA & health -> 200
        let root_res = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(root_res.status(), StatusCode::OK);

        // Valid pair -> token works
        let token = pair_test_token(&app, &code).await;
        let auth_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/files/roots")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auth_res.status(), StatusCode::OK);

        // 5 invalid codes from another IP -> 6th returns 429 Too Many Requests
        for i in 0..6 {
            let bad = Request::builder()
                .method("POST")
                .uri("/api/auth/pair")
                .header("content-type", "application/json")
                .header("x-forwarded-for", "203.0.113.42")
                .body(Body::from(
                    json!({
                        "code": "00000-00000",
                        "device_id": "attacker",
                        "device_name": "attacker"
                    })
                    .to_string(),
                ))
                .unwrap();
            let resp = app.clone().oneshot(bad).await.unwrap();
            if i < 5 {
                assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
            } else {
                assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
            }
        }
    }

    #[tokio::test]
    async fn ed25519_challenge_response_login_succeeds() {
        let (_cfg, _root, state) = test_state();
        let code = state.auth.current_code();
        let client_id = DeviceIdentity::generate();
        let app = build_router(state);

        // Pair once with client's Ed25519 public key
        let pair_req = Request::builder()
            .method("POST")
            .uri("/api/auth/pair")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "code": code,
                    "device_id": client_id.device_id,
                    "device_name": "CLI Client",
                    "os": "linux",
                    "public_key_b64": client_id.public_key_b64
                })
                .to_string(),
            ))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(pair_req).await.unwrap().status(),
            StatusCode::OK
        );

        // Request challenge
        let ch_req = Request::builder()
            .method("POST")
            .uri("/api/auth/challenge")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "device_id": client_id.device_id }).to_string(),
            ))
            .unwrap();
        let ch_resp = app.clone().oneshot(ch_req).await.unwrap();
        assert_eq!(ch_resp.status(), StatusCode::OK);
        let ch_json: serde_json::Value =
            serde_json::from_slice(&ch_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let challenge_b64 = ch_json["challenge_b64"].as_str().unwrap().to_string();
        let sig = client_id.sign_challenge(&challenge_b64).unwrap();

        let ver_req = Request::builder()
            .method("POST")
            .uri("/api/auth/verify")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "device_id": client_id.device_id,
                    "challenge_b64": challenge_b64,
                    "signature_b64": sig
                })
                .to_string(),
            ))
            .unwrap();
        let ver_resp = app.clone().oneshot(ver_req).await.unwrap();
        assert_eq!(ver_resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn file_sandbox_blocks_traversal_and_serves_ranges() {
        let (_cfg, root, state) = test_state();
        let code = state.auth.current_code();
        let sample_file = root.path().join("hello.txt");
        std::fs::write(&sample_file, b"0123456789abcdef").unwrap();

        let outside_dir = tempfile::tempdir().unwrap();
        let secret = outside_dir.path().join("secret.txt");
        std::fs::write(&secret, b"top-secret").unwrap();

        #[cfg(unix)]
        {
            let link_path = root.path().join("escape_link.txt");
            std::os::unix::fs::symlink(&secret, &link_path).unwrap();
        }

        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;

        // Path traversal attempt -> 403
        let trav_raw = format!("{}/../secret.txt", root.path().display());
        let trav = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/files/download?path={}",
                        url_encode_query(&trav_raw)
                    ))
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(trav.status(), StatusCode::FORBIDDEN);

        // Symlink outside root -> 403
        #[cfg(unix)]
        {
            let link_path = root.path().join("escape_link.txt");
            let sym = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!(
                            "/api/files/download?path={}",
                            url_encode_query(&link_path.to_string_lossy())
                        ))
                        .header("authorization", format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(sym.status(), StatusCode::FORBIDDEN);
        }

        // HTTP Range download -> 206 Partial Content
        let range_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/files/download?path={}",
                        url_encode_query(&sample_file.to_string_lossy())
                    ))
                    .header("authorization", format!("Bearer {token}"))
                    .header("range", "bytes=4-9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(range_res.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            range_res
                .headers()
                .get("content-range")
                .unwrap()
                .to_str()
                .unwrap(),
            "bytes 4-9/16"
        );
        let bytes = range_res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], b"456789");

        // Korean / non-ASCII filename download with &download=1 -> 200 OK attachment (never 500 JSON)
        let ko_file = root.path().join("테스트_문서.txt");
        std::fs::write(&ko_file, "안녕하세요 Link Anything".as_bytes()).unwrap();
        let ko_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/files/download?path={}&download=1",
                        url_encode_query(&ko_file.to_string_lossy())
                    ))
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ko_res.status(), StatusCode::OK);
        let cd = ko_res
            .headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cd.starts_with("attachment; "), "unexpected CD: {cd}");
        assert!(
            cd.contains("filename*=UTF-8''"),
            "missing RFC 5987 filename*: {cd}"
        );
        let ko_bytes = ko_res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&ko_bytes[..], "안녕하세요 Link Anything".as_bytes());
    }

    #[tokio::test]
    async fn a_web_page_among_the_files_cannot_use_the_login() {
        let (_cfg, root, state) = test_state();
        let code = state.auth.current_code();
        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;
        for (name, policy) in [
            ("invoice.html", Some("sandbox")),
            ("logo.svg", Some("sandbox")),
            // Browsers would not show it.
            ("manual.pdf", None),
        ] {
            let file = root.path().join(name);
            std::fs::write(&file, b"<script>fetch('/api/host')</script>").unwrap();
            let path = url_encode_query(&file.to_string_lossy());
            let request = Request::builder()
                .uri(format!("/api/files/download?path={path}&token={token}"))
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let sent = response.headers().get("content-security-policy");
            assert_eq!(sent.map(|v| v.to_str().unwrap()), policy, "{name}");
        }
    }

    #[tokio::test]
    async fn video_library_subtitle_conversion_and_resume_work() {
        let (_cfg, root, state) = test_state();
        let code = state.auth.current_code();
        let mp4 = root.path().join("clip.mp4");
        let srt = root.path().join("clip.ko.srt");
        std::fs::write(&mp4, b"ftypmp42data").unwrap();
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,500\n안녕하세요\n").unwrap();

        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;

        let lib_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/video/library")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lib_res.status(), StatusCode::OK);
        let items: Vec<link_protocol::VideoItem> =
            serde_json::from_slice(&lib_res.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].subtitles.len(), 1);

        let sub_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/video/subtitle?path={}",
                        url_encode_query(&srt.to_string_lossy())
                    ))
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sub_res.status(), StatusCode::OK);
        let vtt = String::from_utf8(
            sub_res
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:02.500"));

        let put_resume = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/video/resume")
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "path": mp4.to_string_lossy(),
                            "position_sec": 42.5,
                            "duration_sec": 120.0
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_resume.status(), StatusCode::OK);

        let get_resume = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/video/resume?path={}",
                        url_encode_query(&mp4.to_string_lossy())
                    ))
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let saved: Option<link_protocol::ResumeState> =
            serde_json::from_slice(&get_resume.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert!((saved.unwrap().position_sec - 42.5).abs() < 0.01);
    }

    #[tokio::test]
    async fn ws_remote_streams_jpeg_frames_and_webrtc_offer_returns_h264_answer() {
        let (_cfg, _root, state) = test_state();
        let code = state.auth.current_code();
        let app = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let pair: PairResponse = client
            .post(format!("http://{addr}/api/auth/pair"))
            .json(&json!({
                "code": code,
                "device_id": "e2e-viewer",
                "device_name": "E2E",
                "os": "linux"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let token = pair.token.unwrap();

        // 1. Test WS /ws/remote binary JPEG frame + input ping/pong
        let (mut ws, _) = connect_async(format!("ws://{addr}/ws/remote?token={token}"))
            .await
            .unwrap();
        ws.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::Input(InputEvent::ImeToggle)).unwrap(),
        ))
        .await
        .unwrap();
        ws.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::Ping { ts: 1234 }).unwrap(),
        ))
        .await
        .unwrap();

        let mut got_jpeg = false;
        let mut got_pong = false;
        for _ in 0..20 {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(3), ws.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            match frame {
                TMsg::Binary(bin) if bin.len() > 15 && bin[0] == 0x01 => {
                    assert_eq!(&bin[13..15], &[0xFF, 0xD8]);
                    got_jpeg = true;
                }
                TMsg::Text(txt) if txt.contains("pong") => {
                    got_pong = true;
                }
                _ => {}
            }
            if got_jpeg && got_pong {
                break;
            }
        }
        assert!(got_jpeg, "expected binary JPEG frame from headless host");
        assert!(got_pong, "expected pong response");
        let _ = ws.close(None).await;

        // 2. Test WebRTC Offer -> Answer SDP negotiation
        let mut me = webrtc::api::media_engine::MediaEngine::default();
        me.register_default_codecs().unwrap();
        let api = webrtc::api::APIBuilder::new().with_media_engine(me).build();
        let pc = api
            .new_peer_connection(
                webrtc::peer_connection::configuration::RTCConfiguration::default(),
            )
            .await
            .unwrap();
        pc.add_transceiver_from_kind(
            webrtc::rtp_transceiver::rtp_codec::RTPCodecType::Video,
            Some(webrtc::rtp_transceiver::RTCRtpTransceiverInit {
                direction: webrtc::rtp_transceiver::rtp_transceiver_direction::RTCRtpTransceiverDirection::Recvonly,
                send_encodings: vec![],
            }),
        )
        .await
        .unwrap();
        let _dc = pc.create_data_channel("control", None).await.unwrap();
        let offer = pc.create_offer(None).await.unwrap();

        let ans_resp = client
            .post(format!("http://{addr}/api/remote/webrtc/offer"))
            .bearer_auth(&token)
            .json(&json!({ "viewer_id": "e2e-viewer", "sdp": offer.sdp }))
            .send()
            .await
            .unwrap();
        assert_eq!(ans_resp.status(), StatusCode::OK);
        let ans_json: serde_json::Value = ans_resp.json().await.unwrap();
        let ans_sdp = ans_json["sdp"].as_str().unwrap();
        assert!(ans_sdp.contains("m=video"));
        assert!(ans_sdp.contains("H264"));
        let _ = pc.close().await;
    }

    #[tokio::test]
    async fn manual_approval_persists_ed25519_key_for_relogin() {
        let (_cfg, _root, state) = test_state();
        state.store.config.write().expect("cfg lock").auto_approve = false;
        let code = state.auth.current_code();
        let client_id = DeviceIdentity::generate();
        let auth_mgr = Arc::clone(&state.auth);
        let app = build_router(state);

        // 1. Pair without auto-approve -> returns pending request_id
        let pair_req = Request::builder()
            .method("POST")
            .uri("/api/auth/pair")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "code": code,
                    "device_id": client_id.device_id,
                    "device_name": "GUI Client",
                    "os": "linux",
                    "public_key_b64": client_id.public_key_b64
                })
                .to_string(),
            ))
            .unwrap();
        let pair_resp = app.clone().oneshot(pair_req).await.unwrap();
        assert_eq!(pair_resp.status(), StatusCode::OK);
        let pair_json: PairResponse =
            serde_json::from_slice(&pair_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(pair_json.status, "pending");
        let req_id = pair_json.request_id.expect("pending request_id");

        // 2. Host owner approves pending request
        auth_mgr.decide_approval(&req_id, true).unwrap();

        // 3. Viewer polls /api/auth/pair/status -> receives approved token
        let status_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/auth/pair/status?request_id={req_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let status_json: PairResponse =
            serde_json::from_slice(&status_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(status_json.status, "approved");
        assert!(status_json.token.is_some());

        // 4. Subsequent reconnect using Ed25519 challenge-response succeeds without re-entering code
        let ch_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/challenge")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({ "device_id": client_id.device_id }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ch_resp.status(), StatusCode::OK);
        let ch_json: serde_json::Value =
            serde_json::from_slice(&ch_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let challenge_b64 = ch_json["challenge_b64"].as_str().unwrap().to_string();
        let sig = client_id.sign_challenge(&challenge_b64).unwrap();

        let ver_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/verify")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "device_id": client_id.device_id,
                            "challenge_b64": challenge_b64,
                            "signature_b64": sig
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ver_resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn multi_controller_fanout_audio_sidecar_select_display_and_session_api() {
        use link_capture::headless::{HeadlessCapturer, MockInputInjector};
        use link_protocol::{
            ArbitrationPolicy, HostSessionSummary, InputRole, KeyModifiers, TransportMode,
        };
        use std::sync::Mutex;

        let cfg_dir = tempfile::tempdir().unwrap();
        let root_dir = tempfile::tempdir().unwrap();
        let store = HostStore::for_testing(
            cfg_dir.path().to_path_buf(),
            vec![root_dir.path().to_path_buf()],
        );
        let mock_inj = MockInputInjector::default();
        let recorded_inputs: Arc<Mutex<Vec<InputEvent>>> = Arc::clone(&mock_inj.events);
        let remote = Arc::new(RemoteHub::with_components(
            Arc::clone(&store),
            Some(Box::new(HeadlessCapturer::default())),
            Box::new(mock_inj),
        ));
        let state = AppState::with_remote(Arc::clone(&store), Arc::clone(&remote));
        let auth = Arc::clone(&state.auth);
        let app = build_router(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let pair1: PairResponse = client
            .post(format!("http://{addr}/api/auth/pair"))
            .json(&json!({
                "code": auth.current_code(),
                "device_id": "ctrl-1",
                "device_name": "Controller One",
                "os": "linux"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let tok1 = pair1.token.unwrap();

        let pair2: PairResponse = client
            .post(format!("http://{addr}/api/auth/pair"))
            .json(&json!({
                "code": auth.current_code(),
                "device_id": "ctrl-2",
                "device_name": "Controller Two",
                "os": "web"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let tok2 = pair2.token.unwrap();

        // Set policy to SingleLock via HTTP API
        let pol_resp = client
            .post(format!("http://{addr}/api/remote/sessions/policy"))
            .bearer_auth(&tok1)
            .json(&json!({ "policy": "single_lock" }))
            .send()
            .await
            .unwrap();
        assert_eq!(pol_resp.status(), StatusCode::OK);

        // Connect Viewer 1 (WsH264) & Viewer 2 (WsH264) + Audio-Only Sidecar
        let (mut ws1, _) = connect_async(format!("ws://{addr}/ws/remote?token={tok1}"))
            .await
            .unwrap();
        ws1.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::Hello {
                viewer_id: Some("ctrl-1".into()),
                device_name: Some("Controller One".into()),
                os: Some(OsKind::Linux),
                supports_h264: true,
                supports_tile: true,
                supports_tile_moves: true,
                preferred_transport: Some(TransportMode::WsH264),
                audio_only: false,
            })
            .unwrap(),
        ))
        .await
        .unwrap();

        let (mut ws2, _) = connect_async(format!("ws://{addr}/ws/remote?token={tok2}"))
            .await
            .unwrap();
        ws2.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::Hello {
                viewer_id: Some("ctrl-2".into()),
                device_name: Some("Controller Two".into()),
                os: Some(OsKind::Web),
                supports_h264: true,
                supports_tile: true,
                supports_tile_moves: true,
                preferred_transport: Some(TransportMode::WsH264),
                audio_only: false,
            })
            .unwrap(),
        ))
        .await
        .unwrap();

        // Audio-only sidecar must NOT register a duplicate viewer session
        let (mut ws_aud, _) = connect_async(format!("ws://{addr}/ws/remote?token={tok2}"))
            .await
            .unwrap();
        ws_aud
            .send(TMsg::Text(
                serde_json::to_string(&ControlMessage::SwitchTransport {
                    mode: TransportMode::WebRtc,
                    audio_only: true,
                })
                .unwrap(),
            ))
            .await
            .unwrap();

        // Both ws1 and ws2 receive 0x03 H.264 IDR frames from the single shared worker
        let mut got_h264_1 = false;
        let mut got_session_1 = false;
        for _ in 0..20 {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(3), ws1.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            match msg {
                TMsg::Binary(bin) if bin.len() > 18 && bin[0] == 0x03 => {
                    assert_eq!(bin[1] & 0x01, 0x01, "expected IDR keyframe flag");
                    got_h264_1 = true;
                }
                TMsg::Text(txt) if txt.contains("session_state") => {
                    got_session_1 = true;
                }
                _ => {}
            }
            if got_h264_1 && got_session_1 {
                break;
            }
        }
        assert!(got_h264_1, "ws1 should receive 0x03 H.264 frame");
        assert!(got_session_1, "ws1 should receive SessionState");

        let mut got_h264_2 = false;
        for _ in 0..20 {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(3), ws2.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            if let TMsg::Binary(bin) = msg {
                if bin.len() > 18 && bin[0] == 0x03 {
                    got_h264_2 = true;
                    break;
                }
            }
        }
        assert!(got_h264_2, "ws2 should receive 0x03 H.264 frame");

        // Verify GET /api/remote/sessions has exactly 2 viewers (not 3) and 1 shared H264 worker
        let summary: HostSessionSummary = client
            .get(format!("http://{addr}/api/remote/sessions"))
            .bearer_auth(&tok1)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(summary.policy, ArbitrationPolicy::SingleLock);
        assert_eq!(summary.viewers.len(), 2);
        assert_eq!(remote.active_subscribed_worker_count(), 1);

        let v1_id = summary
            .viewers
            .iter()
            .find(|v| v.device_id == "ctrl-1")
            .unwrap()
            .session_id
            .clone();
        let v2_id = summary
            .viewers
            .iter()
            .find(|v| v.device_id == "ctrl-2")
            .unwrap()
            .session_id
            .clone();

        // ws1 holds KeyF; ws2's KeyG is rejected while ws1 holds lock
        ws1.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
                code: "KeyF".into(),
                key: "f".into(),
                down: true,
                modifiers: KeyModifiers::default(),
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
        ws2.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::Input(InputEvent::Key {
                code: "KeyG".into(),
                key: "g".into(),
                down: true,
                modifiers: KeyModifiers::default(),
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        {
            let evs = recorded_inputs.lock().unwrap();
            assert!(evs
                .iter()
                .any(|e| matches!(e, InputEvent::Key { code, down: true, .. } if code == "KeyF")));
            assert!(!evs
                .iter()
                .any(|e| matches!(e, InputEvent::Key { code, .. } if code == "KeyG")));
        }

        // Downgrade v1 to ViewOnly via HTTP API -> KeyF must be auto-released!
        let role_resp = client
            .post(format!("http://{addr}/api/remote/sessions/{v1_id}/role"))
            .bearer_auth(&tok1)
            .json(&json!({ "role": InputRole::ViewOnly }))
            .send()
            .await
            .unwrap();
        assert_eq!(role_resp.status(), StatusCode::OK);
        {
            let evs = recorded_inputs.lock().unwrap();
            assert!(evs
                .iter()
                .any(|e| matches!(e, InputEvent::Key { code, down: false, .. } if code == "KeyF")));
        }

        // Switch ws2 to TileDelta (0x04) and SelectDisplay headless-2 -> DisplaySelected + 0x04
        ws2.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::SwitchTransport {
                mode: TransportMode::WsTile,
                audio_only: false,
            })
            .unwrap(),
        ))
        .await
        .unwrap();
        ws2.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::SelectDisplay {
                id: "headless-2".into(),
            })
            .unwrap(),
        ))
        .await
        .unwrap();

        let mut got_disp_sel = false;
        let mut got_tile_2 = false;
        for _ in 0..30 {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(3), ws2.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            match msg {
                TMsg::Text(txt)
                    if txt.contains("display_selected") && txt.contains("headless-2") =>
                {
                    got_disp_sel = true;
                }
                TMsg::Binary(bin) if bin.len() > 24 && bin[0] == 0x04 => {
                    let fb_w = u16::from_be_bytes([bin[10], bin[11]]);
                    let fb_h = u16::from_be_bytes([bin[12], bin[13]]);
                    if (fb_w, fb_h) == (1024, 768) {
                        got_tile_2 = true;
                    }
                }
                _ => {}
            }
            if got_disp_sel && got_tile_2 {
                break;
            }
        }
        assert!(got_disp_sel, "expected DisplaySelected for headless-2");
        assert!(got_tile_2, "expected 0x04 TileDelta frame at 1024x768");

        // Missing SelectDisplay -> pushes DisplaysUpdated instead of freezing
        ws2.send(TMsg::Text(
            serde_json::to_string(&ControlMessage::SelectDisplay {
                id: "nonexistent-monitor".into(),
            })
            .unwrap(),
        ))
        .await
        .unwrap();
        let mut got_displays_updated = false;
        for _ in 0..20 {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(3), ws2.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            if let TMsg::Text(txt) = msg {
                if txt.contains("displays_updated") {
                    got_displays_updated = true;
                    break;
                }
            }
        }
        assert!(
            got_displays_updated,
            "expected DisplaysUpdated on invalid display"
        );

        // Kick v2 via DELETE /api/remote/sessions/:session_id
        let del_resp = client
            .delete(format!("http://{addr}/api/remote/sessions/{v2_id}"))
            .bearer_auth(&tok1)
            .send()
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);

        let after_kick: HostSessionSummary = client
            .get(format!("http://{addr}/api/remote/sessions"))
            .bearer_auth(&tok1)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(after_kick.viewers.len(), 1);

        let _ = ws1.close(None).await;
        let _ = ws2.close(None).await;
        let _ = ws_aud.close(None).await;
    }

    #[tokio::test]
    async fn wss_remote_clean_close_sends_tls_close_notify_without_unexpected_eof() {
        let (_cfg, _root, state) = test_state();
        let code = state.auth.current_code();
        let known_hosts = Arc::clone(&state.store.known_hosts);
        let remote_shutdown = Arc::clone(&state.remote);
        let tls_cfg = crate::tls::load_or_create_tls_config(&state.store.config_dir)
            .await
            .expect("tls config");
        let acceptor = crate::tls::build_tls_acceptor(tls_cfg);
        let handle = axum_server::Handle::new();
        let listen_handle = handle.clone();
        let app = build_router(state);

        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = std_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum_server::from_tcp(std_listener)
                .acceptor(acceptor)
                .handle(listen_handle)
                .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                .await;
        });

        let tls = known_hosts.tls_config(&format!("https://{addr}"));
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(tls.clone())
            .build()
            .unwrap();
        let pair: PairResponse = client
            .post(format!("https://{addr}/api/auth/pair"))
            .json(&json!({
                "code": code,
                "device_id": "tls-e2e-viewer",
                "device_name": "TLS Viewer",
                "os": "windows"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let token = pair.token.unwrap();

        let ws_url = format!("wss://{addr}/ws/remote?token={token}");
        let connector = Some(tokio_tungstenite::Connector::Rustls(Arc::new(tls)));
        let (mut ws, _) =
            tokio_tungstenite::connect_async_tls_with_config(&ws_url, None, true, connector)
                .await
                .expect("wss connect");

        // Wait for at least one binary frame to prove active streaming over WSS.
        let mut got_frame = false;
        for _ in 0..10 {
            let item = tokio::time::timeout(std::time::Duration::from_secs(3), ws.next())
                .await
                .expect("frame timeout")
                .expect("stream open")
                .expect("valid ws frame");
            if matches!(item, TMsg::Binary(_)) {
                got_frame = true;
                break;
            }
        }
        assert!(got_frame, "expected binary frame over WSS");

        // Trigger host shutdown: active WS session must close cleanly without TLS UnexpectedEof.
        remote_shutdown.shutdown_all_sessions();
        handle.graceful_shutdown(Some(std::time::Duration::from_millis(500)));

        let mut saw_close = false;
        for _ in 0..32 {
            match tokio::time::timeout(std::time::Duration::from_secs(2), ws.next()).await {
                Ok(Some(Ok(TMsg::Close(_)))) => {
                    saw_close = true;
                }
                Ok(Some(Ok(_))) => continue,
                Ok(None) => break,
                Ok(Some(Err(e))) => {
                    panic!("expected clean TLS close without UnexpectedEof, got error: {e}");
                }
                Err(_) => panic!("timed out waiting for WSS close"),
            }
        }
        assert!(
            saw_close,
            "expected explicit WebSocket Close frame before EOF"
        );
    }

    #[tokio::test]
    async fn ws_remote_rejects_with_403_when_allow_remote_disabled() {
        let (_cfg, _root, state) = test_state();
        {
            let mut cfg = state.store.config.write().unwrap();
            cfg.permissions.allow_remote = false;
        }
        let code = state.auth.current_code();
        let app = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let pair: PairResponse = client
            .post(format!("http://{addr}/api/auth/pair"))
            .json(&json!({
                "code": code,
                "device_id": "perm-viewer",
                "device_name": "Perm",
                "os": "windows"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let token = pair.token.unwrap();

        for path in ["ws/remote", "ws/control"] {
            let err = connect_async(format!("ws://{addr}/{path}?token={token}"))
                .await
                .expect_err("expected 403 rejection before upgrade");
            match err {
                tokio_tungstenite::tungstenite::Error::Http(resp) => {
                    assert_eq!(resp.status().as_u16(), 403, "path={path}");
                }
                other => panic!("expected HTTP 403 error for {path}, got {other:?}"),
            }
        }
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        token: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    async fn upload(
        app: &Router,
        token: &str,
        dir: &std::path::Path,
        extra: &str,
        name: &str,
        content: &str,
    ) -> (StatusCode, serde_json::Value) {
        let body = format!(
            "--XX\r\nContent-Disposition: form-data; name=\"f\"; filename=\"{name}\"\r\n\r\n{content}\r\n--XX--\r\n"
        );
        let req = Request::builder()
            .method("POST")
            .uri(format!(
                "/api/files/upload?dir={}{extra}",
                url_encode_query(&dir.to_string_lossy())
            ))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "multipart/form-data; boundary=XX")
            .body(Body::from(body))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    fn names_in(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn view_only_devices_cannot_change_anything() {
        let (_cfg, root, state) = test_state();
        std::fs::write(root.path().join("a.txt"), "a").unwrap();
        let code = state.auth.current_code();
        let store = Arc::clone(&state.store);
        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;
        store.set_device_view_only("test-viewer-1", true);

        let dir = root.path().to_string_lossy().into_owned();
        let file = root.path().join("a.txt").to_string_lossy().into_owned();
        let perms = serde_json::to_value(store.permissions()).unwrap();
        for (method, uri, body) in [
            (
                "POST",
                "/api/files/mkdir".to_string(),
                Some(json!({"dir": dir, "name": "x"})),
            ),
            (
                "POST",
                "/api/files/rename".to_string(),
                Some(json!({"path": file, "new_name": "b.txt"})),
            ),
            (
                "DELETE",
                format!("/api/files/item?path={}", url_encode_query(&file)),
                None,
            ),
            ("GET", "/api/remote/clipboard".to_string(), None),
            (
                "POST",
                "/api/remote/clipboard".to_string(),
                Some(json!({"text": "x"})),
            ),
            ("PUT", "/api/settings/permissions".to_string(), Some(perms)),
            ("GET", "/api/devices/code".to_string(), None),
            ("GET", "/api/devices/pending".to_string(), None),
            (
                "POST",
                "/api/remote/sessions/policy".to_string(),
                Some(json!({"policy": "shared"})),
            ),
        ] {
            let (status, _) = call(&app, method, &uri, &token, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
        }
        let (status, _) = upload(&app, &token, root.path(), "", "b.txt", "b").await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(names_in(root.path()), ["a.txt"]);

        // Watching and reading stay available.
        let (status, _) = call(&app, "GET", "/api/files/roots", &token, None).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_files_only_host_cannot_be_opened_up_remotely() {
        let (_cfg, _root, state) = test_state();
        state.store.config.write().unwrap().permissions.allow_remote = false;
        let code = state.auth.current_code();
        let admin = state.auth.issue_local_admin_token();
        let store = Arc::clone(&state.store);
        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;

        let mut wanted = store.permissions();
        wanted.allow_remote = true;
        let wanted = serde_json::to_value(wanted).unwrap();
        let uri = "/api/settings/permissions";
        let (status, _) = call(&app, "PUT", uri, &token, Some(wanted.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!store.permissions().allow_remote);

        // The host computer itself still can.
        let (status, _) = call(&app, "PUT", uri, &admin, Some(wanted)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(store.permissions().allow_remote);
    }

    #[tokio::test]
    async fn uploads_never_replace_a_file_unless_asked() {
        let (_cfg, root, state) = test_state();
        std::fs::write(root.path().join("note.txt"), "old").unwrap();
        let code = state.auth.current_code();
        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;
        let read = |name: &str| std::fs::read_to_string(root.path().join(name)).unwrap();

        let (status, body) = upload(&app, &token, root.path(), "", "note.txt", "new").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["uploaded"][0]
            .as_str()
            .unwrap()
            .ends_with("note (1).txt"));
        assert_eq!(read("note.txt"), "old");
        assert_eq!(read("note (1).txt"), "new");

        let extra = "&on_conflict=overwrite";
        let (status, _) = upload(&app, &token, root.path(), extra, "note.txt", "newer").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(read("note.txt"), "newer");
        assert_eq!(names_in(root.path()), ["note (1).txt", "note.txt"]);
    }

    #[tokio::test]
    async fn an_interrupted_upload_leaves_the_old_file_and_no_leftovers() {
        let (_cfg, root, state) = test_state();
        std::fs::write(root.path().join("note.txt"), "old").unwrap();
        let code = state.auth.current_code();
        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;

        // The closing boundary never arrives, as when the phone loses its connection.
        let cut =
            "--XX\r\nContent-Disposition: form-data; name=\"f\"; filename=\"note.txt\"\r\n\r\npart";
        let req = Request::builder()
            .method("POST")
            .uri(format!(
                "/api/files/upload?on_conflict=overwrite&dir={}",
                url_encode_query(&root.path().to_string_lossy())
            ))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "multipart/form-data; boundary=XX")
            .body(Body::from(cut))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(names_in(root.path()), ["note.txt"]);
        assert_eq!(
            std::fs::read_to_string(root.path().join("note.txt")).unwrap(),
            "old"
        );
    }

    #[tokio::test]
    async fn renaming_onto_an_existing_file_is_refused() {
        let (_cfg, root, state) = test_state();
        std::fs::write(root.path().join("a.txt"), "a").unwrap();
        std::fs::write(root.path().join("b.txt"), "b").unwrap();
        let code = state.auth.current_code();
        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;
        let a = root.path().join("a.txt").to_string_lossy().into_owned();
        let rename = |to: &str| Some(json!({ "path": a, "new_name": to }));

        let uri = "/api/files/rename";
        let (status, _) = call(&app, "POST", uri, &token, rename("b.txt")).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            std::fs::read_to_string(root.path().join("b.txt")).unwrap(),
            "b"
        );
        let (status, _) = call(&app, "POST", uri, &token, rename("c.txt")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(names_in(root.path()), ["b.txt", "c.txt"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_to_a_shared_folder_can_be_opened() {
        use std::os::unix::fs::symlink;
        let (_cfg, root, state) = test_state();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("photos")).unwrap();
        symlink(root.path().join("photos"), root.path().join("inside")).unwrap();
        symlink(outside.path(), root.path().join("outside")).unwrap();
        let app = build_router(state.clone());
        let token = pair_test_token(&app, &state.auth.current_code()).await;

        let (status, list) = call(&app, "GET", "/api/files/list", &token, None).await;
        assert_eq!(status, StatusCode::OK);
        let is_dir = |name: &str| {
            let entries = list["entries"].as_array().unwrap();
            let entry = entries.iter().find(|e| e["name"] == name).unwrap();
            entry["is_dir"].as_bool().unwrap()
        };
        assert!(is_dir("photos") && is_dir("inside"));
        assert!(!is_dir("outside"));
    }

    #[tokio::test]
    async fn thumbnails_of_phone_photos_are_upright() {
        let (_cfg, root, state) = test_state();
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(200, 100)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        // "Turn right by 90 degrees" as the only entry of an EXIF block.
        let exif = b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut photo = jpeg.into_inner();
        photo.splice(2..2, exif.iter().copied());
        let path = root.path().join("photo.jpg");
        std::fs::write(&path, photo).unwrap();

        let app = build_router(state.clone());
        let token = pair_test_token(&app, &state.auth.current_code()).await;
        let uri = format!(
            "/api/files/thumbnail?path={}",
            url_encode_query(&path.to_string_lossy())
        );
        let req = Request::builder()
            .uri(uri)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let thumb = image::load_from_memory(&bytes).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (128, 256));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn deleting_or_renaming_a_link_leaves_its_target_alone() {
        let (_cfg, root, state) = test_state();
        let photos = root.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        std::fs::write(photos.join("1.jpg"), "x").unwrap();
        std::os::unix::fs::symlink(&photos, root.path().join("link")).unwrap();
        let code = state.auth.current_code();
        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;

        let link = root.path().join("link").to_string_lossy().into_owned();
        let body = Some(json!({ "path": link, "new_name": "link2" }));
        let (status, _) = call(&app, "POST", "/api/files/rename", &token, body).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(names_in(root.path()), ["link2", "photos"]);

        let link2 = root.path().join("link2").to_string_lossy().into_owned();
        let uri = format!("/api/files/item?path={}", url_encode_query(&link2));
        let (status, _) = call(&app, "DELETE", &uri, &token, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(names_in(root.path()), ["photos"]);
        assert_eq!(names_in(&photos), ["1.jpg"]);

        // The shared folder itself stays.
        let uri = format!(
            "/api/files/item?path={}",
            url_encode_query(&root.path().to_string_lossy())
        );
        let (status, _) = call(&app, "DELETE", &uri, &token, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    type Ws = tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >;

    async fn serve(state: AppState) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_router(state);
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        addr
    }

    async fn pair_over_http(state: &AppState, addr: SocketAddr, device: &str) -> String {
        let resp: serde_json::Value = reqwest::Client::new()
            .post(format!("http://{addr}/api/auth/pair"))
            .json(&json!({
                "code": state.auth.current_code(),
                "device_id": device,
                "device_name": device,
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        resp["token"].as_str().expect("token").to_string()
    }

    async fn open_ws(addr: SocketAddr, path: &str, token: &str) -> Ws {
        let sep = if path.contains('?') { '&' } else { '?' };
        connect_async(format!("ws://{addr}{path}{sep}token={token}"))
            .await
            .unwrap()
            .0
    }

    async fn say_hello(ws: &mut Ws) -> (String, link_protocol::InputRole) {
        let hello = ControlMessage::Hello {
            viewer_id: None,
            device_name: None,
            os: None,
            supports_h264: false,
            supports_tile: true,
            supports_tile_moves: true,
            preferred_transport: Some(link_protocol::TransportMode::WsTile),
            audio_only: false,
        };
        ws.send(TMsg::Text(serde_json::to_string(&hello).unwrap()))
            .await
            .unwrap();
        wait_for(ws, |m| match m {
            ControlMessage::SessionState {
                session_id, role, ..
            } => Some((session_id, role)),
            _ => None,
        })
        .await
    }

    async fn wait_for<T>(ws: &mut Ws, pick: impl Fn(ControlMessage) -> Option<T>) -> T {
        let search = async {
            while let Some(Ok(msg)) = ws.next().await {
                let TMsg::Text(txt) = msg else { continue };
                if let Some(found) = serde_json::from_str(&txt).ok().and_then(&pick) {
                    return found;
                }
            }
            panic!("connection closed before the expected message");
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), search)
            .await
            .expect("expected message did not arrive")
    }

    #[tokio::test]
    async fn revoking_a_device_closes_its_screen_and_says_why() {
        let (_cfg, _root, state) = test_state();
        let addr = serve(state.clone()).await;
        let token = pair_over_http(&state, addr, "phone").await;
        let mut ws = open_ws(addr, "/ws/remote", &token).await;
        say_hello(&mut ws).await;

        assert!(state.revoke_device("phone"));
        let reason = wait_for(&mut ws, |m| match m {
            ControlMessage::SessionEnded { reason } => Some(reason),
            _ => None,
        })
        .await;
        assert_eq!(reason, link_protocol::SessionEndReason::Revoked);
        assert!(state.remote.sessions_summary().viewers.is_empty());
        assert!(
            connect_async(format!("ws://{addr}/ws/remote?token={token}"))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_view_only_device_stays_view_only_after_reconnecting() {
        use link_protocol::InputRole;
        let (_cfg, _root, state) = test_state();
        let addr = serve(state.clone()).await;
        let token = pair_over_http(&state, addr, "guest").await;
        let mut ws = open_ws(addr, "/ws/remote", &token).await;
        let (session_id, role) = say_hello(&mut ws).await;
        assert_eq!(role, InputRole::Controller);
        state
            .remote
            .set_viewer_role(&session_id, InputRole::ViewOnly, None)
            .unwrap();
        drop(ws);

        let mut again = open_ws(addr, "/ws/remote", &token).await;
        assert_eq!(say_hello(&mut again).await.1, InputRole::ViewOnly);
    }

    #[tokio::test]
    async fn limiting_yourself_can_be_undone_and_ends_with_the_session() {
        use link_protocol::InputRole;
        let (_cfg, _root, state) = test_state();
        let app = build_router(state.clone());
        let addr = serve(state.clone()).await;
        let token = pair_over_http(&state, addr, "phone").await;
        let mut ws = open_ws(addr, "/ws/remote", &token).await;
        let (session_id, _) = say_hello(&mut ws).await;

        let route = format!("/api/remote/sessions/{session_id}/role");
        for role in ["view_only", "controller", "view_only"] {
            let body = Some(json!({ "role": role }));
            let (status, summary) = call(&app, "POST", &route, &token, body).await;
            assert_eq!(status, StatusCode::OK, "{role}");
            assert_eq!(summary["viewers"][0]["role"], role);
        }
        drop(ws);

        let mut again = open_ws(addr, "/ws/remote", &token).await;
        assert_eq!(say_hello(&mut again).await.1, InputRole::Controller);
    }

    #[tokio::test]
    async fn a_device_cannot_attach_its_input_to_another_devices_session() {
        let (_cfg, _root, state) = test_state();
        let addr = serve(state.clone()).await;
        let owner = pair_over_http(&state, addr, "owner").await;
        let guest = pair_over_http(&state, addr, "guest").await;
        state.store.set_device_view_only("guest", true);
        let mut owner_ws = open_ws(addr, "/ws/remote", &owner).await;
        let (owner_session, _) = say_hello(&mut owner_ws).await;

        let path = format!("/ws/control?session_id={owner_session}");
        let mut guest_ws = open_ws(addr, &path, &guest).await;
        let click = ControlMessage::Input(InputEvent::MouseMoveRel { dx: 1.0, dy: 1.0 });
        guest_ws
            .send(TMsg::Text(serde_json::to_string(&click).unwrap()))
            .await
            .unwrap();
        // Answered after the input above was handled.
        guest_ws
            .send(TMsg::Text(
                serde_json::to_string(&ControlMessage::Ping { ts: 7 }).unwrap(),
            ))
            .await
            .unwrap();
        wait_for(&mut guest_ws, |m| {
            matches!(m, ControlMessage::Pong { ts: 7 }).then_some(())
        })
        .await;
        assert_eq!(state.remote.injected_input_count(), 0);
    }

    #[tokio::test]
    async fn an_invalid_webrtc_offer_leaves_no_viewer_behind() {
        let (_cfg, _root, state) = test_state();
        let code = state.auth.current_code();
        let remote = Arc::clone(&state.remote);
        let app = build_router(state);
        let token = pair_test_token(&app, &code).await;
        for sdp in [
            "nonsense",
            "v=0\r\no=- 1 1 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\n",
        ] {
            let body = Some(json!({ "sdp": sdp }));
            let (status, _) = call(&app, "POST", "/api/remote/webrtc/offer", &token, body).await;
            assert!(!status.is_success(), "{sdp:?}");
            assert!(remote.sessions_summary().viewers.is_empty(), "{sdp:?}");
        }
    }
}
