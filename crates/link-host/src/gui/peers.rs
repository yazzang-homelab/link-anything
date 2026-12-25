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
        base_url(self.tls, &self.address, self.port)
    }
}

fn base_url(tls: bool, address: &str, port: u16) -> String {
    let scheme = if tls { "https" } else { "http" };
    if address.contains(':') {
        format!("{scheme}://[{address}]:{port}")
    } else {
        format!("{scheme}://{address}:{port}")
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
        // Phones cannot be controlled, and the servers that Tailscale adds for its "Funnel" are not
        // anybody's computer.
        if matches!(os, OsKind::Ios | OsKind::Android) || name == "funnel-ingress-node" {
            continue;
        }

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

/// Computers on this network and in the tailnet, those that accept connections first. `own_id` is this
/// computer, which is left out.
pub async fn discover_all_peers(own_id: String) -> Vec<DiscoveredPeer> {
    let (lan_res, ts_res) = tokio::join!(
        tokio::task::spawn_blocking(|| discover_lan_hosts(900)),
        tokio::task::spawn_blocking(discover_tailscale_peers),
    );
    let client = probe_client(Duration::from_millis(800));

    let lan = lan_res
        .unwrap_or_default()
        .into_iter()
        .filter(|h| h.host_id != own_id)
        .map(|h| {
            let peer = DiscoveredPeer {
                name: h.name,
                os: h.os,
                address: String::new(),
                port: h.port,
                tls: h.tls,
                source: PeerSource::LanMdns,
                online_tailscale: true,
                host_running: false,
                host_version: Some(h.version),
            };
            find_host(&client, peer, h.addresses)
        });
    let tailnet = ts_res.unwrap_or_default().into_iter().map(|p| {
        let addresses = vec![p.address.clone()];
        find_host(&client, p, addresses)
    });
    let (lan, tailnet) = tokio::join!(join_all(lan), join_all(tailnet));

    let mut peers: Vec<DiscoveredPeer> = Vec::new();
    for peer in lan.into_iter().chain(tailnet).flatten() {
        let known = |p: &DiscoveredPeer| p.address == peer.address && p.port == peer.port;
        if !peers.iter().any(known) {
            peers.push(peer);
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

/// Only asks whether a host is there; nothing secret is sent.
fn probe_client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .danger_accept_invalid_certs(true)
        // An encrypted host sends plain requests on, but it has to be listed as encrypted.
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap_or_default()
}

/// Fills in the address at which `peer` answers. A computer announces all its addresses, also those of
/// networks that exist only inside it.
async fn find_host(
    client: &reqwest::Client,
    mut peer: DiscoveredPeer,
    addresses: Vec<String>,
) -> Option<DiscoveredPeer> {
    peer.address = addresses.first()?.clone();
    if !peer.online_tailscale {
        return Some(peer);
    }
    let attempts = addresses.iter().map(|address| async {
        for tls in [peer.tls, !peer.tls] {
            if let Some(version) = probe_peer_health(client, tls, address, peer.port).await {
                return Some((address.clone(), tls, version));
            }
        }
        None
    });
    let answer = join_all(attempts).await.into_iter().flatten().next();
    if let Some((address, tls, version)) = answer {
        peer.address = address;
        peer.tls = tls;
        peer.host_running = true;
        peer.host_version = version.or(peer.host_version);
    }
    Some(peer)
}

async fn probe_peer_health(
    client: &reqwest::Client,
    tls: bool,
    address: &str,
    port: u16,
) -> Option<Option<String>> {
    let url = format!("{}/api/health", base_url(tls, address, port));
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
                "key-phone": {
                    "ID": "node-phone",
                    "HostName": "somebodys-phone",
                    "OS": "iOS",
                    "TailscaleIPs": ["100.64.0.40"],
                    "Online": true
                },
                "key-funnel": {
                    "ID": "node-funnel",
                    "HostName": "funnel-ingress-node",
                    "OS": "",
                    "TailscaleIPs": ["fd7a:115c:a1e0::c301:f2b1"],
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

    #[test]
    fn ipv6_addresses_are_bracketed() {
        assert_eq!(base_url(false, "fd7a::1", 8484), "http://[fd7a::1]:8484");
        assert_eq!(base_url(true, "10.0.0.2", 8484), "https://10.0.0.2:8484");
    }

    fn healthy() -> axum::Router {
        let health = || async { r#"{"status":"ok","version":"0.7.0"}"# };
        axum::Router::new().route("/api/health", axum::routing::get(health))
    }

    /// Looks for a host on `port` that was announced with or without encryption.
    async fn find(port: u16, tls: bool) -> DiscoveredPeer {
        let peer = DiscoveredPeer {
            name: "pc".into(),
            os: OsKind::Linux,
            address: String::new(),
            port,
            tls,
            source: PeerSource::LanMdns,
            online_tailscale: true,
            host_running: false,
            host_version: None,
        };
        // Nothing listens on the first one, as with the bridge of a container.
        let addresses = vec!["127.0.0.9".to_string(), "127.0.0.1".into()];
        let client = probe_client(Duration::from_secs(3));
        find_host(&client, peer, addresses).await.unwrap()
    }

    #[tokio::test]
    async fn the_address_that_answers_is_used() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, healthy()).await });
        let found = find(port, true).await;
        assert!(found.host_running);
        assert_eq!(found.url(), format!("http://127.0.0.1:{port}"));
        assert_eq!(found.host_version.as_deref(), Some("0.7.0"));
    }

    #[tokio::test]
    async fn an_encrypted_host_is_listed_as_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let config = crate::tls::load_or_create_tls_config(dir.path())
            .await
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(
            axum_server::from_tcp(listener)
                .acceptor(crate::tls::build_tls_acceptor(config))
                .serve(healthy().into_make_service()),
        );
        let found = find(port, false).await;
        assert!(found.host_running);
        assert_eq!(found.url(), format!("https://127.0.0.1:{port}"));
    }
}
