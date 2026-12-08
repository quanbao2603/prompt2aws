# Dependency & Security Risk Register (`prompt2aws`)

This register tracks every upstream RustSec `unmaintained` advisory and transitive duplicate crate reported by `cargo audit` and `cargo deny check`.

> **Hard Policy (`AGENTS.md` §13.6 & §15):** Zero unmitigated CVEs / security vulnerabilities are permitted. Only upstream `unmaintained` advisories with **no fixed upgrade available** and documented compensating controls may appear here.

---

## 1. Tracked RustSec Advisories (`cargo audit` — 0 CVEs, 3 Upstream `unmaintained` Advisories)

`cargo audit` scans `279` locked crate entries with `0` CVEs/vulnerabilities (`cargo deny check advisories`: `advisories ok`). The three `informational = "unmaintained"` advisories present in the RustSec database for transitive dependencies are tracked below with compensating controls:

| Advisory ID | Crate & Version | Severity / Type | Dependency Chain | Exposure Scope & Compensating Controls | Exit / Replacement Plan |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `RUSTSEC-2026-0206` | `rustybuzz 0.20.1` | Informational (`unmaintained`) | `p2a-export (png)` → `resvg 0.45.1` → `usvg 0.45.1` | **Opt-in PNG rasterization only.** Never compiled into pure SVG/Draw.io/Mermaid export (`p2a-export --no-default-features`), CLI validate, or MCP. Bounded by `MAX_PNG_PIXELS` and sanitized SVG input. | Upgrade when `resvg` / `usvg` releases a version migrating off `rustybuzz` (e.g., to `harfrust`). |
| `RUSTSEC-2026-0192` | `ttf-parser 0.25.1` | Informational (`unmaintained`) | `p2a-export (png)` → `fontdb 0.23.0` / `usvg 0.45.1` | **Opt-in PNG rasterization only.** Parses local system/bundled fonts only; never loads remote network font URLs. Never compiled into `p2a-export --no-default-features` (pure SVG/Draw.io/Mermaid export). | Upgrade together with `resvg` / `fontdb` when upstream migrates to `read-fonts` / `skrifa`. |
| `RUSTSEC-2024-0449` | `unsafe-libyaml 0.2.11` | Informational (`unmaintained`) | `p2a-schema` / `p2a-catalog` → `serde_yaml_ng 0.10.0` | **Bounded parser boundary.** All YAML inputs pass strict size budgets (`DocumentLimits::default().max_bytes = 4 MiB`, `max_nesting_depth = 16`) and are covered by malformed/deep-nesting/oversized fuzz tests (`schema_hardening_tests.rs`). | Migrate to a pure-Rust maintained YAML 1.2 + Serde crate (`saphyr` / `yaml-rust2` serde adapter) once stable on crates.io without breaking canonical YAML formatting. |

---

## 2. Pure-Core Resolved Dependency & Feature Graph Audit (13 Crates — `ADR-016` / `R17-D2`)

Per-crate resolved graph inspection (`cargo tree -p <crate> -e normal,build` with default features `[]` on `p2a-catalog` and `--no-default-features` on `p2a-export`) confirms across all **13 pure core crates**:

- **Resolved footprint:** `54` unique packages total (`13` pure workspace crates + `41` pure external transitive crates).
- **Zero forbidden transitive dependencies:** `0` instances of `getrandom`, `zip`, `rand*`, `libc`, `nix`, `windows-sys`, `windows-link`, `tokio`, `axum`, `rusqlite`, `libsqlite3-sys`, `reqwest`, `ureq`, `keyring`, `aws-sdk-*`, `hyper`, `socket2`, or `mio`.
- **Zero runtime duplicates in pure core:** Only compile-time proc-macro `syn` (`2.0.119`, `3.0.10`) appears in two versions across pure cores.
- **Feature isolation verified:**
  - `p2a-catalog` (`default = []`): zero `zip`, `flate2`, `getrandom`, `libc`, `nix`, or `windows-sys`. Its opt-in `archive = ["dep:zip", "dep:flate2"]` feature (enabled only by `p2a-infrastructure` and `prompt2aws-cli`) activates `flate2/rust_backend` (`miniz_oxide 0.9.1`) cleanly so standalone `cargo test -p p2a-catalog --all-features` passes without pulling `zlib-rs` or `zopfli`.
  - `p2a-export` (`--no-default-features`): resolves pure `flate2 1.1.11` (`rust_backend`) and `base64 0.23.1`; `resvg` / `usvg` / `fontdb` / `png` / `bitflags` remain strictly behind the opt-in `png` feature.

---

## 3. Transitive Duplicate Dependencies (`cargo tree -d` / `cargo deny check` — 0 Errors, 0 Warnings)

Workspace crates target the newest compatible major version directly (e.g. `base64 = "0.23"`, `getrandom = "0.4"` in outer/app crates only). Measured duplicate entries in `Cargo.lock` originate exclusively from upstream crates pinning older major/minor lines and cannot be deduplicated without breaking `ADR-016`, the `resvg 0.45` license boundary, or introducing heavier/`unsafe` crates:

| Crate | Lockfile Versions | Upstream Root Cause & Boundary Audit | Disposition |
| :--- | :--- | :--- | :--- |
| `base64` | `0.22.1`, `0.23.1` | Workspace crates (`p2a-export`, `apps/*`), `ureq 3.5`, and `hyper-util 0.1` use `0.23`; upstream `reqwest 0.12` and `usvg 0.45` pin `^0.22`. Downgrading workspace to `0.22` would still retain `0.23` via `ureq`/`hyper-util`. | Tracked in `deny.toml` (`skip`); auto-resolves on upstream `reqwest` / `resvg` bump. |
| `bitflags` | `1.3.2`, `2.13.2` | `png 0.17.16` (via `tiny-skia 0.11` → `resvg 0.45`, opt-in `p2a-export/png` only) requires `1.3`; `rusqlite`, `rustybuzz`, `tower-http`, `nix`, `linux-keyutils`, and `src-tauri` (`png 0.18`, `tao`) use `2.13`. | Tracked in `deny.toml` (`skip`); auto-resolves when `resvg`/`tiny-skia` upgrades `png`. |
| `getrandom` | `0.2.17`, `0.4.3` | `ring 0.17.14` (`rustls` in `reqwest`/`ureq`) pins `0.2`; outer crates (`p2a-security`, `p2a-persistence`, `apps/*`, `zip 9.9` under `p2a-catalog/archive`) use `0.4`. **0 instances in all 13 pure core crates (`ADR-016`).** | Tracked in `deny.toml` (`skip`); auto-resolves when `ring` migrates to `getrandom 0.4`. |
| `miniz_oxide` | `0.8.9`, `0.9.1` | `png 0.17.16` (`resvg 0.45` opt-in `png`) pins `^0.8`; `flate2 1.1.11` (`rust_backend` in `p2a-export`, `p2a-catalog/archive`, `ureq`, `usvg`) uses `0.9.1`. | Tracked in `deny.toml` (`skip`); auto-resolves on upstream `png` upgrade. |
| `syn` | `2.0.119`, `3.0.10` | `schemars_derive 0.8` and `zeroize_derive 1.5` require `syn 2`; `serde_derive`, `thiserror-impl`, `clap_derive`, `tokio-macros`, and `displaydoc` use `syn 3`. | Tracked in `deny.toml` (`skip`); compile-time proc-macro only (zero runtime footprint). |
| `windows-sys` (+ `windows-targets` / `windows_*`) | `0.52.0`, `0.60.2`, `0.61.2` (plus `0.101.0` in excluded `src-tauri`) | `ring 0.17` & `errno 0.3` pin `0.52` (`windows-targets 0.52.6`); `keyring 3.6` pins `0.60` (`windows-targets 0.53.5`); `tokio 1.54`, `mio 1.2`, `socket2 0.6`, `rpassword 7.5`, and `zip 9.9` use `0.61` (`windows-link 0.2`); `src-tauri` (`dirs-sys 0.5`) adds `0.101`. | Tracked in `deny.toml` (`skip`); Windows compile-time FFI import stubs only (zero pure-core presence). |
| `core-foundation` / `security-framework` | `0.9.4`/`0.10.1`, `2.11.1`/`3.7.0` | macOS-only (`apple-native`) transitive dependencies of `keyring 3.6.3` in outer `p2a-security`. | Upstream macOS target-only FFI; absent on Linux/Windows and pure cores. |
| `cpufeatures` | `0.2.17`, `0.3.1` | `sha2 0.10.9` uses `0.2.17`; `chacha20 0.10.2` (dev-dependency tree only, via `rand_core`) uses `0.3.1`. | Zero production binary duplication (`cargo tree -e normal,build` resolves single `0.2.17`). |

---

## 4. Review Cadence

- Re-verified automatically on every push/PR by `.github/workflows/ci.yml` (`cargo deny check` + `cargo audit`) and before every tagged release by `.github/workflows/release.yml`.
- Any new CVE or high-severity advisory fails CI immediately (blocking merge and release).
