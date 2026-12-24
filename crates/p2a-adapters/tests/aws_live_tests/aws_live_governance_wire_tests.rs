use p2a_adapters::cloud::aws_live::AwsLiveConfig;
use p2a_adapters::cloud::AwsLiveGovernanceAdapter;
use p2a_adapters::AwsCredentials;
use p2a_ports::{
    CloudGovernancePort, LiveGovernanceScanRequest, LiveGovernanceSource, NeverCancelled,
    SecretString,
};
use p2a_security::OutboundNetPolicy;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn credentials() -> AwsCredentials {
    AwsCredentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
        secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        session_token: None,
    }
}

async fn read_request(stream: &mut TcpStream) -> (String, String, String, String) {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    let header_end;
    loop {
        let count = stream.read(&mut buffer).await.unwrap_or(0);
        if count == 0 {
            header_end = bytes.len();
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            header_end = index + 4;
            break;
        }
    }
    let headers = String::from_utf8_lossy(&bytes[..header_end]).to_string();
    let content_len = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while bytes.len() < header_end + content_len {
        let count = stream.read(&mut buffer).await.unwrap_or(0);
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    let request_line = headers.lines().next().unwrap_or_default();
    let method = request_line
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string();
    let target = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_string();
    let body =
        String::from_utf8_lossy(&bytes[header_end..bytes.len().min(header_end + content_len)])
            .to_string();
    (method, target, headers, body)
}

async fn respond(stream: &mut TcpStream, body: &str, content_type: &str) {
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(), body
    );
    let _ = stream.write_all(response.as_bytes()).await;
}

fn adapter(port: u16) -> AwsLiveGovernanceAdapter {
    AwsLiveGovernanceAdapter::new(
        AwsLiveConfig::new("us-east-1", None)
            .with_endpoint_override(format!("http://127.0.0.1:{port}"))
            .with_net_policy(OutboundNetPolicy::for_loopback_test(port))
            .with_test_credentials(credentials()),
    )
}

#[tokio::test]
async fn well_architected_tool_uses_rest_json_contract_and_parses_review() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let workload_page = r#"{"WorkloadSummaries":[{"WorkloadId":"wl-1","WorkloadName":"production","Environment":"PRODUCTION","ReviewOwner":"team"}]}"#;
        let lens_page = r#"{"LensReviewSummaries":[{"LensAlias":"wellarchitected"}]}"#;
        let review = r#"{"LensReview":{"RiskCounts":{"HIGH":2,"MEDIUM":1,"NONE":3,"UNANSWERED":4},"PillarReviewSummaries":[{"RiskCounts":{"HIGH":9},"QuestionReviewSummaries":[{"Risk":"HIGH"},{"Risk":"UNANSWERED"}]}]}}"#;
        let improvements = r#"{"ImprovementSummaries":[{"QuestionId":"SEC-1","PillarId":"security","Risk":"HIGH","QuestionTitle":"Protect data at rest","ImprovementPlans":[{"ImprovementPlanUrl":"https://example.invalid/plan"}]}]}"#;
        let responses = [workload_page, lens_page, review, improvements];
        let mut observed = Vec::new();
        for response in responses {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (method, target, headers, body) = read_request(&mut stream).await;
            assert!(!headers.to_ascii_lowercase().contains("x-amz-target:"));
            observed.push((method, target, body));
            respond(&mut stream, response, "application/json").await;
        }
        observed
    });

    let adapter = adapter(port);
    let mut request = LiveGovernanceScanRequest::default();
    request.sources = vec![LiveGovernanceSource::WellArchitectedTool];
    request.wa_workload_id = Some("wl-1".to_string());
    request.wa_lens = Some("wellarchitected".to_string());
    let report = adapter.scan(request, &NeverCancelled).await.unwrap();
    let requests = server.await.unwrap();

    assert_eq!(requests[0].0, "POST");
    assert_eq!(requests[0].1, "/aws/wellarchitected/workloadsSummaries");
    assert!(requests[0].2.contains(r#""MaxResults":50"#));
    assert_eq!(requests[1].0, "GET");
    assert_eq!(
        requests[1].1,
        "/aws/wellarchitected/workloads/wl-1/lensReviews"
    );
    assert_eq!(
        requests[2].1,
        "/aws/wellarchitected/workloads/wl-1/lensReviews/wellarchitected"
    );
    assert!(requests[3].1.ends_with("/improvements"));
    let summary = report.wa_summary.as_ref().unwrap();
    assert_eq!(summary.high_risk_count, 2);
    assert_eq!(summary.medium_risk_count, 1);
    assert_eq!(summary.none_risk_count, 3);
    assert_eq!(summary.unanswered_count, 4);
    assert_eq!(summary.improvements[0].risk, "HIGH");
    assert_eq!(
        summary.improvements[0].question_title.as_deref(),
        Some("Protect data at rest")
    );
    assert_eq!(
        summary.improvements[0].improvement_plan_url.as_deref(),
        Some("https://example.invalid/plan")
    );
}

#[tokio::test]
async fn security_hub_keeps_next_token_at_top_level_and_normalizes_asff() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let standards = r#"{"StandardsSubscriptions":[]}"#;
        let first = r#"{"Findings":[{"Id":"finding-1","Title":"S3 control","Description":"bucket is public","Compliance":{"Status":"FAILED","SecurityControlId":"S3.8"},"Severity":{"Label":"HIGH"},"Workflow":{"Status":"NEW"},"Resources":[{"Id":"arn:aws:s3:::bucket","Type":"AwsS3Bucket"}]}],"NextToken":"page-2"}"#;
        let second = r#"{"Findings":[{"Id":"finding-2","Title":"Fallback control","Description":"fallback","Compliance":{},"ProductFields":{"ControlId":"S3.1"},"Severity":{"Label":"MEDIUM"},"Workflow":{"Status":"NEW"},"Resources":[{"Id":"arn:aws:s3:::bucket2","Type":"AwsS3Bucket"}]}]}"#;
        let mut observed = Vec::new();
        for response in [standards, first, second] {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (method, target, headers, body) = read_request(&mut stream).await;
            observed.push((method, target, headers, body));
            respond(&mut stream, response, "application/json").await;
        }
        observed
    });

    let adapter = adapter(port);
    let mut request = LiveGovernanceScanRequest::default();
    request.sources = vec![LiveGovernanceSource::SecurityHub];
    request.max_findings = 2;
    let report = adapter.scan(request, &NeverCancelled).await.unwrap();
    let requests = server.await.unwrap();

    assert_eq!(requests[0].0, "POST");
    assert_eq!(requests[0].1, "/aws/securityhub/standards/get");
    assert!(!requests[0].2.to_ascii_lowercase().contains("x-amz-target:"));
    assert_eq!(requests[1].0, "POST");
    assert_eq!(requests[1].1, "/aws/securityhub/findings");
    assert!(!requests[1].2.to_ascii_lowercase().contains("x-amz-target:"));
    assert!(!requests[1].3.contains("NextToken"));
    assert!(requests[2].3.contains(r#""NextToken":"page-2""#));
    assert_eq!(report.findings[0].control_id.as_deref(), Some("S3.8"));
    assert_eq!(report.findings[0].status, "FAILED");
    assert_eq!(report.findings[1].control_id.as_deref(), Some("S3.1"));
    assert_eq!(report.findings[1].status, "NEW");
    assert_eq!(
        report.findings[0].resource_id.as_deref(),
        Some("arn:aws:s3:::bucket")
    );
}

#[tokio::test]
async fn aws_config_reads_aggregate_and_resource_compliance() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let responses = [
            r#"{"ConfigRules":[{"ConfigRuleName":"custom-s3-check","Source":{"Owner":"AWS","SourceIdentifier":"S3_BUCKET_LEVEL_PUBLIC_ACCESS_PROHIBITED"}}]}"#,
            r#"{"ComplianceByConfigRules":[{"ConfigRuleName":"custom-s3-check","Compliance":{"ComplianceType":"NON_COMPLIANT"}}]}"#,
            r#"{"EvaluationResults":[{"EvaluationResultIdentifier":{"EvaluationResultQualifier":{"ConfigRuleName":"custom-s3-check","ResourceId":"bucket-1","ResourceType":"AWS::S3::Bucket"}},"ComplianceType":"NON_COMPLIANT"},{"EvaluationResultIdentifier":{"EvaluationResultQualifier":{"ConfigRuleName":"custom-s3-check","ResourceId":"bucket-2","ResourceType":"AWS::S3::Bucket"}},"ComplianceType":"COMPLIANT"}]}"#,
        ];
        let mut observed = Vec::new();
        for response in responses {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (method, target, headers, body) = read_request(&mut stream).await;
            observed.push((method, target, headers, body));
            respond(&mut stream, response, "application/x-amz-json-1.1").await;
        }
        observed
    });

    let adapter = adapter(port);
    let mut request = LiveGovernanceScanRequest::default();
    request.sources = vec![LiveGovernanceSource::AwsConfig];
    let report = adapter.scan(request, &NeverCancelled).await.unwrap();
    let requests = server.await.unwrap();

    assert_eq!(requests.len(), 3);
    assert!(requests[0]
        .2
        .to_ascii_lowercase()
        .contains("x-amz-target: starlingdoveservice.describeconfigrules"));
    assert!(requests[1]
        .2
        .to_ascii_lowercase()
        .contains("x-amz-target: starlingdoveservice.describecompliancebyconfigrule"));
    assert!(requests[2]
        .2
        .to_ascii_lowercase()
        .contains("x-amz-target: starlingdoveservice.getcompliancedetailsbyconfigrule"));
    assert!(requests[0]
        .2
        .to_ascii_lowercase()
        .contains("application/x-amz-json-1.1"));
    assert!(!requests[0].3.contains("MaxResults"));
    assert!(!requests[0].3.contains("Limit"));
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].resource_id.as_deref(), Some("bucket-1"));
    assert_eq!(
        report.findings[0].config_rule_id.as_deref(),
        Some("s3-bucket-level-public-access-prohibited")
    );
    assert_eq!(report.compliance_items.len(), 2);
    assert_eq!(
        report.compliance_items[0].config_rule_id,
        "s3-bucket-level-public-access-prohibited"
    );
    assert_eq!(
        report.compliance_items[0].resource_id.as_deref(),
        Some("bucket-1")
    );
    assert_eq!(report.compliance_items[1].compliance_type, "COMPLIANT");
}

#[test]
fn governance_source_wire_names_match_cli_and_web_contract() {
    let request: LiveGovernanceScanRequest = serde_json::from_value(serde_json::json!({
        "region": "us-east-1",
        "sources": ["securityhub", "config", "wa_tool"],
        "max_findings": 10
    }))
    .unwrap_or_else(|_| unreachable!());
    assert_eq!(
        request.sources,
        vec![
            LiveGovernanceSource::SecurityHub,
            LiveGovernanceSource::AwsConfig,
            LiveGovernanceSource::WellArchitectedTool,
        ]
    );
    assert_eq!(
        serde_json::to_value(&request.sources).unwrap_or_else(|_| unreachable!()),
        serde_json::json!(["securityhub", "config", "wa_tool"])
    );
}
