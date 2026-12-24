//! Integration tests for `EnhanceIac` application use case (`AI Enhance` for IaC).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

use p2a_ai::NoopProgressSink;
use p2a_application::{
    workspace_service::ProposalBaseDocService, AiArchitectureService, DefaultApprovalPolicy,
    EnhanceIacRequest, IacEmitOverrides, IacTargetFormat,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, BoxFuture, CancellationCheck, NetworkState, NeverCancelled, PortError,
};
use p2a_schema::ArchitectureDocument;

struct MockProvider;
impl AiProviderPort for MockProvider {
    fn provider_id(&self) -> &str {
        "mock"
    }
    fn is_deterministic_offline(&self) -> bool {
        true
    }
    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "mock".to_string(),
            model_id: "mock-semantic-v1".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 4096,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        }
    }
    fn complete<'a>(
        &'a self,
        _request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async { Err(PortError::not_supported("unused")) })
    }
}

struct StaticLlmProvider(String);
impl AiProviderPort for StaticLlmProvider {
    fn provider_id(&self) -> &str {
        "openai"
    }
    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "openai".to_string(),
            model_id: "gpt-test".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 4096,
            network_state: NetworkState::OnlineRequired,
            data_residency: "remote".to_string(),
        }
    }
    fn complete<'a>(
        &'a self,
        _request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        let body = self.0.clone();
        Box::pin(async move {
            Ok(AiCompletionResponse {
                provider_id: "openai".to_string(),
                model_id: "gpt-test".to_string(),
                request_id: String::new(),
                content: body,
                usage: Default::default(),
            })
        })
    }
}

fn poll_ready<F: Future>(fut: F) -> Option<F::Output> {
    let mut cx = Context::from_waker(Waker::noop());
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Some(out),
        Poll::Pending => None,
    }
}

fn sample_doc() -> ArchitectureDocument {
    ProposalBaseDocService::build_starter_document("doc_test", "Test", "page_main", "Main")
}

#[test]
fn mock_enhance_fills_hcl_gaps_and_passes_offline_hcl_validation() {
    let mut baseline = BTreeMap::new();
    baseline.insert(
        "providers.tf".to_string(),
        "terraform {\n  required_version = \">= 1.6.0\"\n}\n\nprovider \"aws\" {\n  region = var.aws_region\n}\n"
            .to_string(),
    );
    baseline.insert(
        "variables.tf".to_string(),
        "variable \"aws_region\" {\n  type = string\n  default = \"us-east-1\"\n}\n\nvariable \"project_name\" {\n  type = string\n  default = \"doc_test\"\n}\n"
            .to_string(),
    );
    baseline.insert(
        "main.tf".to_string(),
        "resource \"aws_cloudwatch_metric_alarm\" \"cw\" {\n  alarm_name = \"x\"\n  # Missing input alarm fields (not fabricated): comparison_operator, metric_name, namespace, statistic, evaluation_periods, period, threshold\n}\n"
            .to_string(),
    );
    let doc = sample_doc();
    let registry = CatalogRegistry::from_embedded().unwrap_or_else(|_| unreachable!());
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let req = EnhanceIacRequest {
        document_id: "doc_test".to_string(),
        page_id: None,
        format: IacTargetFormat::Terraform,
        baseline_files: baseline,
        instructions: Some("make production ready for AKIAIOSFODNN7EXAMPLE".to_string()),
        overrides: IacEmitOverrides::default(),
        request_id: "enh-1".to_string(),
        model: None,
        max_output_tokens: 0,
    };
    let resp = poll_ready(svc.enhance_iac_with_progress(
        &MockProvider,
        &doc,
        &req,
        &NeverCancelled,
        &NoopProgressSink,
    ))
    .unwrap_or_else(|| unreachable!())
    .unwrap_or_else(|_| unreachable!());
    assert_eq!(resp.mode, "deterministic_mock");
    assert!(resp.requires_approval);
    assert!(resp.changed_files.contains(&"main.tf".to_string()));
    assert!(resp.changed_files.contains(&"providers.tf".to_string()));
    assert!(resp.hcl_validation.as_ref().is_some_and(|r| r.valid));
}

#[test]
fn llm_enhance_parses_fenced_json_redacts_secrets_and_rejects_unsafe_paths() {
    let mut baseline = BTreeMap::new();
    baseline.insert(
        "main.tf".to_string(),
        "resource \"aws_s3_bucket\" \"b\" {}\n".to_string(),
    );
    let payload = r#"```json
{
  "summary": "Hardened S3",
  "highlights": ["Versioning"],
  "files": {
    "main.tf": "resource \"aws_s3_bucket\" \"b\" { tags = { Key = \"AKIAIOSFODNN7EXAMPLE\" } }\n",
    "../evil.tf": "bad",
    ".env": "secret",
    "extra.tf": "resource \"aws_sqs_queue\" \"q\" {}\n"
  }
}
```"#;
    let provider = StaticLlmProvider(payload.to_string());
    let doc = sample_doc();
    let registry = CatalogRegistry::from_embedded().unwrap_or_else(|_| unreachable!());
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let req = EnhanceIacRequest {
        document_id: "doc_test".to_string(),
        page_id: None,
        format: IacTargetFormat::Terraform,
        baseline_files: baseline,
        instructions: None,
        overrides: IacEmitOverrides::default(),
        request_id: "enh-llm".to_string(),
        model: None,
        max_output_tokens: 0,
    };
    let resp = poll_ready(svc.enhance_iac_with_progress(
        &provider,
        &doc,
        &req,
        &NeverCancelled,
        &NoopProgressSink,
    ))
    .unwrap_or_else(|| unreachable!())
    .unwrap_or_else(|_| unreachable!());
    assert_eq!(resp.mode, "llm");
    assert!(resp.requires_approval);
    assert!(!resp.files.contains_key("../evil.tf"));
    assert!(!resp.files.contains_key(".env"));
    assert!(resp.files.contains_key("extra.tf"));
    assert!(resp.output_redactions >= 1);
    assert!(!resp
        .files
        .get("main.tf")
        .is_some_and(|s| s.contains("AKIAIOSFODNN7EXAMPLE")));
}

#[test]
fn llm_enhance_accepts_cdk_nested_paths_and_rejects_traversal() {
    let mut baseline = BTreeMap::new();
    baseline.insert(
        "lib/architecture-stack.ts".to_string(),
        "export class Stack {}\n".to_string(),
    );
    baseline.insert("bin/app.ts".to_string(), "new App();\n".to_string());
    let payload = r#"{
  "summary": "Hardened CDK stack",
  "highlights": ["Added alarms"],
  "files": {
    "lib/architecture-stack.ts": "// enhanced\nexport class Stack {}\n",
    "bin/app.ts": "// enhanced\nnew App();\n",
    "../evil.ts": "bad",
    "/abs.ts": "bad",
    "lib/.env.ts": "bad",
    "lib\\win.ts": "bad"
  }
}"#;
    let provider = StaticLlmProvider(payload.to_string());
    let doc = sample_doc();
    let registry = CatalogRegistry::from_embedded().unwrap_or_else(|_| unreachable!());
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let req = EnhanceIacRequest {
        document_id: "doc_test".to_string(),
        page_id: None,
        format: IacTargetFormat::CdkTypeScript,
        baseline_files: baseline,
        instructions: None,
        overrides: IacEmitOverrides::default(),
        request_id: "enh-cdk".to_string(),
        model: None,
        max_output_tokens: 0,
    };
    let resp = poll_ready(svc.enhance_iac_with_progress(
        &provider,
        &doc,
        &req,
        &NeverCancelled,
        &NoopProgressSink,
    ))
    .unwrap_or_else(|| unreachable!())
    .unwrap_or_else(|_| unreachable!());
    assert_eq!(resp.mode, "llm");
    assert!(resp.files.contains_key("lib/architecture-stack.ts"));
    assert!(resp.files.contains_key("bin/app.ts"));
    assert!(resp
        .files
        .get("lib/architecture-stack.ts")
        .is_some_and(|s| s.contains("// enhanced")));
    assert!(resp
        .files
        .get("bin/app.ts")
        .is_some_and(|s| s.contains("// enhanced")));
    assert!(!resp.files.contains_key("../evil.ts"));
    assert!(!resp.files.contains_key("/abs.ts"));
    assert!(!resp.files.contains_key("lib/.env.ts"));
    assert!(!resp.files.contains_key("lib\\win.ts"));
}
