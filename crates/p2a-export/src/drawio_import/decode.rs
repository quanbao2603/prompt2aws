//! Bounded payload decoding, XXE DOCTYPE rejection, and deflate/URL inflation.

use std::io::Read;

use base64::Engine as _;
use p2a_schema::projection::DrawioCompression;

use crate::error::ExportError;

use super::MAX_DRAWIO_INFLATED_BYTES;

/// Detects the `<mxfile>` payload encoding and returns the inner `mxGraphModel` XML.
pub(super) fn extract_graph_model(raw: &str) -> Result<(String, DrawioCompression), ExportError> {
    reject_doctype(raw)?;

    let diagram_open = raw
        .find("<diagram")
        .ok_or_else(|| ExportError::XmlMalformed {
            reason: "missing <diagram> element".to_string(),
        })?;
    let open_end = raw[diagram_open..]
        .find('>')
        .map(|i| i + diagram_open + 1)
        .ok_or_else(|| ExportError::XmlMalformed {
            reason: "unterminated <diagram> tag".to_string(),
        })?;
    let diagram_close = raw
        .rfind("</diagram>")
        .ok_or_else(|| ExportError::XmlMalformed {
            reason: "missing </diagram>".to_string(),
        })?;
    if diagram_close < open_end {
        return Err(ExportError::XmlMalformed {
            reason: "</diagram> appears before <diagram>".to_string(),
        });
    }

    let inner = raw[open_end..diagram_close].trim();

    if inner.starts_with("<mxGraphModel") {
        reject_doctype(inner)?;
        return Ok((inner.to_string(), DrawioCompression::PlainXml));
    }

    if inner.is_empty() {
        return Err(ExportError::XmlMalformed {
            reason: "<diagram> has no payload".to_string(),
        });
    }

    // Otherwise treat the body as a deflate+base64 compressed graph model.
    let inflated = inflate_bounded(inner)?;
    reject_doctype(&inflated)?;
    Ok((inflated, DrawioCompression::DeflateBase64))
}

/// Rejects DOCTYPE/ENTITY declarations before any parsing (XXE defense).
fn reject_doctype(xml: &str) -> Result<(), ExportError> {
    let lower = xml.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err(ExportError::XmlDoctypeForbidden);
    }
    Ok(())
}

/// Inflates a `deflate_base64` payload with a hard output ceiling.
fn inflate_bounded(encoded: &str) -> Result<String, ExportError> {
    let cleaned: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .map_err(|err| ExportError::DecodeFailed {
            reason: format!("invalid base64 payload: {err}"),
        })?;

    let mut decoder = flate2::read::DeflateDecoder::new(compressed.as_slice());
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = decoder
            .read(&mut chunk)
            .map_err(|err| ExportError::DecodeFailed {
                reason: format!("deflate decode failed: {err}"),
            })?;
        if read == 0 {
            break;
        }
        if out.len() + read > MAX_DRAWIO_INFLATED_BYTES {
            return Err(ExportError::DeflateBomb {
                max_bytes: MAX_DRAWIO_INFLATED_BYTES,
            });
        }
        out.extend_from_slice(&chunk[..read]);
    }

    let decoded_str = String::from_utf8(out).map_err(|_| ExportError::DecodeFailed {
        reason: "inflated payload is not valid UTF-8".to_string(),
    })?;
    // Real app.diagrams.net compressed payloads are raw-deflated URI-encoded XML (`%3CmxGraphModel...`).
    if decoded_str.trim_start().starts_with("%3C") || decoded_str.trim_start().starts_with("%3c") {
        percent_decode_bounded(&decoded_str, MAX_DRAWIO_INFLATED_BYTES)
    } else {
        Ok(decoded_str)
    }
}

fn percent_decode_bounded(input: &str, max_bytes: usize) -> Result<String, ExportError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_nibble(bytes[i + 1]);
            let lo = hex_nibble(bytes[i + 2]);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h << 4) | l);
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
        if out.len() > max_bytes {
            return Err(ExportError::DeflateBomb { max_bytes });
        }
    }
    String::from_utf8(out).map_err(|_| ExportError::DecodeFailed {
        reason: "URL-decoded Draw.io payload is not valid UTF-8".to_string(),
    })
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
