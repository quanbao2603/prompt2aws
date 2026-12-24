//! Composition root outbound network policy propagation tests (`F-R17-04`).

use p2a_ports::{NeverCancelled, PortErrorCategory};
use p2a_security::OutboundNetPolicy;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn app_container_propagates_deny_all_policy_to_catalog_sync_ai_and_cloud_ports() -> TestResult
{
    use p2a_application::{ApplicationError, ProbeModelRequest, ResolveAiProviderRequest};
    use p2a_infrastructure::{AppContainer, AppContainerConfig};
    use p2a_ports::{AiCompletionRequest, CloudDiscoveryTargetRequest, DiscoveryRequest};

    let deny_all = OutboundNetPolicy::with_allowed_https_hosts(Vec::new(), false);
    let mut cfg = AppContainerConfig::in_memory(std::env::temp_dir());
    cfg.outbound_net_policy_override = Some(deny_all);
    let container = AppContainer::build(cfg)?;
    let services = container.services();

    // 1. OfficialCatalogSyncAdapter via services.catalog.sync_official_icons fails closed with PolicyDenied.
    let sync_err = services
        .catalog
        .sync_official_icons(&NeverCancelled)
        .err()
        .ok_or("expected PolicyDenied from catalog.sync_official_icons under deny-all policy")?;
    assert!(
        matches!(
            sync_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ),
        "expected PolicyDenied, got: {sync_err:?}"
    );

    // 2. OpenAiAdapter, GeminiAdapter, and BedrockAdapter via AppServices fail closed with PolicyDenied.
    for prov in ["openai", "gemini", "bedrock"] {
        let resolved = services
            .models
            .resolve_provider_for_request(ResolveAiProviderRequest {
                provider: Some(prov.to_string()),
                ..Default::default()
            })?;
        let err = resolved
            .provider
            .complete(
                AiCompletionRequest {
                    request_id: format!("deny-{prov}"),
                    model: None,
                    system_prompt: "sys".to_string(),
                    user_prompt: "usr".to_string(),
                    max_output_tokens: 16,
                    temperature_tenths: 0,
                    expect_json: false,
                    image_attachments: Vec::new(),
                    reasoning_effort: None,
                },
                p2a_ports::AiExecutionHooks::default(),
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or_else(|| format!("expected PolicyDenied for {prov}"))?;
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);

        let probe = services
            .models
            .probe_provider(
                ProbeModelRequest {
                    protocol_or_provider: prov.to_string(),
                    ..Default::default()
                },
                &NeverCancelled,
            )
            .await?;
        assert!(!probe.ok);
        assert_eq!(probe.status, "invalid_url");
    }

    // 3. MiniStackDiscoveryAdapter via DefaultCloudDiscoveryFactory fails closed with PolicyDenied.
    let mini_err = services
        .cloud_pricing()
        .discover_cloud_preview(
            &CloudDiscoveryTargetRequest {
                target: "ministack-live".to_string(),
                region: "us-east-1".to_string(),
                profile: None,
                ministack_endpoint: Some("http://127.0.0.1:4566".to_string()),
                ephemeral_credentials: None,
            },
            DiscoveryRequest::default(),
            None,
            "doc_deny_mini",
            &NeverCancelled,
        )
        .await
        .err()
        .ok_or("expected PolicyDenied from ministack-live under deny-all policy")?;
    assert!(matches!(
        mini_err,
        ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
    ));

    #[cfg(feature = "aws-live")]
    {
        use p2a_application::PricingEstimateOptions;

        let aws_err = services
            .cloud_pricing()
            .discover_cloud_preview(
                &CloudDiscoveryTargetRequest {
                    target: "aws-live".to_string(),
                    region: "us-east-1".to_string(),
                    profile: None,
                    ministack_endpoint: None,
                    ephemeral_credentials: None,
                },
                DiscoveryRequest::default(),
                None,
                "doc_deny_aws",
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or("expected PolicyDenied from aws-live under deny-all policy")?;
        assert!(matches!(
            aws_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ));

        let doc = p2a_schema::parse_yaml(
            r#"schema_version: 1
meta:
  id: "doc_pricing_deny"
  title: "Pricing Deny"
  default_region: "us-east-1"
pages:
  - id: "p1"
    name: "P1"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers: []
      nodes:
        - id: "n1"
          label: "Lambda"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }
      edges: []
"#,
        )?;
        let price_err = services
            .cloud_pricing()
            .estimate_online_cost(&doc, &PricingEstimateOptions::default(), &NeverCancelled)
            .await
            .err()
            .ok_or("expected PolicyDenied from estimate_online_cost under deny-all policy")?;
        assert!(matches!(
            price_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ));
    }

    Ok(())
}
