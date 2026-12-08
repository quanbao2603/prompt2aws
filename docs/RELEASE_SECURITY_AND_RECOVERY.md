# Release Security, Code Signing & Recovery Guide (`prompt2aws`)

This document specifies release artifact verification, signing/notarization status, SBOM checks, and rollback procedures for `prompt2aws`.

## 1. Current Release Signing Status

- **Channel status:** Until EV Authenticode (Windows) and Apple Developer ID + notarization (macOS) certificates are configured in GitHub Actions Secrets, tagged releases built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) are explicitly marked as **`unsigned-preview`** (`prerelease: true`) inside `release-manifest-v1.0.json`.
- **Never mislabel unsigned artifacts as signed production releases.**

## 2. Artifact Integrity, SBOM & Contract-Derived Release Truth (`ADR-018`, `F-R17-12`)

Every release publishes:

1. `SHA256SUMS.txt` — deterministic SHA-256 checksums for all native archives and desktop installers, self-verified during CI release packaging.
2. `sbom.cdx.json` & `sbom-tauri.cdx.json` — CycloneDX JSON Software Bills of Materials generated from locked `Cargo.lock` dependency graphs covering **all shipped binaries**: the workspace targets (`prompt2aws-cli`, `prompt2aws-server`, `prompt2aws-mcp`, `prompt2aws-desktop`) **and** the excluded Tauri v2 desktop bundle (`apps/prompt2aws-desktop/src-tauri/Cargo.toml` / `prompt2aws-tauri-app`).
3. `release-manifest-v1.0.json` — generated dynamically by [`scripts/generate-release-manifest.ps1`](../scripts/generate-release-manifest.ps1) directly from canonical Rust constants and cross-checked at runtime against the compiled `prompt2aws-mcp` `tools/list` output (`schema_version = 1`, `spec_revision = "1.2"`, `db_migration_version = 7`, `api_contract_version`, `mcp_schema_version`, `mcp_tools_count = 38`, `eca_ruleset_version`, reproducible `embedded_catalog_content_hash` SHA-256 verified against `compute_catalog_content_hash`, `signing_status`, `dependency_risk_register`, and per-artifact byte size + SHA-256).
4. [DEPENDENCY_RISK_REGISTER.md](DEPENDENCY_RISK_REGISTER.md) — tracks `cargo audit` (`0` CVEs, `3` upstream informational `unmaintained` advisories with compensating controls) and the `54`-package pure-core resolved dependency audit across all 13 pure core crates (`ADR-016`).

Verify downloaded artifacts locally:

```powershell
# Windows PowerShell
Get-Content SHA256SUMS.txt | ForEach-Object {
  $parts = $_ -split '\s+', 2
  $actual = (Get-FileHash $parts[1] -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($actual -ne $parts[0]) { throw "CHECKSUM MISMATCH: $($parts[1])" }
}
```

```bash
# Linux / macOS
sha256sum -c SHA256SUMS.txt
```

## 3. Enabling Code Signing & Tauri Updater Verification

To promote from `unsigned-preview` to a **signed production release**:

1. **Windows:** Configure `WINDOWS_CERTIFICATE_BASE64` and `WINDOWS_CERTIFICATE_PASSWORD` secrets and sign `.exe`/`.msi` with Authenticode + RFC 3161 timestamp server.
2. **macOS:** Configure `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, and `APPLE_TEAM_ID` for Developer ID signing and notarization.
3. **Tauri Updater:** Generate a dedicated Ed25519 signing keypair (`tauri signer generate`), store the private key exclusively in CI secrets (`TAURI_SIGNING_PRIVATE_KEY`), and embed only the public key in `tauri.conf.json`.

## 4. Runtime Security & Operability Invariants (Wave R17)

1. **Pure-Core Entropy Boundary (`ADR-016`, `F-R17-02`):** `p2a-security-core` contains zero `getrandom` or predictable counter/address fallbacks. Production CSPRNG randomness is injected via `EntropySourcePort` (`OsEntropySource` hard-fails with `CSPRNG_UNAVAILABLE` on OS RNG failure), and `p2a-catalog` gates `zip` behind the opt-in `archive` feature.
2. **Whole-Document Save Validation & Destructive Guard (`F-R17-01`):** Every whole-document save, import, and page mutation enforces `DocumentLimits` (e.g., `<=32` pages, `<=16 KiB`/edge description), `ArchitectureValidator`, optimistic CAS (`expected_document_revision`), and semantic destructive replacement approval (`422`/`428`), backed by a persistence-layer `prepare_document` size/limits invariant.
3. **Connection-Bound SSRF DNS Pinning (`F-R17-04`):** Outbound AI HTTP, AWS Live, MiniStack (`reqwest`), and `icon_sync` (`ureq::Agent::with_parts`) resolve DNS with a bounded timeout, validate all IPs against loopback/RFC1918/IMDS/IPv4-mapped IPv6 rules, disable automatic redirects, and pin the socket connector strictly to the validated `SocketAddr` list (eliminating DNS rebinding TOCTOU).
4. **BYOK Secret Isolation & Token Lifecycle (`F-R17-07`, `F-R17-10`):** Web/Desktop session BYOK keys live strictly in volatile RAM (`InMemorySecretStore`) while persistent model profiles (`p2a.ai.model.<id>`) use OS Keyring/Memory with truthful `storage_mode` and mandatory `save_profile_with_clear`. `prompt2aws-server` rotates session tokens before expiry with a 300s grace window (`X-P2A-Session-Rotated`), wires `CancelOnDrop` cancellation into long tasks (`catalog/sync`), and `frontend/web` enforces AST static lint (`npm run lint`) plus `tauriParity.test.ts` (`501 DESKTOP_IPC_UNSUPPORTED` for unimplemented desktop routes).
5. **11 Architecture Gates 3.0:** [`scripts/check-architecture-gates.ps1`](../scripts/check-architecture-gates.ps1) verifies all 11 automated gates across pure-core resolved allowlists, narrow `AppServices` facades (`F-R17-08`), zero silent port defaults (`F-R17-11`), mutation validation, and cross-entrypoint/release truth parity.

## 5. Database, Lease & Drift Sync Recovery (`ADR-017`)

1. **SQLite `v7` & Pre-Migration Backup:** `prompt2aws` automatically runs a WAL checkpoint and creates a verified `.backup.sqlite` before applying any schema migration (current: `v7` — `0007_document_history_cursor.sql`, adding `document_history_cursor` for logical parent-chain Undo/Redo), and strictly rejects databases whose `schema_migrations.version` is newer than `CURRENT_DB_MIGRATION_VERSION` (`FUTURE_MIGRATION`).
2. **Single-Owner Workspace Write Lease (`WorkspaceLeasePort`):** CLI, Local Web Server, MCP, and Desktop coordinate all mutating operations through a single non-blocking intra-process + cross-process lease (`.prompt2aws/.workspace_write.lock` with CSPRNG `owner_token` and TTL reclamation). Contention immediately returns `LOCK_BUSY` (`PortErrorCategory::Conflict`, HTTP `409 Conflict`, CLI exit code `3`) rather than blocking or overwriting a peer writer.
3. **3-Way `pending_fs` / `fs_promoted` Drift Recovery:** `drift_sync` captures both `prior_manifest` and target `files` SHA-256 digests in `drift_sync_intents.bundle_manifest_json` before atomic multi-file staging/promotion (`write_iac_files_atomic`). On crash recovery (`recover_pending_drift_intents`), `pending_fs` reconciles strictly:
   - Live disk == `files` → advances to `fs_promoted` and completes CAS idempotently.
   - Live disk == `prior_manifest` → marks `rolled_back` cleanly without touching disk.
   - Neither (external edit or torn write) → marks `recovery_required` with redacted audit warning and **never overwrites user files on disk**.
4. **Rollback a binary release:**
   - Stop `prompt2aws-server` / `prompt2aws-mcp` / Desktop app.
   - Replace the binary with the previous verified release archive (after checking `SHA256SUMS.txt`).
   - If a newer schema migration was applied, restore the pre-upgrade `.backup.sqlite` file before starting the older binary.
5. **Recovery of corrupted local DB:** Restore the latest verified `.backup.sqlite` over `workspace.sqlite` and confirm startup passes `PRAGMA quick_check`.
