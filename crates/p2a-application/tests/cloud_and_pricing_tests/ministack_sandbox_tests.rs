//! Pure synchronous unit tests for MiniStack local sandbox planning and hybrid simulation
//! (uses a zero-Tokio safe std::task poll runner because `p2a-application` is pure core).

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use p2a_application::{
    deploy_diagram_to_ministack, plan_ministack_resources, simulate_hybrid_with_ministack,
    CatalogService, HybridSimulationRequest, SimulationService,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::ministack_sandbox::{
    MiniStackSandboxPort, SandboxConsoleRequest, SandboxConsoleResponse, SandboxDeployRequest,
    SandboxDeployStatus, SandboxProbeOutcome, SandboxResourceOutcome, SandboxServiceKind,
};
use p2a_ports::{BoxFuture, CancellationCheck, NeverCancelled, PortError};
use p2a_schema::profiles::SimulationMode;
use p2a_schema::ArchitectureDocument;

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, &'static str> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = pin!(fut);
    match pinned.as_mut().poll(&mut cx) {
        Poll::Ready(v) => Ok(v),
        Poll::Pending => Err("mock future unexpectedly returned Pending"),
    }
}

fn sample_doc_with_kinds() -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let reg = CatalogRegistry::from_embedded()?;
    let src = r#"
flowchart LR
  subgraph VPC1 [Production VPC]
    subgraph Priv [Private Subnet]
      LMB[AWS Lambda]
    end
  end
  DDB[Amazon DynamoDB]
  RDS[Amazon RDS]
  ALB[Application Load Balancer]
  VPC1 --> LMB
  ALB --> LMB
  S3[Amazon S3] --> LMB
  SQS[Amazon SQS] --> LMB
  SNS[Amazon SNS] --> LMB
  EB[Amazon EventBridge] --> LMB
  KIN[Amazon Kinesis] --> LMB
  APIG[Amazon API Gateway] --> LMB
  IAM[AWS Identity and Access Management IAM] --> LMB
  KMS[AWS KMS] --> LMB
  SEC[AWS Secrets Manager] --> LMB
  SSM[AWS Systems Manager] --> LMB
  CW[Amazon CloudWatch Logs] --> LMB
"#;
    Ok(
        p2a_export::import_mermaid(src, &reg, &p2a_export::MermaidImportOptions::default())?
            .document,
    )
}

#[test]
fn plans_all_13_sandbox_services_and_marks_unsupported() -> Result<(), Box<dyn std::error::Error>> {
    let reg = CatalogRegistry::from_embedded()?;
    let doc = sample_doc_with_kinds()?;
    let plan = plan_ministack_resources(&doc, Some("page_main"), &reg)?;
    let kinds: BTreeSet<SandboxServiceKind> =
        plan.supported.iter().map(|s| s.service_kind).collect();
    for expected in SandboxServiceKind::ALL {
        assert!(
            kinds.contains(expected),
            "missing planned kind {:?}",
            expected
        );
    }
    assert!(plan.unsupported.len() >= 2);
    assert!(plan
        .unsupported
        .iter()
        .any(|u| u.label.contains("Load Balancer") || u.label.contains("RDS")));
    Ok(())
}

#[test]
fn classifies_hyphenated_sqs_and_excludes_cloudwatch_alarm(
) -> Result<(), Box<dyn std::error::Error>> {
    let reg = CatalogRegistry::from_embedded()?;
    let src = r#"
flowchart LR
  dlq[Orchestrator DLQ]
  s3b[Data Bucket]
  alarm[CloudWatch Alarm]
  logs[CloudWatch Logs]
  dlq --> s3b
  s3b --> alarm
  s3b --> logs
"#;
    let mut doc =
        p2a_export::import_mermaid(src, &reg, &p2a_export::MermaidImportOptions::default())?
            .document;
    let page = doc
        .pages
        .first_mut()
        .ok_or("imported mermaid document missing page")?;
    let slags = [
        ("dlq", "amazon-simple-queue-service"),
        ("s3b", "amazon-simple-storage-service"),
        ("alarm", "amazon-cloudwatch-alarm"),
        ("logs", "amazon-cloudwatch-logs"),
    ];
    for (id, slug) in slags {
        if let Some(node) = page.topology.nodes.iter_mut().find(|n| n.id == id) {
            node.catalog_ref = Some(p2a_schema::model::CatalogRef {
                catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
                entry_id: format!("aws:service:{slug}"),
                kind: p2a_schema::model::CatalogEntryKind::Service,
                category: None,
                slug: slug.to_string(),
                asset: None,
                service_entry_id: None,
                aliases: Vec::new(),
                catalog_content_hash: None,
            });
        }
    }
    let page_id = page.id.clone();
    let plan = plan_ministack_resources(&doc, Some(&page_id), &reg)?;
    let by_node: BTreeMap<String, SandboxServiceKind> = plan
        .supported
        .into_iter()
        .map(|s| (s.node_id, s.service_kind))
        .collect();
    assert_eq!(by_node.get("dlq"), Some(&SandboxServiceKind::Sqs));
    assert_eq!(by_node.get("s3b"), Some(&SandboxServiceKind::S3));
    assert_eq!(
        by_node.get("logs"),
        Some(&SandboxServiceKind::CloudWatchLogs)
    );
    assert!(!by_node.contains_key("alarm"));
    assert!(plan.unsupported.iter().any(|u| u.node_id == "alarm"));
    Ok(())
}

struct MockSandbox;

impl MiniStackSandboxPort for MockSandbox {
    fn deploy_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxResourceOutcome>, PortError>> {
        Box::pin(async move {
            Ok(req
                .resources
                .iter()
                .map(|r| SandboxResourceOutcome {
                    node_id: r.node_id.clone(),
                    label: r.label.clone(),
                    service_kind: Some(r.service_kind),
                    resource_name: r.resource_name.clone(),
                    status: SandboxDeployStatus::Deployed,
                    endpoint_ref: Some(r.resource_name.clone()),
                    message: "mock deployed".into(),
                    duration_ms: 2,
                })
                .collect())
        })
    }

    fn teardown_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxResourceOutcome>, PortError>> {
        Box::pin(async move {
            Ok(req
                .resources
                .iter()
                .map(|r| SandboxResourceOutcome {
                    node_id: r.node_id.clone(),
                    label: r.label.clone(),
                    service_kind: Some(r.service_kind),
                    resource_name: r.resource_name.clone(),
                    status: SandboxDeployStatus::Deleted,
                    endpoint_ref: Some(r.resource_name.clone()),
                    message: "mock deleted".into(),
                    duration_ms: 1,
                })
                .collect())
        })
    }

    fn execute_console<'a>(
        &'a self,
        req: &'a SandboxConsoleRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<SandboxConsoleResponse, PortError>> {
        Box::pin(async move {
            Ok(SandboxConsoleResponse {
                ok: true,
                status_code: 200,
                latency_ms: 3,
                data: serde_json::json!({
                    "service": req.service_kind.as_str(),
                    "action": req.action
                }),
                message: "mock ok".into(),
            })
        })
    }

    fn probe_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxProbeOutcome>, PortError>> {
        Box::pin(async move {
            Ok(req
                .resources
                .iter()
                .enumerate()
                .map(|(i, r)| SandboxProbeOutcome {
                    node_id: r.node_id.clone(),
                    service_kind: r.service_kind,
                    resource_name: r.resource_name.clone(),
                    reachable: i % 2 == 0,
                    latency_ms: if i % 2 == 0 { 14.5 } else { 0.0 },
                    status_code: Some(if i % 2 == 0 { 200 } else { 503 }),
                    error: if i % 2 == 0 {
                        None
                    } else {
                        Some("unreachable mock".into())
                    },
                })
                .collect())
        })
    }
}

#[test]
fn deploy_and_hybrid_simulation_apply_probed_latency() -> Result<(), Box<dyn std::error::Error>> {
    let catalog_svc = Arc::new(CatalogService::from_embedded()?);
    let sim_svc = SimulationService::new(Arc::clone(&catalog_svc));
    let reg = catalog_svc.snapshot();
    let doc = sample_doc_with_kinds()?;
    let mock = MockSandbox;

    let report = block_on_ready(deploy_diagram_to_ministack(
        &doc,
        Some("page_main"),
        "http://127.0.0.1:4566",
        "us-east-1",
        &reg,
        &mock,
        &NeverCancelled,
    ))??;
    assert!(report.deployed_count >= 13);
    assert_eq!(report.failed_count, 0);

    let hybrid = block_on_ready(simulate_hybrid_with_ministack(
        &doc,
        &HybridSimulationRequest {
            page_id: Some("page_main".into()),
            endpoint: "http://127.0.0.1:4566".into(),
            region: "us-east-1".into(),
            seed: Some(42),
            initial_requests: Some(20),
            max_events: Some(2_000),
            node_ids: Vec::new(),
        },
        &reg,
        &sim_svc,
        &mock,
        &NeverCancelled,
    ))??;
    assert_eq!(hybrid.simulation.mode, SimulationMode::MinistackHybrid);
    assert!(!hybrid.probes.is_empty());
    assert!(hybrid
        .probes
        .iter()
        .any(|p| p.reachable && p.latency_ms >= 14.0));
    Ok(())
}
