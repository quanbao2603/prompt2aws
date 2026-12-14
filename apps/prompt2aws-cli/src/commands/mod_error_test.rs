use p2a_application::ApplicationError;
use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

use super::{CliFailure, ErrorFormatArg, GlobalCliArgs};

#[test]
fn cli_failure_preserves_error_code_and_retryable_across_app_and_port_errors() {
    let rate_limited = PortError::new(
        port_error_codes::RATE_LIMITED,
        PortErrorCategory::RateLimited,
        "429 sk-proj-MustBeRedacted1234567890",
        true,
    );
    let failure = CliFailure::from_application_error(&ApplicationError::Port(rate_limited));
    assert_eq!(failure.code, 2);
    assert_eq!(failure.error_code, port_error_codes::RATE_LIMITED);
    assert!(failure.retryable);
    let line = failure.to_json_envelope_line();
    assert!(!line.contains("sk-proj-MustBeRedacted"));
    let parsed: serde_json::Value = serde_json::from_str(&line).ok().unwrap_or_default();
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["exit_code"], 2);
    assert_eq!(parsed["error_code"], port_error_codes::RATE_LIMITED);
    assert_eq!(parsed["retryable"], true);

    let cas = CliFailure::from_application_error(&ApplicationError::EditGateConflict {
        expected_revision: 1,
        actual_revision: 2,
        expected_fingerprint: "sha256:a".to_string(),
        actual_fingerprint: "sha256:b".to_string(),
    });
    assert_eq!(cas.code, 3);
    assert_eq!(cas.error_code, "APP_EDIT_GATE_CONFLICT");
    assert!(!cas.retryable);
    assert!(cas.hint.is_some());
    assert_eq!(
        cas.next_command.as_deref(),
        Some("prompt2aws docs pull <id>")
    );

    let hinted = CliFailure::runtime("missing credential")
        .with_hint("Run auth set with sk-proj-SecretHintValue1234567890")
        .with_next_command("prompt2aws auth set openai");
    let hinted_line = hinted.to_json_envelope_line();
    assert!(!hinted_line.contains("SecretHintValue1234567890"));
    let hinted_parsed: serde_json::Value =
        serde_json::from_str(&hinted_line).ok().unwrap_or_default();
    assert!(hinted_parsed["hint"].is_string());
    assert_eq!(hinted_parsed["next_command"], "prompt2aws auth set openai");

    let global = GlobalCliArgs {
        error_format: ErrorFormatArg::Json,
        ..Default::default()
    };
    assert!(global.is_json_errors());
    assert!(global.suppress_stderr_text());
}
