//! Instance-injected audit trail service with CSPRNG event IDs and secret/token redaction (`S2-3`).
//!
//! Replaces the process-global `static AUDIT_EVENT_SEQ: AtomicU64` with instance-scoped sequence
//! counters so `p2a-application` maintains zero mutable global state.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use p2a_ports::{ApprovalActor, AuditEventRecord, AuditLogPort, EntropySourcePort};
use p2a_security_core::Redactor;
use sha2::{Digest, Sha256};

use crate::ApplicationError;

const AUDIT_FORBIDDEN_KEYS: [&str; 5] = [
    "token_nonce",
    "nonce",
    "signature",
    "approval_token",
    "approval_binding",
];

/// Instance-scoped monotonic counter used alongside `EntropySourcePort` for unique audit IDs.
#[derive(Debug)]
pub struct AuditSequenceCounter(AtomicU64);

impl Default for AuditSequenceCounter {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditSequenceCounter {
    pub fn new() -> Self {
        Self(AtomicU64::new(1))
    }

    pub fn next_event_id(
        &self,
        action: &str,
        entropy: &dyn EntropySourcePort,
    ) -> Result<String, ApplicationError> {
        let seq = self.0.fetch_add(1, Ordering::Relaxed);
        format_audit_event_id(seq, action, entropy)
    }
}

/// Formats a unique audit `event_id` combining an instance sequence number and CSPRNG entropy (`ADR-016`).
///
/// Hard-fails if the entropy source is unavailable — zero predictable fallback.
pub(crate) fn format_audit_event_id(
    seq: u64,
    action: &str,
    entropy: &dyn EntropySourcePort,
) -> Result<String, ApplicationError> {
    let nonce = entropy.random_nonce_128()?;
    let mut h = Sha256::new();
    h.update(action.as_bytes());
    h.update(b"|");
    h.update(seq.to_le_bytes());
    h.update(b"|");
    h.update(nonce);
    let short: String = hex::encode(h.finalize()).chars().take(16).collect();
    Ok(format!("evt_{seq}_{short}"))
}

/// Recursively strips sensitive token keys and applies `Redactor` before exposing audit metadata.
pub fn sanitize_audit_value(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::Array(items) => {
            for item in items {
                sanitize_audit_value(item);
            }
        }
        serde_json::Value::Object(map) => {
            map.retain(|k, _| {
                let lower = k.trim().to_ascii_lowercase();
                !AUDIT_FORBIDDEN_KEYS.iter().any(|bad| lower == *bad)
            });
            for v in map.values_mut() {
                sanitize_audit_value(v);
            }
        }
        _ => {}
    }
    Redactor::new().redact_json_value(val);
}

/// Instance-owned application service for recording and querying redacted audit events.
pub struct AuditTrailService {
    audit: Arc<dyn AuditLogPort>,
    entropy: Arc<dyn EntropySourcePort>,
    counter: AuditSequenceCounter,
}

impl std::fmt::Debug for AuditTrailService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditTrailService").finish()
    }
}

impl AuditTrailService {
    pub fn new(audit: Arc<dyn AuditLogPort>, entropy: Arc<dyn EntropySourcePort>) -> Self {
        Self {
            audit,
            entropy,
            counter: AuditSequenceCounter::new(),
        }
    }

    /// Generates an instance-unique CSPRNG-backed audit `event_id`.
    pub fn next_event_id(&self, action: &str) -> Result<String, ApplicationError> {
        self.counter.next_event_id(action, self.entropy.as_ref())
    }

    /// Records a redacted audit event with an instance-generated CSPRNG `event_id`.
    pub fn record_event(
        &self,
        document_id: Option<&str>,
        actor: &ApprovalActor,
        action: &str,
        status: &str,
        mut details: serde_json::Value,
        now_epoch_secs: u64,
    ) -> Result<(), ApplicationError> {
        let event_id = self.next_event_id(action)?;
        sanitize_audit_value(&mut details);
        self.audit
            .record_event(&AuditEventRecord {
                event_id,
                document_id: document_id.map(str::to_string),
                actor: actor.audit_label(),
                action: action.to_string(),
                status: status.to_string(),
                details_redacted: details,
                created_at_epoch_secs: now_epoch_secs,
            })
            .map_err(ApplicationError::Port)
    }

    /// Lists bounded, redacted audit events with token/nonce keys stripped.
    pub fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        let mut events = self
            .audit
            .list_events(document_id, limit.clamp(1, 500))
            .map_err(ApplicationError::Port)?;
        for evt in &mut events {
            sanitize_audit_value(&mut evt.details_redacted);
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use p2a_ports::{EntropySourcePort, PortError};
    use std::sync::atomic::{AtomicU8, Ordering};

    use super::*;

    struct DeterministicTestEntropy(AtomicU8);

    impl EntropySourcePort for DeterministicTestEntropy {
        fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
            let v = self.0.fetch_add(1, Ordering::Relaxed);
            dest.fill(v);
            Ok(())
        }

        fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
            let mut buf = [0u8; 16];
            self.fill_bytes(&mut buf)?;
            Ok(buf)
        }
    }

    struct FailingEntropy;

    impl EntropySourcePort for FailingEntropy {
        fn fill_bytes(&self, _dest: &mut [u8]) -> Result<(), PortError> {
            Err(PortError::csprng_unavailable("simulated failure"))
        }

        fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
            Err(PortError::csprng_unavailable("simulated failure"))
        }
    }

    #[test]
    fn instance_counter_generates_unique_ids_and_hard_fails_without_entropy() {
        let ctr = AuditSequenceCounter::new();
        let ent = DeterministicTestEntropy(AtomicU8::new(1));
        let a = ctr.next_event_id("save", &ent).ok();
        let b = ctr.next_event_id("save", &ent).ok();
        assert!(a.is_some());
        assert!(b.is_some());
        assert_ne!(a, b);
        assert!(ctr.next_event_id("save", &FailingEntropy).is_err());
    }
}
