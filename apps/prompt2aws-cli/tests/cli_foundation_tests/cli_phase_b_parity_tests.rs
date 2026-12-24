//! Phase B CLI parity tests: PDF/PDF-multipage render, Mermaid import, Architecture Spec,
//! MiniStack sandbox plan + loopback SSRF rejection, and Simulation v2 flags.

use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

type TestResult = Result<(), Box<dyn Error>>;

fn repo_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(rel)
}

fn temp_ws(tag: &str) -> Result<PathBuf, Box<dyn Error>> {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_cli_pb_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn run_cli(bin: &str, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(bin).args(args).stdin(Stdio::null()).output()?)
}

#[test]
fn cli_render_pdf_import_mermaid_spec_sandbox_and_sim_v2() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("all")?;
    let ws_str = ws.to_str().ok_or("non-UTF-8 workspace")?;
    let fixture = repo_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let fixture_str = fixture.to_str().ok_or("non-UTF-8 fixture")?;

    // 1. `render --format pdf` and `--format pdf-multipage`
    let pdf_out = ws.join("arch.pdf");
    let pdf_out_str = pdf_out.to_str().ok_or("path")?;
    let out = run_cli(
        bin,
        &[
            "--workspace",
            ws_str,
            "render",
            fixture_str,
            "--format",
            "pdf",
            "--scale",
            "2.0",
            "--out",
            pdf_out_str,
            "--yes",
            "--json-report",
        ],
    )?;
    assert!(
        out.status.success(),
        "pdf render failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = fs::read(&pdf_out)?;
    assert!(bytes.starts_with(b"%PDF-"), "output missing PDF header");
    let report: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(report["format"], "pdf");

    let multipage_out = ws.join("arch-all.pdf");
    let multipage_str = multipage_out.to_str().ok_or("path")?;
    let out = run_cli(
        bin,
        &[
            "--workspace",
            ws_str,
            "render",
            fixture_str,
            "--format",
            "pdf-multipage",
            "--scale",
            "1.5",
            "--out",
            multipage_str,
            "--yes",
            "--json-report",
        ],
    )?;
    assert!(
        out.status.success(),
        "pdf-multipage failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = fs::read(&multipage_out)?;
    assert!(bytes.starts_with(b"%PDF-"), "output missing PDF header");
    let report: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(report["format"], "pdf_multipage");

    // 2. `import mermaid`
    let mmd_path = ws.join("sample.mmd");
    fs::write(
        &mmd_path,
        "flowchart LR\n  alb[ALB] --> ecs[ECS Service]\n  ecs --> db[RDS Database]\n",
    )?;
    let mmd_str = mmd_path.to_str().ok_or("path")?;
    let mmd_out = ws.join("imported-mermaid.p2a.yaml");
    let mmd_out_str = mmd_out.to_str().ok_or("path")?;
    let out = run_cli(
        bin,
        &[
            "--workspace",
            ws_str,
            "import",
            "mermaid",
            mmd_str,
            "--out",
            mmd_out_str,
            "--yes",
            "--json-report",
        ],
    )?;
    assert!(
        out.status.success(),
        "import mermaid failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(fs::read_to_string(&mmd_out)?.contains("schema_version"));
    let report: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(report["requires_approval"], true);

    // 3. `spec` offline Markdown generation
    let out = run_cli(bin, &["--workspace", ws_str, "spec", fixture_str, "--json"])?;
    assert!(
        out.status.success(),
        "spec failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let spec_val: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(spec_val["mode"], "offline");
    let md = spec_val["markdown"].as_str().ok_or("missing markdown")?;
    assert!(md.contains("## 1. Executive Overview"));
    assert!(md.contains("## 5. Monthly AWS Cost Breakdown (BOM)"));

    // 4. `sandbox plan` + SSRF rejection for non-loopback endpoint
    let out = run_cli(
        bin,
        &[
            "--workspace",
            ws_str,
            "sandbox",
            "plan",
            fixture_str,
            "--json",
        ],
    )?;
    assert!(
        out.status.success(),
        "sandbox plan failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let plan_val: Value = serde_json::from_slice(&out.stdout)?;
    assert!(
        plan_val["supported"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "expected supported sandbox resources: {plan_val}"
    );
    let ssrf = run_cli(
        bin,
        &[
            "--workspace",
            ws_str,
            "sandbox",
            "deploy",
            fixture_str,
            "--endpoint",
            "http://169.254.169.254",
            "--json",
        ],
    )?;
    assert!(
        !ssrf.status.success(),
        "expected SSRF non-loopback endpoint to fail"
    );

    // 5. `simulate` v2 flags
    let out = run_cli(
        bin,
        &[
            "--workspace",
            ws_str,
            "simulate",
            fixture_str,
            "--seed",
            "7",
            "--requests",
            "40",
            "--max-events",
            "10000",
            "--rps",
            "120",
            "--burst",
            "2.0",
            "--routing-mode",
            "single-path",
            "--include-control-flow",
            "--json",
        ],
    )?;
    assert!(
        out.status.success(),
        "simulate v2 failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let sim_val: Value = serde_json::from_slice(&out.stdout)?;
    assert!(sim_val["run_id"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(sim_val["metrics"]["events_processed"].is_number());

    Ok(())
}
