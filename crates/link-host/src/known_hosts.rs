//! Certificates of the hosts this computer connects to.
//!
//! A host makes its own certificate, so nobody vouches for it. As with ssh, the first one seen at an
//! address is remembered, and from then on the address has to show it again.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
};
use sha2::{Digest, Sha256};

use crate::config::{load_json_or_set_aside, write_atomic};
use crate::tls::crypto_provider;

/// Why no trustworthy connection to a host was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreachable {
    /// It shows another certificate than before.
    OtherCertificate,
    /// It was encrypted before and is not any more.
    NotEncrypted,
    NoAnswer(String),
}

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OtherCertificate => f.write_str(
                "the certificate is not the one seen here before. Either the host was set up \
                 again, or another computer is answering in its place",
            ),
            Self::NotEncrypted => f.write_str(
                "the connection was encrypted before and is not any more. Either TLS was turned \
                 off on the host, or another computer is answering in its place",
            ),
            Self::NoAnswer(err) => write!(f, "no answer from the host ({err})"),
        }
    }
}

impl std::error::Error for Unreachable {}

#[derive(Debug, Default)]
struct Known {
    /// SHA-256 of the certificate, by `host:port`.
    certificates: BTreeMap<String, String>,
    /// Addresses whose last certificate was turned down.
    refused: HashSet<String>,
}

#[derive(Debug)]
pub struct KnownHosts {
    file: PathBuf,
    known: Mutex<Known>,
}

impl KnownHosts {
    pub fn load(file: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            known: Mutex::new(Known {
                certificates: load_json_or_set_aside(&file),
                refused: HashSet::new(),
            }),
            file,
        })
    }

    /// Whether the address of `url` has shown a certificate of its own making before.
    fn knows(&self, url: &str) -> bool {
        address(url).is_some_and(|a| self.lock().certificates.contains_key(&a))
    }

    /// Trusts whatever the address of `url` offers next, as if it was new.
    pub fn forget(&self, url: &str) {
        let Some(address) = address(url) else { return };
        let mut known = self.lock();
        known.refused.remove(&address);
        if known.certificates.remove(&address).is_some() {
            self.save(&known.certificates);
        }
    }

    /// TLS settings for connections to the address of `url`, and only for those.
    pub fn tls_config(self: &Arc<Self>, url: &str) -> ClientConfig {
        let provider = Arc::new(crypto_provider());
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let public =
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
                .build()
                .expect("the list of public authorities is not empty");
        let verifier = Verifier {
            address: address(url).unwrap_or_default(),
            hosts: Arc::clone(self),
            public,
        };
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring supports TLS 1.2 and 1.3")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        config
    }

    /// Finds out whether the host at `url` speaks HTTPS or HTTP, and returns the URL that answers.
    ///
    /// Once an address was encrypted, unencrypted answers do not count: anyone in between could
    /// give them.
    pub async fn find(&self, client: &reqwest::Client, url: &str) -> Result<String, Unreachable> {
        let (https, http) = both_schemes(url);
        let encrypted_before = self.knows(url);
        let candidates = if encrypted_before {
            vec![&https]
        } else if url.starts_with("https://") {
            vec![&https, &http]
        } else {
            vec![&http, &https]
        };
        let mut first_error = None;
        for candidate in candidates {
            match health(client, candidate).await {
                Ok(()) => return Ok(candidate.clone()),
                Err(e) => first_error = first_error.or(Some(e)),
            }
        }
        if address(url).is_some_and(|a| self.lock().refused.contains(&a)) {
            return Err(Unreachable::OtherCertificate);
        }
        if encrypted_before && health(client, &http).await.is_ok() {
            return Err(Unreachable::NotEncrypted);
        }
        Err(Unreachable::NoAnswer(first_error.unwrap_or_default()))
    }

    fn check(&self, address: &str, certificate: &CertificateDer<'_>) -> Result<(), Error> {
        let seen: String = Sha256::digest(certificate)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut known = self.lock();
        match known.certificates.get(address) {
            Some(expected) if *expected != seen => {
                known.refused.insert(address.to_string());
                return Err(CertificateError::ApplicationVerificationFailure.into());
            }
            Some(_) => {}
            None => {
                known.certificates.insert(address.to_string(), seen);
                self.save(&known.certificates);
            }
        }
        known.refused.remove(address);
        Ok(())
    }

    fn save(&self, certificates: &BTreeMap<String, String>) {
        let saved = serde_json::to_string_pretty(certificates)
            .map_err(anyhow::Error::from)
            .and_then(|json| write_atomic(&self.file, &json, false));
        if let Err(e) = saved {
            tracing::warn!("cannot remember the host's certificate: {e:#}");
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Known> {
        self.known.lock().expect("known hosts lock")
    }
}

/// `host:port` of a URL.
fn address(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    Some(format!(
        "{}:{}",
        url.host_str()?,
        url.port_or_known_default()?
    ))
}

fn both_schemes(url: &str) -> (String, String) {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    (format!("https://{rest}"), format!("http://{rest}"))
}

async fn health(client: &reqwest::Client, base_url: &str) -> Result<(), String> {
    let response = client
        .get(format!("{base_url}/api/health"))
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    // An encrypted host answers plain HTTP with its encrypted address, which is asked separately.
    let scheme = response.url().scheme();
    if !base_url.starts_with(&format!("{scheme}://")) {
        return Err(format!("sent on to {scheme}"));
    }
    match response.status() {
        status if status.is_success() => Ok(()),
        status => Err(format!("HTTP {status}")),
    }
}

#[derive(Debug)]
struct Verifier {
    address: String,
    hosts: Arc<KnownHosts>,
    /// For hosts behind a certificate that a public authority vouches for. Those are renewed every
    /// few weeks, so they are not remembered.
    public: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.public
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
            .or_else(|_| {
                self.hosts.check(&self.address, end_entity)?;
                Ok(ServerCertVerified::assertion())
            })
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.public.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.public.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.public.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tls::{build_tls_acceptor, load_or_create_tls_config};
    use axum::routing::get;
    use axum::Router;

    fn client(hosts: &Arc<KnownHosts>, url: &str) -> reqwest::Client {
        reqwest::Client::builder()
            .use_preconfigured_tls(hosts.tls_config(url))
            .build()
            .unwrap()
    }

    fn healthy() -> Router {
        Router::new().route("/api/health", get(|| async { "{}" }))
    }

    #[tokio::test]
    async fn another_certificate_is_refused_until_the_user_agrees() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let certificate = load_or_create_tls_config(first.path()).await.unwrap();
        load_or_create_tls_config(second.path()).await.unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let https = url.replace("http:", "https:");
        tokio::spawn(
            axum_server::from_tcp(listener)
                .acceptor(build_tls_acceptor(certificate.clone()))
                .serve(healthy().into_make_service()),
        );

        let file = first.path().join("known_hosts.json");
        let hosts = KnownHosts::load(file.clone());
        // Typed without "https", as most people do.
        let found = hosts.find(&client(&hosts, &url), &url).await;
        assert_eq!(found.as_deref(), Ok(https.as_str()));

        certificate
            .reload_from_pem_file(
                second.path().join("cert.pem"),
                second.path().join("key.pem"),
            )
            .await
            .unwrap();
        // Remembered across restarts of the app.
        let hosts = KnownHosts::load(file);
        let found = hosts.find(&client(&hosts, &url), &url).await;
        assert_eq!(found, Err(Unreachable::OtherCertificate));

        hosts.forget(&url);
        let found = hosts.find(&client(&hosts, &url), &url).await;
        assert_eq!(found, Ok(https));
    }

    #[tokio::test]
    async fn a_host_that_was_encrypted_is_not_reached_without_encryption() {
        let dir = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, healthy()).await });

        let hosts = KnownHosts::load(dir.path().join("known_hosts.json"));
        let client = client(&hosts, &url);
        assert_eq!(hosts.find(&client, &url).await, Ok(url.clone()));

        hosts
            .check(&address(&url).unwrap(), &CertificateDer::from(vec![1]))
            .unwrap();
        let found = hosts.find(&client, &url).await;
        assert_eq!(found, Err(Unreachable::NotEncrypted));

        hosts.forget(&url);
        assert_eq!(hosts.find(&client, &url).await, Ok(url));
    }
}
