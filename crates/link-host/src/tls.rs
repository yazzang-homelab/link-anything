use std::fs;
use std::path::Path;

use anyhow::Result;
use axum_server::tls_rustls::RustlsConfig;
use rcgen::{generate_simple_self_signed, CertifiedKey};

/// Installs the `ring` TLS crypto provider once per process (no-op if already installed).
#[allow(deprecated)]
pub fn install_default_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Loads or generates a self-signed TLS certificate with SANs for localhost and detected LAN IPs.
pub async fn load_or_create_tls_config(config_dir: &Path) -> Result<RustlsConfig> {
    install_default_crypto_provider();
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

#[cfg(feature = "gui")]
pub fn self_signed_ws_connector() -> tokio_tungstenite::Connector {
    use std::sync::Arc;

    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::{
        verify_tls12_signature, verify_tls13_signature, WebPkiSupportedAlgorithms,
    };
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};

    #[derive(Debug)]
    struct AcceptSelfSignedCert(WebPkiSupportedAlgorithms);

    impl ServerCertVerifier for AcceptSelfSignedCert {
        fn verify_server_cert(
            &self,
            _end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp_response: &[u8],
            _now: UnixTime,
        ) -> std::result::Result<ServerCertVerified, Error> {
            Ok(ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, Error> {
            verify_tls12_signature(message, cert, dss, &self.0)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, Error> {
            verify_tls13_signature(message, cert, dss, &self.0)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.supported_schemes()
        }
    }

    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let algs = provider.signature_verification_algorithms;
    install_default_crypto_provider();
    let cfg = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptSelfSignedCert(algs)))
        .with_no_client_auth();
    tokio_tungstenite::Connector::Rustls(Arc::new(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn load_or_create_tls_config_initializes_without_panic() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = load_or_create_tls_config(dir.path()).await;
        assert!(cfg.is_ok(), "TLS config init failed: {:?}", cfg.err());
        assert!(dir.path().join("cert.pem").exists());
        assert!(dir.path().join("key.pem").exists());
    }
}
