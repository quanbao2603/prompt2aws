//! Contract tests for `CORE-P2-1`: SSE/NDJSON/EventStream token streaming across AI adapters.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::{Arc, Mutex};

use p2a_adapters::ai::{
    AnthropicCompatibleAdapter, GeminiAdapter, OllamaAdapter, OpenAiAdapter,
    OpenAiCompatibleAdapter,
};
use p2a_adapters::shared::http_transport::AiHttpConfig;
use p2a_ports::{
    AiCompletionRequest, AiDeltaSink, AiExecutionHooks, AiProviderPort, AtomicCancelFlag,
    NeverCancelled, PortError, PortErrorCategory, SecretKey, SecretReader, SecretString,
};
use p2a_security::OutboundNetPolicy;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type TestResult = Result<(), Box<dyn Error>>;

struct MapSecretStore(BTreeMap<String, String>);

impl SecretReader for MapSecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        Ok(self.0.get(&key.account).cloned().map(SecretString::new))
    }
}

struct CollectingDeltaSink(Mutex<Vec<String>>);

impl CollectingDeltaSink {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Vec::new())))
    }

    fn chunks(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl AiDeltaSink for CollectingDeltaSink {
    fn on_delta(&self, delta: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(delta.to_string());
    }
}

fn sample_req() -> AiCompletionRequest {
    AiCompletionRequest {
        request_id: "req-stream-1".to_string(),
        model: None,
        system_prompt: "You are an AWS architect.".to_string(),
        user_prompt: "Design a bucket".to_string(),
        max_output_tokens: 256,
        temperature_tenths: 2,
        expect_json: true,
        image_attachments: Vec::new(),
        reasoning_effort: None,
    }
}

fn test_http_cfg() -> AiHttpConfig {
    AiHttpConfig {
        max_retries: 0,
        ..AiHttpConfig::default()
    }
}

async fn spawn_single_response_server(
    status_line: &str,
    content_type: &str,
    body: Vec<u8>,
) -> Result<(u16, Arc<Mutex<String>>), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let captured = Arc::new(Mutex::new(String::new()));
    let captured_srv = Arc::clone(&captured);
    let status_owned = status_line.to_string();
    let ct_owned = content_type.to_string();

    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 8192];
            if let Ok(n) = sock.read(&mut buf).await {
                if let Ok(req_txt) = std::str::from_utf8(&buf[..n]) {
                    *captured_srv.lock().unwrap_or_else(|e| e.into_inner()) = req_txt.to_string();
                }
            }
            let hdr = format!(
                "HTTP/1.1 {status_owned}\r\nContent-Type: {ct_owned}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = sock.write_all(hdr.as_bytes()).await;
            let _ = sock.write_all(&body).await;
            let _ = sock.shutdown().await;
        }
    });
    Ok((port, captured))
}

#[tokio::test]
async fn openai_and_compatible_stream_sse_deltas() -> TestResult {
    let sse_body = concat!(
        "data: {\"model\":\"gpt-4.1-mini\",\"choices\":[{\"delta\":{\"content\":\"{\\\"ok\\\":\"},\"finish_reason\":null}]}\n\n",
        "data: {\"model\":\"gpt-4.1-mini\",\"choices\":[{\"delta\":{\"content\":\"true}\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4,\"total_tokens\":14}}\n\n",
        "data: [DONE]\n\n"
    )
    .as_bytes()
    .to_vec();

    let mut secrets = BTreeMap::new();
    secrets.insert("openai_api_key".to_string(), "sk-test-123".to_string());
    secrets.insert(
        "openai_compatible_api_key".to_string(),
        "sk-compat-123".to_string(),
    );
    let store: Arc<dyn SecretReader> = Arc::new(MapSecretStore(secrets));

    let (port1, req_txt1) =
        spawn_single_response_server("200 OK", "text/event-stream", sse_body.clone()).await?;
    let openai = OpenAiAdapter::new(Arc::clone(&store), None, test_http_cfg())?
        .with_endpoint_and_policy(
            format!("http://127.0.0.1:{port1}/v1/chat/completions"),
            OutboundNetPolicy::for_loopback_test(port1),
        );
    let sink1 = CollectingDeltaSink::new();
    let resp1 = openai
        .complete(
            sample_req(),
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(Arc::clone(&sink1) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(resp1.content, "{\"ok\":true}");
    assert_eq!(sink1.chunks(), vec!["{\"ok\":", "true}"]);
    assert_eq!(resp1.usage.total_tokens, Some(14));
    assert!(req_txt1
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains("\"stream\":true"));

    let (port2, _) = spawn_single_response_server("200 OK", "text/event-stream", sse_body).await?;
    let compat = OpenAiCompatibleAdapter::new_with_policy(
        store,
        Some(format!("http://127.0.0.1:{port2}/v1/chat/completions")),
        None,
        test_http_cfg(),
        OutboundNetPolicy::for_loopback_test(port2),
    )?;
    let sink2 = CollectingDeltaSink::new();
    let resp2 = compat
        .complete(
            sample_req(),
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(Arc::clone(&sink2) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(resp2.content, "{\"ok\":true}");
    assert_eq!(sink2.chunks(), vec!["{\"ok\":", "true}"]);
    Ok(())
}

#[tokio::test]
async fn anthropic_gemini_and_ollama_stream_deltas_cleanly() -> TestResult {
    let mut secrets = BTreeMap::new();
    secrets.insert(
        "anthropic_compatible_api_key".to_string(),
        "sk-ant-123".to_string(),
    );
    secrets.insert("gemini_api_key".to_string(), "gm-test-123".to_string());
    let store: Arc<dyn SecretReader> = Arc::new(MapSecretStore(secrets));

    let ant_sse = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-3-7-sonnet\",\"usage\":{\"input_tokens\":21}}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hello \"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"aws\"}}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":9}}\n\n"
    )
    .as_bytes()
    .to_vec();
    let (p_ant, _) = spawn_single_response_server("200 OK", "text/event-stream", ant_sse).await?;
    let ant = AnthropicCompatibleAdapter::new_with_policy(
        Arc::clone(&store),
        Some(format!("http://127.0.0.1:{p_ant}/v1/messages")),
        None,
        test_http_cfg(),
        OutboundNetPolicy::for_loopback_test(p_ant),
    )?;
    let ant_sink = CollectingDeltaSink::new();
    let ant_resp = ant
        .complete(
            sample_req(),
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(Arc::clone(&ant_sink) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(ant_resp.content, "hello aws");
    assert_eq!(ant_sink.chunks(), vec!["hello ", "aws"]);
    assert_eq!(ant_resp.usage.total_tokens, Some(30));

    let gem_sse = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"thinking...\"},{\"text\":\"part1 \"}]}}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"part2\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":12,\"candidatesTokenCount\":8,\"totalTokenCount\":20}}\n\n"
    )
    .as_bytes()
    .to_vec();
    let (p_gem, gem_req) =
        spawn_single_response_server("200 OK", "text/event-stream", gem_sse).await?;
    let gem = GeminiAdapter::new(Arc::clone(&store), None, test_http_cfg())?
        .with_base_url_and_policy(
            format!("http://127.0.0.1:{p_gem}/v1beta/models"),
            OutboundNetPolicy::for_loopback_test(p_gem),
        );
    let gem_sink = CollectingDeltaSink::new();
    let gem_resp = gem
        .complete(
            sample_req(),
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(Arc::clone(&gem_sink) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(gem_resp.content, "part1 part2");
    assert_eq!(gem_sink.chunks(), vec!["part1 ", "part2"]);
    assert!(gem_req
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(":streamGenerateContent?alt=sse"));

    let ollama_ndjson = concat!(
        "{\"model\":\"llama3.1:8b\",\"message\":{\"content\":\"a\"},\"done\":false}\n",
        "{\"model\":\"llama3.1:8b\",\"message\":{\"content\":\"b\"},\"done\":true,\"prompt_eval_count\":7,\"eval_count\":3}\n"
    )
    .as_bytes()
    .to_vec();
    let (p_ol, ol_req) =
        spawn_single_response_server("200 OK", "application/x-ndjson", ollama_ndjson).await?;
    let ollama = OllamaAdapter::new_with_policy(
        Some(format!("http://127.0.0.1:{p_ol}/api/chat")),
        None,
        test_http_cfg(),
        OutboundNetPolicy::for_loopback_test(p_ol),
    )?;
    let ol_sink = CollectingDeltaSink::new();
    let ol_resp = ollama
        .complete(
            sample_req(),
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(Arc::clone(&ol_sink) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(ol_resp.content, "ab");
    assert_eq!(ol_sink.chunks(), vec!["a", "b"]);
    assert_eq!(ol_resp.usage.total_tokens, Some(10));
    assert!(ol_req
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains("\"stream\":true"));
    Ok(())
}

#[cfg(feature = "bedrock")]
fn encode_eventstream_frame(event_type: &str, payload: &str) -> Vec<u8> {
    let mut headers = Vec::new();
    let name = b":event-type";
    headers.push(name.len() as u8);
    headers.extend_from_slice(name);
    headers.push(7u8); // string
    headers.extend_from_slice(&(event_type.len() as u16).to_be_bytes());
    headers.extend_from_slice(event_type.as_bytes());

    let payload_bytes = payload.as_bytes();
    let total_len = (12 + headers.len() + payload_bytes.len() + 4) as u32;
    let headers_len = headers.len() as u32;

    let mut frame = Vec::with_capacity(total_len as usize);
    frame.extend_from_slice(&total_len.to_be_bytes());
    frame.extend_from_slice(&headers_len.to_be_bytes());
    frame.extend_from_slice(&0u32.to_be_bytes()); // prelude crc placeholder
    frame.extend_from_slice(&headers);
    frame.extend_from_slice(payload_bytes);
    frame.extend_from_slice(&0u32.to_be_bytes()); // message crc placeholder
    frame
}

#[cfg(feature = "bedrock")]
#[tokio::test]
async fn bedrock_converse_stream_decodes_eventstream_and_falls_back_on_404() -> TestResult {
    use p2a_adapters::ai::BedrockAdapter;

    let mut secrets = BTreeMap::new();
    secrets.insert(
        "bedrock_api_key".to_string(),
        "AKIA123:SECRET123".to_string(),
    );
    let store: Arc<dyn SecretReader> = Arc::new(MapSecretStore(secrets));

    let mut frames = Vec::new();
    frames.extend_from_slice(&encode_eventstream_frame(
        "contentBlockDelta",
        r#"{"delta":{"text":"bedrock "}}"#,
    ));
    frames.extend_from_slice(&encode_eventstream_frame(
        "contentBlockDelta",
        r#"{"delta":{"text":"stream"}}"#,
    ));
    frames.extend_from_slice(&encode_eventstream_frame(
        "messageStop",
        r#"{"stopReason":"end_turn"}"#,
    ));
    frames.extend_from_slice(&encode_eventstream_frame(
        "metadata",
        r#"{"usage":{"inputTokens":11,"outputTokens":6,"totalTokens":17}}"#,
    ));

    let (p_stream, _) =
        spawn_single_response_server("200 OK", "application/vnd.amazon.eventstream", frames)
            .await?;
    let bedrock = BedrockAdapter::new("us-east-1", None, Arc::clone(&store))?
        .with_endpoint_override(format!("http://127.0.0.1:{p_stream}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(p_stream))
        .with_http_config(test_http_cfg());
    let sink = CollectingDeltaSink::new();
    let resp = bedrock
        .complete(
            sample_req(),
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(Arc::clone(&sink) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(resp.content, "bedrock stream");
    assert_eq!(sink.chunks(), vec!["bedrock ", "stream"]);
    assert_eq!(resp.usage.total_tokens, Some(17));

    // Also verify 404 on /converse-stream cleanly falls back to /converse.
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let p_fb = listener.local_addr()?.port();
    tokio::spawn(async move {
        for idx in 0..2 {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let (status, body) = if idx == 0 {
                    ("404 Not Found", r#"{"message":"not found"}"#.to_string())
                } else {
                    (
                        "200 OK",
                        r#"{"output":{"message":{"content":[{"text":"fallback-ok"}]}},"usage":{"inputTokens":3,"outputTokens":2,"totalTokens":5}}"#
                            .to_string(),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        }
    });
    let bedrock_fb = BedrockAdapter::new("us-east-1", None, store)?
        .with_endpoint_override(format!("http://127.0.0.1:{p_fb}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(p_fb))
        .with_http_config(test_http_cfg());
    let fb_sink = CollectingDeltaSink::new();
    let fb_resp = bedrock_fb
        .complete(
            sample_req(),
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(Arc::clone(&fb_sink) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(fb_resp.content, "fallback-ok");
    assert_eq!(fb_sink.chunks(), vec!["fallback-ok"]);
    Ok(())
}

#[tokio::test]
async fn streaming_honors_cancellation() -> TestResult {
    let mut secrets = BTreeMap::new();
    secrets.insert("openai_api_key".to_string(), "sk-test-123".to_string());
    let store: Arc<dyn SecretReader> = Arc::new(MapSecretStore(secrets));
    let openai = OpenAiAdapter::new(store, None, test_http_cfg())?;
    let cancel = AtomicCancelFlag::new();
    cancel.cancel();
    let sink = CollectingDeltaSink::new();
    let err = openai
        .complete(
            sample_req(),
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(sink as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &cancel,
        )
        .await
        .err()
        .ok_or("expected cancelled error")?;
    assert_eq!(err.category, PortErrorCategory::Cancelled);
    Ok(())
}
