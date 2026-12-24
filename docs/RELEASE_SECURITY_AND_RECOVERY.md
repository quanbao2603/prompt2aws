# Release Security, Code Signing & Recovery Guide (`prompt2aws`)

This document specifies release artifact verification, build provenance attestation, conditional code signing, SBOM checks, and rollback procedures for the three supported `prompt2aws` entrypoints (**CLI** `prompt2aws`, **Local Web Server** `prompt2aws-server`, and **MCP Server** `prompt2aws-mcp`).

## 1. Release Signing & Build Provenance Status

- **Strict separation of provenance and code signing:** Build provenance attestation proves *where and how* an artifact was built, whereas code signing proves *publisher/binary signature* (Authenticode, Apple Developer ID, Cosign). `provenance_status = "attested"` **never** flips `signing_status` to signed.
- **Truthful signing state (`signing_status`):**
  - The release workflow ([`.github/workflows/release.yml`](../.github/workflows/release.yml)) includes conditional, secret-gated signing hooks for **Windows Authenticode** (`WINDOWS_CERT_PFX_BASE64` + `WINDOWS_CERT_PASSWORD`), **macOS Apple codesign/notarization** (`APPLE_CERTIFICATE_BASE64`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, plus optional `APPLE_ID`/`APPLE_APP_SPECIFIC_PASSWORD`/`APPLE_TEAM_ID`), and **Cosign** (`COSIGN_PRIVATE_KEY` + `COSIGN_PASSWORD`, or `COSIGN_KEYLESS_ENABLED=true`).
  - `signing_status` inside `release-manifest-v1.0.json` and the Release Notes body becomes **`signed-release`** **only** when every platform signing hook and Cosign signing step runs **and** passes cryptographic verification (`signtool verify /pa` + `Get-AuthenticodeSignature`, `codesign --verify --deep --strict`, and `cosign verify-blob`); otherwise it remains strictly **`unsigned-preview`**.
  - The GitHub Release `prerelease` / `Latest` channel is controlled separately by SemVer tag syntax: stable tags (`v0.1.0`, `v1.0.0`) publish as **Latest** (`prerelease: false`, enabling `/releases/latest/download` installers), while hyphenated pre-release tags (`v0.1.0-rc.1`, `v1.0.0-beta.1`) publish with `prerelease: true`.
- **Never mislabel unsigned artifacts as signed production releases.**

## 2. Artifact Integrity, Build Provenance, SBOM & Release Truth (`ADR-018`, `ADR-019`, `F-R17-12`)

Every release publishes:

1. `SHA256SUMS.txt` — deterministic SHA-256 checksums for the CLI/server/MCP native archives and SBOM, self-verified during CI release packaging.
2. `sbom.cdx.json` — CycloneDX JSON Software Bill of Materials generated from the locked workspace `Cargo.lock` and covering all three shipped binaries: `prompt2aws-cli`, `prompt2aws-server` (`embed-web,aws-live`), and `prompt2aws-mcp` (`aws-live`). Native Tauri/Desktop installers are retired by `ADR-019`.
3. `release-manifest-v1.0.json` — generated dynamically by [`scripts/generate-release-manifest.ps1`](../scripts/generate-release-manifest.ps1) directly from canonical Rust constants and cross-checked at runtime against the compiled `prompt2aws-mcp` `tools/list` output (`schema_version = 1`, `spec_revision = "1.2"`, `db_migration_version = 9`, `api_contract_version`, `mcp_schema_version`, `mcp_tools_count = 48`, `eca_ruleset_version`, reproducible `embedded_catalog_content_hash` SHA-256 verified against `compute_catalog_content_hash`, `signing_status`, `dependency_risk_register`, and per-artifact byte size + SHA-256).
4. **SLSA Build Provenance Attestation (`actions/attest-build-provenance@v2`):** Generated under minimal OIDC permissions (`id-token: write`, `attestations: write`) on `publish-release` for all release archives (`*.zip`, `*.tar.gz`), `SHA256SUMS.txt`, and `sbom.cdx.json`, and verified with `gh attestation verify` against the generated bundle before publishing.
5. [DEPENDENCY_RISK_REGISTER.md](DEPENDENCY_RISK_REGISTER.md) — tracks `cargo audit` (`0` CVEs, `3` upstream informational `unmaintained` advisories with compensating controls and exit criteria) and the `65`-package pure-core resolved dependency audit across all 13 pure core crates (`ADR-016`).

### 2.1 Verify SHA-256 Checksums Locally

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

### 2.2 Verify GitHub Build Provenance Attestations

Requires [GitHub CLI (`gh`)](https://cli.github.com/):

```bash
# Verify release archive, checksum manifest, and CycloneDX SBOM against GitHub Artifact Attestations
gh attestation verify prompt2aws-x86_64-unknown-linux-gnu.tar.gz --repo quanbao2603/prompt2aws
gh attestation verify SHA256SUMS.txt --repo quanbao2603/prompt2aws
gh attestation verify sbom.cdx.json --repo quanbao2603/prompt2aws
```

### 2.3 Verify Signatures on `signed-release` Builds

When a release has `signing_status: "signed-release"` (signature artifacts `*.sig` / `*.pem` / `*.sigstore.json` attached):

```bash
# Cosign bundle/blob verification (keyless Sigstore OIDC)
cosign verify-blob SHA256SUMS.txt \
  --certificate SHA256SUMS.txt.pem \
  --signature SHA256SUMS.txt.sig \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp "^https://github\.com/quanbao2603/prompt2aws/"

# Or with a published Cosign public key
cosign verify-blob SHA256SUMS.txt --key cosign.pub --signature SHA256SUMS.txt.sig
```

```powershell
# Windows Authenticode verification on extracted binaries
Get-AuthenticodeSignature .\prompt2aws.exe, .\prompt2aws-server.exe, .\prompt2aws-mcp.exe
```

```bash
# macOS codesign verification on extracted binaries
codesign --verify --deep --strict --verbose=2 ./prompt2aws ./prompt2aws-server ./prompt2aws-mcp
```

## 3. Desktop Signing & Updater Retirement

`ADR-019` retires the Tauri Desktop host, platform installers, and updater. The corresponding Tauri signing keys, updater configuration, WebKitGTK packaging, and Desktop transport/parity checks are no longer part of the supported product or release process. Supported release artifacts cover strictly the three entrypoints (`prompt2aws`, `prompt2aws-server` with `embed-web`, and `prompt2aws-mcp`).

## 4. Runtime Security & Operability Invariants (Wave R17)

1. **Pure-Core Entropy Boundary (`ADR-016`, `F-R17-02`):** `p2a-security-core` contains zero `getrandom` or predictable counter/address fallbacks. Production CSPRNG randomness is injected via `EntropySourcePort` (`OsEntropySource` hard-fails with `CSPRNG_UNAVAILABLE` on OS RNG failure), and `p2a-catalog` gates `zip` behind the opt-in `archive` feature.
2. **Whole-Document Save Validation & Destructive Guard (`F-R17-01`):** Every whole-document save, import, and page mutation enforces `DocumentLimits` (e.g., `<=32` pages, `<=16 KiB`/edge description), `ArchitectureValidator`, optimistic CAS (`expected_document_revision`), and semantic destructive replacement approval (`422`/`428`), backed by a persistence-layer `prepare_document` size/limits invariant.
3. **Connection-Bound SSRF DNS Pinning (`F-R17-04`):** Outbound AI HTTP, AWS Live, MiniStack (`reqwest`), and `icon_sync` (`ureq::Agent::with_parts`) resolve DNS with a bounded timeout, validate all IPs against loopback/RFC1918/IMDS/IPv4-mapped IPv6 rules, disable automatic redirects, and pin the socket connector strictly to the validated `SocketAddr` list (eliminating DNS rebinding TOCTOU).
4. **BYOK Secret Isolation & Token Lifecycle (`F-R17-07`, `F-R17-10`):** Web session BYOK keys live strictly in volatile server RAM (`InMemorySecretStore`) while persistent model profiles (`p2a.ai.model.<id>`) use OS Keyring/Memory with truthful `storage_mode` and mandatory `save_profile_with_clear`. `prompt2aws-server` rotates session tokens before expiry with a 300s grace window (`X-P2A-Session-Rotated`), wires `CancelOnDrop` cancellation into long tasks (`catalog/sync`), and `frontend/web` enforces AST static lint (`npm run lint`).
5. **Self-Update Security & Safe Restart (`v0.2.0`):**
   - `prompt2aws update` and `/api/v1/system/update/*` strictly target the official hardcoded repository (`quanbao2603/prompt2aws`) using DNS-pinned HTTPS GitHub hosts only (`OutboundNetPolicy::for_github_release_update()`, zero loopback/private/IMDS access; HTTP routes reject `repo_override`).
   - Automatic background checks can be disabled with `P2A_DISABLE_UPDATE_CHECK=1` and never fail offline startup.
   - Before swapping binaries, `SHA256SUMS.txt` is verified, only allowlisted binaries are extracted (traversal/symlink rejected), `*.prev` backups are retained for rollback, and `prompt2aws-server` executes `PRAGMA wal_checkpoint(TRUNCATE)` before graceful self-restart so SQLite data is preserved with zero loss.
6. **11 Architecture Gates 4.0:** [`scripts/check-architecture-gates.ps1`](../scripts/check-architecture-gates.ps1) verifies all 11 automated gates across pure-core resolved allowlists, narrow `AppServices` facades (`F-R17-08`), zero silent port defaults (`F-R17-11`), mutation validation, and cross-entrypoint/release truth parity.

## 5. Database, Lease & Drift Sync Recovery (`ADR-017`)

1. **SQLite `v9` & Pre-Migration Backup:** `prompt2aws` automatically runs a WAL checkpoint and creates a verified `.backup.sqlite` before applying any schema migration (current: `v9` — `0009_aws_pricing_quote_cache.sql`, adding the 24h AWS quote cache on top of `v8`'s `reasoning_effort`/`max_output_tokens`, `v7`'s `document_history_cursor`, and `v6`'s unified proposals), and strictly rejects databases whose `schema_migrations.version` is newer than `CURRENT_DB_MIGRATION_VERSION` (`FUTURE_MIGRATION`).
2. **Single-Owner Workspace Write Lease (`WorkspaceLeasePort`):** CLI, Local Web Server, and MCP coordinate all mutating operations through a single non-blocking intra-process + cross-process lease (`.prompt2aws/.workspace_write.lock` with CSPRNG `owner_token` and TTL reclamation). Contention immediately returns `LOCK_BUSY` (`PortErrorCategory::Conflict`, HTTP `409 Conflict`, CLI exit code `3`) rather than blocking or overwriting a peer writer.
3. **3-Way `pending_fs` / `fs_promoted` Drift Recovery:** `drift_sync` captures both `prior_manifest` and target `files` SHA-256 digests in `drift_sync_intents.bundle_manifest_json` before atomic multi-file staging/promotion (`write_iac_files_atomic`). On crash recovery (`recover_pending_drift_intents`), `pending_fs` reconciles strictly:
   - Live disk == `files` → advances to `fs_promoted` and completes CAS idempotently.
   - Live disk == `prior_manifest` → marks `rolled_back` cleanly without touching disk.
   - Neither (external edit or torn write) → marks `recovery_required` with redacted audit warning and **never overwrites user files on disk**.
4. **Rollback a binary release:**
   - Built-in rollback (`v0.2.0+`): run `prompt2aws update --rollback --yes` or call `POST /api/v1/system/update/rollback` (Top Toolbar `Update` button next to `Import` -> `Check for Updates` -> `Rollback Previous Version`) to restore the `*.prev` backups atomically and gracefully restart `prompt2aws-server`.
   - Manual fallback: stop `prompt2aws-server` and `prompt2aws-mcp`; replace (`prompt2aws`, `prompt2aws-server`, `prompt2aws-mcp`) with the previous verified release archive (after verifying `SHA256SUMS.txt` and provenance). If a newer schema migration was applied, restore the pre-upgrade `.backup.sqlite` file before starting the older binary.
5. **Recovery of corrupted local DB:** Restore the latest verified `.backup.sqlite` over `prompt2aws.sqlite` and confirm startup passes `PRAGMA quick_check`.
