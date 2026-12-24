//! Shared CLI document loading, structured output emission, and cooperative async cancellation/progress (`CLI-3`).

use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use p2a_ai::{AiProgressEvent, AiProgressSink, AiProgressStage};
use p2a_application::{redact_chat_text, AiProposalPreview, ApplicationError, ExportOutput};
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use p2a_schema::{ArchitectureDocument, ValidationReport};

use crate::cli_types::{CliFailure, GlobalCliArgs};
use crate::commands::input::{load_document_from_path, load_document_from_target, InputTarget};
use crate::composition_builders::{
    build_read_only_runtime, CliDbState, CliReadAccess, CliWorkspaceReadAccess,
};

const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(120);

pub fn load_document(path: &Path) -> Result<ArchitectureDocument, CliFailure> {
    load_document_from_path(path)
}

/// Loads an `ArchitectureDocument` from `FILE`, `-` (bounded stdin), or `--doc ID` (`ReadExisting`).
pub fn load_document_with_global(
    target: InputTarget<'_>,
    global: &GlobalCliArgs,
) -> Result<ArchitectureDocument, CliFailure> {
    match target {
        InputTarget::File(_) | InputTarget::Stdin => load_document_from_target(target),
        InputTarget::Doc(id) => {
            let ro = build_read_only_runtime(global)?;
            match ro.db_state() {
                CliDbState::Ready { .. } | CliDbState::InMemory => {}
                CliDbState::NotInitialized => {
                    return Err(CliFailure::runtime(format!(
                        "document '{id}' not found (workspace database not initialized)"
                    )));
                }
                CliDbState::MigrationRequired { current, expected } => {
                    return Err(CliFailure::runtime(format!(
                        "database schema v{current} requires migration to v{expected}"
                    )));
                }
                CliDbState::FutureMigration { current, expected } => {
                    return Err(CliFailure::runtime(format!(
                        "database schema v{current} is newer than supported v{expected}"
                    )));
                }
            }
            ro.workspace_read_services()
                .open_document(id)
                .map_err(|err| CliFailure::from_application_error(&err))?
                .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))
        }
    }
}

pub(crate) fn check_read_existing_db_ready(
    runtime: &dyn CliWorkspaceReadAccess,
) -> Result<bool, CliFailure> {
    match runtime.db_state() {
        CliDbState::Ready { .. } | CliDbState::InMemory => Ok(true),
        CliDbState::NotInitialized => Ok(false),
        CliDbState::MigrationRequired { current, expected } => Err(CliFailure::runtime(format!(
            "database schema v{current} requires migration to v{expected}"
        ))),
        CliDbState::FutureMigration { current, expected } => Err(CliFailure::runtime(format!(
            "database schema v{current} is newer than supported v{expected}"
        ))),
    }
}

pub(crate) fn validate_against_runtime(
    runtime: &dyn CliReadAccess,
    doc: &ArchitectureDocument,
    strict_aws: bool,
) -> ValidationReport {
    runtime
        .read_services()
        .validate_document(doc, strict_aws, true)
}

/// Prints text export formats to stdout or rejects binary formats lacking `--out`.
pub fn emit_output_stdout(output: &ExportOutput) -> Result<(), CliFailure> {
    match output.as_str() {
        Ok(text) => {
            print!("{text}");
            Ok(())
        }
        Err(_) => Err(CliFailure::runtime(format!(
            "{} output is binary; pass --out <path>",
            output.format
        ))),
    }
}

pub fn print_proposal_diagnostics(preview: &AiProposalPreview, quiet: bool) {
    if quiet {
        return;
    }
    if let Some(diff) = &preview.diff {
        eprintln!(
            "AI Proposal [{}]: {}",
            preview.provenance.proposal_id, diff.patch_summary
        );
        for line in &diff.bullet_lines {
            eprintln!("  {line}");
        }
    }
    for issue in &preview.validation.issues {
        eprintln!(
            "{:?} [{}] @ {}: {}",
            issue.severity, issue.code, issue.path, issue.message
        );
    }
}

pub fn build_ai_starter_document(document_id: &str, page_id: &str) -> ArchitectureDocument {
    let starter = ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: p2a_schema::DocumentMeta {
            id: document_id.to_string(),
            title: "Generated AWS Architecture".to_string(),
            description: Some("Generated via prompt2aws semantic AI engine".to_string()),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["ai-generated".to_string()],
        },
        pages: vec![p2a_schema::ArchitecturePage {
            id: page_id.to_string(),
            name: "Main Architecture".to_string(),
            direction: p2a_schema::FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: p2a_schema::Topology::default(),
            layout_overrides: p2a_schema::layout::LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: std::collections::BTreeMap::new(),
    };
    p2a_schema::canonicalize_document(&starter)
}

/// Redacted, rate-limited stderr progress sink suppressed by `--quiet` / `-q`.
pub struct StderrProgressSink {
    quiet: bool,
    last_emit: Mutex<Option<Instant>>,
}

impl StderrProgressSink {
    pub fn new(quiet: bool) -> Self {
        Self {
            quiet,
            last_emit: Mutex::new(None),
        }
    }
}

impl AiProgressSink for StderrProgressSink {
    fn on_progress(&self, event: AiProgressEvent) {
        if self.quiet {
            return;
        }
        let always_emit = matches!(
            event.stage,
            AiProgressStage::RetryingProvider | AiProgressStage::Ready | AiProgressStage::Failed
        );
        if !always_emit {
            let now = Instant::now();
            let mut guard = self.last_emit.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = *guard {
                if now.duration_since(prev) < PROGRESS_MIN_INTERVAL {
                    return;
                }
            }
            *guard = Some(now);
        }
        let clean_msg = redact_chat_text(&event.message);
        let stage_name = match event.stage {
            AiProgressStage::CallingProvider => "calling_provider",
            AiProgressStage::RetryingProvider => "retrying_provider",
            AiProgressStage::AnalyzingSpec => "analyzing_spec",
            AiProgressStage::DecomposingBlueprint => "decomposing_blueprint",
            AiProgressStage::SynthesizingPage => "synthesizing_page",
            AiProgressStage::AuditingCoverage => "auditing_coverage",
            AiProgressStage::Parsing => "parsing",
            AiProgressStage::Validating => "validating",
            AiProgressStage::SelfHealing => "self_healing",
            AiProgressStage::RenderingPreview => "rendering_preview",
            AiProgressStage::Ready => "ready",
            AiProgressStage::Failed => "failed",
        };
        if let Some(retry) = &event.retry {
            eprintln!(
                "[ai:{}] {} (round {}/{}, attempt {}/{}, delay={}ms): {}",
                event.provider,
                stage_name,
                event.round,
                event.max_rounds,
                retry.attempt,
                retry.max_attempts,
                retry.delay_ms,
                clean_msg
            );
        } else {
            eprintln!(
                "[ai:{}] {} (round {}/{}): {}",
                event.provider, stage_name, event.round, event.max_rounds, clean_msg
            );
        }
    }
}

/// Runs an async application future with cooperative Ctrl+C (`SIGINT`) and optional deadline
/// cancellation, returning exit code `130` with distinct `CANCELLED` vs `DEADLINE_EXCEEDED`.
pub fn run_cancellable_async<T, F, Fut>(
    tokio_rt: &tokio::runtime::Runtime,
    deadline_ms: Option<u64>,
    make_fut: F,
) -> Result<(T, Arc<AtomicCancelFlag>, Arc<AtomicBool>), CliFailure>
where
    F: FnOnce(Arc<AtomicCancelFlag>) -> Fut,
    Fut: Future<Output = Result<T, ApplicationError>>,
{
    let cancel = Arc::new(AtomicCancelFlag::new());
    let hit_deadline = Arc::new(AtomicBool::new(false));
    let hit_ctrl_c = Arc::new(AtomicBool::new(false));
    let cancel_notify = Arc::new(tokio::sync::Notify::new());

    let res = tokio_rt.block_on(async {
        let timer_task = deadline_ms.map(|ms| {
            let cancel_tmr = Arc::clone(&cancel);
            let deadline_flag = Arc::clone(&hit_deadline);
            let notify_tmr = Arc::clone(&cancel_notify);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(ms.max(1))).await;
                deadline_flag.store(true, Ordering::SeqCst);
                cancel_tmr.cancel();
                notify_tmr.notify_waiters();
            })
        });

        let sig_cancel = Arc::clone(&cancel);
        let sig_flag = Arc::clone(&hit_ctrl_c);
        let notify_sig = Arc::clone(&cancel_notify);
        let sig_task = tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                sig_flag.store(true, Ordering::SeqCst);
                sig_cancel.cancel();
                notify_sig.notify_waiters();
            }
        });

        let fut = make_fut(Arc::clone(&cancel));
        tokio::pin!(fut);
        let out: Result<Result<T, ApplicationError>, CliFailure> = tokio::select! {
            biased;
            () = cancel_notify.notified() => {
                if hit_deadline.load(Ordering::SeqCst) {
                    Err(CliFailure::cancelled(
                        "DEADLINE_EXCEEDED: operation exceeded configured --deadline-ms",
                    ))
                } else {
                    Err(CliFailure::cancelled(
                        "CANCELLED: interrupted by user signal",
                    ))
                }
            }
            res = &mut fut => Ok(res),
        };
        if let Some(t) = timer_task {
            t.abort();
        }
        sig_task.abort();
        out
    })?;

    match res {
        Ok(val) => Ok((val, cancel, hit_deadline)),
        Err(err) => {
            let failure = CliFailure::from_application_error(&err);
            if failure.code == 130
                && hit_deadline.load(Ordering::SeqCst)
                && !failure.message.contains("DEADLINE_EXCEEDED")
            {
                return Err(CliFailure::cancelled(format!(
                    "DEADLINE_EXCEEDED: {}",
                    failure.message
                )));
            }
            Err(failure)
        }
    }
}

/// Verifies cancellation was not triggered right before performing a persistent commit.
pub fn ensure_not_cancelled_before_commit(
    cancel: &AtomicCancelFlag,
    hit_deadline: bool,
) -> Result<(), CliFailure> {
    if cancel.is_cancelled() {
        if hit_deadline {
            return Err(CliFailure::cancelled(
                "DEADLINE_EXCEEDED before commit; nothing persisted",
            ));
        }
        return Err(CliFailure::cancelled(
            "CANCELLED before commit; nothing persisted",
        ));
    }
    Ok(())
}
