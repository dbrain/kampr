//! A dev server started with `--https` (docs/31 §4). Its certificate is its own, for `localhost`,
//! so the hub encrypts to it without asking who signed it: the mesh link already says which
//! machine is on the other end.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

/// A plain server is slow to answer only while it builds its first page, and that one is plain.
const PROBE: Duration = Duration::from_secs(3);

/// What each port was found to speak, until a request to it fails.
#[derive(Default)]
pub struct Schemes(Mutex<HashMap<(String, u16), bool>>);

impl Schemes {
    pub fn known(&self, machine: &str, port: u16) -> Option<bool> {
        self.0.lock().ok()?.get(&(machine.to_string(), port)).copied()
    }

    pub fn learn(&self, machine: &str, port: u16, tls: bool) {
        if let Ok(mut known) = self.0.lock() {
            known.insert((machine.to_string(), port), tls);
        }
    }

    pub fn forget(&self, machine: &str, port: u16) {
        if let Ok(mut known) = self.0.lock() {
            known.remove(&(machine.to_string(), port));
        }
    }
}

/// Asks in plain HTTP: a TLS server answers with an alert, a close, or (Go) a 400 that says why.
pub async fn speaks_tls(stream: impl AsyncRead + AsyncWrite + Unpin, port: u16) -> bool {
    match ask(stream, port, PROBE).await {
        Some((seen, ended)) => tls_answer(&seen, ended),
        None => false,
    }
}

/// A plain `HEAD /` and the first bytes of whatever comes back, and whether the server then
/// closed. None when the question could not be written.
pub async fn ask(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    port: u16,
    within: Duration,
) -> Option<(Vec<u8>, bool)> {
    let ask = format!("HEAD / HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(ask.as_bytes()).await.ok()?;
    let mut seen = Vec::new();
    let mut ended = false;
    let _ = tokio::time::timeout(within, async {
        let mut buf = [0u8; 512];
        while seen.len() < 512 {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => {
                    ended = true;
                    break;
                }
                Ok(n) => seen.extend_from_slice(&buf[..n]),
            }
        }
    })
    .await;
    Some((seen, ended))
}

fn tls_answer(seen: &[u8], ended: bool) -> bool {
    match seen.starts_with(b"HTTP/") {
        true => String::from_utf8_lossy(seen).contains("to an HTTPS server"),
        false => !seen.is_empty() || ended,
    }
}

pub async fn wrap<S: AsyncRead + AsyncWrite + Unpin>(stream: S) -> std::io::Result<TlsStream<S>> {
    let name = rustls::pki_types::ServerName::try_from("localhost").expect("a valid name");
    connector().connect(name, stream).await
}

fn connector() -> TlsConnector {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .expect("ring supports TLS 1.2 and 1.3")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnySigner(provider)))
            .with_no_client_auth();
        Arc::new(config)
    });
    TlsConnector::from(config.clone())
}

/// Takes any certificate, but still checks the handshake was signed with its key.
#[derive(Debug)]
struct AnySigner(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnySigner {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::tls_answer;

    #[test]
    fn a_plain_question_tells_a_tls_server_from_a_plain_one() {
        for (seen, ended, tls) in [
            (&b"HTTP/1.1 200 OK\r\n"[..], true, false),
            (b"HTTP/1.1 404 Not Found\r\n", false, false),
            (
                b"HTTP/1.0 400 Bad Request\r\n\r\nClient sent an HTTP request to an HTTPS server.\n",
                true,
                true,
            ),
            (b"\x15\x03\x03\x00\x02\x02\x46", true, true),
            (b"", true, true),
            (b"", false, false),
        ] {
            assert_eq!(
                tls_answer(seen, ended),
                tls,
                "{:?} ended {ended}",
                String::from_utf8_lossy(seen)
            );
        }
    }
}
