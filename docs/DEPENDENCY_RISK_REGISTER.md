# Dependency & Security Risk Register (`prompt2aws`)

This register tracks every upstream RustSec `unmaintained` advisory and transitive duplicate crate reported by `cargo audit` and `cargo deny check`.

> **Hard Policy (`AGENTS.md` §13.6 & §15):** Zero unmitigated CVEs / security vulnerabilities are permitted. Only upstream `unmaintained` advisories with **no fixed upgrade available** and documented compensating controls may appear here.

---

## 1. Tracked RustSec Advisories (`cargo audit` — 0 CVEs, 3 Unmaintained Warnings)

| Advisory ID | Crate & Version | Severity / Type | Dependency Chain | Exposure Scope & Compensating Controls | Exit / Replacement Plan |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `RUSTSEC-2026-0206` | `rustybuzz 0.20.1` | Warning (`unmaintained`) | `p2a-export (png)` → `resvg 0.45.1` → `usvg 0.45.1` | **Opt-in PNG rasterization only.** Never compiled into pure SVG/Draw.io/Mermaid export (`p2a-export --no-default-features`), CLI validate, or MCP. Bounded by `MAX_PNG_PIXELS` and sanitized SVG input. | Upgrade when `resvg` / `usvg` releases a version migrating off `rustybuzz` (e.g., to `harfrust`). |
| `RUSTSEC-2026-0192` | `ttf-parser 0.25.1` | Warning (`unmaintained`) | `p2a-export (png)` → `fontdb 0.23.0` / `usvg 0.45.1` | **Opt-in PNG rasterization only.** Parses local system/bundled fonts only; never loads remote network font URLs. Never compiled into `p2a-export --no-default-features` (pure SVG/Draw.io/Mermaid export). | Upgrade together with `resvg` / `fontdb` when upstream migrates to `read-fonts` / `skrifa`. |
| `RUSTSEC-2024-0449` | `unsafe-libyaml 0.2.11` | Warning (`unmaintained`) | `p2a-schema` / `p2a-catalog` → `serde_yaml_ng 0.10.0` | **Bounded parser boundary.** All YAML inputs pass strict size budgets (`DocumentLimits::default().max_bytes = 4 MiB`, `max_nesting_depth = 16`) and are covered by malformed/deep-nesting/oversized fuzz tests (`schema_hardening_tests.rs`). | Migrate to a pure-Rust maintained YAML 1.2 + Serde crate (`saphyr` / `yaml-rust2` serde adapter) once stable on crates.io without breaking canonical YAML formatting. |

---

## 2. Transitive Duplicate Dependencies (`cargo deny check` — 0 Errors)

Workspace crates target the newest compatible major version directly (e.g. `base64 = "0.23"` in root `Cargo.toml`). Remaining duplicate entries in `Cargo.lock` originate exclusively from upstream crates pinning older minor/major lines:

| Crate | Lockfile Versions | Upstream Root Cause | Action |
| :--- | :--- | :--- | :--- |
| `base64` | `0.22.1`, `0.23.1` | Workspace crates + `ureq 3.5` + `hyper-util` use `0.23`; upstream `reqwest 0.12` and `usvg 0.45` still require `0.22`. | Tracked in `deny.toml` (`skip`); auto-resolves on `reqwest` / `resvg` upstream bump. |
| `bitflags` | `1.3.2`, `2.13.2` | `png 0.17` (`resvg` PNG feature) requires `1.3`; rest of workspace uses `2.x`. | Auto-resolves on upstream `resvg`/`tiny-skia`/`png` upgrade. |
| `getrandom` | `0.2.17`, `0.4.3` | `ring 0.17` (`rustls`) uses `0.2`; `zip 9.9` uses `0.4`. | Auto-resolves when `ring` migrates to `getrandom 0.3+/0.4`. |
| `miniz_oxide` | `0.8.9`, `0.9.1` | `png 0.17` requires `0.8`; `flate2 1.1` uses `0.9`. | Auto-resolves on upstream `png` upgrade. |
| `syn` | `2.0.119`, `3.0.10` | `schemars 0.8` / `zeroize_derive` use `syn 2`; `serde_derive` / `clap_derive` use `syn 3`. | Compile-time proc-macro only (zero runtime footprint). |
| `windows-sys` | `0.52`, `0.60`, `0.61` | `ring 0.17`, `keyring 3.6`, and `tokio` pin distinct `windows-sys` lines. | Windows compile-time FFI bindings only; tracked upstream. |

---

## 3. Review Cadence

- Re-verified automatically on every push/PR by `.github/workflows/ci.yml` (`cargo deny check` + `cargo audit`) and before every tagged release by `.github/workflows/release.yml`.
- Any new CVE or high-severity advisory fails CI immediately (blocking merge and release).
