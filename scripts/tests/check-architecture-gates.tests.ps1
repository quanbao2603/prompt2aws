# Positive & Negative Self-Tests for scripts/check-architecture-gates.ps1 (Wave R17-D3)
# Cross-platform: Windows PowerShell 5.1+ AND PowerShell 7+ (`pwsh`).
$ErrorActionPreference = "Stop"

$scriptsDir = Split-Path -Parent $PSScriptRoot
$gatesScript = Join-Path $scriptsDir "check-architecture-gates.ps1"
if (-not (Test-Path $gatesScript)) {
    throw "Cannot locate architecture gates script at '$gatesScript'"
}

# Load pure helper/parser functions from check-architecture-gates.ps1 without executing repo scan.
. $gatesScript -FunctionsOnly

$script:PassedCount = 0
$script:FailedCases = New-Object System.Collections.Generic.List[string]

function Assert-ZeroViolations {
    param(
        [string]$TestName,
        [object[]]$Violations
    )
    $list = @($Violations | Where-Object { -not [string]::IsNullOrWhiteSpace([string]$_) })
    if ($list.Count -ne 0) {
        $script:FailedCases.Add("FAIL [$TestName]: expected 0 violations, got $($list.Count): $($list -join ' | ')")
    } else {
        $script:PassedCount++
        Write-Output "PASS [$TestName]"
    }
}

function Assert-HasViolation {
    param(
        [string]$TestName,
        [object[]]$Violations,
        [string]$ExpectedPattern
    )
    $list = @($Violations | Where-Object { -not [string]::IsNullOrWhiteSpace([string]$_) })
    if ($list.Count -eq 0) {
        $script:FailedCases.Add("FAIL [$TestName]: expected violation matching '$ExpectedPattern', got 0 violations")
        return
    }
    $joined = $list -join "`n"
    if ($joined -notmatch $ExpectedPattern) {
        $script:FailedCases.Add("FAIL [$TestName]: violation did not match '$ExpectedPattern'. Got: $joined")
    } else {
        $script:PassedCount++
        Write-Output "PASS [$TestName]"
    }
}

# ---------------------------------------------------------------------------
# 1. Gate 1: Pure Core Resolved Dependency & Feature Allowlist
# ---------------------------------------------------------------------------
$validTree = @(
    "p2a-application v0.1.0 (D:\Project\prompt2aws\crates\p2a-application) []",
    "p2a-catalog v0.1.0 (D:\Project\prompt2aws\crates\p2a-catalog) [default]",
    "p2a-export v0.1.0 (D:\Project\prompt2aws\crates\p2a-export) []",
    "serde v1.0.229 [default,derive,serde_derive,std]",
    "sha2 v0.10.9 [default,std]"
)
Assert-ZeroViolations -TestName "Gate1-Positive-PureCoreGraph" -Violations @(Test-PureCoreTreeGraph -CrateName "p2a-application" -TreeLines $validTree)

Assert-HasViolation -TestName "Gate1-Negative-ForbiddenGetrandom" `
    -Violations @(Test-PureCoreTreeGraph -CrateName "p2a-security-core" -TreeLines @("p2a-security-core v0.1.0 []", "getrandom v0.3.3 [std]")) `
    -ExpectedPattern 'RESOLVED PURE GRAPH.*getrandom'

Assert-HasViolation -TestName "Gate1-Negative-UnallowlistedTransitiveCrate" `
    -Violations @(Test-PureCoreTreeGraph -CrateName "p2a-ai" -TreeLines @("p2a-ai v0.1.0 []", "unexpected-net-crate v1.0.0 []")) `
    -ExpectedPattern 'PURE ALLOWLIST.*unexpected-net-crate'

Assert-HasViolation -TestName "Gate1-Negative-CatalogArchiveFeature" `
    -Violations @(Test-PureCoreTreeGraph -CrateName "p2a-application" -TreeLines @("p2a-catalog v0.1.0 [archive,default]")) `
    -ExpectedPattern 'PURE FEATURE.*p2a-catalog/archive'

Assert-HasViolation -TestName "Gate1-Negative-ExportPngFeature" `
    -Violations @(Test-PureCoreTreeGraph -CrateName "p2a-export" -TreeLines @("p2a-export v0.1.0 [png]")) `
    -ExpectedPattern 'PURE FEATURE.*p2a-export/png'

# ---------------------------------------------------------------------------
# 2. Gate 2: Narrow AppServices Boundary
# ---------------------------------------------------------------------------
$compAllowlist = @("apps/prompt2aws-server/src/main.rs")
$cleanAppSrc = @'
pub async fn handler(State(state): State<Arc<ServerState>>) {
    let docs = state.services.workspace().list_documents();
}
'@
$cleanAppLines = Get-RustProductionLines (Strip-RustNonCode $cleanAppSrc)
$cleanAppText = ($cleanAppLines | ForEach-Object { $_.Text }) -join "`n"
Assert-ZeroViolations -TestName "Gate2-Positive-NarrowFacade" `
    -Violations @(Test-InboundAppBoundary -RelPath "apps/prompt2aws-server/src/routes/documents.rs" -ProdLines $cleanAppLines -ProdText $cleanAppText -CompositionRootAllowlist $compAllowlist)

$rawPortSrc = @'
pub async fn bad_handler(State(state): State<Arc<ServerState>>) {
    let _ = state.services.docs.get_document("d1");
    let _ = state.services.secret_store.get_secret("k");
}
'@
$rawPortLines = Get-RustProductionLines (Strip-RustNonCode $rawPortSrc)
$rawPortText = ($rawPortLines | ForEach-Object { $_.Text }) -join "`n"
Assert-HasViolation -TestName "Gate2-Negative-RawPortAccess" `
    -Violations @(Test-InboundAppBoundary -RelPath "apps/prompt2aws-server/src/routes/documents.rs" -ProdLines $rawPortLines -ProdText $rawPortText -CompositionRootAllowlist $compAllowlist) `
    -ExpectedPattern 'F-R17-08'

# ---------------------------------------------------------------------------
# 3. Gate 3 Helper: Brace-Tracked #[cfg(test)] Filter
# ---------------------------------------------------------------------------
$cfgTestResumeSrc = @'
#[cfg(test)]
mod tests {
    fn t() { let _ = Some(1).unwrap(); }
}
pub fn prod_after_test() -> i32 {
    Some(42).unwrap()
}
'@
$prodAfter = Get-RustProductionLines (Strip-RustNonCode $cfgTestResumeSrc)
$prodAfterJoined = ($prodAfter | ForEach-Object { $_.Text }) -join "`n"
if ($prodAfterJoined -match '\.unwrap\s*\(') {
    $script:PassedCount++
    Write-Output "PASS [Gate3-Negative-BraceTrackedResumeAfterCfgTest]"
} else {
    $script:FailedCases.Add("FAIL [Gate3-Negative-BraceTrackedResumeAfterCfgTest]: failed to resume scanning after #[cfg(test)] mod closed")
}

# ---------------------------------------------------------------------------
# 4. Gate 4: Mutation Limits/Validator, Port Conformance & Entrypoint Safety
# ---------------------------------------------------------------------------
$validSaveReplace = @'
impl<'a> WorkspaceDocumentService<'a> {
    pub(super) fn save_document_validated(&self, doc: &ArchitectureDocument, catalog: &CatalogRegistry) {
        let canonical = canonicalize_document(doc);
        check_document_limits(&canonical, DocumentLimits::default())?;
        let validation = ArchitectureValidator::new(catalog).validate(&canonical, ValidatorOptions::default());
    }
}
'@
Assert-ZeroViolations -TestName "Gate4-Positive-SaveDocumentLimitsAndValidator" `
    -Violations @(Test-RustFunctionRequiredCalls -RelPath "save_replace.rs" -ProdText (Strip-RustNonCode $validSaveReplace) -FnName "save_document_validated" -RequiredPatterns @('\bcheck_document_limits\b', '\bArchitectureValidator\b'))

$missingValidatorSave = @'
impl<'a> WorkspaceDocumentService<'a> {
    pub(super) fn save_document_validated(&self, doc: &ArchitectureDocument) {
        let canonical = canonicalize_document(doc);
        check_document_limits(&canonical, DocumentLimits::default())?;
    }
}
'@
Assert-HasViolation -TestName "Gate4-Negative-SaveMissingValidator" `
    -Violations @(Test-RustFunctionRequiredCalls -RelPath "save_replace.rs" -ProdText (Strip-RustNonCode $missingValidatorSave) -FnName "save_document_validated" -RequiredPatterns @('\bcheck_document_limits\b', '\bArchitectureValidator\b')) `
    -ExpectedPattern 'ArchitectureValidator'

$missingLimitsPrepare = @'
pub(super) fn prepare_document(doc: &ArchitectureDocument) -> Result<(), PersistenceError> {
    let canonical = canonicalize_document(doc);
    Ok(())
}
'@
Assert-HasViolation -TestName "Gate4-Negative-SqlitePrepareMissingLimits" `
    -Violations @(Test-RustFunctionRequiredCalls -RelPath "sqlite/mod.rs" -ProdText (Strip-RustNonCode $missingLimitsPrepare) -FnName "prepare_document" -RequiredPatterns @('\bcheck_document_limits\b')) `
    -ExpectedPattern 'check_document_limits'

$validPortTrait = @'
pub trait DocumentRepository: Send + Sync {
    fn commit_document_change_with_cas_v6(
        &self,
        doc: &ArchitectureDocument,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError>;
    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError>;
    fn apply_history_cursor_transition_atomic(&self, doc: &ArchitectureDocument) -> Result<DocumentSummary, PortError>;
}
'@
Assert-ZeroViolations -TestName "Gate4-Positive-RequiredPortMethods" `
    -Violations @(Test-PortMethodsNoDefaultBody -RelPath "persistence.rs" -ProdText (Strip-RustNonCode $validPortTrait) -RequiredMethods @("commit_document_change_with_cas_v6", "delete_document_with_receipt_atomic", "apply_history_cursor_transition_atomic"))

$silentDefaultPortTrait = @'
pub trait DocumentRepository: Send + Sync {
    fn commit_document_change_with_cas_v6(
        &self,
        doc: &ArchitectureDocument,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        self.commit_document_change_atomic(doc, None, None, None, None)
    }
}
'@
Assert-HasViolation -TestName "Gate4-Negative-SilentDefaultInPorts" `
    -Violations @(Test-PortMethodsNoDefaultBody -RelPath "persistence.rs" -ProdText (Strip-RustNonCode $silentDefaultPortTrait) -RequiredMethods @("commit_document_change_with_cas_v6")) `
    -ExpectedPattern "commit_document_change_with_cas_v6.*silent-downgrade default body"

$silentDefaultIacPort = @'
pub trait WorkspaceIacFilePort: Send + Sync {
    fn write_iac_files_atomic(&self, files: &[(String, String)]) -> Result<(), PortError> {
        for (p, c) in files { self.write_bounded_iac_file(p, c)?; }
        Ok(())
    }
}
'@
Assert-HasViolation -TestName "Gate4-Negative-SilentDefaultWriteIacFilesAtomic" `
    -Violations @(Test-PortMethodsNoDefaultBody -RelPath "persistence_iac.rs" -ProdText (Strip-RustNonCode $silentDefaultIacPort) -RequiredMethods @("write_iac_files_atomic")) `
    -ExpectedPattern "write_iac_files_atomic.*silent-downgrade default body"

$badRouteSrc = @'
pub async fn bad_route() {
    let _ = std::fs::write("leak.txt", b"x");
}
'@
$badRouteLines = Get-RustProductionLines (Strip-RustNonCode $badRouteSrc)
Assert-HasViolation -TestName "Gate4-Negative-DirectFsWriteInRoute" `
    -Violations @(Test-InboundMutationEntrypoint -RelPath "apps/prompt2aws-server/src/routes/bad.rs" -RawSource $badRouteSrc -ProdLines $badRouteLines -ProdText $badRouteSrc) `
    -ExpectedPattern 'direct filesystem mutation'

# ---------------------------------------------------------------------------
# 5. Gate 11: Cross-Entrypoint Parity & Release/CI Truth
# ---------------------------------------------------------------------------
$rustSamples = @'
pub const CANONICAL_SAMPLE_KEYS: &[&str] = &[
    "blank",
    "aws_workload_discovery",
    "serverless_incident_remediation",
];
'@
$tsDocTypesOk = @'
export type SampleId =
  | "blank"
  | "aws_workload_discovery"
  | "serverless_incident_remediation";
'@
$tsDropdownOk = @'
const EXAMPLE_ITEMS = [
  { id: "aws_workload_discovery", title: "A" },
  { id: "serverless_incident_remediation", title: "B" }
];
onCreateSample("blank");
'@
Assert-ZeroViolations -TestName "Gate11-Positive-SampleParity" `
    -Violations @(Test-SampleRegistryParity -RustSampleTemplatesSrc $rustSamples -TsDocumentTypesSrc $tsDocTypesOk -TsSampleDropdownSrc $tsDropdownOk)

$tsDocTypesStale = @'
export type SampleId =
  | "blank"
  | "aws_workload_discovery";
'@
Assert-HasViolation -TestName "Gate11-Negative-StaleSampleId" `
    -Violations @(Test-SampleRegistryParity -RustSampleTemplatesSrc $rustSamples -TsDocumentTypesSrc $tsDocTypesStale -TsSampleDropdownSrc $tsDropdownOk) `
    -ExpectedPattern 'SampleId in document\.ts drifted.*serverless_incident_remediation'

$tsDropdownStale = @'
const EXAMPLE_ITEMS = [
  { id: "aws_workload_discovery", title: "A" }
];
onCreateSample("blank");
'@
Assert-HasViolation -TestName "Gate11-Negative-StaleSampleDropdown" `
    -Violations @(Test-SampleRegistryParity -RustSampleTemplatesSrc $rustSamples -TsDocumentTypesSrc $tsDocTypesOk -TsSampleDropdownSrc $tsDropdownStale) `
    -ExpectedPattern 'SampleDropdown\.tsx options drifted.*serverless_incident_remediation'

$handlersTsOk = 'export function d(inv: any) { return inv("cmd_get_document", {}); }'
$transportTsOk = 'export class T { f() { return this.invokeCmd<unknown>("cmd_health"); } }'
$mainRsOk = @'
fn main() {
    tauri::Builder::default().invoke_handler(tauri::generate_handler![
        cmd_health,
        cmd_get_document,
    ]);
}
'@
Assert-ZeroViolations -TestName "Gate11-Positive-TauriCommandParity" `
    -Violations @(Test-TauriCommandParity -TauriRouteHandlersTs $handlersTsOk -TauriTransportTs $transportTsOk -TauriMainRs $mainRsOk)

$handlersTsMissing = 'export function d(inv: any) { return inv("cmd_missing_page_op", {}); }'
Assert-HasViolation -TestName "Gate11-Negative-MissingTauriCommand" `
    -Violations @(Test-TauriCommandParity -TauriRouteHandlersTs $handlersTsMissing -TauriTransportTs $transportTsOk -TauriMainRs $mainRsOk) `
    -ExpectedPattern 'cmd_missing_page_op'

$releaseOk = @'
cargo cyclonedx --format json --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml --override-filename sbom-tauri
("prompt2aws-tauri-app", "apps/prompt2aws-desktop/src-tauri/sbom-tauri*.json")
./scripts/generate-release-manifest.ps1 -CheckOnly
'@
Assert-ZeroViolations -TestName "Gate11-Positive-ReleaseTruth" `
    -Violations @(Test-ReleaseWorkflowTruth -ReleaseYmlContent $releaseOk -ManifestGeneratorContent "dynamic")

$releaseStale = @'
Write-Host "Smoke test PASSED (MCP 26 tools verified)"
db_migration_version = 4
cargo cyclonedx --format json --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml
'@
Assert-HasViolation -TestName "Gate11-Negative-StaleReleaseConstants" `
    -Violations @(Test-ReleaseWorkflowTruth -ReleaseYmlContent $releaseStale -ManifestGeneratorContent "dynamic") `
    -ExpectedPattern 'stale hardcoded MCP 26 tools'

Assert-ZeroViolations -TestName "Gate11-Positive-CatalogSha256" `
    -Violations @(Test-EmbeddedCatalogDigest -CatalogJsonContent '{"content_hash":"sha256:f80f7fc32a4071c3e24364da313cbf701482c3e8fb382811f7bfb3bf9a564a6d"}')

Assert-HasViolation -TestName "Gate11-Negative-PlaceholderCatalogHash" `
    -Violations @(Test-EmbeddedCatalogDigest -CatalogJsonContent '{"content_hash":"sha256:embedded-baseline-metadata-only-v1"}') `
    -ExpectedPattern 'placeholder content_hash'

$ciOk = @'
jobs:
  rust-workspace:
    runs-on: ubuntu-latest
    steps:
      - run: cargo test --workspace --all-features
  frontend-web:
    runs-on: ubuntu-latest
    steps:
      - run: npm run lint
      - run: npm run build
      - run: |
          cargo check --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml
          cargo clippy --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
          cargo test --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml
  windows-cross-check:
    runs-on: windows-latest
    steps:
      - run: npm run build
      - run: |
          cargo check --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml
          cargo clippy --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
          cargo test --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml
'@
Assert-ZeroViolations -TestName "Gate11-Positive-CiWorkflow" `
    -Violations @(Test-CiWorkflowParity -CiYmlContent $ciOk)

$ciMissingLint = $ciOk.Replace("npm run lint", "npm run noop")
Assert-HasViolation -TestName "Gate11-Negative-CiMissingLint" `
    -Violations @(Test-CiWorkflowParity -CiYmlContent $ciMissingLint) `
    -ExpectedPattern 'npm run lint'

if ($script:FailedCases.Count -gt 0) {
    throw ("ARCHITECTURE GATE SELF-TESTS FAILED ($($script:FailedCases.Count) failure(s)):`n" + ($script:FailedCases -join "`n"))
}

Write-Output "ALL_ARCHITECTURE_GATE_SELF_TESTS_PASSED ($($script:PassedCount) cases)"
