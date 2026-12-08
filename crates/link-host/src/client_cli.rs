use std::io::{self, Write};
use std::process::Command;

use anyhow::{bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use link_capture::diagnose_system;
use link_protocol::{normalize_pairing_code, HostInfo, OsKind, SignalingMessage};
use serde::Deserialize;
use serde_json::json;
use tokio_tungstenite::{connect_async, tungstenite::Message as TMsg};

use crate::config::HostStore;
use crate::discovery::discover_lan_hosts;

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

pub async fn run_connect(
    target: &str,
    relay_url: Option<&str>,
    code_override: Option<&str>,
    open_browser: bool,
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
        println!("Connected to signaling room {norm}. Waiting for peer signaling response...");
        if let Some(Ok(TMsg::Text(txt))) = ws.next().await {
            println!("Relay message: {txt}");
        }
        return Ok(());
    }

    let base_url = resolve_target_url(target)?;
    println!("Connecting to {base_url}...");

    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()?;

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
    io::stdin().read_line(&mut line)?;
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

pub fn run_devices(scan: bool, revoke: Option<&str>) -> Result<()> {
    let store = HostStore::load_or_init(None)?;
    if let Some(id) = revoke {
        let mut list = store.trusted_devices.write().expect("trusted lock");
        let before = list.len();
        list.retain(|d| d.device_id != id);
        let removed = list.len() != before;
        drop(list);
        if removed {
            store.save_trusted()?;
            println!("Revoked trusted device: {id}");
        } else {
            println!("Device not found: {id}");
        }
        return Ok(());
    }

    if scan {
        println!("Scanning LAN for _link-anything._tcp.local. hosts...");
        let hosts = discover_lan_hosts(1500);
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

    let list = store.trusted_devices.read().expect("trusted lock").clone();
    if list.is_empty() {
        println!("No trusted devices registered.");
    } else {
        for d in list {
            println!(
                "  {} ({:?})  id={}  fp={}",
                d.name,
                d.os,
                d.device_id,
                &d.fingerprint[..12.min(d.fingerprint.len())]
            );
        }
    }
    Ok(())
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
