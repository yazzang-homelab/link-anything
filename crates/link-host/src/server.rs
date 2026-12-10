use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{ConnectInfo, Extension, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::middleware::from_fn_with_state;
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
    extract_ip, formatted_code, require_auth_middleware, AuthManager, CodePayload, PairOutcome,
};
use crate::config::HostStore;
use crate::discovery::discover_lan_hosts;
use crate::files::{self, err, ApiErr};
use crate::rtc::{self, RemoteHub};
use crate::video;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct WebAssets;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<HostStore>,
    pub auth: Arc<AuthManager>,
    pub remote: Arc<RemoteHub>,
}

impl AppState {
    pub fn new(store: Arc<HostStore>) -> Self {
        let auth = Arc::new(AuthManager::new(Arc::clone(&store)));
        let remote = Arc::new(RemoteHub::new(Arc::clone(&store)));
        Self {
            store,
            auth,
            remote,
        }
    }

    pub fn with_remote(store: Arc<HostStore>, remote: Arc<RemoteHub>) -> Self {
        let auth = Arc::new(AuthManager::new(Arc::clone(&store)));
        Self {
            store,
            auth,
            remote,
        }
    }
}

pub fn build_router(state: AppState) -> Router {
    let upload_route = Router::new()
        .route("/api/files/upload", post(files::upload_files))
        .layer(axum::extract::DefaultBodyLimit::disable());

    let protected = Router::new()
        .route("/api/host", get(get_host_info))
        .route("/api/files/roots", get(files::get_roots))
        .route("/api/files/list", get(files::list_dir))
        .route("/api/files/download", get(files::download_file))
        .route("/api/files/thumbnail", get(files::thumbnail))
        .merge(upload_route)
        .route("/api/files/mkdir", post(files::mkdir))
        .route("/api/files/rename", post(files::rename_item))
        .route("/api/files/item", delete(files::delete_item))
        .route(
            "/api/files/favorites",
            get(files::get_favorites)
                .post(files::add_favorite)
                .delete(files::remove_favorite),
        )
        .route("/api/video/library", get(video::library))
        .route("/api/video/stream", get(video::stream_video))
        .route("/api/video/subtitles", get(video::get_subtitles))
        .route("/api/video/subtitle", get(video::serve_subtitle_vtt))
        .route(
            "/api/video/resume",
            get(video::get_resume).put(video::put_resume),
        )
        .route("/api/remote/displays", get(rtc::get_displays))
        .route("/api/remote/ice-config", get(rtc::get_ice_config))
        .route(
            "/api/remote/clipboard",
            get(rtc::get_clipboard).post(rtc::set_clipboard),
        )
        .route("/api/remote/sessions", get(rtc::get_remote_sessions))
        .route("/api/remote/sessions/policy", post(rtc::set_remote_policy))
        .route(
            "/api/remote/sessions/:session_id/role",
            post(rtc::set_remote_session_role),
        )
        .route(
            "/api/remote/sessions/:session_id",
            delete(rtc::kick_remote_session),
        )
        .route("/api/remote/webrtc/offer", post(rtc::webrtc_offer))
        .route("/ws/remote", get(rtc::ws_remote_handler))
        .route("/ws/control", get(rtc::ws_control_handler))
        .route("/api/devices", get(list_trusted_devices))
        .route("/api/devices/:id", delete(revoke_trusted_device))
        .route("/api/devices/pending", get(list_pending_approvals))
        .route("/api/devices/approve", post(approve_pending))
        .route("/api/devices/code", get(get_pairing_code))
        .route("/api/devices/rotate-code", post(rotate_pairing_code))
        .route("/api/discovery/lan", get(scan_lan))
        .route("/api/settings/permissions", put(update_permissions))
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
            host: Some(build_host_info(&state)),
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
            host: Some(build_host_info(&state)),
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
        host: Some(build_host_info(&state)),
    }))
}

fn build_host_info(state: &AppState) -> HostInfo {
    let cfg = state.store.config.read().expect("cfg lock").clone();
    HostInfo {
        host_id: state.store.identity.device_id.clone(),
        name: cfg.host_name,
        version: env!("CARGO_PKG_VERSION").into(),
        os: OsKind::current_host(),
        displays: state.remote.displays(),
        capabilities: state.remote.capabilities(),
        permissions: cfg.permissions,
    }
}

async fn get_host_info(State(state): State<AppState>) -> Json<HostInfo> {
    Json(build_host_info(&state))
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
    if state.auth.revoke_device(&id) {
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
) -> Json<HostPermissions> {
    {
        let mut cfg = state.store.config.write().expect("cfg lock");
        cfg.permissions = next.clone();
    }
    let _ = state.store.save_config();
    Json(next)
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

pub fn collect_host_urls(port: u16, tls: bool) -> Vec<String> {
    let scheme = if tls { "https" } else { "http" };
    let mut tailscale_ips = Vec::new();
    let mut lan_ips = Vec::new();
    let mut other_ips = Vec::new();

    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_, ip) in ifaces {
            if let IpAddr::V4(v4) = ip {
                if v4.is_loopback() || v4.is_link_local() {
                    continue;
                }
                if is_tailscale_ipv4(v4) {
                    if !tailscale_ips.contains(&v4) {
                        tailscale_ips.push(v4);
                    }
                } else if v4.is_private() {
                    if !lan_ips.contains(&v4) {
                        lan_ips.push(v4);
                    }
                } else if !other_ips.contains(&v4) {
                    other_ips.push(v4);
                }
            }
        }
    }

    tailscale_ips.sort();
    lan_ips.sort();
    other_ips.sort();

    let mut urls = Vec::new();
    for ip in tailscale_ips.into_iter().chain(lan_ips).chain(other_ips) {
        urls.push(format!("{scheme}://{ip}:{port}"));
    }
    urls.push(format!("{scheme}://127.0.0.1:{port}"));
    urls
}

pub fn print_host_banner(port: u16, tls: bool, code: &str, relay_url: Option<&str>) {
    let urls = collect_host_urls(port, tls);

    println!("\n=======================================================");
    println!("  link-anything Host Active");
    println!("  10-Digit Pairing Code : {code}");
    for u in &urls {
        println!("  Viewer URL            : {u}");
    }
    if let Some(r) = relay_url {
        println!("  Relay Signaling       : {r}");
    }
    println!("=======================================================\n");

    if let Some(qr_target) = urls
        .iter()
        .find(|u| !u.contains("://127.0.0.1:"))
        .or_else(|| urls.first())
    {
        if let Ok(qr) = QrCode::new(qr_target.as_bytes()) {
            let rendered = qr
                .render::<unicode::Dense1x2>()
                .dark_color(unicode::Dense1x2::Light)
                .light_color(unicode::Dense1x2::Dark)
                .build();
            println!("{rendered}\n");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let code = state.auth.current_code();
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
                "code": code,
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
                "code": code,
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

    #[cfg(feature = "gui")]
    #[tokio::test]
    async fn wss_remote_clean_close_sends_tls_close_notify_without_unexpected_eof() {
        let (_cfg, _root, state) = test_state();
        let code = state.auth.current_code();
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

        let client = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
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
        let connector = Some(crate::tls::self_signed_ws_connector());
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
}
