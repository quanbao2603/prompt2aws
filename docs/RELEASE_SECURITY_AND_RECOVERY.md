# Release Security, Code Signing & Recovery Guide (`prompt2aws`)

This document specifies release artifact verification, signing/notarization status, SBOM checks, and rollback procedures for `prompt2aws`.

## 1. Current Release Signing Status

- **Channel status:** Until EV Authenticode (Windows) and Apple Developer ID + notarization (macOS) certificates are configured in GitHub Actions Secrets, tagged releases built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) are explicitly marked as **`unsigned-preview`** (`prerelease: true`) inside `release-manifest-v1.0.json`.
- **Never mislabel unsigned artifacts as signed production releases.**

## 2. Artifact Integrity & SBOM Verification

Every release publishes:

1. `SHA256SUMS.txt` — deterministic SHA-256 checksums for all native archives, desktop installers, and `prompt2aws-wasm-demo.zip`.
2. `sbom.cdx.json` — CycloneDX JSON Software Bill of Materials generated from the locked `Cargo.lock` dependency graph.
3. `release-manifest-v1.0.json` — contract version matrix (`schema_version`, `spec_revision`, `db_migration_version`, `api_contract_version`, `mcp_schema_version`), commit SHA, `signing_status`, and per-artifact byte size + hash.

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

## 4. Database & Release Rollback / Recovery

1. **SQLite backup before upgrade:** `prompt2aws` automatically creates a checkpointed backup before applying any schema migration and strictly rejects databases whose `schema_migrations.version` is newer than `CURRENT_DB_MIGRATION_VERSION` (preventing silent corruption on downgrade).
2. **Rollback a binary release:**
   - Stop `prompt2aws-server` / `prompt2aws-mcp` / Desktop app.
   - Replace the binary with the previous verified release archive (after checking `SHA256SUMS.txt`).
   - If a newer schema migration was applied, restore the pre-upgrade `.backup.sqlite` file before starting the older binary.
3. **Recovery of corrupted local DB:** Restore the latest verified `.backup.sqlite` over `workspace.sqlite` and confirm startup passes `PRAGMA quick_check`.
