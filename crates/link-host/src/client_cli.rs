use std::collections::HashSet;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use link_capture::diagnose_system;
use link_protocol::{normalize_pairing_code, HostInfo, OsKind, PendingApproval, SignalingMessage};
use serde::Deserialize;
use serde_json::json;
use tokio_tungstenite::{connect_async, tungstenite::Message as TMsg};

use crate::auth::AuthManager;
use crate::config::HostStore;
use crate::discovery::discover_lan_hosts;
use crate::known_hosts::Unreachable;
use crate::local_admin::LocalAdminClient;

#[derive(Debug, Deserialize)]
pub(crate) struct PairApiResp {
    pub status: String,
    pub token: Option<String>,
    pub request_id: Option<String>,
    #[allow(dead_code)]
    pub host: Option<HostInfo>,
}

pub(crate) async fn parse_api_json<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<T> {
    let status = resp.status();
    let bytes = resp.bytes().await?;
    if !status.is_success() {
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(msg) = val.get("error").and_then(|v| v.as_str()) {
                bail!("{msg} ({status})");
            }
        }
        let text = String::from_utf8_lossy(&bytes);
        bail!("HTTP {status}: {text}");
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// For one question to the host.
pub(crate) const API_TIMEOUT: Duration = Duration::from_secs(15);

pub async fn run_connect(
    target: &str,
    relay_url: Option<&str>,
    code_override: Option<&str>,
    open_browser: bool,
    forget_certificate: bool,
) -> Result<()> {
    let store = HostStore::load_or_init(None)?;

    if let Some(relay) = relay_url {
        let norm = normalize_pairing_code(target)
            .or_else(|| code_override.and_then(normalize_pairing_code))
            .context("Pass a 10-digit pairing code when using --relay")?;
        println!("Resolving room {norm} via relay {relay}...");
        let (mut ws, _) = connect_async(relay).await?;
        let join = SignalingMessage::JoinRoom {
            code: norm.clone(),
            viewer_id: store.identity.device_id.clone(),
            viewer_name: store.config.read().expect("cfg").host_name.clone(),
            public_key: store.identity.public_key_b64.clone(),
        };
        ws.send(TMsg::Text(serde_json::to_string(&join)?)).await?;
        return match tokio::time::timeout(API_TIMEOUT, ws.next()).await {
            Ok(Some(Ok(TMsg::Text(txt)))) => match serde_json::from_str(&txt)? {
                SignalingMessage::RelayError { message, .. } => bail!("{message}"),
                _ => {
                    println!(
                        "The relay works and that host is reachable through it. Showing its screen \
                         through a relay is not possible yet: use a direct address or Tailscale."
                    );
                    Ok(())
                }
            },
            _ => bail!("no answer from the relay"),
        };
    }

    let base_url = resolve_target_url(target)?;
    println!("Connecting to {base_url}...");

    let hosts = &store.known_hosts;
    if forget_certificate {
        hosts.forget(&base_url);
    }
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(hosts.tls_config(&base_url))
        .build()?;
    let base_url = hosts.find(&client, &base_url).await.map_err(|e| match e {
        Unreachable::NoAnswer(_) => e.into(),
        _ => anyhow!("{e}. If you know why, repeat with --forget-certificate"),
    })?;

    // Try Ed25519 trusted-device login first, fallback to 10-digit pairing code.
    let token = match try_ed25519_login(&client, &base_url, &store).await {
        Ok(tk) => tk,
        Err(_) => {
            let code = match code_override {
                Some(c) => c.to_string(),
                None => prompt_line("Enter 10-digit pairing code: ")?,
            };
            pair_over_http(&client, &base_url, &store, &code).await?
        }
    };

    let info: HostInfo = client
        .get(format!("{base_url}/api/host"))
        .bearer_auth(&token)
        .timeout(API_TIMEOUT)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    println!(
        "Authenticated with {} ({:?}, {} display(s)).",
        info.name,
        info.os,
        info.displays.len()
    );

    let viewer_url = format!("{base_url}/#token={token}");
    println!("Viewer URL: {viewer_url}");
    if open_browser {
        open_in_browser(&viewer_url);
    }
    Ok(())
}

fn resolve_target_url(target: &str) -> Result<String> {
    if target.starts_with("http://") || target.starts_with("https://") {
        return Ok(target.trim_end_matches('/').to_string());
    }
    if target.contains(':') || target.contains('.') {
        return Ok(format!("http://{}", target.trim_end_matches('/')));
    }
    let hosts = discover_lan_hosts(1200);
    if let Some(found) = hosts
        .into_iter()
        .find(|h| h.name.eq_ignore_ascii_case(target) || h.host_id == target)
    {
        let scheme = if found.tls { "https" } else { "http" };
        if let Some(ip) = found.addresses.first() {
            return Ok(format!("{scheme}://{ip}:{}", found.port));
        }
    }
    bail!("Could not resolve host '{target}'. Pass a URL like http://192.168.1.50:8484 or --relay")
}

pub(crate) async fn try_ed25519_login(
    client: &reqwest::Client,
    base_url: &str,
    store: &HostStore,
) -> Result<String> {
    let resp = client
        .post(format!("{base_url}/api/auth/challenge"))
        .json(&json!({ "device_id": store.identity.device_id }))
        .timeout(API_TIMEOUT)
        .send()
        .await?;
    let ch_res: serde_json::Value = parse_api_json(resp).await?;

    let challenge = ch_res["challenge_b64"]
        .as_str()
        .context("missing challenge_b64")?;
    let sig = store.identity.sign_challenge(challenge)?;

    let ver_resp = client
        .post(format!("{base_url}/api/auth/verify"))
        .json(&json!({
            "device_id": store.identity.device_id,
            "challenge_b64": challenge,
            "signature_b64": sig,
        }))
        .timeout(API_TIMEOUT)
        .send()
        .await?;
    let ver: PairApiResp = parse_api_json(ver_resp).await?;

    ver.token.context("missing session token")
}

pub(crate) async fn submit_pair_request(
    client: &reqwest::Client,
    base_url: &str,
    store: &HostStore,
    code: &str,
) -> Result<PairApiResp> {
    let host_name = store.config.read().expect("cfg").host_name.clone();
    let resp = client
        .post(format!("{base_url}/api/auth/pair"))
        .json(&json!({
            "code": code,
            "device_id": store.identity.device_id,
            "device_name": host_name,
            "os": OsKind::current_host(),
            "public_key_b64": store.identity.public_key_b64,
        }))
        .timeout(API_TIMEOUT)
        .send()
        .await?;
    parse_api_json(resp).await
}

pub(crate) async fn poll_pair_status_once(
    client: &reqwest::Client,
    base_url: &str,
    request_id: &str,
) -> Result<PairApiResp> {
    let resp = client
        .get(format!(
            "{base_url}/api/auth/pair/status?request_id={request_id}"
        ))
        .timeout(API_TIMEOUT)
        .send()
        .await?;
    parse_api_json(resp).await
}

async fn pair_over_http(
    client: &reqwest::Client,
    base_url: &str,
    store: &HostStore,
    code: &str,
) -> Result<String> {
    let res = submit_pair_request(client, base_url, store, code).await?;

    if res.status == "approved" {
        return res.token.context("approved without token");
    }

    let req_id = res.request_id.context("pending without request_id")?;
    println!("Waiting for host approval (request {req_id})...");
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let st = poll_pair_status_once(client, base_url, &req_id).await?;
        if st.status == "approved" {
            let _ = st.host;
            return st.token.context("approved without token");
        }
    }
    bail!("Timed out waiting for host approval")
}

fn prompt_line(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        bail!("no more input");
    }
    Ok(line.trim().to_string())
}

pub(crate) fn open_in_browser(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
}

#[derive(Debug, Default)]
pub struct DevicesOptions {
    pub scan: bool,
    pub code: bool,
    pub approve: Option<String>,
    pub deny: Option<String>,
    pub revoke: Option<String>,
    pub config_dir: Option<PathBuf>,
}

/// Finds the one entry the user meant by its id or device name, or by the start of either.
fn pick<'a, T>(entries: &'a [T], wanted: &str, names: fn(&T) -> [&str; 2]) -> Result<&'a T> {
    let wanted_lower = wanted.to_lowercase();
    let matching = |test: fn(&str, &str) -> bool| -> Vec<&'a T> {
        let is_match = |e: &&T| {
            names(e)
                .iter()
                .any(|n| test(&n.to_lowercase(), &wanted_lower))
        };
        entries.iter().filter(is_match).collect()
    };
    let mut found = matching(|name, wanted| name == wanted);
    if found.is_empty() {
        found = matching(|name, wanted| name.starts_with(wanted));
    }
    match found[..] {
        [only] => Ok(only),
        [] => bail!("No device matches {wanted:?}"),
        _ => bail!("{wanted:?} matches several devices; use the id"),
    }
}

fn pick_request<'a>(pending: &'a [PendingApproval], wanted: &str) -> Result<&'a PendingApproval> {
    if wanted == "last" {
        return pending.last().context("No device is waiting for approval");
    }
    pick(pending, wanted, |p| [&p.request_id, &p.device_name])
}

pub async fn run_devices(opts: DevicesOptions) -> Result<()> {
    let store = HostStore::load_or_init(opts.config_dir)?;
    let running = LocalAdminClient::connect(&store.config_dir).await;

    if opts.code || opts.approve.is_some() || opts.deny.is_some() {
        let host = running
            .as_ref()
            .context("No host is running on this computer with these settings")?;
        if opts.code {
            println!("{}", host.pairing_code().await?);
        }
        for (wanted, approved) in [(opts.approve, true), (opts.deny, false)] {
            let Some(wanted) = wanted else { continue };
            let pending = host.pending().await?;
            let req = pick_request(&pending, &wanted)?;
            host.decide(&req.request_id, approved).await?;
            println!(
                "{} {} ({})",
                if approved { "Approved" } else { "Denied" },
                req.device_name,
                req.remote_addr
            );
        }
        return Ok(());
    }

    if let Some(wanted) = opts.revoke {
        let trusted = store.trusted_devices.read().expect("trusted lock").clone();
        let device = pick(&trusted, &wanted, |d| [&d.device_id, &d.name])?;
        if let Some(host) = &running {
            host.revoke(&device.device_id).await?;
        } else {
            AuthManager::new(Arc::clone(&store)).revoke_device(&device.device_id);
        }
        println!("Removed {} ({})", device.name, device.device_id);
        return Ok(());
    }

    if opts.scan {
        println!("Scanning LAN for _link-anything._tcp.local. hosts...");
        let hosts = tokio::task::spawn_blocking(|| discover_lan_hosts(1500)).await?;
        if hosts.is_empty() {
            println!("No LAN hosts discovered.");
        } else {
            for h in hosts {
                let scheme = if h.tls { "https" } else { "http" };
                let addr = h
                    .addresses
                    .first()
                    .map(String::as_str)
                    .unwrap_or("localhost");
                println!(
                    "  {} ({:?}) -> {scheme}://{addr}:{}  [{}]",
                    h.name, h.os, h.port, h.host_id
                );
            }
        }
        return Ok(());
    }

    if let Some(host) = &running {
        for p in host.pending().await? {
            println!(
                "Waiting for approval: {} ({:?}) from {}  id={}",
                p.device_name,
                p.os,
                p.remote_addr,
                &p.request_id[..8.min(p.request_id.len())]
            );
        }
    }

    let list = store.trusted_devices.read().expect("trusted lock").clone();
    if list.is_empty() {
        println!("No trusted devices registered.");
    } else {
        for d in list {
            println!(
                "  {} ({:?}){}  id={}  fp={}",
                d.name,
                d.os,
                if d.view_only { "  view-only" } else { "" },
                d.device_id,
                &d.fingerprint[..12.min(d.fingerprint.len())]
            );
        }
    }
    Ok(())
}

/// Asks on the host's terminal whether to let a new device in, so a computer without the desktop app
/// can accept its first device. Does nothing when nobody is at a terminal (services, pipes).
pub fn spawn_terminal_approver(auth: Arc<AuthManager>) {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return;
    }
    std::thread::spawn(move || {
        let mut asked = HashSet::new();
        loop {
            std::thread::sleep(Duration::from_millis(400));
            for req in auth.pending_approvals() {
                if !asked.insert(req.request_id.clone()) {
                    continue;
                }
                let question = format!(
                    "\nAllow {} ({:?}, {}) to use this computer? [y/N] ",
                    req.device_name, req.os, req.remote_addr
                );
                // End of input: nobody can answer any more.
                let Ok(answer) = prompt_line(&question) else {
                    return;
                };
                let yes = matches!(answer.to_lowercase().as_str(), "y" | "yes");
                match auth.decide_approval(&req.request_id, yes) {
                    Ok(()) if yes => println!("Allowed {}.", req.device_name),
                    Ok(()) => println!("Refused {}.", req.device_name),
                    Err((_, why)) => println!("{why}"),
                }
            }
        }
    });
}

pub fn run_doctor() {
    let rep = diagnose_system();
    println!("link-anything doctor");
    println!("--------------------");
    println!("OS               : {:?}", rep.os);
    println!("Session          : {}", rep.session_type);
    println!("Capture backend  : {}", rep.capture_backend);
    println!("Input backend    : {}", rep.input_backend);
    println!("Audio backend    : {}", rep.audio_backend);
    println!("Clipboard backend: {}", rep.clipboard_backend);
    println!("ffmpeg available : {}", rep.ffmpeg_available);
    println!(
        "HW encoders      : {}",
        if rep.hw_encoders.is_empty() {
            "none".into()
        } else {
            rep.hw_encoders.join(", ")
        }
    );
    if !rep.checks.is_empty() {
        println!("\nChecks:");
        for (label, ok, detail) in rep.checks {
            println!(
                "  [{}] {} ({})",
                if ok { "OK" } else { "--" },
                label,
                detail
            );
        }
    }
    if !rep.hints.is_empty() {
        println!("\nHints:");
        for h in rep.hints {
            println!("  * {h}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_found_by_id_name_or_the_start_of_either() {
        let devices = [
            ["a1f0", "iPhone"],
            ["b2e0", "iPhone 15"],
            ["b3d0", "거실 태블릿"],
        ];
        let pick = |wanted| pick(&devices, wanted, |d| *d).ok().map(|d| d[0]);
        assert_eq!(pick("b2e0"), Some("b2e0"));
        assert_eq!(pick("iphone"), Some("a1f0"));
        assert_eq!(pick("iphone 1"), Some("b2e0"));
        assert_eq!(pick("거실"), Some("b3d0"));
        assert_eq!(pick("b"), None, "matches two");
        assert_eq!(pick("ipad"), None);
    }
}
