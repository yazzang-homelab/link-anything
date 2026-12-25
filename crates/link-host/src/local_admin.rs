//! Lets `link-anything devices …` manage the host already running on this computer.
//!
//! The running host writes its address and a random token to an owner-only file in its settings
//! folder. Being able to read that file proves the caller is the same user on the same computer.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use link_protocol::PendingApproval;
use reqwest::Method;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::write_atomic;
use crate::server::AppState;

const FILE_NAME: &str = "running_host.json";

#[derive(Serialize, Deserialize)]
struct RunningHostRecord {
    url: String,
    token: String,
}

/// Keeps the file in place while the host runs and removes it when dropped.
pub struct LocalAdminFile {
    path: PathBuf,
    token: String,
}

impl LocalAdminFile {
    pub fn publish(state: &AppState, addr: SocketAddr, tls: bool) -> Option<Self> {
        let path = state.store.config_dir.join(FILE_NAME);
        let token = state.auth.issue_local_admin_token();
        let record = RunningHostRecord {
            url: format!(
                "{}://{}",
                if tls { "https" } else { "http" },
                reachable_from_here(addr)
            ),
            token: token.clone(),
        };
        let written = serde_json::to_string(&record)
            .map_err(anyhow::Error::from)
            .and_then(|json| write_atomic(&path, &json, true));
        match written {
            Ok(()) => Some(Self { path, token }),
            Err(e) => {
                tracing::warn!("`link-anything devices` cannot reach this host: {e:#}");
                None
            }
        }
    }
}

impl Drop for LocalAdminFile {
    fn drop(&mut self) {
        // Another host started with the same settings folder may own the file by now.
        let ours = read_record(&self.path).is_some_and(|r| r.token == self.token);
        if ours {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// `0.0.0.0` accepts connections everywhere but is not an address to connect to.
fn reachable_from_here(addr: SocketAddr) -> SocketAddr {
    let ip = match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, addr.port())
}

fn read_record(path: &Path) -> Option<RunningHostRecord> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

pub struct LocalAdminClient {
    record: RunningHostRecord,
    http: reqwest::Client,
}

impl LocalAdminClient {
    /// `None` when no host is running with these settings.
    pub async fn connect(config_dir: &Path) -> Option<Self> {
        let record = read_record(&config_dir.join(FILE_NAME))?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            // The host's own self-signed certificate, reached on this computer.
            .danger_accept_invalid_certs(true)
            .no_proxy()
            .build()
            .ok()?;
        let client = Self { record, http };
        // The file of a host that was killed is stale: nothing answers, or the token is unknown.
        client.pending().await.ok()?;
        Some(client)
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T> {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.record.url))
            .bearer_auth(&self.record.token);
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req
            .send()
            .await
            .context("the running host did not answer")?;
        let status = resp.status();
        if !status.is_success() {
            let detail = resp
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string))
                .unwrap_or_else(|| status.to_string());
            bail!("{detail}");
        }
        Ok(resp.json().await?)
    }

    pub async fn pending(&self) -> Result<Vec<PendingApproval>> {
        self.call(Method::GET, "/api/devices/pending", None).await
    }

    pub async fn decide(&self, request_id: &str, approved: bool) -> Result<()> {
        let body = json!({ "request_id": request_id, "approved": approved });
        self.call::<Value>(Method::POST, "/api/devices/approve", Some(body))
            .await?;
        Ok(())
    }

    pub async fn revoke(&self, device_id: &str) -> Result<()> {
        self.call::<Value>(Method::DELETE, &format!("/api/devices/{device_id}"), None)
            .await?;
        Ok(())
    }

    pub async fn pairing_code(&self) -> Result<String> {
        let v: Value = self.call(Method::GET, "/api/devices/code", None).await?;
        Ok(v["code"].as_str().unwrap_or_default().to_string())
    }
}
