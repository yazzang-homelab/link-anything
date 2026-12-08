use std::fs;
use std::path::Path;

use anyhow::Result;
use axum_server::tls_rustls::RustlsConfig;
use rcgen::{generate_simple_self_signed, CertifiedKey};

/// Loads or generates a self-signed TLS certificate with SANs for localhost and detected LAN IPs.
pub async fn load_or_create_tls_config(config_dir: &Path) -> Result<RustlsConfig> {
    let cert_path = config_dir.join("cert.pem");
    let key_path = config_dir.join("key.pem");

    if !cert_path.exists() || !key_path.exists() {
        let mut sans = vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "::1".to_string(),
        ];
        if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
            for (_, ip) in ifaces {
                let s = ip.to_string();
                if !sans.contains(&s) {
                    sans.push(s);
                }
            }
        }

        let CertifiedKey { cert, key_pair } = generate_simple_self_signed(sans)?;
        fs::write(&cert_path, cert.pem())?;
        let key_pem = key_pair.serialize_pem();
        fs::write(&key_path, key_pem)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600));
        }
        tracing::info!(cert = %cert_path.display(), "Generated self-signed TLS certificate");
    }

    let cfg = RustlsConfig::from_pem_file(&cert_path, &key_path).await?;
    Ok(cfg)
}
