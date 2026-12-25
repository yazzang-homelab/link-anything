use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::{rngs::OsRng, Rng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ProtocolError;

/// Persistent Ed25519 identity owned by a host or viewer device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceIdentity {
    pub device_id: String,
    pub public_key_b64: String,
    pub secret_key_b64: String,
}

/// Public view of a device identity (safe to share over the wire).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicDeviceIdentity {
    pub device_id: String,
    pub public_key_b64: String,
    pub fingerprint: String,
}

impl DeviceIdentity {
    /// Generates a fresh Ed25519 identity using OS randomness.
    pub fn generate() -> Self {
        let mut csprng = OsRng;
        let signing = SigningKey::generate(&mut csprng);
        let verifying = signing.verifying_key();
        let pub_bytes = verifying.to_bytes();
        let fp = fingerprint_from_bytes(&pub_bytes);
        let device_id = format!("dev-{}", &fp[..16]);

        Self {
            device_id,
            public_key_b64: B64.encode(pub_bytes),
            secret_key_b64: B64.encode(signing.to_bytes()),
        }
    }

    /// Returns the public portion of this identity.
    pub fn public(&self) -> PublicDeviceIdentity {
        let fingerprint = B64
            .decode(&self.public_key_b64)
            .ok()
            .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
            .map(|arr| fingerprint_from_bytes(&arr))
            .unwrap_or_else(|| "invalid".to_string());

        PublicDeviceIdentity {
            device_id: self.device_id.clone(),
            public_key_b64: self.public_key_b64.clone(),
            fingerprint,
        }
    }

    /// Signs a base64-encoded challenge nonce and returns the base64 Ed25519 signature.
    pub fn sign_challenge(&self, challenge_b64: &str) -> Result<String, ProtocolError> {
        let secret_bytes = B64.decode(&self.secret_key_b64)?;
        let secret_arr: [u8; 32] = secret_bytes
            .as_slice()
            .try_into()
            .map_err(|_| ProtocolError::InvalidKey("secret key must be 32 bytes".into()))?;
        let signing = SigningKey::from_bytes(&secret_arr);
        let challenge = B64.decode(challenge_b64)?;
        let sig = signing.sign(&challenge);
        Ok(B64.encode(sig.to_bytes()))
    }
}

/// Computes a short lowercase hex SHA-256 fingerprint for a 32-byte public key.
pub fn fingerprint_from_bytes(pub_bytes: &[u8; 32]) -> String {
    let digest = Sha256::digest(pub_bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Computes a fingerprint from a base64-encoded Ed25519 public key.
pub fn fingerprint_from_b64(public_key_b64: &str) -> Result<String, ProtocolError> {
    let pub_bytes = B64.decode(public_key_b64)?;
    let arr: [u8; 32] = pub_bytes
        .as_slice()
        .try_into()
        .map_err(|_| ProtocolError::InvalidKey("public key must be 32 bytes".into()))?;
    Ok(fingerprint_from_bytes(&arr))
}

/// Verifies a base64-encoded Ed25519 signature over a base64-encoded challenge nonce.
pub fn verify_challenge(
    public_key_b64: &str,
    challenge_b64: &str,
    signature_b64: &str,
) -> Result<bool, ProtocolError> {
    let pub_bytes = B64.decode(public_key_b64)?;
    let pub_arr: [u8; 32] = pub_bytes
        .as_slice()
        .try_into()
        .map_err(|_| ProtocolError::InvalidKey("public key must be 32 bytes".into()))?;
    let verifying =
        VerifyingKey::from_bytes(&pub_arr).map_err(|e| ProtocolError::InvalidKey(e.to_string()))?;

    let challenge = B64.decode(challenge_b64)?;
    let sig_bytes = B64.decode(signature_b64)?;
    let sig_arr: [u8; 64] = sig_bytes
        .as_slice()
        .try_into()
        .map_err(|_| ProtocolError::InvalidSignature("signature must be 64 bytes".into()))?;
    let sig = Signature::from_bytes(&sig_arr);

    Ok(verifying.verify(&challenge, &sig).is_ok())
}

/// Generates a 32-byte random challenge encoded as base64.
pub fn generate_challenge() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill(&mut bytes);
    B64.encode(bytes)
}

/// What a viewer signs so a host can accept its WebRTC offer from a relay. Covering the host id and
/// the whole SDP (which carries the DTLS fingerprint) means the relay can neither reuse the offer
/// for another host nor put itself in the middle.
pub fn relay_offer_challenge(host_id: &str, sdp: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"link-anything relay offer v1\n");
    hasher.update(host_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(sdp.as_bytes());
    B64.encode(hasher.finalize())
}

/// Generates a 10-digit pairing code formatted as `XXXXX-XXXXX`.
pub fn generate_pairing_code() -> String {
    let mut rng = OsRng;
    let digits: String = (0..10)
        .map(|_| char::from(b'0' + rng.gen_range(0..10)))
        .collect();
    format!("{}-{}", &digits[..5], &digits[5..])
}

/// Strips spaces/hyphens from a user-entered pairing code and validates 10 ASCII digits.
pub fn normalize_pairing_code(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if cleaned.len() == 10 && cleaned.bytes().all(|b| b.is_ascii_digit()) {
        Some(cleaned)
    } else {
        None
    }
}

/// Formats a normalized 10-digit code as `XXXXX-XXXXX`.
pub fn format_pairing_code(code: &str) -> String {
    if let Some(norm) = normalize_pairing_code(code) {
        format!("{}-{}", &norm[..5], &norm[5..])
    } else {
        code.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_challenge_roundtrip() {
        let id = DeviceIdentity::generate();
        let challenge = generate_challenge();
        let sig = id.sign_challenge(&challenge).expect("sign");
        assert!(verify_challenge(&id.public_key_b64, &challenge, &sig).expect("verify"));

        let other = DeviceIdentity::generate();
        assert!(
            !verify_challenge(&other.public_key_b64, &challenge, &sig).expect("verify wrong key")
        );

        let altered_challenge = generate_challenge();
        assert!(
            !verify_challenge(&id.public_key_b64, &altered_challenge, &sig)
                .expect("verify wrong nonce")
        );
    }

    #[test]
    fn pairing_code_generation_and_normalization() {
        let code = generate_pairing_code();
        assert_eq!(code.len(), 11);
        assert_eq!(&code[5..6], "-");
        let norm = normalize_pairing_code(&code).expect("valid code");
        assert_eq!(norm.len(), 10);
        assert_eq!(format_pairing_code(&norm), code);
        assert_eq!(
            normalize_pairing_code("12345 67890"),
            Some("1234567890".into())
        );
        assert_eq!(normalize_pairing_code("12345-abcde"), None);
        assert_eq!(normalize_pairing_code("123"), None);
    }
}
