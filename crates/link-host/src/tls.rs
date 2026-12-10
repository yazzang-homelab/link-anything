use std::fs;
use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::Result;
use axum_server::accept::Accept;
use axum_server::tls_rustls::RustlsConfig;
use rcgen::{generate_simple_self_signed, CertifiedKey};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

/// Server TLS stream wrapper that ensures a TLS `close_notify` alert is flushed to the kernel
/// socket buffer on drop even when higher-level upgraded protocols (such as `axum::extract::ws::WebSocket`
/// via `tokio-tungstenite`) drop the upgraded stream without calling `AsyncWrite::poll_shutdown`.
pub struct CloseNotifyTlsStream {
    inner: TlsStream<TcpStream>,
    shutdown_sent: bool,
}

impl CloseNotifyTlsStream {
    fn new(inner: TlsStream<TcpStream>) -> Self {
        Self {
            inner,
            shutdown_sent: false,
        }
    }
}

impl AsyncRead for CloseNotifyTlsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for CloseNotifyTlsStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.shutdown_sent = true;
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

impl Drop for CloseNotifyTlsStream {
    fn drop(&mut self) {
        if !self.shutdown_sent {
            let (tcp, conn) = self.inner.get_mut();
            conn.send_close_notify();
            let mut buf = Vec::with_capacity(64);
            while conn.wants_write() {
                match conn.write_tls(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            if !buf.is_empty() {
                let mut written = 0;
                while written < buf.len() {
                    match tcp.try_write(&buf[written..]) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => written += n,
                    }
                }
            }
        }
    }
}

/// Custom `axum_server` acceptor that sets `TCP_NODELAY`, performs the rustls handshake with a
/// 10-second timeout, and yields `CloseNotifyTlsStream` so WebSocket drops still emit TLS `close_notify`.
#[derive(Clone)]
pub struct CloseNotifyTlsAcceptor {
    config: RustlsConfig,
    handshake_timeout: Duration,
}

pub fn build_tls_acceptor(config: RustlsConfig) -> CloseNotifyTlsAcceptor {
    CloseNotifyTlsAcceptor {
        config,
        handshake_timeout: Duration::from_secs(10),
    }
}

impl<S> Accept<TcpStream, S> for CloseNotifyTlsAcceptor
where
    S: Send + 'static,
{
    type Stream = CloseNotifyTlsStream;
    type Service = S;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, Self::Service)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let acceptor = TlsAcceptor::from(self.config.get_inner());
        let timeout = self.handshake_timeout;
        Box::pin(async move {
            let _ = stream.set_nodelay(true);
            let tls_stream = tokio::time::timeout(timeout, acceptor.accept(stream))
                .await
                .map_err(|_| {
                    io::Error::new(io::ErrorKind::TimedOut, "TLS handshake timed out")
                })??;
            Ok((CloseNotifyTlsStream::new(tls_stream), service))
        })
    }
}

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
    let mut cfg = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptSelfSignedCert(algs)))
        .with_no_client_auth();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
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
