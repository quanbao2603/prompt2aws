//! Pure cryptographic approval-token signing, RFC-2104 HMAC-SHA256, expiry checks,
//! and bounded one-time replay protection (`refactor.md` §3.3 & §4 R12).
//!
//! 100% pure core: ZERO `std::fs`, ZERO `std::env`, ZERO `std::net`.

use std::collections::BTreeMap;
use std::sync::Mutex;

use p2a_ports::{
    ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, EntropySourcePort, PortError,
    SecretString, VerifyApprovalTokenRequest, VerifyTokenBindingRequest,
};
use sha2::{Digest, Sha256};

use crate::secret::{security_error_codes, SecurityError};

pub use crate::redactor::sanitize_untrusted_context;

/// Size in bytes of the CSPRNG workspace/session HMAC-SHA256 signing key.
pub const APPROVAL_SIGNING_KEY_BYTES: usize = 32;

/// Constant-time byte-slice comparison preventing timing side-channels.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Pure RFC-2104 HMAC-SHA256 returning the 32-byte authentication digest.
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut o_key_pad = [0x5cu8; BLOCK_SIZE];
    let mut i_key_pad = [0x36u8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        o_key_pad[i] ^= key_block[i];
        i_key_pad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(i_key_pad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_key_pad);
    outer.update(inner_hash);
    let digest = outer.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Pure RFC-2104 HMAC-SHA256 returning lowercase hex digest.
fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    hex::encode(hmac_sha256(key, message))
}

/// Thread-safe approval token signer, verifier, and bounded one-time replay guard.
pub struct ApprovalTokenGuard {
    signing_key: SecretString,
    /// Maps `"<token_id>|<nonce>"` -> `expires_at_epoch_secs` so expired entries are evicted on every verify.
    consumed_nonces: Mutex<BTreeMap<String, u64>>,
}

impl std::fmt::Debug for ApprovalTokenGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalTokenGuard")
            .field("signing_key", &"[REDACTED]")
            .finish()
    }
}

impl ApprovalTokenGuard {
    /// Creates a guard bound to an explicit signing secret.
    pub fn new(signing_key: SecretString) -> Self {
        Self {
            signing_key,
            consumed_nonces: Mutex::new(BTreeMap::new()),
        }
    }

    /// Creates a guard deterministically from an explicit 32-byte key (`ADR-016`).
    pub fn from_key_bytes(key_bytes: [u8; APPROVAL_SIGNING_KEY_BYTES]) -> Self {
        Self::new(SecretString::new(hex::encode(key_bytes)))
    }

    /// Creates a guard by drawing 32 bytes from an injected `EntropySourcePort` (`ADR-016`).
    ///
    /// Hard-fails with `CSPRNG_UNAVAILABLE` if the entropy port fails — zero predictable fallback.
    pub fn from_entropy(entropy: &dyn EntropySourcePort) -> Result<Self, SecurityError> {
        let mut key_bytes = [0u8; APPROVAL_SIGNING_KEY_BYTES];
        entropy.fill_bytes(&mut key_bytes).map_err(|err| {
            SecurityError::new(
                security_error_codes::CSPRNG_UNAVAILABLE,
                format!("entropy source failed while generating approval signing key: {err}"),
            )
        })?;
        Ok(Self::from_key_bytes(key_bytes))
    }

    /// Returns the number of currently tracked unexpired nonces in the replay store.
    pub fn consumed_nonce_count(&self) -> usize {
        self.consumed_nonces.lock().map(|g| g.len()).unwrap_or(0)
    }

    /// Signs `token` in-place using HMAC-SHA256 over `token.canonical_signing_payload()`.
    pub fn sign(&self, token: &mut ApprovalToken) {
        let sig = hmac_sha256_hex(
            self.signing_key.expose_secret().as_bytes(),
            token.canonical_signing_payload().as_bytes(),
        );
        token.signature = Some(sig);
    }
}

/// Request parameters for [`ApprovalTokenGuard::verify_and_consume_request`].
#[derive(Debug, Clone, Copy)]
pub struct ApprovalVerificationRequest<'a> {
    pub token: &'a ApprovalToken,
    pub proposal_id: &'a str,
    pub action: &'a str,
    pub actor: &'a ApprovalActor,
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub topology_fingerprint: &'a str,
    pub now_epoch_secs: u64,
}

impl ApprovalTokenGuard {
    /// Verifies signature, semantic bindings, expiry, evicts expired nonces, AND consumes
    /// `token.nonce` atomically so any replay attempt is rejected.
    pub fn verify_and_consume_request(
        &self,
        req: &ApprovalVerificationRequest<'_>,
    ) -> Result<(), SecurityError> {
        let ApprovalVerificationRequest {
            token,
            proposal_id,
            action,
            actor,
            document_id,
            expected_revision,
            topology_fingerprint,
            now_epoch_secs,
        } = *req;
        let Some(ref provided_sig) = token.signature else {
            return Err(SecurityError::new(
                security_error_codes::APPROVAL_TOKEN_INVALID,
                "approval token is missing cryptographic signature",
            ));
        };
        let expected_sig = hmac_sha256_hex(
            self.signing_key.expose_secret().as_bytes(),
            token.canonical_signing_payload().as_bytes(),
        );
        if !constant_time_eq(provided_sig.as_bytes(), expected_sig.as_bytes()) {
            return Err(SecurityError::new(
                security_error_codes::APPROVAL_TOKEN_INVALID,
                "approval token signature verification failed",
            ));
        }

        token
            .verify_binding(&VerifyTokenBindingRequest {
                proposal_id,
                action,
                actor,
                document_id,
                expected_revision,
                topology_fingerprint,
                now_epoch_secs,
            })
            .map_err(|err| {
                SecurityError::new(
                    security_error_codes::APPROVAL_TOKEN_INVALID,
                    err.to_string(),
                )
            })?;

        let mut consumed = self.consumed_nonces.lock().map_err(|_| {
            SecurityError::new(
                security_error_codes::INTERNAL,
                "approval replay guard lock poisoned",
            )
        })?;
        // Evict all expired nonces (exp <= now_epoch_secs) so memory stays strictly bounded.
        consumed.retain(|_, exp| *exp > now_epoch_secs);

        let replay_key = format!("{}|{}", token.token_id, token.nonce);
        if consumed.contains_key(&replay_key) {
            return Err(SecurityError::new(
                security_error_codes::APPROVAL_TOKEN_REPLAY,
                "approval token has already been consumed (replay rejected)",
            ));
        }
        consumed.insert(replay_key, token.expires_at_epoch_secs);
        Ok(())
    }
}

impl ApprovalTokenVerifierPort for ApprovalTokenGuard {
    fn sign_token(&self, token: &mut ApprovalToken) -> Result<(), PortError> {
        self.sign(token);
        Ok(())
    }

    fn verify_and_consume(&self, req: &VerifyApprovalTokenRequest<'_>) -> Result<(), PortError> {
        self.verify_and_consume_request(&ApprovalVerificationRequest {
            token: req.token,
            proposal_id: req.expected_proposal_id,
            action: req.expected_action.as_str(),
            actor: req.expected_actor,
            document_id: req.expected_doc_id,
            expected_revision: req.expected_revision,
            topology_fingerprint: req.expected_fingerprint,
            now_epoch_secs: req.now_epoch_secs,
        })
        .map_err(|err| PortError::policy_denied(err.to_string()))
    }
}
