//! `CLI-4` integration tests for `render` multi-page (`drawio-multipage`, `yaml`, `json`,
//! `svg-zip`, `png-zip`, `--all-pages --out-dir`, `--edge-routing`, `--scale`, `>32` page limit)
//! and `discover` (`--ministack-endpoint`, `--services`, `--merge-into`, `--list-profiles`,
//! `--save-doc`, `--deadline-ms`).

use std::fs;
use std::io::Read as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use p2a_schema::{canonicalize_document, parse_yaml, to_canonical_yaml, ArchitectureDocument};
use serde_json::Value;
use zip::ZipArchive;

fn make_multipage_doc(bin: &str, page_count: usize) -> ArchitectureDocument {
    let init_out = Command::new(bin)
        .args([
            "init",
            "--sample",
            "ha_three_tier",
            "--id",
            "multi-page-test",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(init_out.status.success());
    let base_yaml = String::from_utf8_lossy(&init_out.stdout);
    let mut doc = parse_yaml(&base_yaml)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let template_page = doc.pages[0].clone();
    doc.pages.clear();
    doc.meta.id = "multi-page-test".to_string();
    for idx in 1..=page_count {
        let mut p = template_page.clone();
        p.id = format!("page_{idx}");
        p.name = format!("Page {idx}");
        doc.pages.push(p);
    }
    canonicalize_document(&doc)
}

fn temp_ws(tag: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_cli4_{tag}_{nanos}"));
    let _ = fs::create_dir_all(&dir);
    dir
}

#[test]
fn cli4_render_multipage_zip_dir_and_option_guards() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("render");
    let doc_path = ws.join("two_pages.p2a.yaml");
    let yaml = to_canonical_yaml(&make_multipage_doc(bin, 2))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fs::write(&doc_path, yaml).is_ok());

    // 1. drawio-multipage emits <mxfile> with 2 <diagram> tabs.
    let drawio_mp = Command::new(bin)
        .args(["render"])
        .arg(&doc_path)
        .args(["--format", "drawio-multipage"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        drawio_mp.status.success(),
        "drawio-multipage failed: {}",
        String::from_utf8_lossy(&drawio_mp.stderr)
    );
    let drawio_xml = String::from_utf8_lossy(&drawio_mp.stdout);
    assert!(drawio_xml.contains("<mxfile"));
    assert_eq!(drawio_xml.matches("<diagram ").count(), 2);

    // 2. yaml and json whole-doc formats succeed.
    for fmt in ["yaml", "json"] {
        let out = Command::new(bin)
            .args(["render"])
            .arg(&doc_path)
            .args(["--format", fmt])
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(out.status.success(), "format {fmt} failed");
    }

    // 3. svg-zip produces ZIP with 2 SVGs + manifest.json.
    let svg_zip = ws.join("bundle-svg.zip");
    let svg_zip_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render"])
        .arg(&doc_path)
        .args(["--format", "svg-zip", "--out"])
        .arg(&svg_zip)
        .arg("--yes")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        svg_zip_out.status.success(),
        "svg-zip failed: {}",
        String::from_utf8_lossy(&svg_zip_out.stderr)
    );
    let zip_file = fs::File::open(&svg_zip)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut archive = ZipArchive::new(zip_file)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(archive.len(), 3);
    let mut manifest_text = String::new();
    archive
        .by_name("manifest.json")
        .ok()
        .unwrap_or_else(|| unreachable!())
        .read_to_string(&mut manifest_text)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let manifest: Value = serde_json::from_str(&manifest_text)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(manifest["format"], "svg-zip");
    assert_eq!(manifest["pages"].as_array().map(|a| a.len()), Some(2));

    // 4. png-zip with --scale 2 produces ZIP with PNG headers.
    let png_zip = ws.join("bundle-png.zip");
    let png_zip_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render"])
        .arg(&doc_path)
        .args(["--format", "png-zip", "--scale", "2", "--out"])
        .arg(&png_zip)
        .arg("--yes")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        png_zip_out.status.success(),
        "png-zip failed: {}",
        String::from_utf8_lossy(&png_zip_out.stderr)
    );
    let png_file = fs::File::open(&png_zip)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut png_archive = ZipArchive::new(png_file)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(png_archive.len(), 3);
    let mut first_png = [0u8; 8];
    let mut first_entry = png_archive
        .by_name("page-01-page-1.png")
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(first_entry.read_exact(&mut first_png).is_ok());
    assert_eq!(&first_png, b"\x89PNG\r\n\x1a\n");

    // 5. --all-pages --out-dir DIR stages per-page SVGs + manifest.json atomically.
    let out_dir = ws.join("pages_dir");
    let dir_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render"])
        .arg(&doc_path)
        .args(["--format", "svg", "--all-pages", "--out-dir"])
        .arg(&out_dir)
        .arg("--yes")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        dir_out.status.success(),
        "--all-pages failed: {}",
        String::from_utf8_lossy(&dir_out.stderr)
    );
    assert!(out_dir.join("page-01-page-1.svg").is_file());
    assert!(out_dir.join("page-02-page-2.svg").is_file());
    assert!(out_dir.join("manifest.json").is_file());

    // 6. --edge-routing smooth-step succeeds on svg.
    let routing_out = Command::new(bin)
        .args(["render"])
        .arg(&doc_path)
        .args(["--format", "svg", "--edge-routing", "smooth-step"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(routing_out.status.success());

    // 7. Guards: non-PNG scale != 1.0, drawio-multipage non-default theme, --all-pages without --out-dir -> exit 2.
    for bad_args in [
        vec!["--format", "svg", "--scale", "2"],
        vec!["--format", "yaml", "--scale", "2"],
        vec!["--format", "drawio-multipage", "--scale", "2"],
        vec!["--format", "drawio-multipage", "--theme", "dark"],
        vec!["--format", "svg", "--all-pages"],
    ] {
        let mut cmd = Command::new(bin);
        cmd.arg("render").arg(&doc_path).args(&bad_args);
        let res = cmd.output().ok().unwrap_or_else(|| unreachable!());
        assert_eq!(
            res.status.code(),
            Some(2),
            "expected exit 2 for {bad_args:?}, got {:?}; stderr={}",
            res.status.code(),
            String::from_utf8_lossy(&res.stderr)
        );
    }

    // 8. >32 pages rejected cleanly on ZIP bundle.
    let too_many_path = ws.join("33_pages.p2a.yaml");
    let too_many_yaml = to_canonical_yaml(&make_multipage_doc(bin, 33))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fs::write(&too_many_path, too_many_yaml).is_ok());
    let zip_33 = ws.join("too_many.zip");
    let over_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render"])
        .arg(&too_many_path)
        .args(["--format", "svg-zip", "--out"])
        .arg(&zip_33)
        .arg("--yes")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(over_out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&over_out.stderr).contains("32")
            || String::from_utf8_lossy(&over_out.stderr).contains("EXPORT_LIMIT_EXCEEDED")
    );

    let _ = fs::remove_dir_all(&ws);
}

#[test]
fn cli4_discover_profiles_merge_save_doc_and_ssrf_guard() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("discover");

    // 1. `--list-profiles` is ReadExisting (zero `.prompt2aws` dir or DB created).
    let profiles_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["discover", "--list-profiles", "--json-report"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(profiles_out.status.success());
    assert!(!ws.join(".prompt2aws").exists());
    let prof_json: Value = serde_json::from_slice(&profiles_out.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(prof_json.get("redacted_status").is_some());

    // 2. `discover --target mock --services vpc,ec2 --out ... --yes`
    let disc_yaml = ws.join("discovered.p2a.yaml");
    let disc_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "discover",
            "--target",
            "mock",
            "--services",
            "vpc,ec2",
            "--out",
        ])
        .arg(&disc_yaml)
        .args(["--yes", "--json-report"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        disc_out.status.success(),
        "discover failed: {}",
        String::from_utf8_lossy(&disc_out.stderr)
    );
    assert!(disc_yaml.is_file());

    // 3. `--merge-into` preserves existing nodes while merging discovered ones.
    let merge_file = ws.join("merge_target.p2a.yaml");
    let base_out = Command::new(bin)
        .args(["init", "--sample", "ha_three_tier", "--id", "merge-base"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(base_out.status.success());
    assert!(fs::write(&merge_file, &base_out.stdout).is_ok());
    let base_doc = parse_yaml(&String::from_utf8_lossy(&base_out.stdout))
        .ok()
        .unwrap_or_else(|| unreachable!());
    let existing_first_node_id = base_doc.pages[0].topology.nodes[0].id.clone();
    let merge_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["discover", "--target", "mock", "--merge-into"])
        .arg(&merge_file)
        .args(["--yes", "--json-report"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        merge_out.status.success(),
        "discover merge failed: {}",
        String::from_utf8_lossy(&merge_out.stderr)
    );
    let merged_text = fs::read_to_string(&merge_file)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let merged_doc = parse_yaml(&merged_text)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(merged_doc.pages[0]
        .topology
        .nodes
        .iter()
        .any(|n| n.id == existing_first_node_id));

    // 4. `--save-doc` without `--yes` in non-TTY exits 4 AND leaves zero `.prompt2aws`/SQLite files on fresh workspace.
    let empty_save_ws = temp_ws("discover_no_yes_zero_db");
    let no_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&empty_save_ws)
        .args(["discover", "--target", "mock", "--save-doc", "blocked-disc"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(no_yes.status.code(), Some(4));
    assert!(!empty_save_ws.join(".prompt2aws").exists());
    let _ = fs::remove_dir_all(&empty_save_ws);

    // 5. `--save-doc disc-1 --yes` persists into workspace SQLite DB (`docs list` sees it).
    let save_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "discover",
            "--target",
            "mock",
            "--save-doc",
            "disc-1",
            "--yes",
            "--json-report",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        save_out.status.success(),
        "discover --save-doc failed: {}",
        String::from_utf8_lossy(&save_out.stderr)
    );
    let list_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "list", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(list_out.status.success());
    let list_json: Value = serde_json::from_slice(&list_out.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(list_json["documents"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|d| d["id"] == "disc-1")));

    // 6. SSRF guard on non-loopback `--ministack-endpoint` exits 2 (POLICY_DENIED).
    let ssrf = Command::new(bin)
        .args([
            "discover",
            "--target",
            "ministack",
            "--ministack-endpoint",
            "http://169.254.169.254/latest",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ssrf.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&ssrf.stderr).contains("POLICY_DENIED"));

    let _ = fs::remove_dir_all(&ws);
}
