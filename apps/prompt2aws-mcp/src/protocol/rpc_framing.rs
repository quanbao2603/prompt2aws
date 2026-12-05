//! Bounded stdio JSON-RPC 2.0 line framing, response redaction, error mapping, and CSPRNG helpers (`P1-6`).

use std::io::{self, BufRead};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::ApplicationError;
use p2a_security_core::Redactor;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MAX_RESPONSE_BYTES: usize = 512 * 1024;
/// Hard per-line framing cap on `stdin` JSON-RPC 2.0 requests (`4 MiB`, `P1-6`, `AGENTS.md` §16.0).
pub const MAX_MCP_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Bounded line-reading outcome for `stdio` JSON-RPC framing without unbounded allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoundedLine {
    Eof,
    Line(String),
    TooLong,
}

/// Reads one newline-delimited UTF-8 line from `reader` using strictly `O(max_bytes)` RAM.
///
/// If a line exceeds `max_bytes`, discards the remainder of that line up to `\n` (or EOF)
/// without buffering it and returns [`BoundedLine::TooLong`] so subsequent lines remain framed.
pub fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<BoundedLine> {
    let mut buf: Vec<u8> = Vec::new();
    let mut exceeded = false;
    let mut saw_any = false;

    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if !saw_any {
                return Ok(BoundedLine::Eof);
            }
            if exceeded {
                return Ok(BoundedLine::TooLong);
            }
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            let text = String::from_utf8(buf)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            return Ok(BoundedLine::Line(text));
        }
        saw_any = true;

        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            let chunk = &available[..nl_pos];
            if !exceeded && buf.len().saturating_add(chunk.len()) <= max_bytes {
                buf.extend_from_slice(chunk);
            } else {
                exceeded = true;
                buf.clear();
            }
            reader.consume(nl_pos + 1);
            if exceeded {
                return Ok(BoundedLine::TooLong);
            }
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            let text = String::from_utf8(buf)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            return Ok(BoundedLine::Line(text));
        }

        let avail_len = available.len();
        if !exceeded && buf.len().saturating_add(avail_len) <= max_bytes {
            buf.extend_from_slice(available);
        } else {
            exceeded = true;
            buf.clear();
        }
        reader.consume(avail_len);
    }
}

/// Formats a bounded JSON-RPC 2.0 line-too-long error for `stdout`.
pub fn json_rpc_line_too_long_error(max_bytes: usize) -> String {
    json_rpc_error(
        Value::Null,
        -32000,
        &format!("MCP request line exceeded maximum byte limit ({max_bytes} bytes)"),
    )
}

pub(crate) fn json_rpc_error(id: Value, code: i32, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
    .to_string()
}

pub(crate) fn format_rpc_reply(req_id: Value, result: Result<Value, (i32, String)>) -> String {
    let redactor = Redactor::new();
    match result {
        Ok(mut val) => {
            redact_mcp_response_strings(&redactor, &mut val);
            let serialized = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": val
            })
            .to_string();
            if serialized.len() > MAX_RESPONSE_BYTES {
                json_rpc_error(req_id, -32000, "MCP response exceeded bounded byte limit")
            } else {
                serialized
            }
        }
        Err((code, msg)) => {
            let (safe_msg, _) = redactor.redact_text(&msg);
            json_rpc_error(req_id, code, &safe_msg)
        }
    }
}

pub(crate) fn redact_mcp_response_strings(redactor: &Redactor, val: &mut Value) {
    match val {
        Value::String(s) => {
            let (clean, _) = redactor.redact_text(s);
            *s = clean;
        }
        Value::Array(arr) => {
            for item in arr {
                redact_mcp_response_strings(redactor, item);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                redact_mcp_response_strings(redactor, v);
            }
        }
        _ => {}
    }
}

pub(crate) fn map_app_err_to_rpc(err: ApplicationError) -> (i32, String) {
    let code = match &err {
        ApplicationError::NotFound { .. } | ApplicationError::PageNotFound { .. } => -32004,
        ApplicationError::EditGateConflict { .. } | ApplicationError::Conflict { .. } => -32009,
        ApplicationError::ApprovalRejected { .. } | ApplicationError::ValidationBlocked { .. } => {
            -32003
        }
        ApplicationError::InvalidInput { .. } => -32602,
        ApplicationError::Port(pe) => match pe.category {
            p2a_ports::PortErrorCategory::NotFound => -32004,
            p2a_ports::PortErrorCategory::Conflict => -32009,
            p2a_ports::PortErrorCategory::PolicyDenied => -32003,
            p2a_ports::PortErrorCategory::NotSupported
            | p2a_ports::PortErrorCategory::NotConfigured
            | p2a_ports::PortErrorCategory::InvalidInput => -32602,
            _ => -32000,
        },
        _ => -32000,
    };
    (code, err.to_string())
}

pub(crate) fn parse_args<T: serde::de::DeserializeOwned>(val: Value) -> Result<T, (i32, String)> {
    serde_json::from_value(val).map_err(|e| (-32602, format!("invalid tool arguments: {e}")))
}

pub(crate) fn generate_random_nonce() -> Result<String, (i32, String)> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| {
        (
            -32000,
            format!("OS CSPRNG failed while generating approval nonce: {err}"),
        )
    })?;
    Ok(hex::encode(bytes))
}

pub(crate) fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn make_hash(prefix: &str, parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"|");
    }
    let digest = hex::encode(h.finalize());
    let short: String = digest.chars().take(16).collect();
    format!("{prefix}_{short}")
}
