//! Two-stage automatic build-intent resolution (`Generate New` vs `Patch Existing`).
//!
//! Stage 1 runs pure deterministic classification (`p2a_ai::classify_build_intent`).
//! When Stage 1 returns `Ambiguous` on a non-empty diagram with a real LLM provider,
//! Stage 2 runs a tiny bounded 1-shot LLM router (`max_output_tokens = 32`, `reasoning_effort = None`)
//! so the AI itself decides whether the user asked for a separate new architecture or an edit.

use p2a_ai::{
    analyze_spec, classify_build_intent, BuildIntentDecision, BuildIntentInput, SpecTier,
};
use p2a_ports::{
    AiCompletionRequest, AiExecutionHooks, AiProviderPort, CancellationCheck, ChatMessageRecord,
    ReasoningEffort,
};
use p2a_schema::{AiSelection, ArchitectureDocument};
use p2a_security_core::Redactor;

use super::ChatHistoryTurn;
use crate::ApplicationError;

const MAX_ROUTER_NODE_LABELS: usize = 15;
const ROUTER_SYSTEM_PROMPT: &str = "You are an AWS diagram intent router. Reply with ONLY one word: NEW if the user is requesting a separate brand-new AWS architecture unrelated to the current diagram, or PATCH if the user is modifying, extending, or fixing the current diagram.";

/// Resolved execution strategy for a unified AI Architect build/edit request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedBuildIntent {
    /// Create a brand-new standalone document (preserving the currently open doc).
    GenerateNew,
    /// Populate the currently open empty/blank document in-place.
    GenerateIntoEmptyDoc,
    /// Apply an incremental semantic patch onto the currently open document.
    PatchExisting,
}

/// Outcome returned by [`resolve_build_intent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildIntentResolution {
    pub intent: ResolvedBuildIntent,
    pub reason: &'static str,
    pub ai_classified: bool,
}

/// Cohesive inputs for [`resolve_build_intent`].
#[derive(Debug)]
pub struct ResolveBuildIntentRequest<'a> {
    pub doc: &'a ArchitectureDocument,
    pub page_id: &'a str,
    pub user_prompt: &'a str,
    pub selection: &'a AiSelection,
    pub has_images: bool,
    pub model: Option<String>,
    pub request_id: &'a str,
}

/// Parses an explicit caller-provided build-intent override (`generate|new` or `patch|extend`).
pub fn parse_explicit_build_intent(raw: Option<&str>) -> Option<BuildIntentResolution> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("generate" | "new") => Some(BuildIntentResolution {
            intent: ResolvedBuildIntent::GenerateNew,
            reason: "explicit_override_generate",
            ai_classified: false,
        }),
        Some("patch" | "extend") => Some(BuildIntentResolution {
            intent: ResolvedBuildIntent::PatchExisting,
            reason: "explicit_override_patch",
            ai_classified: false,
        }),
        _ => None,
    }
}

/// Converts persisted chat messages into build context turns, excluding read-only `ask` turns.
pub fn filter_build_chat_history(rows: Vec<ChatMessageRecord>) -> Vec<ChatHistoryTurn> {
    rows.into_iter()
        .filter(|m| !m.proposal_id.as_deref().is_some_and(|p| p.contains("ask")))
        .map(|m| ChatHistoryTurn {
            role: m.role,
            content: m.content_redacted,
        })
        .collect()
}

/// Resolves whether a build prompt should generate a new diagram or patch the open one.
pub async fn resolve_build_intent(
    provider: &dyn AiProviderPort,
    req: &ResolveBuildIntentRequest<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<BuildIntentResolution, ApplicationError> {
    let has_existing_elements = req
        .doc
        .pages
        .iter()
        .any(|p| !p.topology.nodes.is_empty() || !p.topology.containers.is_empty());
    let is_long_spec = analyze_spec(req.user_prompt)
        .map(|a| a.tier != SpecTier::Standard)
        .unwrap_or(false);

    if !has_existing_elements {
        return Ok(if is_long_spec {
            BuildIntentResolution {
                intent: ResolvedBuildIntent::GenerateNew,
                reason: "empty_canvas_long_spec",
                ai_classified: false,
            }
        } else {
            BuildIntentResolution {
                intent: ResolvedBuildIntent::GenerateIntoEmptyDoc,
                reason: "empty_canvas_generate",
                ai_classified: false,
            }
        });
    }

    let has_selection =
        !req.selection.node_ids.is_empty() || !req.selection.container_ids.is_empty();
    let stage1 = classify_build_intent(
        req.user_prompt,
        BuildIntentInput {
            has_existing_elements,
            has_selection,
            has_images: req.has_images,
            is_long_spec,
        },
    );
    match stage1 {
        BuildIntentDecision::GenerateNew(reason) => {
            return Ok(BuildIntentResolution {
                intent: ResolvedBuildIntent::GenerateNew,
                reason,
                ai_classified: false,
            });
        }
        BuildIntentDecision::PatchExisting(reason) => {
            return Ok(BuildIntentResolution {
                intent: ResolvedBuildIntent::PatchExisting,
                reason,
                ai_classified: false,
            });
        }
        BuildIntentDecision::Ambiguous => {}
    }

    if provider.is_deterministic_offline() {
        return Ok(BuildIntentResolution {
            intent: ResolvedBuildIntent::PatchExisting,
            reason: "mock_default_patch",
            ai_classified: false,
        });
    }

    let redactor = Redactor::new();
    let (clean_title, _) = redactor.redact_text(&req.doc.meta.title);
    let (clean_prompt, _) = redactor.redact_text(req.user_prompt.trim());
    let labels = req
        .doc
        .pages
        .iter()
        .find(|p| p.id == req.page_id)
        .or_else(|| req.doc.pages.first())
        .map(|page| {
            page.topology
                .nodes
                .iter()
                .take(MAX_ROUTER_NODE_LABELS)
                .map(|n| redactor.redact_text(&n.label).0)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    let router_req = AiCompletionRequest {
        request_id: format!("intent-{}", req.request_id),
        model: req.model.clone(),
        system_prompt: ROUTER_SYSTEM_PROMPT.to_string(),
        user_prompt: format!(
            "CURRENT DIAGRAM TITLE: {clean_title}\nCURRENT SERVICES: {labels}\nUSER REQUEST: {clean_prompt}"
        ),
        max_output_tokens: 32,
        temperature_tenths: 0,
        expect_json: false,
        image_attachments: Vec::new(),
        reasoning_effort: Some(ReasoningEffort::None),
    };

    match provider
        .complete(router_req, AiExecutionHooks::default(), cancel)
        .await
    {
        Ok(resp) => {
            let token = resp
                .content
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_uppercase();
            if token == "NEW" || token == "GENERATE" {
                Ok(BuildIntentResolution {
                    intent: ResolvedBuildIntent::GenerateNew,
                    reason: "ai_router_new",
                    ai_classified: true,
                })
            } else {
                Ok(BuildIntentResolution {
                    intent: ResolvedBuildIntent::PatchExisting,
                    reason: "ai_router_patch",
                    ai_classified: true,
                })
            }
        }
        Err(err) if err.category == p2a_ports::PortErrorCategory::Cancelled => {
            Err(ApplicationError::Port(err))
        }
        Err(_) => Ok(BuildIntentResolution {
            intent: ResolvedBuildIntent::PatchExisting,
            reason: "ai_router_fallback_patch",
            ai_classified: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2a_ports::{AiProviderCapabilities, BoxFuture, NetworkState, PortError, TokenUsage};

    struct StubRouterProvider {
        id: &'static str,
        reply: Result<&'static str, PortError>,
        deterministic_offline: bool,
    }

    impl AiProviderPort for StubRouterProvider {
        fn provider_id(&self) -> &str {
            self.id
        }
        fn is_deterministic_offline(&self) -> bool {
            self.deterministic_offline
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: self.id.to_string(),
                model_id: "stub".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 4096,
                max_output_tokens: 1024,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            req: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<p2a_ports::AiCompletionResponse, PortError>> {
            let reply = self.reply.clone();
            let id = self.id.to_string();
            Box::pin(async move {
                Ok(p2a_ports::AiCompletionResponse {
                    provider_id: id,
                    model_id: "stub".to_string(),
                    request_id: req.request_id,
                    content: reply?.to_string(),
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    fn doc_with_node() -> ArchitectureDocument {
        let mut doc = crate::ai_service::types::build_starter_document(
            "d1",
            "AWS Healing",
            "page_main",
            "Main",
        );
        if let Some(page) = doc.pages.first_mut() {
            if let Ok(node) = serde_json::from_value::<p2a_schema::Node>(serde_json::json!({
                "id": "lam_1",
                "kind": "service",
                "label": "Orchestrator Lambda"
            })) {
                page.topology.nodes.push(node);
            }
        }
        doc
    }

    #[test]
    fn resolves_new_patch_mock_empty_and_error_fallback() {
        let sel = AiSelection::default();
        let doc = doc_with_node();
        let empty =
            crate::ai_service::types::build_starter_document("e1", "Blank", "page_main", "Main");
        let poll = |fut: BoxFuture<'_, Result<BuildIntentResolution, ApplicationError>>| {
            let waker = std::task::Waker::noop();
            let mut cx = std::task::Context::from_waker(waker);
            let mut pinned = fut;
            match pinned.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(v) => v,
                std::task::Poll::Pending => Err(ApplicationError::InvalidInput {
                    code: "TEST_PENDING",
                    message: "unexpected pending future".to_string(),
                }),
            }
        };

        let mock = StubRouterProvider {
            id: "mock",
            reply: Ok("NEW"),
            deterministic_offline: true,
        };
        let r_empty = poll(Box::pin(resolve_build_intent(
            &mock,
            &ResolveBuildIntentRequest {
                doc: &empty,
                page_id: "page_main",
                user_prompt: "Add S3",
                selection: &sel,
                has_images: false,
                model: None,
                request_id: "r1",
            },
            &p2a_ports::NeverCancelled,
        )));
        assert_eq!(
            r_empty.ok().map(|r| r.intent),
            Some(ResolvedBuildIntent::GenerateIntoEmptyDoc)
        );

        let r_mock = poll(Box::pin(resolve_build_intent(
            &mock,
            &ResolveBuildIntentRequest {
                doc: &doc,
                page_id: "page_main",
                user_prompt: "Hệ thống bán vé xem phim",
                selection: &sel,
                has_images: false,
                model: None,
                request_id: "r2",
            },
            &p2a_ports::NeverCancelled,
        )));
        assert_eq!(r_mock.ok().map(|r| r.reason), Some("mock_default_patch"));

        let llm_new = StubRouterProvider {
            id: "openai_compatible",
            reply: Ok("NEW"),
            deterministic_offline: false,
        };
        let r_new = poll(Box::pin(resolve_build_intent(
            &llm_new,
            &ResolveBuildIntentRequest {
                doc: &doc,
                page_id: "page_main",
                user_prompt: "Hệ thống bán vé xem phim",
                selection: &sel,
                has_images: false,
                model: None,
                request_id: "r3",
            },
            &p2a_ports::NeverCancelled,
        )));
        assert_eq!(
            r_new.ok().map(|r| (r.intent, r.ai_classified)),
            Some((ResolvedBuildIntent::GenerateNew, true))
        );

        let llm_err = StubRouterProvider {
            id: "openai_compatible",
            reply: Err(PortError::new(
                p2a_ports::port_error_codes::NETWORK_ERROR,
                p2a_ports::PortErrorCategory::Network,
                "boom",
                true,
            )),
            deterministic_offline: false,
        };
        let r_fb = poll(Box::pin(resolve_build_intent(
            &llm_err,
            &ResolveBuildIntentRequest {
                doc: &doc,
                page_id: "page_main",
                user_prompt: "Hệ thống bán vé xem phim",
                selection: &sel,
                has_images: false,
                model: None,
                request_id: "r4",
            },
            &p2a_ports::NeverCancelled,
        )));
        assert_eq!(
            r_fb.ok().map(|r| r.reason),
            Some("ai_router_fallback_patch")
        );
    }
}
