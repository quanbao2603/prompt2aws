use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::time::Duration;

use p2a_adapters::ai::ollama::{build_ollama_request_body, DEFAULT_OLLAMA_NUM_CTX};
use p2a_adapters::ai::{build_anthropic_request_body, parse_anthropic_response_body};
use p2a_adapters::{OllamaAdapter, SandboxedIacCliValidator};
use p2a_ports::{
    AiCompletionRequest, AiImageAttachment, AiProviderPort, IacCliValidationRequest,
    IacCliValidatorPort, NeverCancelled, PortErrorCategory, ReasoningEffort,
};

#[test]
fn ollama_request_builder_supports_images_think_false_and_num_ctx() {
    let mut req = AiCompletionRequest {
        request_id: "ol-1".to_string(),
        model: Some("qwen3:8b".to_string()),
        system_prompt: "Return JSON".to_string(),
        user_prompt: "Reconstruct".to_string(),
        max_output_tokens: 4096,
        temperature_tenths: 1,
        expect_json: true,
        image_attachments: vec![AiImageAttachment {
            mime_type: "image/png".to_string(),
            base64_data: "iVBORw0KGgo=".to_string(),
        }],
        reasoning_effort: None,
    };

    let body = build_ollama_request_body(&req, "llama3.1:8b");
    assert_eq!(body["think"], false);
    assert_eq!(body["options"]["num_ctx"], DEFAULT_OLLAMA_NUM_CTX);
    assert_eq!(body["messages"][1]["images"][0], "iVBORw0KGgo=");

    req.model = Some("llama3.1:8b".to_string());
    req.reasoning_effort = Some(ReasoningEffort::None);
    let body_off = build_ollama_request_body(&req, "llama3.1:8b");
    assert_eq!(body_off["think"], false);

    let adapter = OllamaAdapter::new(None, None, Default::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!adapter.capabilities().supports_vision);
    let vision_adapter = OllamaAdapter::new(
        None,
        Some("llama3.2-vision:11b".to_string()),
        Default::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(vision_adapter.capabilities().supports_vision);
}

#[test]
fn anthropic_builder_and_parser_emit_cache_control_thinking_and_stop_reason() {
    let long_system = "System rules. ".repeat(32);
    assert!(long_system.len() >= 256);
    let req = AiCompletionRequest {
        request_id: "ant-1".to_string(),
        model: Some("claude-3-7-sonnet-20250219".to_string()),
        system_prompt: long_system.clone(),
        user_prompt: "Add VPC".to_string(),
        max_output_tokens: 8192,
        temperature_tenths: 2,
        expect_json: true,
        image_attachments: Vec::new(),
        reasoning_effort: Some(ReasoningEffort::Medium),
    };

    let body = build_anthropic_request_body(&req, "claude-3-7-sonnet-20250219");
    assert_eq!(body["system"][0]["type"], "text");
    assert_eq!(body["system"][0]["text"], long_system);
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["thinking"]["type"], "enabled");
    assert_eq!(body["thinking"]["budget_tokens"], 4096);
    assert!(body.get("temperature").is_none());

    let refusal = parse_anthropic_response_body(
        r#"{"stop_reason":"refusal","content":[]}"#,
        "ant-refusal",
        "claude-3-7-sonnet-20250219",
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(refusal.category, PortErrorCategory::PolicyDenied);

    let max_tok = parse_anthropic_response_body(
        r#"{"stop_reason":"max_tokens","content":[{"type":"thinking","thinking":"..."}]}"#,
        "ant-max",
        "claude-3-7-sonnet-20250219",
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert!(max_tok.message.contains("stop_reason=max_tokens"));
}

#[cfg(feature = "bedrock")]
#[test]
fn bedrock_converse_builder_maps_reasoning_effort() -> Result<(), Box<dyn Error>> {
    use p2a_adapters::ai::bedrock::build_bedrock_converse_request_body;

    let claude_req = AiCompletionRequest {
        request_id: "b-1".to_string(),
        model: Some("anthropic.claude-3-7-sonnet-20250219-v1:0".to_string()),
        system_prompt: "Sys".to_string(),
        user_prompt: "User".to_string(),
        max_output_tokens: 8192,
        temperature_tenths: 1,
        expect_json: true,
        image_attachments: Vec::new(),
        reasoning_effort: Some(ReasoningEffort::Low),
    };
    let claude_body = build_bedrock_converse_request_body(&claude_req)?;
    assert_eq!(
        claude_body["additionalModelRequestFields"]["thinking"]["type"],
        "enabled"
    );
    assert_eq!(
        claude_body["additionalModelRequestFields"]["thinking"]["budget_tokens"],
        2048
    );

    let generic_req = AiCompletionRequest {
        model: Some("us.deepseek.r1-v1:0".to_string()),
        reasoning_effort: Some(ReasoningEffort::High),
        ..claude_req
    };
    let generic_body = build_bedrock_converse_request_body(&generic_req)?;
    assert_eq!(
        generic_body["additionalModelRequestFields"]["reasoning_effort"],
        "high"
    );
    Ok(())
}

#[test]
fn iac_sandbox_rejects_invalid_plugin_dir_and_allows_valid_directory() -> Result<(), Box<dyn Error>>
{
    let fake_tf = std::env::temp_dir()
        .join("p2a_nonexistent_iac_cli_bin_dir")
        .join("terraform");
    let validator = SandboxedIacCliValidator::new(&fake_tf)?;

    let mut clean = BTreeMap::new();
    clean.insert(
        "main.tf".to_string(),
        r#"resource "aws_s3_bucket" "ok" { bucket = "safe-bucket" }"#.to_string(),
    );

    let traversal = validator
        .validate_hcl(
            &IacCliValidationRequest {
                files: clean.clone(),
                plugin_dir: Some("../escape_mirror".to_string()),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .err()
        .ok_or("expected traversal rejection")?;
    assert_eq!(traversal.category, PortErrorCategory::PolicyDenied);

    let missing_dir = validator
        .validate_hcl(
            &IacCliValidationRequest {
                files: clean.clone(),
                plugin_dir: Some(
                    std::env::temp_dir()
                        .join("p2a_missing_plugin_mirror_dir_xyz")
                        .to_string_lossy()
                        .to_string(),
                ),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .err()
        .ok_or("expected missing plugin_dir rejection")?;
    assert_eq!(missing_dir.category, PortErrorCategory::NotFound);

    let valid_mirror =
        std::env::temp_dir().join(format!("p2a_plugin_mirror_{}", std::process::id()));
    fs::create_dir_all(&valid_mirror)?;
    let reach_bin = validator
        .validate_hcl(
            &IacCliValidationRequest {
                files: clean,
                plugin_dir: Some(valid_mirror.to_string_lossy().to_string()),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .err()
        .ok_or("expected NotFound for missing terraform binary after valid plugin_dir")?;
    let _ = fs::remove_dir_all(&valid_mirror);
    assert_eq!(reach_bin.category, PortErrorCategory::NotFound);
    Ok(())
}

#[cfg(feature = "aws-live")]
#[tokio::test]
async fn aws_live_bounded_parallel_discovery_speedup_and_extended_services(
) -> Result<(), Box<dyn Error>> {
    use p2a_adapters::{AwsCredentials, AwsLiveConfig, AwsLiveDiscoveryAdapter};
    use p2a_ports::{CloudDiscoveryPort, DiscoveryRequest, SecretString};
    use p2a_security::OutboundNetPolicy;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let in_flight_srv = Arc::clone(&in_flight);
    let max_in_flight_srv = Arc::clone(&max_in_flight);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let in_flight = Arc::clone(&in_flight_srv);
            let max_in_flight = Arc::clone(&max_in_flight_srv);
            tokio::spawn(async move {
                let mut raw = vec![0u8; 4096];
                let n = sock.read(&mut raw).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&raw[..n]);
                let first = req_str.lines().next().unwrap_or_default().to_string();
                let target = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                let amz_target = req_str
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("x-amz-target")
                            .then(|| v.trim().to_string())
                    })
                    .unwrap_or_default();

                let cur = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                max_in_flight.fetch_max(cur, Ordering::SeqCst);
                if cur < 5 {
                    let _ = tokio::time::timeout(Duration::from_millis(150), async {
                        while in_flight.load(Ordering::SeqCst) < 5 {
                            tokio::task::yield_now().await;
                        }
                    })
                    .await;
                }

                let (status, ctype, body) = if target.starts_with("/aws/eks/clusters") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "clusters": ["prod-eks"] }).to_string(),
                    )
                } else if target.starts_with("/aws/elasticache") {
                    ("200 OK", "text/xml", "<DescribeCacheClustersResponse><DescribeCacheClustersResult><CacheClusters><CacheCluster><CacheClusterId>redis-prod</CacheClusterId><ARN>arn:aws:elasticache:us-east-1:123:cluster:redis-prod</ARN></CacheCluster></CacheClusters></DescribeCacheClustersResult></DescribeCacheClustersResponse>".to_string())
                } else if target.starts_with("/aws/route53/2013-04-01/hostedzone") {
                    ("200 OK", "text/xml", "<ListHostedZonesResponse><HostedZones><HostedZone><Id>/hostedzone/Z123</Id><Name>example.com.</Name></HostedZone></HostedZones><IsTruncated>false</IsTruncated></ListHostedZonesResponse>".to_string())
                } else if target.starts_with("/aws/wafv2") {
                    assert_eq!(amz_target, "AWSWAF_20190729.ListWebACLs");
                    ("200 OK", "application/json", json!({ "WebACLs": [{ "Id": "acl-1", "Name": "edge-waf", "ARN": "arn:aws:wafv2:us-east-1:123:regional/webacl/edge-waf/acl-1" }] }).to_string())
                } else if target.starts_with("/aws/kms") {
                    (
                        "403 Forbidden",
                        "application/json",
                        json!({ "__type": "AccessDeniedException", "message": "AccessDenied" })
                            .to_string(),
                    )
                } else if target.starts_with("/aws/secretsmanager") {
                    ("200 OK", "application/json", json!({ "SecretList": [{ "ARN": "arn:aws:secretsmanager:us-east-1:123:secret:db-pass", "Name": "db-pass" }] }).to_string())
                } else if target.starts_with("/aws/efs/2015-02-01/file-systems") {
                    ("200 OK", "application/json", json!({ "FileSystems": [{ "FileSystemId": "fs-123", "FileSystemArn": "arn:aws:elasticfilesystem:us-east-1:123:file-system/fs-123", "Name": "shared-efs" }] }).to_string())
                } else if target.starts_with("/aws/ecr") {
                    ("200 OK", "application/json", json!({ "repositories": [{ "repositoryName": "web-api", "repositoryArn": "arn:aws:ecr:us-east-1:123:repository/web-api" }] }).to_string())
                } else if target.starts_with("/aws/opensearch/2021-01-01/domain") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "DomainNames": [{ "DomainName": "logs-search" }] }).to_string(),
                    )
                } else if target.starts_with("/aws/apigateway/restapis") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "item": [{ "id": "rest-1", "name": "legacy-rest-api" }] })
                            .to_string(),
                    )
                } else if target.starts_with("/aws/apigateway/v2/apis") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "items": [] }).to_string(),
                    )
                } else {
                    ("200 OK", "application/json", "{}".to_string())
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                in_flight.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });

    let cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_test_credentials(AwsCredentials {
            access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
            secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
            session_token: None,
        });

    let graph = tokio::time::timeout(
        Duration::from_secs(5),
        AwsLiveDiscoveryAdapter::new(cfg).discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec![
                    "eks".to_string(),
                    "elasticache".to_string(),
                    "route53".to_string(),
                    "wafv2".to_string(),
                    "kms".to_string(),
                    "secretsmanager".to_string(),
                    "efs".to_string(),
                    "ecr".to_string(),
                    "opensearch".to_string(),
                    "apigateway".to_string(),
                ],
                ..Default::default()
            },
            &NeverCancelled,
        ),
    )
    .await??;

    let observed_max = max_in_flight.load(Ordering::SeqCst);
    assert_eq!(
        observed_max, 5,
        "expected bounded parallelism cap of 5 concurrent AWS actions, observed {observed_max}"
    );
    assert!(graph
        .partial_failures
        .iter()
        .any(|f| f.contains("AccessDenied")));
    for expected_kind in [
        "eks",
        "elasticache",
        "route53",
        "waf",
        "secretsmanager",
        "efs",
        "ecr",
        "opensearch",
        "apigateway",
    ] {
        assert!(
            graph
                .resources
                .iter()
                .any(|r| r.resource_kind == expected_kind),
            "missing resource_kind '{expected_kind}' in {:?}",
            graph
                .resources
                .iter()
                .map(|r| &r.resource_kind)
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}
