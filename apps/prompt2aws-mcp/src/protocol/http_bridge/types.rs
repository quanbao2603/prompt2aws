//! Configuration, request, response, and rejection DTOs for [`crate::protocol::McpHttpBridge`].

use std::collections::BTreeSet;
use std::path::PathBuf;

use p2a_application::LoopbackRuntimeDescriptor;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::era::{DEFAULT_DEADLINE_SECS, DEFAULT_MAX_ACTIVE};
use crate::tools::{ToolProfile, ToolToolset};

/// Configuration for [`crate::protocol::McpHttpBridge`] bound inside `prompt2aws-server` (`M3-3`).
#[derive(Debug, Clone)]
pub struct McpHttpConfig {
    pub workspace_root: PathBuf,
    pub read_only: bool,
    pub enabled_toolsets: BTreeSet<ToolToolset>,
    pub tool_profile: ToolProfile,
    pub enable_mcp_apps: bool,
    pub enable_mcp_http_legacy: bool,
    pub deadline_secs: u64,
    pub max_concurrent_requests: usize,
    pub runtime_descriptor: Option<LoopbackRuntimeDescriptor>,
}

impl McpHttpConfig {
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            read_only: false,
            enabled_toolsets: ToolToolset::all(),
            tool_profile: ToolProfile::Full,
            enable_mcp_apps: false,
            enable_mcp_http_legacy: false,
            deadline_secs: DEFAULT_DEADLINE_SECS,
            max_concurrent_requests: DEFAULT_MAX_ACTIVE,
            runtime_descriptor: None,
        }
    }
}

impl Default for McpHttpConfig {
    fn default() -> Self {
        Self::new(".")
    }
}

/// Framework-agnostic HTTP `POST /mcp` request input passed from `prompt2aws-server`.
#[derive(Debug, Clone, Default)]
pub struct McpHttpRequest {
    pub body: Vec<u8>,
    pub content_type: Option<String>,
    pub accept: Option<String>,
    pub mcp_protocol_version: Option<String>,
    pub mcp_method: Option<String>,
    pub mcp_name: Option<String>,
    pub mcp_session_id: Option<String>,
    pub client_label: Option<String>,
}

/// Framework-agnostic HTTP `GET /mcp` SSE stream request (opt-in legacy mode only).
#[derive(Debug, Clone, Default)]
pub struct McpHttpSseRequest {
    pub accept: Option<String>,
    pub mcp_protocol_version: Option<String>,
    pub mcp_session_id: Option<String>,
    pub client_label: Option<String>,
}

/// Single SSE frame emitted by [`McpHttpResponse::SseStream`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHttpSseItem {
    pub event: &'static str,
    pub data: String,
}

/// Successful HTTP `/mcp` outcome mapped to HTTP 202, JSON 200, or SSE 200 by the server.
#[derive(Debug)]
pub enum McpHttpResponse {
    AcceptedNotification,
    Json(Value),
    SseStream(mpsc::Receiver<McpHttpSseItem>),
    LegacySessionAccepted {
        session_id: String,
    },
    LegacySessionJson {
        value: Value,
        session_id: String,
    },
    LegacySseStream {
        rx: mpsc::Receiver<McpHttpSseItem>,
        session_id: String,
    },
}

/// Pre-JSON-RPC HTTP status rejection (400/404/405/406/409/413/415/429).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHttpRejection {
    pub status_code: u16,
    pub code: String,
    pub message: String,
}
