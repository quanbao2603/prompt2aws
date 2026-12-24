//! Comprehensive pure-core contract tests for Wave CM-3 (`C3-1`, `C3-2`, `M3-2`, `M3-3`):
//! - `.prompt2aws/mcp-policy.yaml` strict parsing, validation, globs, presets, and policy intersection
//! - `waivers.rs` reconciliation (`extract_policy_default_waivers_file`)
//! - `LoopbackRuntimeDescriptor`, `compute_workspace_id_hash`, and RFC 3986 `build_web_canvas_handoff_url`

use std::collections::BTreeSet;
use std::error::Error;

use p2a_application::{
    build_policy_preset_spec, compute_workspace_id_hash, enforce_governance_fail_on,
    export_path_matches_globs, extract_policy_default_waivers_file,
    extract_policy_default_waivers_file_with_catalog, intersect_mcp_policy_with_catalog,
    render_policy_preset_yaml, ApplicationError, GovernanceFailOn, LoopbackRuntimeDescriptor,
    McpPolicyRequest, RuntimeHandoffService, ToolCapabilityDescriptor, ToolCatalogView,
    WorkspacePolicyPreset, WorkspacePolicySpec, MAX_RUNTIME_DESCRIPTOR_BYTES,
    MAX_WORKSPACE_POLICY_BYTES, MONTHLY_BUDGET_ADVISORY_MODE, MONTHLY_BUDGET_ENFORCED,
    RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
};

const TEST_KNOWN_TOOLSETS: [&str; 5] = ["core", "workbench", "eca", "ai", "lifecycle"];
const TEST_KNOWN_PROFILES: [&str; 5] = ["full", "minimal", "reviewer", "architect", "iac"];

fn test_mcp_catalog() -> ToolCatalogView {
    let entries: Vec<(&str, &[&str], &[&str], bool)> = vec![
        (
            "p2a_list_documents",
            &["core"],
            &["minimal", "reviewer", "architect", "iac"],
            false,
        ),
        (
            "p2a_get_topology",
            &["core"],
            &["minimal", "reviewer", "architect", "iac"],
            false,
        ),
        (
            "p2a_list_pages",
            &["core"],
            &["reviewer", "architect"],
            false,
        ),
        (
            "p2a_search_catalog",
            &["core"],
            &["minimal", "architect"],
            false,
        ),
        (
            "p2a_validate_architecture",
            &["core"],
            &["minimal", "reviewer", "architect"],
            false,
        ),
        (
            "p2a_render_preview_image",
            &["core"],
            &["minimal", "reviewer", "architect"],
            false,
        ),
        (
            "p2a_create_document",
            &["workbench"],
            &["minimal", "architect"],
            true,
        ),
        (
            "p2a_propose_topology_patch",
            &["core"],
            &["minimal", "architect"],
            true,
        ),
        (
            "p2a_commit_proposal",
            &["core"],
            &["minimal", "architect", "iac"],
            true,
        ),
        (
            "p2a_export_architecture",
            &["core"],
            &["minimal", "architect"],
            true,
        ),
        (
            "p2a_get_proposal",
            &["lifecycle"],
            &["minimal", "reviewer", "architect", "iac"],
            false,
        ),
        ("p2a_list_versions", &["core"], &["reviewer"], false),
        ("p2a_diff_version", &["core"], &["reviewer"], false),
        ("p2a_get_history_status", &["core"], &["reviewer"], false),
        ("p2a_list_proposals", &["lifecycle"], &["reviewer"], false),
        (
            "p2a_review_architecture",
            &["eca"],
            &["reviewer", "architect"],
            false,
        ),
        ("p2a_evaluate_guardrails", &["eca"], &["reviewer"], false),
        (
            "p2a_estimate_pricing",
            &["workbench"],
            &["reviewer", "architect"],
            false,
        ),
        (
            "p2a_get_drift_report",
            &["eca"],
            &["reviewer", "iac"],
            false,
        ),
        ("p2a_discover_preview", &["workbench"], &["iac"], false),
        ("p2a_propose_ai_edit", &["ai"], &["architect"], true),
    ];
    let tools = entries
        .into_iter()
        .map(
            |(name, toolsets, profiles, mutates)| ToolCapabilityDescriptor {
                name: name.to_string(),
                toolsets: toolsets.iter().map(|s| (*s).to_string()).collect(),
                profiles: profiles.iter().map(|s| (*s).to_string()).collect(),
                mutates_workspace_or_db: mutates,
            },
        )
        .collect();
    ToolCatalogView::new(TEST_KNOWN_TOOLSETS, TEST_KNOWN_PROFILES, "full", tools)
}

type TestResult = Result<(), Box<dyn Error>>;

fn assert_invalid_code<T: std::fmt::Debug>(
    res: Result<T, ApplicationError>,
    expected_code: &str,
) -> Result<(), Box<dyn Error>> {
    match res {
        Err(ApplicationError::InvalidInput { code, .. }) => {
            assert_eq!(code, expected_code, "unexpected error code: {code}");
            Ok(())
        }
        other => Err(format!("expected InvalidInput({expected_code}), got {other:?}").into()),
    }
}

#[test]
fn workspace_policy_strict_parsing_rejects_duplicates_unknowns_and_traversals() -> TestResult {
    let catalog = test_mcp_catalog();
    // 1. Valid minimal & full policies parse cleanly and mark budget strictly advisory.
    let valid = r#"
schema_version: 1
mcp:
  enforce_read_only: true
  allowed_toolsets:
    - core
    - eca
  allowed_profiles:
    - reviewer
  denied_tools:
    - p2a_discover_preview
  allowed_export_globs:
    - docs/diagrams/**
governance:
  default_waivers_file: .prompt2aws/waivers.yaml
  monthly_budget_usd: 250.0
  fail_on: high
  fail_on_expired_waivers: true
cli:
  default_profile: reviewer
  use_workspace_policy_by_default: true
"#;
    let spec = WorkspacePolicySpec::parse_yaml_with_catalog(valid, Some(&catalog))?;
    assert_eq!(spec.schema_version, 1);
    assert!(spec.mcp.enforce_read_only);
    assert_eq!(
        spec.governance.default_waivers_file.as_deref(),
        Some(".prompt2aws/waivers.yaml")
    );
    assert_eq!(spec.governance.monthly_budget_usd, Some(250.0));
    assert!(!spec.is_monthly_budget_enforced());
    const {
        assert!(!MONTHLY_BUDGET_ENFORCED);
    }
    assert_eq!(MONTHLY_BUDGET_ADVISORY_MODE, "advisory_only");
    assert!(spec
        .monthly_budget_advisory_note()
        .is_some_and(|n| n.contains("advisory")));
    assert_eq!(spec.governance.fail_on, Some(GovernanceFailOn::High));
    assert_eq!(spec.cli.default_profile.as_deref(), Some("reviewer"));

    // 2. Reject empty, oversized, NUL, non-mapping root, missing/unsupported schema_version.
    assert!(WorkspacePolicySpec::parse_yaml_with_catalog("", Some(&catalog)).is_err());
    assert!(
        WorkspacePolicySpec::parse_yaml_with_catalog("- core\n- eca\n", Some(&catalog)).is_err()
    );
    assert!(
        WorkspacePolicySpec::parse_yaml_with_catalog("schema_version: 1\0", Some(&catalog))
            .is_err()
    );
    assert!(WorkspacePolicySpec::parse_yaml_with_catalog(
        "mcp:\n  enforce_read_only: true\n",
        Some(&catalog),
    )
    .is_err());
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog("schema_version: 2\n", Some(&catalog)),
        "UNSUPPORTED_POLICY_SCHEMA_VERSION",
    )?;
    let oversized = "a".repeat(MAX_WORKSPACE_POLICY_BYTES + 1);
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(&oversized, Some(&catalog)),
        "POLICY_FILE_TOO_LARGE",
    )?;

    // 3. Reject duplicate YAML keys at root AND inside nested sections!
    for dup_yaml in [
        "schema_version: 1\nschema_version: 1\n",
        "schema_version: 1\nmcp:\n  enforce_read_only: true\n  enforce_read_only: false\n",
        "schema_version: 1\ngovernance:\n  fail_on: high\n  fail_on: low\n",
        "schema_version: 1\ncli:\n  default_profile: full\n  default_profile: reviewer\n",
    ] {
        assert!(
            WorkspacePolicySpec::parse_yaml_with_catalog(dup_yaml, Some(&catalog)).is_err(),
            "duplicate YAML keys must fail: {dup_yaml}"
        );
    }

    // 4. Reject unknown fields at root and nested sections.
    for unknown_field_yaml in [
        "schema_version: 1\nextra_top: true\n",
        "schema_version: 1\nmcp:\n  unknown_mcp_opt: 1\n",
        "schema_version: 1\ngovernance:\n  unknown_gov_opt: 1\n",
        "schema_version: 1\ncli:\n  unknown_cli_opt: 1\n",
    ] {
        assert!(
            WorkspacePolicySpec::parse_yaml_with_catalog(unknown_field_yaml, Some(&catalog))
                .is_err(),
            "unknown field must fail: {unknown_field_yaml}"
        );
    }

    // 5. Reject unknown/duplicate toolsets, profiles, and tools, plus contradictory cli.default_profile.
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\nmcp:\n  allowed_toolsets: [all]\n",
            Some(&catalog),
        ),
        "UNKNOWN_POLICY_TOOLSET",
    )?;
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\nmcp:\n  allowed_toolsets: [core, core]\n",
            Some(&catalog),
        ),
        "DUPLICATE_POLICY_TOOLSET",
    )?;
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\nmcp:\n  allowed_profiles: [superuser]\n",
            Some(&catalog),
        ),
        "UNKNOWN_POLICY_PROFILE",
    )?;
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\nmcp:\n  allowed_profiles: [reviewer, reviewer]\n",
            Some(&catalog),
        ),
        "DUPLICATE_POLICY_PROFILE",
    )?;
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\ncli:\n  default_profile: invalid\n",
            Some(&catalog),
        ),
        "UNKNOWN_POLICY_PROFILE",
    )?;
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\nmcp:\n  allowed_profiles: [reviewer]\ncli:\n  default_profile: architect\n",
            Some(&catalog),
        ),
        "CONFLICTING_POLICY_PROFILE",
    )?;
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\nmcp:\n  denied_tools: [p2a_self_approve]\n",
            Some(&catalog),
        ),
        "UNKNOWN_POLICY_TOOL",
    )?;
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\nmcp:\n  denied_tools: [p2a_list_documents, p2a_list_documents]\n",
            Some(&catalog),
        ),
        "DUPLICATE_POLICY_DENIED_TOOL",
    )?;

    // 6. Reject negative/NaN/Inf budget, invalid fail_on, and unsafe waivers path.
    assert_invalid_code(
        WorkspacePolicySpec::parse_yaml_with_catalog(
            "schema_version: 1\ngovernance:\n  monthly_budget_usd: -5.0\n",
            Some(&catalog),
        ),
        "INVALID_POLICY_BUDGET",
    )?;
    assert!(WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: .nan\n",
        Some(&catalog),
    )
    .is_err());
    assert!(WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\ngovernance:\n  fail_on: urgent\n",
        Some(&catalog),
    )
    .is_err());
    for bad_waivers in [
        "../outside.yaml",
        "/etc/waivers.yaml",
        r"\\server\share\waivers.yaml",
        r"C:\waivers.yaml",
        "~/waivers.yaml",
        "docs/*.yaml",
        "docs/",
    ] {
        let yaml =
            format!("schema_version: 1\ngovernance:\n  default_waivers_file: \"{bad_waivers}\"\n");
        assert!(
            WorkspacePolicySpec::parse_yaml_with_catalog(&yaml, Some(&catalog)).is_err(),
            "bad waivers path must fail: {bad_waivers}"
        );
    }

    Ok(())
}

#[test]
fn workspace_policy_globs_validate_patterns_and_block_escapes() -> TestResult {
    let globs = vec![
        "docs/diagrams/**".to_string(),
        "exports/arch-[0-9]?.svg".to_string(),
        "nested/**/diagram.png".to_string(),
    ];
    assert!(export_path_matches_globs("docs/diagrams/vpc.svg", &globs)?);
    assert!(export_path_matches_globs(
        "docs/diagrams/prod/us-east-1/vpc.png",
        &globs
    )?);
    assert!(export_path_matches_globs(
        "./docs\\diagrams\\vpc.svg",
        &globs
    )?);
    assert!(export_path_matches_globs("exports/arch-1a.svg", &globs)?);
    assert!(export_path_matches_globs("nested/diagram.png", &globs)?);
    assert!(export_path_matches_globs("nested/a/b/diagram.png", &globs)?);

    assert!(!export_path_matches_globs("docs/diagrams", &globs)?);
    assert!(!export_path_matches_globs("docs/diagrams2/a.svg", &globs)?);
    assert!(!export_path_matches_globs("exports/arch-123.svg", &globs)?);
    assert!(!export_path_matches_globs("docs/diagrams/a.svg", &[])?);

    // Unsafe candidate paths must return Err.
    for bad_path in [
        "../docs/diagrams/a.svg",
        "docs/diagrams/../../evil.svg",
        "/docs/diagrams/a.svg",
        r"\\server\share\a.svg",
        r"C:\docs\diagrams\a.svg",
        "~/docs/diagrams/a.svg",
        "docs/diagrams/",
        "",
    ] {
        assert!(
            export_path_matches_globs(bad_path, &globs).is_err(),
            "unsafe export path must be rejected: {bad_path}"
        );
    }

    // Invalid/traversal glob definitions must return Err.
    for bad_glob in [
        "../outside/*",
        "docs/../../etc/*",
        "/tmp/**",
        r"\\server\share\*",
        r"docs\diagrams\**",
        "C:/exports/*",
        "~/exports/**",
        "docs//a.svg",
        "docs/",
        "docs/**.svg",
        "docs/*.{svg,png}",
        "docs/[unclosed",
        "",
    ] {
        assert!(
            export_path_matches_globs("docs/a.svg", &[bad_glob.to_string()]).is_err(),
            "invalid glob must be rejected: {bad_glob}"
        );
    }

    Ok(())
}

#[test]
fn intersect_mcp_policy_enforces_fail_closed_ceilings_and_presets() -> TestResult {
    let catalog = test_mcp_catalog();
    let expected_total = catalog.tools.len();
    let reviewer_count = catalog
        .tools
        .iter()
        .filter(|t| t.profiles.contains("reviewer"))
        .count();

    // 1. Absent policy preserves caller settings cleanly.
    let eff_none = intersect_mcp_policy_with_catalog(
        &McpPolicyRequest::unrestricted_for(&catalog),
        None,
        &catalog,
    )?;
    assert!(!eff_none.policy_applied);
    assert!(!eff_none.read_only);
    assert!(eff_none.allow_mutations);
    assert_eq!(eff_none.effective_tools.len(), expected_total);
    assert_eq!(eff_none.allowed_export_globs, None);
    assert_eq!(
        eff_none.check_export_path("any/path/out.svg")?,
        "any/path/out.svg"
    );

    // 2. Policy enforces read-only, narrows `full` -> `reviewer`, intersects toolsets, unions denied tools, checks export globs.
    let policy = WorkspacePolicySpec::parse_yaml_with_catalog(
        r#"
schema_version: 1
mcp:
  enforce_read_only: true
  allowed_toolsets:
    - core
    - eca
  allowed_profiles:
    - reviewer
  denied_tools:
    - p2a_list_pages
  allowed_export_globs:
    - docs/diagrams/**
governance:
  default_waivers_file: .prompt2aws/waivers.yaml
  monthly_budget_usd: 100.0
  fail_on: high
  fail_on_expired_waivers: true
"#,
        Some(&catalog),
    )?;
    let req = McpPolicyRequest {
        read_only: false,
        profile: "full".to_string(),
        toolsets: ["core", "eca", "ai"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        denied_tools: BTreeSet::from(["p2a_diff_version".to_string()]),
    };
    let eff = intersect_mcp_policy_with_catalog(&req, Some(&policy), &catalog)?;
    assert!(eff.policy_applied);
    assert!(eff.read_only);
    assert!(!eff.allow_mutations);
    assert!(eff.monthly_budget_advisory_only);
    assert!(!eff.monthly_budget_enforced);
    assert_eq!(
        eff.allowed_toolsets,
        ["core", "eca"].into_iter().map(str::to_string).collect()
    );
    assert_eq!(
        eff.allowed_profiles,
        BTreeSet::from(["reviewer".to_string()])
    );
    assert!(!eff.is_tool_visible("p2a_list_pages"));
    assert!(!eff.is_tool_visible("p2a_diff_version"));
    assert!(!eff.is_tool_visible("p2a_estimate_pricing")); // workbench excluded by toolset intersection
    assert!(!eff.is_tool_visible("p2a_create_document")); // excluded by reviewer profile
    assert!(eff.is_tool_callable("p2a_review_architecture"));
    assert!(eff.is_tool_callable("p2a_list_documents"));
    assert_eq!(eff.governance_fail_on, Some(GovernanceFailOn::High));
    assert!(eff.fail_on_expired_waivers);
    assert_eq!(
        eff.check_export_path("docs/diagrams/prod.svg")?,
        "docs/diagrams/prod.svg"
    );
    assert_invalid_code(eff.check_export_path("out.svg"), "PATH_POLICY_BLOCKED")?;

    // 3. Explicit profile outside policy.allowed_profiles fails closed.
    let bad_prof_req = McpPolicyRequest {
        read_only: false,
        profile: "architect".to_string(),
        toolsets: TEST_KNOWN_TOOLSETS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        denied_tools: BTreeSet::new(),
    };
    assert_invalid_code(
        intersect_mcp_policy_with_catalog(&bad_prof_req, Some(&policy), &catalog),
        "POLICY_PROFILE_DENIED",
    )?;

    // 4. Empty allowlist or disjoint toolsets fail closed.
    let empty_ts_policy = WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\nmcp:\n  allowed_toolsets: []\n",
        Some(&catalog),
    )?;
    assert_invalid_code(
        intersect_mcp_policy_with_catalog(
            &McpPolicyRequest::unrestricted_for(&catalog),
            Some(&empty_ts_policy),
            &catalog,
        ),
        "POLICY_INTERSECTION_EMPTY",
    )?;
    let empty_prof_policy = WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\nmcp:\n  allowed_profiles: []\n",
        Some(&catalog),
    )?;
    assert_invalid_code(
        intersect_mcp_policy_with_catalog(
            &McpPolicyRequest::unrestricted_for(&catalog),
            Some(&empty_prof_policy),
            &catalog,
        ),
        "POLICY_INTERSECTION_EMPTY",
    )?;
    let disjoint_req = McpPolicyRequest {
        read_only: false,
        profile: "full".to_string(),
        toolsets: BTreeSet::from(["ai".to_string()]),
        denied_tools: BTreeSet::new(),
    };
    assert_invalid_code(
        intersect_mcp_policy_with_catalog(&disjoint_req, Some(&policy), &catalog),
        "POLICY_INTERSECTION_EMPTY",
    )?;

    // 5. CLI read_only=true cannot be relaxed by policy enforce_read_only=false.
    let permissive_policy = WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\nmcp:\n  enforce_read_only: false\n",
        Some(&catalog),
    )?;
    let ro_req = McpPolicyRequest {
        read_only: true,
        profile: "minimal".to_string(),
        toolsets: TEST_KNOWN_TOOLSETS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        denied_tools: BTreeSet::new(),
    };
    let eff_ro = intersect_mcp_policy_with_catalog(&ro_req, Some(&permissive_policy), &catalog)?;
    assert!(eff_ro.read_only);
    assert!(!eff_ro.allow_mutations);
    assert!(eff_ro.is_tool_visible("p2a_create_document"));
    assert!(!eff_ro.is_tool_callable("p2a_create_document"));
    assert!(eff_ro.is_tool_callable("p2a_list_documents"));

    // 6. governance.fail_on ceiling checks.
    assert_eq!(
        enforce_governance_fail_on(None, Some(GovernanceFailOn::High))?,
        GovernanceFailOn::High
    );
    assert_eq!(
        enforce_governance_fail_on(Some(GovernanceFailOn::Low), Some(GovernanceFailOn::High))?,
        GovernanceFailOn::Low
    );
    assert_invalid_code(
        enforce_governance_fail_on(
            Some(GovernanceFailOn::Critical),
            Some(GovernanceFailOn::High),
        ),
        "POLICY_FAIL_ON_DOWNGRADE",
    )?;
    assert_invalid_code(
        enforce_governance_fail_on(Some(GovernanceFailOn::None), Some(GovernanceFailOn::High)),
        "POLICY_FAIL_ON_DOWNGRADE",
    )?;

    // 7. Presets render valid YAML that round-trips cleanly and satisfies strict/balanced contracts.
    for preset in [
        WorkspacePolicyPreset::StrictReadonly,
        WorkspacePolicyPreset::CiBalanced,
    ] {
        let yaml = render_policy_preset_yaml(preset, &catalog)?;
        let parsed = WorkspacePolicySpec::parse_yaml_with_catalog(&yaml, Some(&catalog))?;
        assert_eq!(parsed, build_policy_preset_spec(preset, &catalog));
        let eff_preset = intersect_mcp_policy_with_catalog(
            &McpPolicyRequest::unrestricted_for(&catalog),
            Some(&parsed),
            &catalog,
        )?;
        match preset {
            WorkspacePolicyPreset::StrictReadonly => {
                assert!(eff_preset.read_only);
                assert_eq!(eff_preset.effective_tools.len(), reviewer_count);
                assert_invalid_code(
                    eff_preset.check_export_path("docs/diagrams/a.svg"),
                    "PATH_POLICY_BLOCKED",
                )?;
            }
            WorkspacePolicyPreset::CiBalanced => {
                assert!(!eff_preset.read_only);
                assert_eq!(eff_preset.effective_tools.len(), expected_total);
                assert_eq!(
                    eff_preset.check_export_path("docs/diagrams/a.svg")?,
                    "docs/diagrams/a.svg"
                );
                assert_invalid_code(
                    eff_preset.check_export_path("outside/a.svg"),
                    "PATH_POLICY_BLOCKED",
                )?;
            }
        }
    }

    Ok(())
}

#[test]
fn waivers_extract_policy_default_waivers_file_reconciles_with_workspace_policy() -> TestResult {
    let catalog = test_mcp_catalog();
    let ok = extract_policy_default_waivers_file(
        "schema_version: 1\ngovernance:\n  default_waivers_file: .prompt2aws/waivers.yaml\n",
    )?;
    assert_eq!(ok.as_deref(), Some(".prompt2aws/waivers.yaml"));

    let none = extract_policy_default_waivers_file(
        "schema_version: 1\nmcp:\n  enforce_read_only: true\n",
    )?;
    assert_eq!(none, None);

    assert!(extract_policy_default_waivers_file(
        "schema_version: 1\ngovernance:\n  default_waivers_file: ../outside.yaml\n"
    )
    .is_err());
    assert!(extract_policy_default_waivers_file("schema_version: 99\n").is_err());
    assert!(extract_policy_default_waivers_file_with_catalog(
        "schema_version: 1\nmcp:\n  allowed_toolsets: [bogus]\n",
        Some(&catalog),
    )
    .is_err());
    Ok(())
}

#[test]
fn runtime_descriptor_validation_hash_and_rfc3986_handoff_url() -> TestResult {
    let ws_hash_a = compute_workspace_id_hash(r"\\?\D:\Project\prompt2aws\");
    let ws_hash_b = compute_workspace_id_hash("d:/Project/prompt2aws");
    assert_eq!(ws_hash_a, ws_hash_b);
    assert_eq!(ws_hash_a.len(), 64);

    let linux_a = compute_workspace_id_hash("/tmp/Workspace/");
    let linux_b = compute_workspace_id_hash("/tmp/Workspace");
    let linux_c = compute_workspace_id_hash("/tmp/workspace");
    assert_eq!(linux_a, linux_b);
    assert_ne!(linux_a, linux_c);

    let desc = LoopbackRuntimeDescriptor::new(
        ws_hash_a.clone(),
        4242,
        "inst-01_abc".to_string(),
        "127.0.0.1".to_string(),
        47831,
        false,
        1_700_000_000,
    )?;
    assert_eq!(desc.web_url, "http://127.0.0.1:47831");
    assert_eq!(RUNTIME_DESCRIPTOR_LIVENESS_STATUS, "liveness_unverified");

    let json = desc.to_pretty_json()?;
    let roundtrip = LoopbackRuntimeDescriptor::parse_json(&json)?;
    assert_eq!(roundtrip, desc);

    // Accepts `started_at` JSON alias as well while strictly rejecting unknown/secret fields.
    let alias_json = format!(
        r#"{{
  "schema_version": 1,
  "workspace_id": "{ws_hash_a}",
  "pid": 4242,
  "instance_id": "srv-1",
  "host": "::1",
  "port": 47831,
  "web_url": "http://[::1]:47831",
  "mcp_http_enabled": true,
  "started_at": 1700000000
}}"#
    );
    let ipv6_desc = LoopbackRuntimeDescriptor::parse_json(&alias_json)?;
    assert_eq!(ipv6_desc.started_at_epoch_secs, 1_700_000_000);
    assert!(ipv6_desc.mcp_http_enabled);

    // Reject secret/token smuggling and unknown fields (`deny_unknown_fields`).
    let secret_json = format!(
        r#"{{
  "schema_version": 1,
  "workspace_id": "{ws_hash_a}",
  "pid": 4242,
  "instance_id": "srv-1",
  "host": "127.0.0.1",
  "port": 47831,
  "web_url": "http://127.0.0.1:47831",
  "mcp_http_enabled": false,
  "started_at_epoch_secs": 1700000000,
  "mcp_http_token": "secret-should-fail"
}}"#
    );
    assert_invalid_code(
        LoopbackRuntimeDescriptor::parse_json(&secret_json),
        "INVALID_RUNTIME_DESCRIPTOR",
    )?;

    // Reject non-loopback hosts, port 0, bad schema version, oversized JSON, and spoofed web_url.
    for bad_host in ["192.168.1.50", "0.0.0.0", "::", "localhost", "evil.local"] {
        let mut d = desc.clone();
        d.host = bad_host.to_string();
        assert_invalid_code(d.validate(), "RUNTIME_DESCRIPTOR_HOST_REJECTED")?;
    }
    let mut bad_port = desc.clone();
    bad_port.port = 0;
    assert_invalid_code(bad_port.validate(), "INVALID_RUNTIME_DESCRIPTOR")?;

    let mut bad_ver = desc.clone();
    bad_ver.schema_version = 2;
    assert_invalid_code(bad_ver.validate(), "UNSUPPORTED_RUNTIME_DESCRIPTOR_VERSION")?;

    let mut spoofed_url = desc.clone();
    spoofed_url.web_url = "https://evil.example:47831".to_string();
    assert_invalid_code(spoofed_url.validate(), "INVALID_RUNTIME_DESCRIPTOR")?;

    let too_big = " ".repeat(MAX_RUNTIME_DESCRIPTOR_BYTES + 1);
    assert_invalid_code(
        LoopbackRuntimeDescriptor::parse_json(&too_big),
        "RUNTIME_DESCRIPTOR_TOO_LARGE",
    )?;

    // Core WebHandoffTarget validation and injection/secret defense via RuntimeHandoffService.
    let target =
        RuntimeHandoffService::target_for_descriptor(&desc, Some("doc_1"), None, Some("prop_2"))?;
    assert_eq!(target.base_url, "http://127.0.0.1:47831");
    assert_eq!(target.doc_id.as_deref(), Some("doc_1"));
    assert_eq!(target.proposal_id.as_deref(), Some("prop_2"));

    let ipv6_target = RuntimeHandoffService::target_for_descriptor(
        &ipv6_desc,
        Some("doc/a b&proposal=evil"),
        Some("p2/sub"),
        None,
    )?;
    assert_eq!(ipv6_target.base_url, "http://[::1]:47831");
    assert_eq!(ipv6_target.doc_id.as_deref(), Some("doc/a b&proposal=evil"));
    assert_eq!(ipv6_target.page_id.as_deref(), Some("p2/sub"));

    assert_invalid_code(
        RuntimeHandoffService::target_for_descriptor(
            &desc,
            Some("sk-proj-SecretValue1234567890"),
            None,
            None,
        ),
        "INVALID_HANDOFF_ID",
    )?;
    assert_invalid_code(
        RuntimeHandoffService::target_for_descriptor(&desc, Some("   "), None, None),
        "INVALID_HANDOFF_ID",
    )?;

    Ok(())
}
