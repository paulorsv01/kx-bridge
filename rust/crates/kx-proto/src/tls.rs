//! rustls client configuration for the printer (docs/design.md D2).
//!
//! The printer negotiated TLS 1.3 with `TLS13_AES_256_GCM_SHA384` and a
//! self-signed `O=AnyCubic` certificate (observed on the printer), so rustls
//! with its default aws-lc-rs provider is enough; no OpenSSL. The client
//! authenticates with the Anycubic Slicer certificate loaded from the
//! configured paths.
//!
//! There is no CA to verify the server against, so [`PinningVerifier`] pins
//! the certificate's SHA-256 fingerprint ([`ServerCertPin`]). The handshake
//! signature is still checked: a replayed certificate without its key fails.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::{CertificateError, DigitallySignedStruct, Error, SignatureScheme};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};

use crate::{ProtoConfig, ProtoError, ServerCertPin};

/// Builds the mutual-TLS client config for the MQTT connection.
pub fn client_config(config: &ProtoConfig) -> Result<Arc<rustls::ClientConfig>, ProtoError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let identity = |path: &Path, reason: String| ProtoError::ClientIdentity { path: path.to_owned(), reason };
    let certs = CertificateDer::pem_file_iter(&config.client_cert_path)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| identity(&config.client_cert_path, e.to_string()))?;
    if certs.is_empty() {
        return Err(identity(&config.client_cert_path, "no certificate in the file".into()));
    }
    let key = PrivateKeyDer::from_pem_file(&config.client_key_path)
        .map_err(|e| identity(&config.client_key_path, e.to_string()))?;
    let verifier = PinningVerifier { pin: normalized_pin(&config.server_cert_pin)?, provider: provider.clone() };
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| ProtoError::Config(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_client_auth_cert(certs, key)
        .map_err(|e| identity(&config.client_key_path, e.to_string()))?;
    Ok(Arc::new(tls))
}

fn normalized_pin(pin: &ServerCertPin) -> Result<ServerCertPin, ProtoError> {
    match pin {
        ServerCertPin::TrustOnFirstUse { .. } => Ok(pin.clone()),
        ServerCertPin::Fingerprint(text) => parse_fingerprint(text)
            .map(ServerCertPin::Fingerprint)
            .ok_or_else(|| ProtoError::Config("server certificate fingerprint must be 64 hex characters".into())),
    }
}

/// Lower-case hex of a SHA-256, accepting `AA:BB:..` as openssl prints it.
fn parse_fingerprint(text: &str) -> Option<String> {
    let hex: String = text.trim().chars().filter(|c| *c != ':').map(|c| c.to_ascii_lowercase()).collect();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

#[derive(Debug)]
struct PinningVerifier {
    pin: ServerCertPin,
    provider: Arc<CryptoProvider>,
}

impl PinningVerifier {
    fn check(&self, presented: &str) -> Result<(), String> {
        let pinned = match &self.pin {
            ServerCertPin::Fingerprint(pinned) => pinned.clone(),
            ServerCertPin::TrustOnFirstUse { pin_file } => match read_pin(pin_file)? {
                Some(pinned) => pinned,
                None => {
                    write_pin(pin_file, presented)?;
                    tracing::warn!(fingerprint = %presented, pin_file = %pin_file.display(), "pinned the printer certificate on first use");
                    return Ok(());
                }
            },
        };
        if pinned == presented {
            return Ok(());
        }
        Err(format!("the printer certificate changed: pinned {pinned}, presented {presented}"))
    }
}

/// `None` only when the file does not exist: an unreadable or damaged pin must
/// not turn into a new first use.
fn read_pin(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_fingerprint(&text)
            .map(Some)
            .ok_or_else(|| format!("pin file {} does not hold a SHA-256 fingerprint", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read pin file {}: {e}", path.display())),
    }
}

fn write_pin(path: &Path, fingerprint: &str) -> Result<(), String> {
    let temporary: PathBuf = path.with_extension("tmp");
    std::fs::write(&temporary, format!("{fingerprint}\n"))
        .and_then(|()| std::fs::rename(&temporary, path))
        .map_err(|e| format!("cannot write pin file {}: {e}", path.display()))
}

impl ServerCertVerifier for PinningVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        match self.check(&hex::encode(Sha256::digest(end_entity))) {
            Ok(()) => Ok(ServerCertVerified::assertion()),
            Err(reason) => {
                tracing::error!(%reason, "refusing the printer certificate");
                Err(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure))
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verifier(pin: ServerCertPin) -> PinningVerifier {
        PinningVerifier { pin, provider: Arc::new(rustls::crypto::aws_lc_rs::default_provider()) }
    }

    /// The pin survives a restart, a different certificate is refused, and a
    /// damaged pin file is an error instead of a silent re-pin.
    #[test]
    fn trust_on_first_use_pins_once() {
        let dir = tempfile::tempdir().unwrap();
        let pin_file = dir.path().join("printer.pin");
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let tofu = || verifier(ServerCertPin::TrustOnFirstUse { pin_file: pin_file.clone() });
        assert_eq!(tofu().check(&a), Ok(()));
        assert_eq!(tofu().check(&a), Ok(()));
        assert!(tofu().check(&b).unwrap_err().contains("changed"));
        std::fs::write(&pin_file, "garbage").unwrap();
        assert!(tofu().check(&a).is_err());
    }

    #[test]
    fn a_configured_fingerprint_accepts_the_openssl_form() {
        let colons = vec!["AB"; 32].join(":");
        let pin = normalized_pin(&ServerCertPin::Fingerprint(colons)).unwrap();
        assert_eq!(verifier(pin).check(&"ab".repeat(32)), Ok(()));
        assert!(normalized_pin(&ServerCertPin::Fingerprint("xyz".into())).is_err());
    }
}
