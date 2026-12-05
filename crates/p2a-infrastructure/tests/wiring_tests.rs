//! Composition root signing-key security & explicit catalog validation tests
//! for `p2a-infrastructure::AppContainer` (`P0-1`, `P2-2`).

use std::fs;

use p2a_infrastructure::{AppContainer, AppContainerConfig, InfraError, P2aConfig};
use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort};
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

    // Sibling process (e.g., MCP) loading the same workspace shares the exact same CSPRNG key.
    let container_mcp = AppContainer::build(AppContainerConfig::from_p2a_config(cfg))?;
    let verifier_server: &dyn ApprovalTokenVerifierPort =
        container_server.services.approval_verifier.as_ref();
    let verifier_mcp: &dyn ApprovalTokenVerifierPort =
        container_mcp.services.approval_verifier.as_ref();
    let mut tok = sample_token("shared_1");
    verifier_server.sign_token(&mut tok)?;
    verifier_mcp.verify_and_consume(
        &tok,
        "prop_wiring_1",
        ApprovalAction::CommitAiProposal,
        &ApprovalActor::WebUser,
        "doc_wiring_1",
        1,
        "sha256:wiring",
        5_000,
    )?;

    // Legacy predictable PID-derived key MUST be rejected!
    let pid_forger = ApprovalTokenGuard::new(SecretString::new(format!(
        "p2a-session-signing-key-{}",
        std::process::id()
    )));
    let mut forged = sample_token("forged_pid");
    pid_forger.sign(&mut forged);
    assert!(verifier_server
        .verify_and_consume(
            &forged,
            "prop_wiring_1",
            ApprovalAction::CommitAiProposal,
            &ApprovalActor::WebUser,
            "doc_wiring_1",
            1,
            "sha256:wiring",
            5_000,
        )
        .is_err());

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

    let v1: &dyn ApprovalTokenVerifierPort = c1.services.approval_verifier.as_ref();
    let v2: &dyn ApprovalTokenVerifierPort = c2.services.approval_verifier.as_ref();

    let mut tok = sample_token("ephemeral_1");
    v1.sign_token(&mut tok)?;
    assert!(v2
        .verify_and_consume(
            &tok,
            "prop_wiring_1",
            ApprovalAction::CommitAiProposal,
            &ApprovalActor::WebUser,
            "doc_wiring_1",
            1,
            "sha256:wiring",
            5_000,
        )
        .is_err());

    let mut forged = sample_token("forged_inmem_pid");
    pid_forger.sign(&mut forged);
    assert!(v1
        .verify_and_consume(
            &forged,
            "prop_wiring_1",
            ApprovalAction::CommitAiProposal,
            &ApprovalActor::WebUser,
            "doc_wiring_1",
            1,
            "sha256:wiring",
            5_000,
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
