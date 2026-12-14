//! Pure loopback companion server runtime descriptor & RFC 3986 deep-link handoff URLs (`CM-3` / `C3-1` / `M3-2` / `M3-3`).
//!
//! Zero filesystem, OS, network, Tokio, or SQLite dependencies (Gate 1 pure core).
//! Security invariants:
//! - Loopback hosts ONLY (`127.0.0.1`, `::1`, `[::1]`) and non-zero port (`1..=65535`).
//! - NEVER stores bearer tokens, `session_token`, `mcp_http_token`, secrets, or raw OS paths.
//! - File presence does NOT prove server liveness (`liveness_unverified` unless actively probed by user).

use std::fmt::Write as _;

use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ApplicationError;

/// Supported schema version for `.prompt2aws/server-runtime.json`.
pub const RUNTIME_DESCRIPTOR_SCHEMA_VERSION: u32 = 1;
/// Workspace-relative path for the companion loopback runtime descriptor.
pub const RUNTIME_DESCRIPTOR_REL_PATH: &str = ".prompt2aws/server-runtime.json";
/// Bounded read/write size ceiling (`16 KiB`) for `.prompt2aws/server-runtime.json`.
pub const MAX_RUNTIME_DESCRIPTOR_BYTES: usize = 16 * 1024;
/// Honest descriptor liveness status when read from disk without active probing.
pub const RUNTIME_DESCRIPTOR_LIVENESS_STATUS: &str = "liveness_unverified";

const MAX_HANDOFF_ID_CHARS: usize = 256;
const MAX_INSTANCE_ID_CHARS: usize = 128;

/// Non-secret companion runtime descriptor persisted by `prompt2aws-server` in `.prompt2aws/server-runtime.json`.
///
/// Uses `#[serde(deny_unknown_fields)]` so accidental/forged `token`, `session_token`,
/// `mcp_http_token`, or raw path fields are rejected fail-closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopbackRuntimeDescriptor {
    pub schema_version: u32,
    pub workspace_id: String,
    pub pid: u32,
    pub instance_id: String,
    pub host: String,
    pub port: u16,
    pub web_url: String,
    #[serde(default)]
    pub mcp_http_enabled: bool,
    #[serde(alias = "started_at")]
    pub started_at_epoch_secs: u64,
}

impl LoopbackRuntimeDescriptor {
    /// Constructs and validates a canonical `LoopbackRuntimeDescriptor` for a bound loopback listener.
    pub fn new(
        workspace_id: String,
        pid: u32,
        instance_id: String,
        host: String,
        port: u16,
        mcp_http_enabled: bool,
        started_at_epoch_secs: u64,
    ) -> Result<Self, ApplicationError> {
        let web_url = canonical_loopback_base_url(&host, port)?;
        let desc = Self {
            schema_version: RUNTIME_DESCRIPTOR_SCHEMA_VERSION,
            workspace_id,
            pid,
            instance_id,
            host,
            port,
            web_url,
            mcp_http_enabled,
            started_at_epoch_secs,
        };
        desc.validate()?;
        Ok(desc)
    }

    /// Parses and validates a bounded JSON `.prompt2aws/server-runtime.json` payload (`<= 16 KiB`).
    pub fn parse_json(raw: &str) -> Result<Self, ApplicationError> {
        if raw.len() > MAX_RUNTIME_DESCRIPTOR_BYTES {
            return Err(ApplicationError::InvalidInput {
                code: "RUNTIME_DESCRIPTOR_TOO_LARGE",
                message: format!(
                    "runtime descriptor ({} bytes) exceeds maximum {MAX_RUNTIME_DESCRIPTOR_BYTES} bytes",
                    raw.len()
                ),
            });
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || raw.contains('\0') {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_RUNTIME_DESCRIPTOR",
                message: "runtime descriptor must be non-empty UTF-8 JSON without NUL bytes"
                    .to_string(),
            });
        }
        let desc: Self =
            serde_json::from_str(trimmed).map_err(|err| ApplicationError::InvalidInput {
                code: "INVALID_RUNTIME_DESCRIPTOR",
                message: format!("failed parsing runtime descriptor JSON: {err}"),
            })?;
        desc.validate()?;
        Ok(desc)
    }

    /// Serializes a validated descriptor to pretty JSON bounded within `16 KiB`.
    pub fn to_pretty_json(&self) -> Result<String, ApplicationError> {
        self.validate()?;
        let json =
            serde_json::to_string_pretty(self).map_err(|err| ApplicationError::InvalidInput {
                code: "RUNTIME_DESCRIPTOR_SERIALIZE_ERROR",
                message: format!("failed serializing runtime descriptor: {err}"),
            })?;
        if json.len() > MAX_RUNTIME_DESCRIPTOR_BYTES {
            return Err(ApplicationError::InvalidInput {
                code: "RUNTIME_DESCRIPTOR_TOO_LARGE",
                message: "serialized runtime descriptor exceeds 16 KiB ceiling".to_string(),
            });
        }
        Ok(json)
    }

    /// Validates schema version, loopback-only host, non-zero port, workspace hash,
    /// safe non-secret `instance_id`, and canonical `web_url` consistency.
    pub fn validate(&self) -> Result<(), ApplicationError> {
        if self.schema_version != RUNTIME_DESCRIPTOR_SCHEMA_VERSION {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_RUNTIME_DESCRIPTOR_VERSION",
                message: format!(
                    "unsupported runtime descriptor schema_version {}; expected {RUNTIME_DESCRIPTOR_SCHEMA_VERSION}",
                    self.schema_version
                ),
            });
        }
        if !is_valid_sha256_hex(&self.workspace_id) {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_RUNTIME_DESCRIPTOR",
                message: "workspace_id must be a 64-character lowercase SHA-256 hex digest"
                    .to_string(),
            });
        }
        if self.pid == 0 {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_RUNTIME_DESCRIPTOR",
                message: "pid must be greater than 0".to_string(),
            });
        }
        validate_instance_id(&self.instance_id)?;
        if !is_strict_loopback_host(&self.host) {
            return Err(ApplicationError::InvalidInput {
                code: "RUNTIME_DESCRIPTOR_HOST_REJECTED",
                message: format!(
                    "runtime descriptor host '{}' is forbidden; only loopback IP addresses (127.0.0.1 or ::1) are allowed",
                    self.host
                ),
            });
        }
        if self.port == 0 {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_RUNTIME_DESCRIPTOR",
                message: "port must be in 1..=65535 (non-zero)".to_string(),
            });
        }
        let expected_base = canonical_loopback_base_url(&self.host, self.port)?;
        let expected_with_slash = format!("{expected_base}/");
        if self.web_url != expected_base && self.web_url != expected_with_slash {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_RUNTIME_DESCRIPTOR",
                message: format!(
                    "web_url '{}' does not match canonical loopback base '{expected_base}'",
                    self.web_url
                ),
            });
        }
        Ok(())
    }
}

/// Returns `true` strictly for loopback IP literals `"127.0.0.1"`, `"::1"`, and `"[::1]"`.
pub fn is_strict_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1" | "[::1]")
}

/// Builds the canonical loopback HTTP base URL (no trailing slash, no query/fragment/userinfo).
pub fn canonical_loopback_base_url(host: &str, port: u16) -> Result<String, ApplicationError> {
    if !is_strict_loopback_host(host) {
        return Err(ApplicationError::InvalidInput {
            code: "RUNTIME_DESCRIPTOR_HOST_REJECTED",
            message: format!(
                "host '{host}' is not a permitted loopback address (expected 127.0.0.1 or ::1)"
            ),
        });
    }
    if port == 0 {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_RUNTIME_DESCRIPTOR",
            message: "port must be in 1..=65535 (non-zero)".to_string(),
        });
    }
    let formatted_host = match host {
        "::1" | "[::1]" => "[::1]",
        "127.0.0.1" => "127.0.0.1",
        _ => unreachable_rejected_host(),
    };
    Ok(format!("http://{formatted_host}:{port}"))
}

fn unreachable_rejected_host() -> &'static str {
    "127.0.0.1"
}

/// Computes a deterministic, OS-independent SHA-256 workspace identity hash (64 lowercase hex chars)
/// from a canonicalized workspace path string without exposing the raw filesystem path.
pub fn compute_workspace_id_hash(canonical_workspace: &str) -> String {
    let mut s = canonical_workspace.trim().to_string();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        s = format!("//{rest}");
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            s = rest.to_string();
        }
    }
    let mut normalized = s.replace('\\', "/");
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let lower_drive = (bytes[0] as char).to_ascii_lowercase();
        normalized = format!("{lower_drive}{}", &normalized[1..]);
    }
    while normalized.len() > 1 && normalized.ends_with('/') {
        let b = normalized.as_bytes();
        if b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' {
            break;
        }
        normalized.pop();
    }
    let payload = format!("p2a-workspace-v1:{normalized}");
    hex::encode(Sha256::digest(payload.as_bytes()))
}

/// Percent-encodes UTF-8 bytes outside the RFC 3986 §2.3 `unreserved` set
/// (`ALPHA / DIGIT / "-" / "." / "_" / "~"`).
pub fn percent_encode_rfc3986(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if is_unreserved {
            out.push(*byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Builds a validated RFC 3986 Local Web Canvas deep-link URL (`http://127.0.0.1:<port>/#doc=...&page=...&proposal=...`).
///
/// Enforces:
/// - full validation of `descriptor` (loopback-only host, non-zero port, schema_version == 1)
/// - `page_id` requires `doc_id` (`PAGE_REQUIRES_DOC`)
/// - percent-encoding of `doc_id`, `page_id`, and `proposal_id` (RFC 3986 unreserved-safe)
/// - zero secret/token material and zero filesystem paths in the generated URL
pub fn build_web_canvas_handoff_url_with_page(
    descriptor: &LoopbackRuntimeDescriptor,
    doc_id: Option<&str>,
    page_id: Option<&str>,
    proposal_id: Option<&str>,
) -> Result<String, ApplicationError> {
    descriptor.validate()?;
    let base = canonical_loopback_base_url(&descriptor.host, descriptor.port)?;

    let clean_doc = doc_id
        .map(|id| validate_handoff_id(id, "doc_id"))
        .transpose()?;
    let clean_page = page_id
        .map(|id| validate_handoff_id(id, "page_id"))
        .transpose()?;
    let clean_prop = proposal_id
        .map(|id| validate_handoff_id(id, "proposal_id"))
        .transpose()?;

    if clean_doc.is_none() && clean_page.is_some() {
        return Err(ApplicationError::InvalidInput {
            code: "PAGE_REQUIRES_DOC",
            message: "page_id requires doc_id in Web Canvas handoff URL".to_string(),
        });
    }

    match (clean_doc, clean_page, clean_prop) {
        (Some(d), Some(pg), Some(p)) => Ok(format!(
            "{base}/#doc={}&page={}&proposal={}",
            percent_encode_rfc3986(d),
            percent_encode_rfc3986(pg),
            percent_encode_rfc3986(p)
        )),
        (Some(d), Some(pg), None) => Ok(format!(
            "{base}/#doc={}&page={}",
            percent_encode_rfc3986(d),
            percent_encode_rfc3986(pg)
        )),
        (Some(d), None, Some(p)) => Ok(format!(
            "{base}/#doc={}&proposal={}",
            percent_encode_rfc3986(d),
            percent_encode_rfc3986(p)
        )),
        (Some(d), None, None) => Ok(format!("{base}/#doc={}", percent_encode_rfc3986(d))),
        (None, None, Some(p)) => Ok(format!("{base}/#proposal={}", percent_encode_rfc3986(p))),
        (None, None, None) => Ok(format!("{base}/")),
        (None, Some(_), _) => Err(ApplicationError::InvalidInput {
            code: "PAGE_REQUIRES_DOC",
            message: "page_id requires doc_id in Web Canvas handoff URL".to_string(),
        }),
    }
}

/// Builds a validated RFC 3986 Local Web Canvas deep-link URL (`http://127.0.0.1:<port>/#doc=...&proposal=...`).
pub fn build_web_canvas_handoff_url(
    descriptor: &LoopbackRuntimeDescriptor,
    doc_id: Option<&str>,
    proposal_id: Option<&str>,
) -> Result<String, ApplicationError> {
    build_web_canvas_handoff_url_with_page(descriptor, doc_id, None, proposal_id)
}

fn validate_handoff_id<'a>(raw: &'a str, label: &str) -> Result<&'a str, ApplicationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_HANDOFF_ID_CHARS
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_HANDOFF_ID",
            message: format!(
                "{label} must be non-empty, <= {MAX_HANDOFF_ID_CHARS} chars, and free of control characters"
            ),
        });
    }
    if Redactor::new().redact_text(trimmed).1.redacted_count > 0 {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_HANDOFF_ID",
            message: format!(
                "{label} contains redacted secret pattern and cannot appear in handoff URL"
            ),
        });
    }
    Ok(trimmed)
}

fn validate_instance_id(instance_id: &str) -> Result<(), ApplicationError> {
    if instance_id.is_empty()
        || instance_id.len() > MAX_INSTANCE_ID_CHARS
        || !instance_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_RUNTIME_DESCRIPTOR",
            message: format!(
                "instance_id must be 1..={MAX_INSTANCE_ID_CHARS} chars of [A-Za-z0-9._-]"
            ),
        });
    }
    if Redactor::new().redact_text(instance_id).1.redacted_count > 0 {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_RUNTIME_DESCRIPTOR",
            message: "instance_id must not contain secret patterns".to_string(),
        });
    }
    Ok(())
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_descriptor() -> LoopbackRuntimeDescriptor {
        let ws_hash = compute_workspace_id_hash("/tmp/ws");
        LoopbackRuntimeDescriptor::new(
            ws_hash,
            1234,
            "srv-test-1".to_string(),
            "127.0.0.1".to_string(),
            47831,
            false,
            1_700_000_000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!())
    }

    #[test]
    fn handoff_url_with_page_formats_order_encodes_and_enforces_page_requires_doc() {
        let desc = sample_descriptor();
        let url_all =
            build_web_canvas_handoff_url_with_page(&desc, Some("d1"), Some("p2/sub"), Some("pr1"))
                .ok()
                .unwrap_or_else(|| unreachable!());
        assert_eq!(
            url_all,
            "http://127.0.0.1:47831/#doc=d1&page=p2%2Fsub&proposal=pr1"
        );

        let url_doc_page =
            build_web_canvas_handoff_url_with_page(&desc, Some("d1"), Some("p2"), None)
                .ok()
                .unwrap_or_else(|| unreachable!());
        assert_eq!(url_doc_page, "http://127.0.0.1:47831/#doc=d1&page=p2");

        let url_pre_doc = build_web_canvas_handoff_url_with_page(&desc, None, None, Some("pr1"))
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(url_pre_doc, "http://127.0.0.1:47831/#proposal=pr1");

        let url_compat = build_web_canvas_handoff_url(&desc, Some("d1"), Some("pr1"))
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(url_compat, "http://127.0.0.1:47831/#doc=d1&proposal=pr1");

        let err = build_web_canvas_handoff_url_with_page(&desc, None, Some("p2"), Some("pr1"))
            .err()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err.error_code(), "PAGE_REQUIRES_DOC");
    }
}
