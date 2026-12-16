//! Application handoff service resolving validated loopback runtime endpoints via
//! [`WorkspaceRuntimeDescriptorPort`] without embedding frontend UI URL fragments (`S2-4`).

use std::sync::Arc;

use p2a_ports::{
    PortError, PortErrorCategory, WorkspaceRuntimeDescriptor, WorkspaceRuntimeDescriptorPort,
};
use p2a_security_core::SecurityError;
use serde::{Deserialize, Serialize};

use super::model::{canonical_loopback_base_url, validate_handoff_id, LoopbackRuntimeDescriptor};
use crate::ApplicationError;

/// Structured loopback target metadata handed back to CLI/MCP callers (`S2-4`).
///
/// Frontend-specific fragment formatting (`#doc=...&page=...`) belongs to the inbound adapter,
/// not core `p2a-application` business services.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebHandoffTarget {
    pub workspace_id: String,
    pub instance_id: String,
    pub pid: u32,
    pub base_url: String,
    pub mcp_http_enabled: bool,
    pub started_at_epoch_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
}

/// Application service owning runtime descriptor lookup, validation, and handoff target resolution.
#[derive(Clone, Default)]
pub struct RuntimeHandoffService {
    descriptor_store: Option<Arc<dyn WorkspaceRuntimeDescriptorPort>>,
}

impl std::fmt::Debug for RuntimeHandoffService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeHandoffService")
            .field("has_descriptor_store", &self.descriptor_store.is_some())
            .finish()
    }
}

impl RuntimeHandoffService {
    pub fn new(descriptor_store: Option<Arc<dyn WorkspaceRuntimeDescriptorPort>>) -> Self {
        Self { descriptor_store }
    }

    pub fn has_descriptor_store(&self) -> bool {
        self.descriptor_store.is_some()
    }

    /// Reads and validates `.prompt2aws/server-runtime.json` through [`WorkspaceRuntimeDescriptorPort`].
    pub fn read_verified_descriptor(
        &self,
    ) -> Result<Option<LoopbackRuntimeDescriptor>, ApplicationError> {
        let Some(ref store) = self.descriptor_store else {
            return Ok(None);
        };
        let Some(raw) = store
            .read_descriptor()
            .map_err(map_read_descriptor_port_error)?
        else {
            return Ok(None);
        };
        let descriptor = port_to_model(raw);
        descriptor.validate()?;
        Ok(Some(descriptor))
    }

    /// Validates and atomically persists `.prompt2aws/server-runtime.json` via
    /// [`WorkspaceRuntimeDescriptorPort`].
    pub fn write_descriptor(
        &self,
        desc: &LoopbackRuntimeDescriptor,
    ) -> Result<(), ApplicationError> {
        let Some(ref store) = self.descriptor_store else {
            return Err(ApplicationError::Port(PortError::not_configured(
                "WorkspaceRuntimeDescriptorPort is not configured",
            )));
        };
        desc.validate()?;
        let pretty = desc.to_pretty_json()?;
        let lower = pretty.to_ascii_lowercase();
        if lower.contains("session_token") || lower.contains("mcp_http_token") {
            return Err(ApplicationError::InvalidInput {
                code: "RUNTIME_DESCRIPTOR_TOKEN_REJECTED",
                message: "runtime descriptor serialization guard rejected token field".to_string(),
            });
        }
        store
            .write_descriptor(&model_to_port(desc))
            .map_err(ApplicationError::Port)
    }

    /// Removes `.prompt2aws/server-runtime.json` ONLY if it currently belongs to `expected`
    /// (`instance_id`, `pid`, and `workspace_id` all match). Returns `Ok(true)` if removed,
    /// `Ok(false)` if absent or owned by a different/newer instance.
    pub fn remove_descriptor_if_owner(
        &self,
        expected: &LoopbackRuntimeDescriptor,
    ) -> Result<bool, ApplicationError> {
        let Some(ref store) = self.descriptor_store else {
            return Ok(false);
        };
        let Some(raw) = store.read_descriptor().map_err(ApplicationError::Port)? else {
            return Ok(false);
        };
        let current = port_to_model(raw);
        if current.instance_id != expected.instance_id
            || current.pid != expected.pid
            || current.workspace_id != expected.workspace_id
        {
            return Ok(false);
        }
        store
            .cleanup_descriptor(&expected.instance_id)
            .map_err(ApplicationError::Port)?;
        Ok(true)
    }

    /// Resolves and validates a structured handoff target without formatting UI URL fragments.
    pub fn prepare_web_handoff(
        &self,
        doc_id: Option<&str>,
        page_id: Option<&str>,
        proposal_id: Option<&str>,
    ) -> Result<Option<WebHandoffTarget>, ApplicationError> {
        let Some(desc) = self.read_verified_descriptor()? else {
            return Ok(None);
        };
        Self::target_for_descriptor(&desc, doc_id, page_id, proposal_id).map(Some)
    }

    /// Validates an already-loaded runtime descriptor and builds a [`WebHandoffTarget`] without
    /// embedding inbound UI URL routing fragments (`S2-4`).
    pub fn target_for_descriptor(
        desc: &LoopbackRuntimeDescriptor,
        doc_id: Option<&str>,
        page_id: Option<&str>,
        proposal_id: Option<&str>,
    ) -> Result<WebHandoffTarget, ApplicationError> {
        desc.validate()?;
        let clean_doc = doc_id
            .map(|id| validate_handoff_id(id, "doc_id"))
            .transpose()?
            .map(str::to_string);
        let clean_page = page_id
            .map(|id| validate_handoff_id(id, "page_id"))
            .transpose()?
            .map(str::to_string);
        let clean_prop = proposal_id
            .map(|id| validate_handoff_id(id, "proposal_id"))
            .transpose()?
            .map(str::to_string);
        if clean_doc.is_none() && clean_page.is_some() {
            return Err(ApplicationError::InvalidInput {
                code: "PAGE_REQUIRES_DOC",
                message: "page_id requires doc_id in Web Canvas handoff target".to_string(),
            });
        }
        let base_url = canonical_loopback_base_url(&desc.host, desc.port)?;
        Ok(WebHandoffTarget {
            workspace_id: desc.workspace_id.clone(),
            instance_id: desc.instance_id.clone(),
            pid: desc.pid,
            base_url,
            mcp_http_enabled: desc.mcp_http_enabled,
            started_at_epoch_secs: desc.started_at_epoch_secs,
            doc_id: clean_doc,
            page_id: clean_page,
            proposal_id: clean_prop,
        })
    }
}

fn port_to_model(raw: WorkspaceRuntimeDescriptor) -> LoopbackRuntimeDescriptor {
    LoopbackRuntimeDescriptor {
        schema_version: raw.schema_version,
        workspace_id: raw.workspace_id,
        pid: raw.pid,
        instance_id: raw.instance_id,
        host: raw.host,
        port: raw.port,
        web_url: raw.web_url,
        mcp_http_enabled: raw.mcp_http_enabled,
        started_at_epoch_secs: raw.started_at_epoch_secs,
    }
}

fn model_to_port(desc: &LoopbackRuntimeDescriptor) -> WorkspaceRuntimeDescriptor {
    WorkspaceRuntimeDescriptor {
        schema_version: desc.schema_version,
        workspace_id: desc.workspace_id.clone(),
        pid: desc.pid,
        instance_id: desc.instance_id.clone(),
        host: desc.host.clone(),
        port: desc.port,
        web_url: desc.web_url.clone(),
        mcp_http_enabled: desc.mcp_http_enabled,
        started_at_epoch_secs: desc.started_at_epoch_secs,
    }
}

fn map_read_descriptor_port_error(err: PortError) -> ApplicationError {
    match err.category {
        PortErrorCategory::PolicyDenied => {
            if err.code == "RUNTIME_DESCRIPTOR_HOST_REJECTED"
                || err.message.contains("only loopback IP addresses")
            {
                ApplicationError::InvalidInput {
                    code: "RUNTIME_DESCRIPTOR_HOST_REJECTED",
                    message: err.message,
                }
            } else {
                ApplicationError::Security(SecurityError::new(err.code, err.message))
            }
        }
        PortErrorCategory::InvalidInput if err.code == "UNSUPPORTED_RUNTIME_DESCRIPTOR_VERSION" => {
            ApplicationError::InvalidInput {
                code: "UNSUPPORTED_RUNTIME_DESCRIPTOR_VERSION",
                message: err.message,
            }
        }
        PortErrorCategory::InvalidInput => ApplicationError::InvalidInput {
            code: "INVALID_RUNTIME_DESCRIPTOR",
            message: err.message,
        },
        PortErrorCategory::SizeLimit => ApplicationError::InvalidInput {
            code: "RUNTIME_DESCRIPTOR_TOO_LARGE",
            message: err.message,
        },
        _ => ApplicationError::Port(err),
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::compute_workspace_id_hash;
    use super::*;

    #[test]
    fn target_for_descriptor_validates_ids_and_enforces_page_requires_doc() {
        let desc = LoopbackRuntimeDescriptor::new(
            compute_workspace_id_hash("/tmp/ws"),
            1234,
            "srv-test-1".to_string(),
            "127.0.0.1".to_string(),
            47831,
            false,
            1_700_000_000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

        let target = RuntimeHandoffService::target_for_descriptor(
            &desc,
            Some("d1"),
            Some("p2"),
            Some("pr1"),
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
        assert_eq!(target.base_url, "http://127.0.0.1:47831");
        assert_eq!(target.doc_id.as_deref(), Some("d1"));
        assert_eq!(target.page_id.as_deref(), Some("p2"));
        assert_eq!(target.proposal_id.as_deref(), Some("pr1"));

        let err =
            RuntimeHandoffService::target_for_descriptor(&desc, None, Some("p2"), Some("pr1"))
                .err()
                .unwrap_or_else(|| unreachable!());
        assert_eq!(err.error_code(), "PAGE_REQUIRES_DOC");
    }
}
