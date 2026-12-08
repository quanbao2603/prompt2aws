//! Composition root signing-key security & explicit catalog validation tests
//! for `p2a-infrastructure::AppContainer` (`P0-1`, `P2-2`).

use std::fs;

use p2a_application::CreateFromSampleRequest;
use p2a_infrastructure::{AppContainer, AppContainerConfig, InfraError, P2aConfig};
use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken};
use p2a_security::{ApprovalTokenGuard, SecretString, APPROVAL_SIGNING_KEY_BYTES};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn sample_token(nonce: &str) -> ApprovalToken {
    ApprovalToken {
        token_id: format!("tok_{nonce}"),
        proposal_id: "prop_wiring_1".to_string(),
        action: ApprovalAction::CommitAiProposal.as_str().to_string(),
        actor: ApprovalActor::WebUser,
        document_id: "doc_wiring_1".to_string(),
        expected_revision: 1,
        topology_fingerprint: "sha256:wiring".to_string(),
        expires_at_epoch_secs: 9_999,
        nonce: nonce.to_string(),
        signature: None,
    }
}

fn unique_temp_dir(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "p2a_wiring_{label}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ))
}

#[test]
fn app_container_persists_shared_csprng_workspace_key_and_rejects_pid_forgery() -> TestResult {
    let tmp_dir = unique_temp_dir("key_test");
    let state_dir = tmp_dir.join(".prompt2aws");
    let cfg = P2aConfig {
        workspace_dir: tmp_dir.clone(),
        db_path: state_dir.join("prompt2aws.sqlite"),
        ..Default::default()
    };

    let container_server = AppContainer::build(AppContainerConfig::from_p2a_config(cfg.clone()))?;
    let key_path = state_dir.join(".approval_hmac_key");
    let key_bytes = fs::read(&key_path)?;
    assert_eq!(key_bytes.len(), APPROVAL_SIGNING_KEY_BYTES);

    // Seed a document and mint a delete-approval challenge on server container.
    let created = container_server.services.create_from_sample_create_only(
        CreateFromSampleRequest {
            sample_id: "blank".to_string(),
            document_id: Some("doc_wiring_1".to_string()),
            title: Some("Wiring Test".to_string()),
        },
        &ApprovalActor::WebUser,
        5_000,
    )?;
    let challenge = container_server.services.request_delete_document_approval(
        "doc_wiring_1",
        created.summary.document_revision,
        ApprovalActor::WebUser,
        5_000,
    )?;

    // Legacy predictable PID-derived key MUST be rejected!
    let pid_forger = ApprovalTokenGuard::new(SecretString::new(format!(
        "p2a-session-signing-key-{}",
        std::process::id()
    )));
    let mut forged = ApprovalToken {
        token_id: challenge.approval_token.token_id.clone(),
        proposal_id: challenge.proposal_id.clone(),
        action: ApprovalAction::DeleteDocument.as_str().to_string(),
        actor: ApprovalActor::WebUser,
        document_id: "doc_wiring_1".to_string(),
        expected_revision: created.summary.document_revision,
        topology_fingerprint: challenge.topology_fingerprint.clone(),
        expires_at_epoch_secs: 9_999,
        nonce: "forged_pid".to_string(),
        signature: None,
    };
    pid_forger.sign(&mut forged);
    assert!(container_server
        .services
        .delete_document_approved(
            created.summary.document_revision,
            "doc_wiring_1",
            &ApprovalActor::WebUser,
            Some(&forged),
            5_001,
        )
        .is_err());

    // Sibling process (e.g., MCP) loading the same workspace shares the exact same CSPRNG key
    // and successfully verifies + executes the server-signed challenge!
    let container_mcp = AppContainer::build(AppContainerConfig::from_p2a_config(cfg))?;
    container_mcp.services.delete_document_approved(
        created.summary.document_revision,
        "doc_wiring_1",
        &ApprovalActor::WebUser,
        Some(&challenge.approval_token),
        5_002,
    )?;

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}

#[test]
fn app_container_in_memory_generates_distinct_ephemeral_csprng_keys() -> TestResult {
    let tmp_dir = unique_temp_dir("inmem_test");
    fs::create_dir_all(&tmp_dir)?;

    let c1 = AppContainer::in_memory_with_workspace(&tmp_dir)?;
    let c2 = AppContainer::in_memory_with_workspace(&tmp_dir)?;
    let pid_forger = ApprovalTokenGuard::new(SecretString::new(format!(
        "p2a-inmem-signing-key-{}",
        std::process::id()
    )));

    let c1_doc = c1.services.create_from_sample_create_only(
        CreateFromSampleRequest {
            sample_id: "blank".to_string(),
            document_id: Some("doc_inmem_1".to_string()),
            title: Some("Inmem 1".to_string()),
        },
        &ApprovalActor::WebUser,
        5_000,
    )?;
    c2.services.create_from_sample_create_only(
        CreateFromSampleRequest {
            sample_id: "blank".to_string(),
            document_id: Some("doc_inmem_1".to_string()),
            title: Some("Inmem 2".to_string()),
        },
        &ApprovalActor::WebUser,
        5_000,
    )?;
    let c1_challenge = c1.services.request_delete_document_approval(
        "doc_inmem_1",
        c1_doc.summary.document_revision,
        ApprovalActor::WebUser,
        5_000,
    )?;
    assert!(c2
        .services
        .delete_document_approved(
            c1_doc.summary.document_revision,
            "doc_inmem_1",
            &ApprovalActor::WebUser,
            Some(&c1_challenge.approval_token),
            5_001,
        )
        .is_err());

    let mut forged = sample_token("forged_inmem_pid");
    forged.proposal_id = c1_challenge.proposal_id;
    forged.action = ApprovalAction::DeleteDocument.as_str().to_string();
    forged.document_id = "doc_inmem_1".to_string();
    forged.expected_revision = c1_doc.summary.document_revision;
    forged.topology_fingerprint = c1_challenge.topology_fingerprint;
    pid_forger.sign(&mut forged);
    assert!(c1
        .services
        .delete_document_approved(
            c1_doc.summary.document_revision,
            "doc_inmem_1",
            &ApprovalActor::WebUser,
            Some(&forged),
            5_001,
        )
        .is_err());

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}

#[test]
fn app_container_explicit_missing_or_invalid_catalog_dir_fails_hard_without_fallback() -> TestResult
{
    let tmp_dir = unique_temp_dir("explicit_catalog");
    fs::create_dir_all(&tmp_dir)?;

    // 1. Nonexistent explicit `--catalog <dir>` MUST fail with InfraError::Catalog (no embedded fallback).
    let missing_dir = tmp_dir.join("does_not_exist");
    let mut missing_cfg = AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: tmp_dir.clone(),
        catalog_dir: Some(missing_dir),
        ..Default::default()
    });
    missing_cfg.use_in_memory_db = true;
    missing_cfg.disable_os_keyring = true;

    let missing_err = match AppContainer::build(missing_cfg) {
        Ok(_) => return Err("expected missing explicit catalog dir to return InfraError".into()),
        Err(err) => err,
    };
    assert!(
        matches!(missing_err, InfraError::Catalog(_)),
        "expected InfraError::Catalog for missing dir, got: {missing_err:?}"
    );

    // 2. Existing empty explicit catalog directory (missing catalog.generated.json) MUST fail hard.
    let empty_dir = tmp_dir.join("empty_catalog");
    fs::create_dir_all(&empty_dir)?;
    let mut empty_cfg = AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: tmp_dir.clone(),
        catalog_dir: Some(empty_dir),
        ..Default::default()
    });
    empty_cfg.use_in_memory_db = true;
    empty_cfg.disable_os_keyring = true;

    let empty_err = match AppContainer::build(empty_cfg) {
        Ok(_) => return Err("expected empty explicit catalog dir to return InfraError".into()),
        Err(err) => err,
    };
    assert!(
        matches!(empty_err, InfraError::Catalog(_)),
        "expected InfraError::Catalog for empty dir, got: {empty_err:?}"
    );

    // 3. Existing directory with corrupted catalog.generated.json MUST fail hard.
    let invalid_dir = tmp_dir.join("corrupted_catalog");
    fs::create_dir_all(&invalid_dir)?;
    fs::write(
        invalid_dir.join("catalog.generated.json"),
        b"{ invalid json",
    )?;
    let mut invalid_cfg = AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: tmp_dir.clone(),
        catalog_dir: Some(invalid_dir),
        ..Default::default()
    });
    invalid_cfg.use_in_memory_db = true;
    invalid_cfg.disable_os_keyring = true;

    let invalid_err = match AppContainer::build(invalid_cfg) {
        Ok(_) => return Err("expected corrupted explicit catalog dir to return InfraError".into()),
        Err(err) => err,
    };
    assert!(
        matches!(invalid_err, InfraError::Catalog(_)),
        "expected InfraError::Catalog for invalid catalog JSON, got: {invalid_err:?}"
    );

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}
