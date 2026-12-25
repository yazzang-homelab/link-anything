use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::process::Command;
use std::time::Duration;

use futures_util::future::join_all;
use link_protocol::OsKind;
use serde::Deserialize;

use crate::discovery::discover_lan_hosts;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerSource {
    LanMdns,
    Tailscale,
}

#[derive(Debug, Clone)]
pub struct DiscoveredPeer {
    pub name: String,
    pub os: OsKind,
    pub address: String,
    pub port: u16,
    pub tls: bool,
    pub source: PeerSource,
    pub online_tailscale: bool,
    pub host_running: bool,
    pub host_version: Option<String>,
}

impl DiscoveredPeer {
    pub fn url(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://{}:{}", self.address, self.port)
    }
}

#[derive(Debug, Deserialize)]
struct TsStatus {
    #[serde(rename = "Self")]
    self_node: Option<TsPeer>,
    #[serde(rename = "Peer", default)]
    peers: HashMap<String, TsPeer>,
}

#[derive(Debug, Deserialize)]
struct TsPeer {
    #[serde(rename = "ID", default)]
    id: String,
    #[serde(rename = "HostName", default)]
    host_name: String,
    #[serde(rename = "DNSName", default)]
    dns_name: String,
    #[serde(rename = "OS", default)]
    os: String,
    #[serde(rename = "TailscaleIPs", default)]
    ips: Vec<String>,
    #[serde(rename = "Online", default)]
    online: bool,
}

#[derive(Debug, Deserialize)]
struct HealthResp {
    status: String,
    #[serde(default)]
    version: Option<String>,
}

pub fn parse_tailscale_status_json(raw: &str) -> Vec<DiscoveredPeer> {
    let Ok(parsed) = serde_json::from_str::<TsStatus>(raw) else {
        return Vec::new();
    };
    let self_id = parsed
        .self_node
        .as_ref()
        .map(|s| s.id.as_str())
        .unwrap_or("");

    let mut peers = Vec::new();
    for peer in parsed.peers.into_values() {
        if !self_id.is_empty() && peer.id == self_id {
            continue;
        }
        let Some(address) = peer
            .ips
            .iter()
            .find(|ip| ip.parse::<Ipv4Addr>().is_ok())
            .or_else(|| peer.ips.first())
            .cloned()
        else {
            continue;
        };

        let name = if !peer.host_name.trim().is_empty() {
            peer.host_name.trim().to_string()
        } else {
            peer.dns_name
                .split('.')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&address)
                .to_string()
        };

        let os = match peer.os.to_ascii_lowercase().as_str() {
            "linux" => OsKind::Linux,
            "windows" => OsKind::Windows,
            "macos" | "darwin" => OsKind::MacOs,
            "ios" => OsKind::Ios,
            "android" => OsKind::Android,
            _ => OsKind::Other,
        };

        peers.push(DiscoveredPeer {
            name,
            os,
            address,
            port: 8484,
            tls: false,
            source: PeerSource::Tailscale,
            online_tailscale: peer.online,
            host_running: false,
            host_version: None,
        });
    }

    peers.sort_by(|a, b| {
        b.online_tailscale
            .cmp(&a.online_tailscale)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    peers
}

pub fn discover_tailscale_peers() -> Vec<DiscoveredPeer> {
    #[cfg_attr(
        not(any(target_os = "windows", target_os = "macos")),
        allow(unused_mut)
    )]
    let mut candidates = vec!["tailscale"];
    #[cfg(target_os = "windows")]
    candidates.push(r"C:\Program Files\Tailscale\tailscale.exe");
    #[cfg(target_os = "macos")]
    {
        candidates.push("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
        candidates.push("/usr/local/bin/tailscale");
    }

    for bin in candidates {
        let mut cmd = Command::new(bin);
        cmd.args(["status", "--json"]);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                if let Ok(raw) = String::from_utf8(out.stdout) {
                    return parse_tailscale_status_json(&raw);
                }
            }
        }
    }
    Vec::new()
}

pub async fn discover_all_peers() -> Vec<DiscoveredPeer> {
    let (lan_res, ts_res) = tokio::join!(
        tokio::task::spawn_blocking(|| discover_lan_hosts(900)),
        tokio::task::spawn_blocking(discover_tailscale_peers),
    );
    let lan_hosts = lan_res.unwrap_or_default();
    let ts_peers = ts_res.unwrap_or_default();

    let mut merged: HashMap<(String, u16), DiscoveredPeer> = HashMap::new();
    for h in lan_hosts {
        if let Some(addr) = h.addresses.first() {
            merged.insert(
                (addr.clone(), h.port),
                DiscoveredPeer {
                    name: h.name,
                    os: h.os,
                    address: addr.clone(),
                    port: h.port,
                    tls: h.tls,
                    source: PeerSource::LanMdns,
                    online_tailscale: true,
                    host_running: true,
                    host_version: Some(h.version),
                },
            );
        }
    }

    for p in ts_peers {
        merged
            .entry((p.address.clone(), p.port))
            .and_modify(|existing| {
                existing.online_tailscale = existing.online_tailscale || p.online_tailscale;
            })
            .or_insert(p);
    }

    let mut peers: Vec<DiscoveredPeer> = merged.into_values().collect();
    if let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        // Only asks whether a host is there; nothing secret is sent.
        .danger_accept_invalid_certs(true)
        .build()
    {
        let probes = peers.iter().enumerate().filter_map(|(idx, p)| {
            if p.source == PeerSource::LanMdns || p.online_tailscale {
                let cli = client.clone();
                let addr = p.address.clone();
                let port = p.port;
                let primary_tls = p.tls;
                Some(async move {
                    let primary_scheme = if primary_tls { "https" } else { "http" };
                    if let Some(ver) = probe_peer_health(&cli, primary_scheme, &addr, port).await {
                        return Some((idx, primary_tls, ver));
                    }
                    if !primary_tls {
                        if let Some(ver) = probe_peer_health(&cli, "https", &addr, port).await {
                            return Some((idx, true, ver));
                        }
                    }
                    None
                })
            } else {
                None
            }
        });

        for hit in join_all(probes).await.into_iter().flatten() {
            let (idx, used_tls, ver) = hit;
            if let Some(peer) = peers.get_mut(idx) {
                peer.tls = used_tls;
                peer.host_running = true;
                if ver.is_some() {
                    peer.host_version = ver;
                }
            }
        }
    }

    peers.sort_by(|a, b| {
        b.host_running
            .cmp(&a.host_running)
            .then_with(|| b.online_tailscale.cmp(&a.online_tailscale))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    peers
}

async fn probe_peer_health(
    client: &reqwest::Client,
    scheme: &str,
    addr: &str,
    port: u16,
) -> Option<Option<String>> {
    let url = format!("{scheme}://{addr}:{port}/api/health");
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let health = resp.json::<HealthResp>().await.ok()?;
    (health.status == "ok").then_some(health.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tailscale_status_json_peers() {
        let fixture = r#"{
            "Self": {
                "ID": "self-node",
                "HostName": "local-box",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.10"],
                "Online": true
            },
            "Peer": {
                "key-self-dup": {
                    "ID": "self-node",
                    "HostName": "local-box",
                    "OS": "linux",
                    "TailscaleIPs": ["100.64.0.10"],
                    "Online": true
                },
                "key-off": {
                    "ID": "node-off",
                    "HostName": "gamma-mac",
                    "OS": "macOS",
                    "TailscaleIPs": ["100.64.0.30"],
                    "Online": false
                },
                "key-win": {
                    "ID": "node-win",
                    "HostName": "beta-win",
                    "OS": "windows",
                    "TailscaleIPs": ["fd7a:115c::1", "100.64.0.20"],
                    "Online": true
                },
                "key-lin": {
                    "ID": "node-lin",
                    "HostName": "",
                    "DNSName": "alpha-lin.tailnet.ts.net.",
                    "OS": "linux",
                    "TailscaleIPs": ["100.64.0.15"],
                    "Online": true
                },
                "key-no-ip": {
                    "ID": "node-empty",
                    "HostName": "no-ip-peer",
                    "OS": "linux",
                    "TailscaleIPs": [],
                    "Online": true
                }
            }
        }"#;

        let peers = parse_tailscale_status_json(fixture);
        assert_eq!(peers.len(), 3);
        assert_eq!(peers[0].name, "alpha-lin");
        assert_eq!(peers[0].os, OsKind::Linux);
        assert_eq!(peers[0].address, "100.64.0.15");
        assert!(peers[0].online_tailscale);

        assert_eq!(peers[1].name, "beta-win");
        assert_eq!(peers[1].os, OsKind::Windows);
        assert_eq!(peers[1].address, "100.64.0.20");
        assert!(peers[1].online_tailscale);

        assert_eq!(peers[2].name, "gamma-mac");
        assert_eq!(peers[2].os, OsKind::MacOs);
        assert!(!peers[2].online_tailscale);
    }
}
