//! Shared HTTP wire helpers for the loopback-confined MiniStack sandbox adapter.

pub(crate) struct SignedCall<'a> {
    pub(crate) service: &'a str,
    pub(crate) method: &'a str,
    pub(crate) path_and_query: &'a str,
    pub(crate) content_type: Option<&'a str>,
    pub(crate) extra_headers: Vec<(String, String)>,
    pub(crate) body: &'a [u8],
}

pub(crate) fn ok_2xx(status: u16) -> bool {
    (200..300).contains(&status)
}

pub(crate) fn is_idempotent_conflict(status: u16, body: &str) -> bool {
    status == 409
        || body.contains("BucketAlreadyOwnedByYou")
        || body.contains("BucketAlreadyExists")
        || body.contains("ResourceInUseException")
        || body.contains("ResourceConflictException")
        || body.contains("QueueAlreadyExists")
        || body.contains("QueueNameExists")
        || body.contains("EntityAlreadyExists")
        || body.contains("ResourceExistsException")
        || body.contains("ResourceAlreadyExistsException")
}

pub(crate) fn truncate_body(body: &str, max: usize) -> String {
    let trimmed = body.trim();
    if trimmed.chars().count() <= max {
        trimmed.to_string()
    } else {
        format!("{}...", trimmed.chars().take(max).collect::<String>())
    }
}

pub(crate) fn extract_xml_tag(body: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = body.find(&open)? + open.len();
    let rest = &body[start..];
    let end = rest.find(&close)?;
    Some(rest[..end].trim().to_string())
}

pub(crate) fn form_encode(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (idx, (k, v)) in pairs.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        push_url_encoded(&mut out, k);
        out.push('=');
        push_url_encoded(&mut out, v);
    }
    out
}

fn push_url_encoded(out: &mut String, s: &str) {
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Builds a deterministic minimal uncompressed ZIP archive containing `index.py` for Lambda `CreateFunction`.
pub(crate) fn build_minimal_lambda_zip_b64() -> String {
    let name = b"index.py";
    let content =
        b"def handler(event, context):\n    return {\"statusCode\": 200, \"body\": \"ok\"}\n";
    let crc = crc32(content);
    let size = content.len() as u32;
    let mut zip = Vec::with_capacity(64 + content.len());

    zip.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0x0021u16.to_le_bytes());
    zip.extend_from_slice(&crc.to_le_bytes());
    zip.extend_from_slice(&size.to_le_bytes());
    zip.extend_from_slice(&size.to_le_bytes());
    zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(name);
    zip.extend_from_slice(content);

    let cd_offset = zip.len() as u32;
    zip.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0x0021u16.to_le_bytes());
    zip.extend_from_slice(&crc.to_le_bytes());
    zip.extend_from_slice(&size.to_le_bytes());
    zip.extend_from_slice(&size.to_le_bytes());
    zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(name);
    let cd_size = (zip.len() as u32).saturating_sub(cd_offset);

    zip.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&1u16.to_le_bytes());
    zip.extend_from_slice(&1u16.to_le_bytes());
    zip.extend_from_slice(&cd_size.to_le_bytes());
    zip.extend_from_slice(&cd_offset.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());

    base64_encode(&zip)
}

pub(crate) fn parse_s3_keys(body: &str) -> Vec<serde_json::Value> {
    let mut items = Vec::new();
    let mut cursor = body;
    while let Some(pos) = cursor.find("<Contents>") {
        let after = &cursor[pos + "<Contents>".len()..];
        let Some(end) = after.find("</Contents>") else {
            break;
        };
        let block = &after[..end];
        let key = extract_xml_tag(block, "Key").unwrap_or_default();
        let size = extract_xml_tag(block, "Size").unwrap_or_else(|| "0".to_string());
        items.push(serde_json::json!({
            "key": key,
            "size": size.parse::<u64>().unwrap_or(0),
        }));
        cursor = &after[end + "</Contents>".len()..];
    }
    items
}

pub(crate) fn parse_xml_messages(body: &str) -> Vec<serde_json::Value> {
    let mut items = Vec::new();
    let mut cursor = body;
    while let Some(pos) = cursor.find("<Message>") {
        let after = &cursor[pos + "<Message>".len()..];
        let Some(end) = after.find("</Message>") else {
            break;
        };
        let block = &after[..end];
        items.push(serde_json::json!({
            "messageId": extract_xml_tag(block, "MessageId").unwrap_or_default(),
            "receiptHandle": extract_xml_tag(block, "ReceiptHandle").unwrap_or_default(),
            "body": extract_xml_tag(block, "Body").unwrap_or_default(),
        }));
        cursor = &after[end + "</Message>".len()..];
    }
    items
}

pub(crate) fn normalize_ddb_item(item: &serde_json::Value) -> serde_json::Value {
    let Some(obj) = item.as_object() else {
        return item.clone();
    };
    let mut out = serde_json::Map::new();
    for (k, v) in obj {
        if v.is_object()
            && v.as_object().is_some_and(|m| {
                m.contains_key("S") || m.contains_key("N") || m.contains_key("BOOL")
            })
        {
            out.insert(k.clone(), v.clone());
        } else if let Some(s) = v.as_str() {
            out.insert(k.clone(), serde_json::json!({ "S": s }));
        } else if let Some(n) = v.as_i64() {
            out.insert(k.clone(), serde_json::json!({ "N": n.to_string() }));
        } else if let Some(b) = v.as_bool() {
            out.insert(k.clone(), serde_json::json!({ "BOOL": b }));
        } else {
            out.insert(k.clone(), serde_json::json!({ "S": v.to_string() }));
        }
    }
    serde_json::Value::Object(out)
}
