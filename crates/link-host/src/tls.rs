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
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

use crate::config::write_atomic;

/// The first byte of every TLS connection.
const TLS_HANDSHAKE: u8 = 0x16;
/// Browsers send less than this when they ask for a page.
const MAX_REQUEST_HEAD: usize = 16 * 1024;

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
/// Whoever forgot the `https://` in front of the address is sent to it.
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
            let handshake = async {
                let mut first = [0];
                if stream.peek(&mut first).await? == 1 && first[0] != TLS_HANDSHAKE {
                    redirect_to_https(stream).await?;
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "plain HTTP on the encrypted port",
                    ));
                }
                acceptor.accept(stream).await
            };
            let tls_stream = tokio::time::timeout(timeout, handshake)
                .await
                .map_err(|_| {
                    io::Error::new(io::ErrorKind::TimedOut, "TLS handshake timed out")
                })??;
            Ok((CloseNotifyTlsStream::new(tls_stream), service))
        })
    }
}

/// Answers a plain HTTP request with the encrypted address of the same page.
async fn redirect_to_https(mut stream: TcpStream) -> io::Result<()> {
    let mut head = Vec::new();
    let mut buf = [0; 2048];
    while !head.ends_with(b"\r\n\r\n") {
        let n = stream.read(&mut buf).await?;
        head.extend_from_slice(&buf[..n]);
        if n == 0 || head.len() > MAX_REQUEST_HEAD {
            return Ok(());
        }
    }
    let Some(address) = https_address(&String::from_utf8_lossy(&head)) else {
        return Ok(());
    };
    // Not for ever: the encryption can be switched off again.
    let answer = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: {address}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(answer.as_bytes()).await?;
    stream.shutdown().await
}

/// The encrypted address of what a plain HTTP request asks for.
fn https_address(head: &str) -> Option<String> {
    let mut lines = head.split("\r\n");
    let path = lines.next()?.split(' ').nth(1)?;
    let host = lines.find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host").then(|| value.trim())
    })?;
    let is_host = |c: char| c.is_ascii_alphanumeric() || ".-_:[]".contains(c);
    let valid = path.starts_with('/')
        && path.chars().all(|c| c.is_ascii_graphic())
        && !host.is_empty()
        && host.chars().all(is_host);
    valid.then(|| format!("https://{host}{path}"))
}

#[allow(deprecated)] // Only because it lacks post-quantum algorithms.
pub fn crypto_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Installs the `ring` TLS crypto provider once per process (no-op if already installed).
pub fn install_default_crypto_provider() {
    let _ = crypto_provider().install_default();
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
        write_atomic(&key_path, &key_pair.serialize_pem(), true)?;
        write_atomic(&cert_path, &cert.pem(), false)?;
        tracing::info!(cert = %cert_path.display(), "Generated self-signed TLS certificate");
    }

    let cfg = RustlsConfig::from_pem_file(&cert_path, &key_path).await?;
    Ok(cfg)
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

    #[tokio::test]
    async fn plain_http_is_sent_to_the_encrypted_address() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = load_or_create_tls_config(dir.path()).await.expect("TLS");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let host = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept");
            build_tls_acceptor(config).accept(stream, ()).await.is_err()
        });

        let mut browser = TcpStream::connect(address).await.expect("connect");
        for part in [
            "GET /?a=1 HTTP/1.1\r\nAccept: */*\r\nhost: my-pc.lo",
            "cal:8484\r\n\r\n",
        ] {
            browser.write_all(part.as_bytes()).await.expect("send");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut answer = String::new();
        browser.read_to_string(&mut answer).await.expect("answer");
        assert!(answer.starts_with("HTTP/1.1 307 "), "{answer}");
        assert!(
            answer.contains("\r\nLocation: https://my-pc.local:8484/?a=1\r\n"),
            "{answer}"
        );
        assert!(
            host.await.expect("host"),
            "it must not count as a TLS connection"
        );
    }

    #[test]
    fn only_a_proper_request_is_redirected() {
        let address = |request: &str, host: &str| {
            https_address(&format!("{request}\r\nHost: {host}\r\n\r\n"))
        };
        assert_eq!(
            address("GET /files HTTP/1.1", "[fd7a::1]:8484").as_deref(),
            Some("https://[fd7a::1]:8484/files")
        );
        assert_eq!(address("GET /files HTTP/1.1", "evil.test/x?"), None);
        assert_eq!(address("GET http://other.test/ HTTP/1.1", "pc:8484"), None);
        assert_eq!(address("GET /a\u{1}b HTTP/1.1", "pc:8484"), None);
        assert_eq!(address("GET / HTTP/1.1", ""), None);
        assert_eq!(https_address("GET / HTTP/1.0\r\n\r\n"), None);
        assert_eq!(https_address("nonsense"), None);
    }
}
