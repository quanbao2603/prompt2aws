//! Sticky fail-closed workspace policy tracker delegating to `p2a_application::WorkspacePolicyFacade` (`W-P1-5`, `S2-7`).

use axum::http::StatusCode;
use p2a_application::{
    AppServices, McpPolicyRequest, StickyPolicySnapshot, StickyPolicyStatus, WorkspacePolicySpec,
};

use crate::dto::ApiError;

#[derive(Debug, Clone)]
pub enum WorkspacePolicyOutcome {
    Absent,
    Loaded { spec: WorkspacePolicySpec },
    FailedClosed { code: &'static str, message: String },
}

#[derive(Debug, Default)]
pub struct WorkspacePolicyTracker {
    snapshot: Option<StickyPolicySnapshot>,
}

impl WorkspacePolicyTracker {
    pub fn refresh_and_resolve(
        &mut self,
        services: &AppServices,
    ) -> Result<WorkspacePolicyOutcome, ApiError> {
        #[cfg(feature = "mcp-http")]
        let catalog = Some(prompt2aws_mcp::shared_policy_tool_catalog());
        #[cfg(not(feature = "mcp-http"))]
        let catalog: Option<&p2a_application::ToolCatalogView> = None;

        let req = catalog.map_or_else(
            || McpPolicyRequest {
                read_only: false,
                profile: String::new(),
                toolsets: Default::default(),
                denied_tools: Default::default(),
            },
            McpPolicyRequest::unrestricted_for,
        );

        let next = services
            .workspace_policy()
            .refresh_sticky_policy(&req, catalog, self.snapshot.as_ref())
            .map_err(ApiError::from_app)?;
        self.snapshot = Some(next.clone());

        match next.status {
            StickyPolicyStatus::Absent => Ok(WorkspacePolicyOutcome::Absent),
            StickyPolicyStatus::Active | StickyPolicyStatus::Unchanged => {
                if next.failed_closed {
                    return Err(map_failed_closed(
                        next.failure_code,
                        next.failure_reason.as_deref(),
                    ));
                }
                match next.policy_spec {
                    Some(spec) => Ok(WorkspacePolicyOutcome::Loaded { spec }),
                    None => Ok(WorkspacePolicyOutcome::Absent),
                }
            }
            StickyPolicyStatus::FailedClosed => Err(map_failed_closed(
                next.failure_code,
                next.failure_reason.as_deref(),
            )),
        }
    }
}

fn map_failed_closed(failure_code: Option<&'static str>, reason: Option<&str>) -> ApiError {
    let code = if failure_code == Some("POLICY_PATH_REJECTED") {
        "WORKSPACE_POLICY_SYMLINK_REJECTED"
    } else {
        "WORKSPACE_POLICY_FAIL_CLOSED"
    };
    let message = reason
        .unwrap_or("workspace policy check failed closed")
        .to_string();
    ApiError::new(StatusCode::FORBIDDEN, code, message, false)
}
