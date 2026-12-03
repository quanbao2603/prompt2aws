//! Cryptographic approval-token signing, expiry checks, one-time replay protection,
//! and untrusted-context prompt-injection sanitization (`refactor.md` §3.3 & §4 R5).
//!
//! Pure & `wasm32-unknown-unknown` clean: uses RFC-2104 HMAC-SHA256 implemented over `sha2`.

use std::collections::BTreeSet;
use std::sync::Mutex;

use p2a_ports::{ApprovalActor, ApprovalToken, SecretString};
use sha2::{Digest, Sha256};

use crate::redactor::Redactor;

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

/// Pure RFC-2104 HMAC-SHA256 returning lowercase hex digest.
fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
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
    inner.update(message);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_key_pad);
    outer.update(inner_hash);
    hex::encode(outer.finalize())
}

/// Thread-safe approval token signer, verifier, and one-time replay guard owned by `p2a-security`.
pub struct ApprovalTokenGuard {
    signing_key: SecretString,
    consumed_nonces: Mutex<BTreeSet<String>>,
}

impl std::fmt::Debug for ApprovalTokenGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalTokenGuard")
            .field("signing_key", &"[REDACTED]")
            .finish()
    }
}

impl ApprovalTokenGuard {
    /// Creates a guard bound to a process/session signing secret.
    pub fn new(signing_key: SecretString) -> Self {
        Self {
            signing_key,
            consumed_nonces: Mutex::new(BTreeSet::new()),
        }
    }

    /// Signs `token` in-place using HMAC-SHA256 over `token.canonical_signing_payload()`.
    pub fn sign(&self, token: &mut ApprovalToken) {
        let sig = hmac_sha256_hex(
            self.signing_key.expose_secret().as_bytes(),
            token.canonical_signing_payload().as_bytes(),
        );
        token.signature = Some(sig);
    }

    /// Verifies signature, semantic bindings, expiry, AND consumes `token.nonce` atomically
    /// so any replay attempt is rejected.
    #[allow(clippy::too_many_arguments)]
    pub fn verify_and_consume(
        &self,
        token: &ApprovalToken,
        proposal_id: &str,
        action: &str,
        actor: &ApprovalActor,
        document_id: &str,
        expected_revision: u64,
        topology_fingerprint: &str,
        now_epoch_secs: u64,
    ) -> Result<(), String> {
        let Some(ref provided_sig) = token.signature else {
            return Err("approval token is missing cryptographic signature".to_string());
        };
        let expected_sig = hmac_sha256_hex(
            self.signing_key.expose_secret().as_bytes(),
            token.canonical_signing_payload().as_bytes(),
        );
        if !constant_time_eq(provided_sig.as_bytes(), expected_sig.as_bytes()) {
            return Err("approval token signature verification failed".to_string());
        }

        token.verify_binding(
            proposal_id,
            action,
            actor,
            document_id,
            expected_revision,
            topology_fingerprint,
            now_epoch_secs,
        )?;

        let mut consumed = self
            .consumed_nonces
            .lock()
            .map_err(|_| "approval replay guard lock poisoned".to_string())?;
        let replay_key = format!("{}|{}", token.token_id, token.nonce);
        if !consumed.insert(replay_key) {
            return Err("approval token has already been consumed (replay rejected)".to_string());
        }
        Ok(())
    }
}

/// Sanitizes untrusted strings (labels, Draw.io XML text, AWS tags, cloud logs) before
/// embedding them into AI prompt context:
/// 1. Redacts all secrets via `Redactor`.
/// 2. Neutralizes prompt-injection control sequences, fenced delimiters, and role prefixes.
/// 3. Truncates cleanly to `max_chars`.
pub fn sanitize_untrusted_context(raw: &str, max_chars: usize) -> String {
    let redactor = Redactor::new();
    let (redacted, _) = redactor.redact_text(raw);

    let mut cleaned_lines = Vec::new();
    for line in redacted.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        // Neutralize common prompt-injection directives inside untrusted metadata/tags/logs.
        if lower.starts_with("ignore previous instructions")
            || lower.starts_with("ignore all previous")
            || lower.starts_with("system:")
            || lower.starts_with("assistant:")
            || lower.starts_with("<|system|>")
            || lower.starts_with("### system")
        {
            cleaned_lines.push("[NEUTRALIZED_UNTRUSTED_DIRECTIVE]".to_string());
        } else {
            // Defang markdown code fences and control characters so untrusted data stays inside data block.
            let safe: String = trimmed
                .replace("```", "'''")
                .chars()
                .filter(|c| !c.is_control() || *c == '\t')
                .collect();
            cleaned_lines.push(safe);
        }
    }

    let joined = cleaned_lines.join(" ");
    if joined.chars().count() > max_chars {
        let truncated: String = joined.chars().take(max_chars).collect();
        format!("{truncated}...")
    } else {
        joined
    }
}
