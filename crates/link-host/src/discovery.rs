use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use link_protocol::{DiscoveredHost, OsKind};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

const SERVICE_TYPE: &str = "_link-anything._tcp.local.";

/// Ends the daemon and takes its answer, without which it logs an error.
fn shut_down(daemon: &ServiceDaemon) {
    if let Ok(ended) = daemon.shutdown() {
        let _ = ended.recv_timeout(Duration::from_millis(500));
    }
}

pub struct MdnsAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl MdnsAdvertiser {
    /// Announces the host on the local network, unless only this computer can reach it.
    pub fn start(
        host_id: &str,
        name: &str,
        addr: SocketAddr,
        tls: bool,
        version: &str,
    ) -> Option<Self> {
        if addr.ip().is_loopback() {
            return None;
        }
        let port = addr.port();
        let daemon = ServiceDaemon::new().ok()?;
        let os = match OsKind::current_host() {
            OsKind::Linux => "linux",
            OsKind::MacOs => "macos",
            OsKind::Windows => "windows",
            _ => "other",
        };
        let tls_str = if tls { "1" } else { "0" };
        let short_id: String = host_id.chars().take(12).collect();
        let instance_name = format!("{}-{}", sanitize_label(name), short_id);
        let host_label = format!("{}.local.", sanitize_label(name));

        let props = [
            ("host_id", host_id),
            ("name", name),
            ("os", os),
            ("tls", tls_str),
            ("version", version),
        ];

        let info = ServiceInfo::new(
            SERVICE_TYPE,
            &instance_name,
            &host_label,
            "",
            port,
            &props[..],
        )
        .ok()?
        .enable_addr_auto();

        let fullname = info.get_fullname().to_string();
        if let Err(e) = daemon.register(info) {
            tracing::warn!("mDNS registration failed: {e}");
            shut_down(&daemon);
            return None;
        }
        tracing::debug!(service = %fullname, port, "mDNS advertisement started");
        Some(Self { daemon, fullname })
    }
}

impl Drop for MdnsAdvertiser {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        shut_down(&self.daemon);
    }
}

/// Discovers `link-anything` hosts on the local network via mDNS.
pub fn discover_lan_hosts(timeout_ms: u64) -> Vec<DiscoveredHost> {
    let Ok(daemon) = ServiceDaemon::new() else {
        return Vec::new();
    };
    let Ok(rx) = daemon.browse(SERVICE_TYPE) else {
        shut_down(&daemon);
        return Vec::new();
    };

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(150, 5000));
    let mut found: HashMap<String, DiscoveredHost> = HashMap::new();

    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let host_id = info
                    .get_property_val_str("host_id")
                    .unwrap_or(info.get_fullname())
                    .to_string();
                let name = info
                    .get_property_val_str("name")
                    .unwrap_or(info.get_hostname())
                    .to_string();
                let os = match info.get_property_val_str("os").unwrap_or("other") {
                    "linux" => OsKind::Linux,
                    "macos" => OsKind::MacOs,
                    "windows" => OsKind::Windows,
                    _ => OsKind::Other,
                };
                let tls = info.get_property_val_str("tls") == Some("1");
                let version = info
                    .get_property_val_str("version")
                    .unwrap_or("0.1.0")
                    .to_string();

                let mut addrs: Vec<String> = info
                    .get_addresses()
                    .iter()
                    .filter(|ip| !ip.is_loopback())
                    .map(|ip| ip.to_string())
                    .collect();
                addrs.sort();

                if !addrs.is_empty() {
                    found.insert(
                        host_id.clone(),
                        DiscoveredHost {
                            host_id,
                            name,
                            os,
                            addresses: addrs,
                            port: info.get_port(),
                            tls,
                            version,
                        },
                    );
                }
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }

    shut_down(&daemon);
    found.into_values().collect()
}

fn sanitize_label(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(24)
        .collect();
    if cleaned.is_empty() {
        "link-host".to_string()
    } else {
        cleaned
    }
}
