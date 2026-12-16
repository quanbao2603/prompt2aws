//! Characterization tests for `p2a_adapters::ai::bedrock` (`EXT-B` split invariant).
#![cfg(feature = "bedrock")]

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_adapters::ai::bedrock::{
    build_bedrock_converse_request_body, parse_bedrock_converse_response_body,
    validate_bedrock_model_id, BEDROCK_INVALID_MODEL_ERROR_CODE, DEFAULT_BEDROCK_MODEL,
};
use p2a_adapters::{AiHttpConfig, BedrockAdapter};
use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiExecutionHooks, AiImageAttachment, AiProviderPort,
    NeverCancelled, PortErrorCategory, SecretKey, SecretReader, SecretString, SecretWriter,
};
use p2a_security::{hmac_sha256, InMemorySecretStore, OutboundNetPolicy};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const DUMMY_AK: &str = "AKIAIOSFODNN7EXAMPLE";
const DUMMY_SK: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
const DUMMY_ST: &str = "FwoGZXIvYXdzEBYaDExampleSessionToken";

fn base_req() -> AiCompletionRequest {
    AiCompletionRequest {
        request_id: "req-bedrock-char".to_string(),
        model: None,
        system_prompt: "Return JSON".to_string(),
        user_prompt: "Design serverless API".to_string(),
        max_output_tokens: 512,
        temperature_tenths: 2,
        expect_json: true,
        image_attachments: Vec::new(),
        reasoning_effort: None,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

async fn read_http_request(
    sock: &mut tokio::net::TcpStream,
) -> (String, BTreeMap<String, String>, Vec<u8>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_len: usize = 0;

    loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if header_end.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos);
                let hdr_str = String::from_utf8_lossy(&buf[..pos]);
                content_len = hdr_str
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
            }
        }
        if let Some(pos) = header_end {
            if buf.len() >= pos + 4 + content_len {
                break;
            }
        }
    }

    let hdr_end = header_end.unwrap_or(buf.len());
    let hdr_str = String::from_utf8_lossy(&buf[..hdr_end]);
    let mut lines = hdr_str.lines();
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let body = if buf.len() > hdr_end + 4 {
        buf[hdr_end + 4..].to_vec()
    } else {
        Vec::new()
    };
    (request_line, headers, body)
}

#[test]
fn bedrock_reexports_model_validation_and_payload_builders_characterization() {
    assert_eq!(
        DEFAULT_BEDROCK_MODEL,
        "anthropic.claude-3-7-sonnet-20250219-v1:0"
    );
    assert!(validate_bedrock_model_id(DEFAULT_BEDROCK_MODEL).is_ok());
    assert!(validate_bedrock_model_id("us.amazon.nova-pro-v1:0").is_ok());

    for bad in ["", ".", "..", "a..b", "a/b", "a\\b", "a?b", "a#b", "a b"] {
        let err = validate_bedrock_model_id(bad)
            .err()
            .unwrap_or_else(|| unreachable!("expected invalid model error for '{bad}'"));
        assert_eq!(err.code, BEDROCK_INVALID_MODEL_ERROR_CODE);
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);
    }

    // Blank system prompt omitted; max_output_tokens = 0 clamps to 1
    let mut req = base_req();
    req.system_prompt = "   ".to_string();
    req.max_output_tokens = 0;
    req.temperature_tenths = 5;
    req.image_attachments.push(AiImageAttachment {
        mime_type: "image/webp".to_string(),
        base64_data: "UklGRg==".to_string(),
    });
    let body = build_bedrock_converse_request_body(&req)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(body.get("system").is_none());
    assert_eq!(body["inferenceConfig"]["maxTokens"], 1);
    assert_eq!(body["inferenceConfig"]["temperature"], 0.5);
    assert_eq!(body["messages"][0]["content"][0]["image"]["format"], "webp");
    assert_eq!(
        body["messages"][0]["content"][1]["text"],
        "Design serverless API"
    );

    // Unsupported image mime rejected
    let mut bad_img_req = base_req();
    bad_img_req.image_attachments.push(AiImageAttachment {
        mime_type: "image/gif".to_string(),
        base64_data: "R0lGODlh".to_string(),
    });
    assert_eq!(
        build_bedrock_converse_request_body(&bad_img_req)
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::InvalidInput)
    );

    // Response parser: multi-text concatenation and inferred totalTokens
    let parsed = parse_bedrock_converse_response_body(
        r#"{"output":{"message":{"content":[{"text":"{\"a\":"},{"text":"1}"}]}},"usage":{"inputTokens":12,"outputTokens":8}}"#,
        "req-1",
        DEFAULT_BEDROCK_MODEL,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(parsed.provider_id, "bedrock");
    assert_eq!(parsed.content, "{\"a\":1}");
    assert_eq!(parsed.usage.input_tokens, Some(12));
    assert_eq!(parsed.usage.output_tokens, Some(8));
    assert_eq!(parsed.usage.total_tokens, Some(20));

    // Malformed / missing text blocks
    for bad_json in ["not-json", "{}", r#"{"output":{"message":{"content":[]}}}"#] {
        let err = parse_bedrock_converse_response_body(bad_json, "req-2", DEFAULT_BEDROCK_MODEL)
            .err()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err.code, port_error_codes::INVALID_RESPONSE);
        assert_eq!(err.category, PortErrorCategory::InvalidResponse);
    }
}

#[tokio::test]
async fn bedrock_sigv4_canonical_headers_and_json_secret_store_wire_characterization() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());

    let captured = Arc::new(tokio::sync::Mutex::new(None));
    let cap_clone = Arc::clone(&captured);

    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let req = read_http_request(&mut sock).await;
            *cap_clone.lock().await = Some(req);
            let body = json!({
                "output": { "message": { "content": [{ "text": "{\"ok\":true}" }] } },
                "usage": { "inputTokens": 5, "outputTokens": 3, "totalTokens": 8 }
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let store = Arc::new(InMemorySecretStore::new());
    let _ = store.set_secret(
        &SecretKey::provider_api_key("bedrock"),
        &SecretString::new(
            json!({
                "accessKeyId": DUMMY_AK,
                "secretAccessKey": DUMMY_SK,
                "sessionToken": DUMMY_ST
            })
            .to_string(),
        ),
    );

    let adapter = BedrockAdapter::new(
        "us-west-2",
        None,
        Arc::clone(&store) as Arc<dyn SecretReader>,
    )
    .ok()
    .unwrap_or_else(|| unreachable!())
    .with_endpoint_override(format!("http://{addr}"))
    .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
    .with_http_config(AiHttpConfig {
        max_retries: 0,
        ..AiHttpConfig::default()
    });

    let resp = adapter
        .complete(base_req(), AiExecutionHooks::default(), &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.content, "{\"ok\":true}");

    let (req_line, headers, body) = captured
        .lock()
        .await
        .take()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        req_line,
        "POST /model/anthropic.claude-3-7-sonnet-20250219-v1:0/converse HTTP/1.1"
    );

    let amz_date = headers
        .get("x-amz-date")
        .cloned()
        .unwrap_or_else(|| unreachable!());
    let date_stamp = &amz_date[..8];
    let payload_hash = sha256_hex(&body);
    assert_eq!(
        headers.get("x-amz-content-sha256").map(String::as_str),
        Some(payload_hash.as_str())
    );
    assert_eq!(
        headers.get("x-amz-security-token").map(String::as_str),
        Some(DUMMY_ST)
    );

    let canonical_uri = "/model/anthropic.claude-3-7-sonnet-20250219-v1%3A0/converse";
    let host_header = format!("127.0.0.1:{}", addr.port());
    let canonical_headers = format!(
        "host:{host_header}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\nx-amz-security-token:{DUMMY_ST}\n"
    );
    let signed_headers = "host;x-amz-content-sha256;x-amz-date;x-amz-security-token";
    let canonical_request =
        format!("POST\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}");
    let scope = format!("{date_stamp}/us-west-2/bedrock/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let k_date = hmac_sha256(format!("AWS4{DUMMY_SK}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, b"us-west-2");
    let k_service = hmac_sha256(&k_region, b"bedrock");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let expected_sig = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    let expected_auth = format!(
        "AWS4-HMAC-SHA256 Credential={DUMMY_AK}/{scope}, SignedHeaders={signed_headers}, Signature={expected_sig}"
    );
    assert_eq!(
        headers.get("authorization").map(String::as_str),
        Some(expected_auth.as_str())
    );
}
