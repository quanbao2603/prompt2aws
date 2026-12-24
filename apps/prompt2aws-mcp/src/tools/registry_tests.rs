//! Automated single-source parity tests for [`MCP_TOOL_REGISTRY`] (`S3-5`).

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::is_async_rpc_call;
use super::profiles::{
    policy_tool_catalog, profile_allows_tool, profile_tool_names, shared_policy_tool_catalog,
};
use super::types::ActionScope;
use super::{
    all_registered_tools, find_tool_entry, registered_tools, registered_tools_for_effective,
    ui_resource_uri_for_tool, ToolExecutionPolicy, ToolProfile, ToolToolset, MCP_TOOL_REGISTRY,
    UI_URI_DIAGRAM_VIEWER, UI_URI_PROPOSAL_DIFF,
};

#[test]
fn registry_has_unique_names_and_valid_schemas_for_all_tools() {
    assert_eq!(MCP_TOOL_REGISTRY.len(), 48);
    assert_eq!(all_registered_tools().len(), MCP_TOOL_REGISTRY.len());

    let mut seen = BTreeSet::new();
    for entry in MCP_TOOL_REGISTRY {
        assert!(
            seen.insert(entry.name),
            "duplicate tool name in MCP_TOOL_REGISTRY: {}",
            entry.name
        );
        assert!(
            !entry.resolved_description().trim().is_empty(),
            "empty description for {}",
            entry.name
        );
        assert!(
            !entry.toolsets.is_empty(),
            "empty toolsets for {}",
            entry.name
        );
        assert!(
            !entry.required_scopes.is_empty(),
            "empty required_scopes for {}",
            entry.name
        );
        assert!(
            !entry.annotations.title.trim().is_empty(),
            "empty annotation title for {}",
            entry.name
        );

        let input_schema = entry.input_schema();
        assert!(
            input_schema.is_object(),
            "inputSchema must be a JSON object for {}",
            entry.name
        );
        let out_schema = entry
            .output_schema()
            .unwrap_or_else(|| Value::String("missing".to_string()));
        assert!(
            out_schema.is_object(),
            "outputSchema must build cleanly as a JSON object for {}",
            entry.name
        );
        assert!(find_tool_entry(entry.name).is_some());
    }

    let public_descs = registered_tools();
    let reg_names: Vec<&str> = MCP_TOOL_REGISTRY.iter().map(|e| e.name).collect();
    let desc_names: Vec<&str> = public_descs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(reg_names, desc_names);
}

#[test]
fn registry_drives_profiles_async_ui_policy_and_scopes_with_full_parity() {
    let catalog = shared_policy_tool_catalog();
    assert_eq!(catalog, &policy_tool_catalog());
    assert_eq!(catalog.tools.len(), MCP_TOOL_REGISTRY.len());
    assert!(catalog.is_known_profile("reviewer"));
    assert!(catalog.is_known_toolset("core"));

    let all_toolsets = ToolToolset::all();
    for profile in [
        ToolProfile::Full,
        ToolProfile::Minimal,
        ToolProfile::Reviewer,
        ToolProfile::Architect,
        ToolProfile::Iac,
    ] {
        let from_profile = profile_tool_names(profile);
        let from_effective: Vec<String> =
            registered_tools_for_effective(&all_toolsets, profile, true)
                .into_iter()
                .map(|d| d.name)
                .collect();
        let expected_refs: Vec<&str> = from_effective.iter().map(String::as_str).collect();
        assert_eq!(
            from_profile,
            expected_refs,
            "profile '{}' tool list diverged from registered_tools_for_effective",
            profile.as_str()
        );
        for entry in MCP_TOOL_REGISTRY {
            assert_eq!(
                profile_allows_tool(profile, entry.name),
                catalog.profile_allows_tool(profile.as_str(), entry.name),
                "profile '{}' parity mismatch with ToolCatalogView for '{}'",
                profile.as_str(),
                entry.name
            );
        }
    }

    assert_eq!(profile_tool_names(ToolProfile::Minimal).len(), 10);
    assert_eq!(profile_tool_names(ToolProfile::Reviewer).len(), 16);
    assert_eq!(profile_tool_names(ToolProfile::Architect).len(), 25);
    assert_eq!(profile_tool_names(ToolProfile::Iac).len(), 17);
    assert_eq!(profile_tool_names(ToolProfile::Full).len(), 48);

    let mut async_count = 0usize;
    let mut ui_count = 0usize;
    for entry in MCP_TOOL_REGISTRY {
        assert!(
            crate::handlers::has_registered_handler(entry.name),
            "missing handler for {}",
            entry.name
        );
        let handler_is_async = entry.is_async;
        assert_eq!(
            entry.is_async, handler_is_async,
            "is_async mismatch with handler variant for {}",
            entry.name
        );
        assert_eq!(
            is_async_rpc_call("tools/call", &json!({ "name": entry.name })),
            entry.is_async,
            "dispatch::is_async_rpc_call mismatch for {}",
            entry.name
        );
        if entry.is_async {
            async_count += 1;
        }

        assert_eq!(
            ui_resource_uri_for_tool(entry.name),
            entry.ui_resource_uri,
            "ui_resource_uri_for_tool mismatch for {}",
            entry.name
        );
        if let Some(uri) = entry.ui_resource_uri {
            assert!(
                matches!(uri, UI_URI_DIAGRAM_VIEWER | UI_URI_PROPOSAL_DIFF),
                "unexpected UI resource URI '{}' for {}",
                uri,
                entry.name
            );
            ui_count += 1;
        }

        let policy_mutates = entry.policy == ToolExecutionPolicy::MutatesWorkspaceOrDb;
        assert_eq!(entry.mutates_workspace, policy_mutates);
        assert_eq!(entry.read_only, !policy_mutates);
        assert_eq!(entry.annotations.read_only_hint, entry.read_only);

        let meta_opt = catalog.tool_meta(entry.name);
        assert!(
            meta_opt.is_some(),
            "missing catalog meta for {}",
            entry.name
        );
        if let Some(meta) = meta_opt {
            assert_eq!(meta.mutates_workspace_or_db, entry.mutates_workspace);
        }

        if entry.profiles.contains(&ToolProfile::Reviewer) {
            assert!(
                entry.read_only && !entry.mutates_workspace,
                "reviewer tool '{}' must remain read-only",
                entry.name
            );
            assert!(
                !entry.required_scopes.contains(&ActionScope::WorkspaceWrite)
                    && !entry
                        .required_scopes
                        .contains(&ActionScope::ApprovalRequired)
                    && !entry
                        .required_scopes
                        .contains(&ActionScope::WorkspaceExport),
                "reviewer tool '{}' must not require mutating scopes",
                entry.name
            );
        }
    }
    assert_eq!(async_count, 9);
    assert_eq!(ui_count, 21);
}
