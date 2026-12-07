//! Cooperative Ctrl+C + deadline cancellation (`exit 130`) and redacted stderr progress sink (`CLI-3`).

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use p2a_ai::{AiProgressEvent, AiProgressSink, AiProgressStage};
use p2a_application::{redact_chat_text, ApplicationError};
use p2a_ports::{AtomicCancelFlag, CancellationCheck};

use crate::commands::CliFailure;

const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(120);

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
