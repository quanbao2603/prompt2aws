//! Build script generating `$OUT_DIR/embedded_web.rs` when `embed-web` feature is active
//! and `frontend/web/dist/` exists. When `dist/` is absent (e.g. clean CI Rust-only checks),
//! emits empty stubs so `--all-features` always compiles cleanly without extra crates.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files(root, &path, out);
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                let rel_posix = rel.to_string_lossy().replace('\\', "/");
                out.push((rel_posix, path));
            }
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=../../frontend/web/dist");
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_EMBED_WEB");

    let out_dir = match env::var("OUT_DIR") {
        Ok(v) => PathBuf::from(v),
        Err(_) => return,
    };
    let target_file = out_dir.join("embedded_web.rs");

    let embed_enabled = env::var_os("CARGO_FEATURE_EMBED_WEB").is_some();
    let manifest_dir = env::var("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    let dist_dir = manifest_dir.join("../../frontend/web/dist");

    let mut code = String::new();
    if embed_enabled && dist_dir.join("index.html").is_file() {
        if let Ok(canon_dist) = fs::canonicalize(&dist_dir) {
            let mut files = Vec::new();
            collect_files(&canon_dist, &canon_dist, &mut files);

            let index_path = canon_dist.join("index.html");
            code.push_str(&format!(
                "pub fn embedded_index_html() -> Option<&'static str> {{\n    Some(include_str!({:?}))\n}}\n\n",
                index_path.to_string_lossy()
            ));
            code.push_str(
                "pub fn embedded_asset(rel: &str) -> Option<&'static [u8]> {\n    match rel {\n",
            );
            for (rel, full) in &files {
                if rel != "index.html" {
                    code.push_str(&format!(
                        "        {:?} => Some(include_bytes!({:?})),\n",
                        rel,
                        full.to_string_lossy()
                    ));
                }
            }
            code.push_str("        _ => None,\n    }\n}\n");
        }
    }

    if code.is_empty() {
        code.push_str(
            "pub fn embedded_index_html() -> Option<&'static str> {\n    None\n}\n\npub fn embedded_asset(_rel: &str) -> Option<&'static [u8]> {\n    None\n}\n",
        );
    }

    let _ = fs::write(target_file, code);
}
