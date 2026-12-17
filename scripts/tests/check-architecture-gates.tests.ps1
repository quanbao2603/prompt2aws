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
    let docs = state.services.document_queries().list_documents();
    let has_pricing = state.services.cloud_pricing().has_cloud_pricing();
}
'@
$cleanAppLines = Get-RustProductionLines (Strip-RustNonCode $cleanAppSrc)
$cleanAppText = ($cleanAppLines | ForEach-Object { $_.Text }) -join "`n"
Assert-ZeroViolations -TestName "Gate2-Positive-NarrowFacade" `
    -Violations @(Test-InboundAppBoundary -RelPath "apps/prompt2aws-server/src/routes/documents.rs" -ProdLines $cleanAppLines -ProdText $cleanAppText -CompositionRootAllowlist $compAllowlist)

$rawPortSrc = @'
pub async fn bad_handler(State(state): State<Arc<ServerState>>) {
    let _ = state.services.doc_reads.get_document("d1");
    let _ = state.services.secret_reader.get_secret("k");
    let _ = state.services.cloud_pricing.as_ref();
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
impl<'a> DocumentLifecycleService<'a> {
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
impl<'a> DocumentLifecycleService<'a> {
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
pub trait DocumentWritePort: Send + Sync {
    fn commit_atomic(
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
    -Violations @(Test-PortMethodsNoDefaultBody -RelPath "persistence.rs" -ProdText (Strip-RustNonCode $validPortTrait) -RequiredMethods @("commit_atomic", "delete_document_with_receipt_atomic", "apply_history_cursor_transition_atomic"))

$silentDefaultPortTrait = @'
pub trait DocumentWritePort: Send + Sync {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        Err(PortError::not_supported("silent default"))
    }
}
'@
Assert-HasViolation -TestName "Gate4-Negative-SilentDefaultInPorts" `
    -Violations @(Test-PortMethodsNoDefaultBody -RelPath "persistence.rs" -ProdText (Strip-RustNonCode $silentDefaultPortTrait) -RequiredMethods @("commit_atomic")) `
    -ExpectedPattern "commit_atomic.*silent-downgrade default body"

$silentDefaultIacPort = @'
pub trait WorkspaceIacWriter: Send + Sync {
    fn write_iac_files_atomic(&self, files: &[(String, String)]) -> Result<(), PortError> {
        let _ = files;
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

$desktopRetiredArgs = @{
    WorkspacePackageNames = @("prompt2aws-cli", "prompt2aws-server", "prompt2aws-mcp")
    DesktopAppPresent = $false
    TauriTransportPresent = $false
    TauriRouteHandlersPresent = $false
    TauriParityTestPresent = $false
    ClientSource = 'export const client = new HttpTransport(baseUrl, token);'
    ViteConfigSource = 'return "ai-models";'
    CiYmlContent = "cargo test --workspace --all-features"
    ReleaseYmlContent = "cargo cyclonedx --override-filename sbom-cli sbom-server sbom-mcp"
    ReadmeContent = "The application has exactly three supported entrypoints: Local Web Canvas, CLI, and MCP Server"
    ContributingContent = "CLI, server, and MCP"
    ReleaseGuideContent = "CLI/server/MCP artifacts only"
}
Assert-ZeroViolations -TestName "Gate11-Positive-DesktopRetired-ThreeEntrypoints" `
    -Violations @(Test-DesktopRetired @desktopRetiredArgs)

$desktopStillInWorkspace = $desktopRetiredArgs.Clone()
$desktopStillInWorkspace.WorkspacePackageNames = @("prompt2aws-cli", "prompt2aws-server", "prompt2aws-mcp", "prompt2aws-desktop")
Assert-HasViolation -TestName "Gate11-Negative-DesktopWorkspaceMember" `
    -Violations @(Test-DesktopRetired @desktopStillInWorkspace) `
    -ExpectedPattern 'prompt2aws-desktop remains in the Cargo workspace'

$unexpectedFourthApp = $desktopRetiredArgs.Clone()
$unexpectedFourthApp.WorkspacePackageNames = @("prompt2aws-cli", "prompt2aws-server", "prompt2aws-mcp", "prompt2aws-vscode")
Assert-HasViolation -TestName "Gate11-Negative-FourthInboundApp" `
    -Violations @(Test-DesktopRetired @unexpectedFourthApp) `
    -ExpectedPattern 'expected exactly CLI/server/MCP inbound apps'

$tauriRuntimeStillPresent = $desktopRetiredArgs.Clone()
$tauriRuntimeStillPresent.ClientSource = 'if (isTauriRuntime()) return new TauriTransport();'
Assert-HasViolation -TestName "Gate11-Negative-TauriRuntimeDetection" `
    -Violations @(Test-DesktopRetired @tauriRuntimeStillPresent) `
    -ExpectedPattern 'auto-detects or dispatches Tauri IPC'

$readmeStillFourApps = $desktopRetiredArgs.Clone()
$readmeStillFourApps.ReadmeContent = "Four thin entrypoints include Tauri v2 Desktop"
Assert-HasViolation -TestName "Gate11-Negative-READMEClaimsDesktop" `
    -Violations @(Test-DesktopRetired @readmeStillFourApps) `
    -ExpectedPattern 'README still describes Desktop as a supported entrypoint'

$tauriReleaseStillPresent = $desktopRetiredArgs.Clone()
$tauriReleaseStillPresent.ReleaseYmlContent = "cargo cyclonedx apps/prompt2aws-desktop/src-tauri/Cargo.toml"
Assert-HasViolation -TestName "Gate11-Negative-TauriReleaseArtifacts" `
    -Violations @(Test-DesktopRetired @tauriReleaseStillPresent) `
    -ExpectedPattern 'CI or release workflow still builds or packages Desktop/Tauri'

$releaseOk = @'
cargo cyclonedx --format json --manifest-path apps/prompt2aws-cli/Cargo.toml --override-filename sbom-cli
cargo cyclonedx --format json --manifest-path apps/prompt2aws-server/Cargo.toml --override-filename sbom-server
cargo cyclonedx --format json --manifest-path apps/prompt2aws-mcp/Cargo.toml --override-filename sbom-mcp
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
      - run: npm run test:e2e
  windows-cross-check:
    runs-on: windows-latest
    steps:
      - run: cargo test -p prompt2aws-cli -p prompt2aws-mcp -p p2a-adapters --all-features
'@
Assert-ZeroViolations -TestName "Gate11-Positive-CiWorkflow" `
    -Violations @(Test-CiWorkflowParity -CiYmlContent $ciOk)

$ciMissingLint = $ciOk.Replace("npm run lint", "npm run noop")
Assert-HasViolation -TestName "Gate11-Negative-CiMissingLint" `
    -Violations @(Test-CiWorkflowParity -CiYmlContent $ciMissingLint) `
    -ExpectedPattern 'npm run lint'

$ciStillBuildsDesktop = $ciOk + "`n  desktop-tauri: cargo check --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml"
Assert-HasViolation -TestName "Gate11-Negative-CiDesktopBuild" `
    -Violations @(Test-CiWorkflowParity -CiYmlContent $ciStillBuildsDesktop) `
    -ExpectedPattern 'retired Desktop/Tauri build steps'

$riskRegOk = @'
RUSTSEC-2026-0206 rustybuzz 0.20.1
RUSTSEC-2026-0192 ttf-parser 0.25.1
base64 0.22.1
windows-sys 0.52.0
windows-targets 0.52.6 windows_*
Milestones Exit Criteria Quarterly cargo audit cargo deny check p2a-export --no-default-features
'@
$denyOk = @'
[advisories]
ignore = []
[bans]
skip = [
    { crate = "base64@0.22.1", reason = "test" },
    { crate = "windows-sys@0.52.0", reason = "test" },
    { crate = "windows_x86_64_msvc@0.52.6", reason = "test" },
]
'@
$lockOk = @'
[[package]]
name = "rustybuzz"
version = "0.20.1"

[[package]]
name = "ttf-parser"
version = "0.25.1"

[[package]]
name = "base64"
version = "0.22.1"

[[package]]
name = "windows-sys"
version = "0.52.0"

[[package]]
name = "windows_x86_64_msvc"
version = "0.52.6"
'@
Assert-ZeroViolations -TestName "Gate11-Positive-DependencyRiskRegisterParity" `
    -Violations @(Test-DependencyRiskRegisterParity -RiskRegisterContent $riskRegOk -DenyTomlContent $denyOk -CargoLockContent $lockOk)

Assert-HasViolation -TestName "Gate11-Negative-RiskRegisterTauriRef" `
    -Violations @(Test-DependencyRiskRegisterParity -RiskRegisterContent ($riskRegOk + "`nsrc-tauri") -DenyTomlContent $denyOk -CargoLockContent $lockOk) `
    -ExpectedPattern 'retired Desktop/Tauri'

Assert-HasViolation -TestName "Gate11-Negative-RiskRegisterMissingAdvisory" `
    -Violations @(Test-DependencyRiskRegisterParity -RiskRegisterContent ($riskRegOk.Replace("RUSTSEC-2026-0206", "RUSTSEC-0000-0000")) -DenyTomlContent $denyOk -CargoLockContent $lockOk) `
    -ExpectedPattern 'missing tracked advisory.*RUSTSEC-2026-0206'

Assert-HasViolation -TestName "Gate11-Negative-DenyTomlStaleSkip" `
    -Violations @(Test-DependencyRiskRegisterParity -RiskRegisterContent $riskRegOk -DenyTomlContent ($denyOk.Replace("base64@0.22.1", "base64@0.21.0")) -CargoLockContent $lockOk) `
    -ExpectedPattern 'deny\.toml skip entry.*base64@0\.21\.0.*stale'

Assert-HasViolation -TestName "Gate11-Negative-DenyTomlSilentIgnore" `
    -Violations @(Test-DependencyRiskRegisterParity -RiskRegisterContent $riskRegOk -DenyTomlContent ($denyOk.Replace("ignore = []", 'ignore = ["RUSTSEC-2026-0206"]')) -CargoLockContent $lockOk) `
    -ExpectedPattern '\[advisories\]\.ignore must be empty'

# ---------------------------------------------------------------------------
# 6. Architecture Gates 4.0 Regression Suite (Wave S5-1)
# ---------------------------------------------------------------------------

# 6A. Gate 1: Pure-core Clock ban, PNG embedded font default, adapters DAG, thin infra Cargo.toml, getrandom isolation
$clockCleanSrc = @'
pub fn measure(clock: &dyn ClockPort) -> u64 {
    clock.now_monotonic_ms()
}
'@
$clockCleanLines = Get-RustProductionLines (Strip-RustNonCode $clockCleanSrc)
Assert-ZeroViolations -TestName "Gate1-Positive-PureCoreClockPort" `
    -Violations @(Test-PureCoreNoClockLeak -RelPath "crates/p2a-ai/src/healer/mod.rs" -ProdLines $clockCleanLines)

$clockBadSrc = @'
use std::time::Instant;
pub fn elapsed() -> u64 {
    let started = Instant::now();
    started.elapsed().as_millis() as u64
}
'@
$clockBadLines = Get-RustProductionLines (Strip-RustNonCode $clockBadSrc)
Assert-HasViolation -TestName "Gate1-Negative-InstantNowInPureCore" `
    -Violations @(Test-PureCoreNoClockLeak -RelPath "crates/p2a-ai/src/healer/mod.rs" -ProdLines $clockBadLines) `
    -ExpectedPattern 'forbidden wall/monotonic clock call.*Instant::now'

$pngOkSrc = @'
const EMBEDDED_FALLBACK_FONT: &[u8] = include_bytes!("../assets/fonts/Roboto-Regular.ttf");
fn build_fontdb_with_fallback(load_system: bool) {
    if load_system {
        db.load_system_fonts();
    }
}
impl Default for PngExportOptions {
    fn default() -> Self { Self { allow_system_font_fallback: false } }
}
impl Default for PngPreviewOptions {
    fn default() -> Self { Self { allow_system_font_fallback: false } }
}
'@
Assert-ZeroViolations -TestName "Gate1-Positive-PngDeterministicFontDefault" `
    -Violations @(Test-PngDeterministicFontDefault -RelPath "crates/p2a-export/src/png.rs" -ProdText (Strip-RustNonCode $pngOkSrc))

$pngBadSrc = @'
const EMBEDDED_FALLBACK_FONT: &[u8] = include_bytes!("../assets/fonts/Roboto-Regular.ttf");
fn build_fontdb_with_fallback(_load_system: bool) {
    db.load_system_fonts();
}
impl Default for PngExportOptions {
    fn default() -> Self { Self { allow_system_font_fallback: false } }
}
impl Default for PngPreviewOptions {
    fn default() -> Self { Self { allow_system_font_fallback: false } }
}
'@
Assert-HasViolation -TestName "Gate1-Negative-PngUnconditionalLoadSystemFonts" `
    -Violations @(Test-PngDeterministicFontDefault -RelPath "crates/p2a-export/src/png.rs" -ProdText (Strip-RustNonCode $pngBadSrc)) `
    -ExpectedPattern 'unconditional load_system_fonts\(\) is forbidden'

$adaptersAiClean = Get-RustProductionLines (Strip-RustNonCode 'use crate::shared::http_transport::HttpClient;')
Assert-ZeroViolations -TestName "Gate1-Positive-AdaptersInternalDag" `
    -Violations @(Test-AdaptersInternalDag -RelPath "crates/p2a-adapters/src/ai/bedrock/mod.rs" -ProdLines $adaptersAiClean)

$adaptersAiCycle = Get-RustProductionLines (Strip-RustNonCode 'use crate::cloud::aws_live::transport::sign;')
Assert-HasViolation -TestName "Gate1-Negative-AdaptersAiToCloudCycle" `
    -Violations @(Test-AdaptersInternalDag -RelPath "crates/p2a-adapters/src/ai/bedrock/mod.rs" -ProdLines $adaptersAiCycle) `
    -ExpectedPattern 'forbidden ai -> cloud cycle'

$adaptersCloudCycle = Get-RustProductionLines (Strip-RustNonCode 'use crate::ai::retry_policy::retry;')
Assert-HasViolation -TestName "Gate1-Negative-AdaptersCloudToAiCycle" `
    -Violations @(Test-AdaptersInternalDag -RelPath "crates/p2a-adapters/src/cloud/aws_live/transport.rs" -ProdLines $adaptersCloudCycle) `
    -ExpectedPattern 'forbidden cloud -> ai cycle'

$infraTomlOk = @'
[dependencies]
p2a-adapters = { workspace = true, features = ["bedrock"] }
p2a-application.workspace = true
p2a-catalog.workspace = true
p2a-persistence.workspace = true
'@
Assert-ZeroViolations -TestName "Gate1-Positive-InfraManifestThin" `
    -Violations @(Test-InfraManifestThin -CargoTomlContent $infraTomlOk)

$infraTomlBadArchive = $infraTomlOk.Replace('p2a-catalog.workspace = true', 'p2a-catalog = { workspace = true, features = ["archive"] }')
Assert-HasViolation -TestName "Gate1-Negative-InfraManifestCatalogArchive" `
    -Violations @(Test-InfraManifestThin -CargoTomlContent $infraTomlBadArchive) `
    -ExpectedPattern "must not activate p2a-catalog 'archive' feature"

$infraTomlBadUreq = $infraTomlOk + "`nureq.workspace = true"
Assert-HasViolation -TestName "Gate1-Negative-InfraManifestUreq" `
    -Violations @(Test-InfraManifestThin -CargoTomlContent $infraTomlBadUreq) `
    -ExpectedPattern "forbidden HTTP client dependency 'ureq'"

$getrandomSecOk = Get-RustProductionLines (Strip-RustNonCode 'getrandom::fill(dest)?;')
Assert-ZeroViolations -TestName "Gate1-Positive-GetrandomInSecurity" `
    -Violations @(Test-GetrandomBoundary -RelPath "crates/p2a-security/src/workspace_key.rs" -ProdLines $getrandomSecOk)

$getrandomServerBad = Get-RustProductionLines (Strip-RustNonCode 'let _ = getrandom::fill(&mut buf);')
Assert-HasViolation -TestName "Gate1-Negative-GetrandomOutsideSecurity" `
    -Violations @(Test-GetrandomBoundary -RelPath "apps/prompt2aws-server/src/middleware.rs" -ProdLines $getrandomServerBad) `
    -ExpectedPattern 'direct getrandom usage is forbidden outside crates/p2a-security/src/'

# 6B. Gate 2 & Gate 4: AppServices facades + non-pub ports, Server 100% zero disk I/O, read-only GET handlers
$wiringOk = @'
pub struct AppServices {
    pub catalog: Arc<CatalogService>,
    pub(crate) doc_reads: Arc<dyn DocumentReadPort>,
    pub(crate) doc_writes: Arc<dyn DocumentWritePort>,
}
'@
$facadesModOk = @'
pub use ai::AiArchitectFacade;
pub use auth_model::AuthModelFacade;
pub use cloud_pricing::CloudPricingFacade;
pub use document_commands::DocumentCommands;
pub use document_queries::DocumentQueries;
pub use governance::GovernanceDriftFacade;
pub use pages::PageCommands;
pub use proposals::ProposalWorkflowFacade;
pub use render_export::RenderExportFacade;
pub use versions::VersionHistoryFacade;
pub use workspace_policy::WorkspacePolicyFacade;
'@
$accessorsOk = @'
impl AppServices {
    pub fn document_commands(&self) -> DocumentCommands<'_> { todo!() }
    pub fn document_queries(&self) -> DocumentQueries<'_> { todo!() }
    pub fn page_commands(&self) -> PageCommands<'_> { todo!() }
    pub fn version_history(&self) -> VersionHistoryFacade<'_> { todo!() }
    pub fn proposal_workflow(&self) -> ProposalWorkflowFacade<'_> { todo!() }
    pub fn ai_architect(&self) -> AiArchitectFacade<'_> { todo!() }
    pub fn render_export(&self) -> RenderExportFacade<'_> { todo!() }
    pub fn governance_drift(&self) -> GovernanceDriftFacade<'_> { todo!() }
    pub fn cloud_pricing(&self) -> CloudPricingFacade<'_> { todo!() }
    pub fn auth_model(&self) -> AuthModelFacade<'_> { todo!() }
    pub fn workspace_policy(&self) -> WorkspacePolicyFacade<'_> { todo!() }
}
'@
Assert-ZeroViolations -TestName "Gate2-Positive-AppServicesFacadesAndNonPubPorts" `
    -Violations @(Test-AppServicesFacades -WiringRelPath "crates/p2a-application/src/app_services/wiring.rs" -WiringProdText $wiringOk -FacadesModProdText $facadesModOk -FacadeAccessorsProdText $accessorsOk)

$wiringBadPubPort = $wiringOk.Replace('pub(crate) doc_reads:', 'pub doc_reads:')
Assert-HasViolation -TestName "Gate2-Negative-AppServicesPublicRawPort" `
    -Violations @(Test-AppServicesFacades -WiringRelPath "crates/p2a-application/src/app_services/wiring.rs" -WiringProdText $wiringBadPubPort -FacadesModProdText $facadesModOk -FacadeAccessorsProdText $accessorsOk) `
    -ExpectedPattern 'AppServices raw port field MUST be pub\(crate\)'

$accessorsMissingPolicy = $accessorsOk.Replace('pub fn workspace_policy(&self) -> WorkspacePolicyFacade', 'pub fn other(&self) -> OtherFacade')
Assert-HasViolation -TestName "Gate2-Negative-MissingDomainFacadeAccessor" `
    -Violations @(Test-AppServicesFacades -WiringRelPath "crates/p2a-application/src/app_services/wiring.rs" -WiringProdText $wiringOk -FacadesModProdText $facadesModOk -FacadeAccessorsProdText $accessorsMissingPolicy) `
    -ExpectedPattern 'missing AppServices::workspace_policy'

$badServerStateSrc = @'
pub fn persist_state_leaked() {
    let _ = std::fs::write("waivers.yaml", b"leak");
}
'@
$badServerStateLines = Get-RustProductionLines (Strip-RustNonCode $badServerStateSrc)
Assert-HasViolation -TestName "Gate4-Negative-DirectFsWriteInServerState" `
    -Violations @(Test-InboundMutationEntrypoint -RelPath "apps/prompt2aws-server/src/state.rs" -RawSource $badServerStateSrc -ProdLines $badServerStateLines -ProdText $badServerStateSrc) `
    -ExpectedPattern 'direct filesystem mutation'

$serverGetRouterOk = @'
pub fn build_routes() -> Router<ServerState> {
    Router::new().route("/documents/{id}/review", get(review_document_handler))
}
'@
$serverGetHandlerOk = @'
fn evaluate_review(app: &AppFacadeState, id: &str) {
    let _ = app.document_queries().get_document(id);
}
pub async fn review_document_handler(State(app): State<AppFacadeState>, Path(id): Path<String>) {
    evaluate_review(&app, &id);
}
'@
Assert-ZeroViolations -TestName "Gate4-Positive-ServerGetHandlerReadOnly" `
    -Violations @(Test-ServerGetHandlersReadOnly -ServerProdTextByRel @{
        "apps/prompt2aws-server/src/routes/mod.rs" = $serverGetRouterOk
        "apps/prompt2aws-server/src/eca_routes/review.rs" = $serverGetHandlerOk
    })

$serverGetHandlerMutating = @'
fn get_latest_review(proposals: &ProposalWorkflowFacade) {
    let _ = proposals.record_run(&run);
}
pub async fn review_document_handler(State(app): State<AppFacadeState>) {
    get_latest_review(&app.proposal_workflow());
}
'@
Assert-HasViolation -TestName "Gate4-Negative-ServerGetHandlerMutatesViaHelper" `
    -Violations @(Test-ServerGetHandlersReadOnly -ServerProdTextByRel @{
        "apps/prompt2aws-server/src/routes/mod.rs" = $serverGetRouterOk
        "apps/prompt2aws-server/src/eca_routes/review.rs" = $serverGetHandlerMutating
    }) `
    -ExpectedPattern "HTTP GET handler 'review_document_handler' invokes mutating method '\.record_run'"

# 6C. Gate 6 & Gate 9: too_many_arguments <= 5 budget & forbidden utils/common/misc names
$underBudget = Test-TooManyArgumentsBudget -ProdTextByRel @{
    "a.rs" = "#[allow(clippy::too_many_arguments)]`nfn f() {}"
    "b.rs" = "#[allow(clippy::too_many_arguments)]`nfn g() {}"
} -MaxAllowed 5
if ($underBudget.Passed -and $underBudget.Count -eq 2) {
    $script:PassedCount++
    Write-Output "PASS [Gate6-Positive-TooManyArgumentsWithinBudget]"
} else {
    $script:FailedCases.Add("FAIL [Gate6-Positive-TooManyArgumentsWithinBudget]: expected Passed=true and Count=2")
}

$overBudget = Test-TooManyArgumentsBudget -ProdTextByRel @{
    "a.rs" = ("#[allow(clippy::too_many_arguments)]`n" * 6)
} -MaxAllowed 5
if ((-not $overBudget.Passed) -and $overBudget.Count -eq 6) {
    $script:PassedCount++
    Write-Output "PASS [Gate6-Negative-TooManyArgumentsOverBudget]"
} else {
    $script:FailedCases.Add("FAIL [Gate6-Negative-TooManyArgumentsOverBudget]: expected Passed=false and Count=6, got $($overBudget.Count)")
}

Assert-HasViolation -TestName "Gate9-Negative-ForbiddenUtilDirectory" `
    -Violations @(Test-NoForbiddenUtilNames -CandidateRelPaths @("crates/p2a-application/src/utils/helpers.rs")) `
    -ExpectedPattern "forbidden generic utility name 'utils'"

# 6D. Gate 11: Adapter hardcoded catalog IDs, stale .cargo/audit.toml, CLI HELP_COMMAND_GROUPS parity
$badAdapterEntry = [PSCustomObject]@{
    RelPath = "crates/p2a-adapters/src/cloud/mock_cloud.rs"
    Raw = 'pub fn sample() -> &''static str { "service:s3" }'
    ProdLines = @(Get-RustProductionLines (Strip-RustNonCode 'pub fn sample() -> &''static str { "service:s3" }'))
}
Assert-HasViolation -TestName "Gate11-Negative-HardcodedServiceIdInAdapters" `
    -Violations @(Test-AdaptersNoHardcodedCatalogIds -AdapterEntries @($badAdapterEntry)) `
    -ExpectedPattern 'forbidden hardcoded catalog ID literal "service:s3"'

$goodAdapterTestOnlyRaw = @'
#[cfg(test)]
mod tests {
    fn t() { let _ = "service:s3"; }
}
'@
$goodAdapterEntry = [PSCustomObject]@{
    RelPath = "crates/p2a-adapters/src/cloud/mock_cloud.rs"
    Raw = $goodAdapterTestOnlyRaw
    ProdLines = @(Get-RustProductionLines (Strip-RustNonCode $goodAdapterTestOnlyRaw))
}
Assert-ZeroViolations -TestName "Gate11-Positive-AdapterCatalogIdOnlyInCfgTest" `
    -Violations @(Test-AdaptersNoHardcodedCatalogIds -AdapterEntries @($goodAdapterEntry))

$auditTomlOk = @'
[advisories]
ignore = [
    "RUSTSEC-2026-0206", # rustybuzz 0.20.1
]
'@
$auditRiskReg = @'
| Advisory ID | Crate & Version |
| `RUSTSEC-2026-0206` | `rustybuzz 0.20.1` |
'@
Assert-ZeroViolations -TestName "Gate11-Positive-AuditTomlParity" `
    -Violations @(Test-CargoAuditTomlParity -AuditTomlContent $auditTomlOk -RiskRegisterContent $auditRiskReg -CargoLockContent $lockOk)

$auditTomlStale = @'
[advisories]
ignore = [
    "RUSTSEC-2026-0206", # rustybuzz 0.20.1
    "RUSTSEC-2024-0449", # unsafe-libyaml 0.2.11
]
'@
Assert-HasViolation -TestName "Gate11-Negative-StaleAuditTomlAdvisory" `
    -Violations @(Test-CargoAuditTomlParity -AuditTomlContent $auditTomlStale -RiskRegisterContent $auditRiskReg -CargoLockContent $lockOk) `
    -ExpectedPattern 'AUDIT TOML STALE.*RUSTSEC-2024-0449'

$cliMissingHelpSrc = @'
const HELP_COMMAND_GROUPS: &str = "\
Command Groups:
  Core  validate";

enum Commands {
    Validate(ValidateArgs),
    NewHiddenFeature(NewArgs),
}

#[cfg(test)]
mod tests {
    fn help_command_groups_covers_all_visible_subcommands() {}
}
'@
$ssotCommonArgs = @{
    AwsCapsSrc = 'pub fn aws_live_capabilities() {} pub fn mock_capabilities() {}'
    AwsDiscoverySrc = 'fn aws_live_capabilities_and_extractors_have_100_percent_parity() {}'
    AwsActionsSrc = 'pub(super) struct AwsDiscovererRegistry {}'
    McpToolsModSrc = 'pub const MCP_TOOL_REGISTRY: &[McpToolEntry] = &[];'
    McpProfilesSrc = 'crate::tools::MCP_TOOL_REGISTRY.iter()'
    McpRegistryTestsSrc = 'fn registry_has_unique_names_and_valid_schemas_for_all_tools() {} fn registry_drives_profiles_async_ui_policy_and_scopes_with_full_parity() {}'
}
Assert-HasViolation -TestName "Gate11-Negative-CliHelpGroupMissingSubcommand" `
    -Violations @(Test-SsotRegistryParity @ssotCommonArgs -CliMainSrc $cliMissingHelpSrc) `
    -ExpectedPattern "visible CLI subcommand 'new-hidden-feature'.*missing from HELP_COMMAND_GROUPS"

# 6E. Gate 11J: Well-Architected authority.rs <-> registry.rs parity & official AWS docs URL guard
$waRegOk = @'
impl RuleRegistry {
    pub fn default_aws_rules() -> Self {
        Self::new()
            .with_rule(S3PublicAccessRule)
            .with_rule(KmsKeyRotationRule)
    }
}
'@
$waRuleImplsOk = @(
@'
impl WellArchitectedRule for S3PublicAccessRule {
    fn id(&self) -> &'static str {
        "SEC-S3-PUBLIC-001"
    }
}
impl WellArchitectedRule for KmsKeyRotationRule {
    fn id(&self) -> &'static str {
        "SEC-KMS-ROTATION-001"
    }
}
'@
)
$waAuthOk = @'
pub(crate) const BUILTIN_RULE_AUTHORITIES: &[BuiltinRuleAuthorityEntry] = &[
    auth(
        "SEC-S3-PUBLIC-001",
        "SEC08-BP04",
        Some("S3.8"),
        Some("s3-bucket-level-public-access-prohibited"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html",
        CONFIG,
    ),
    auth(
        "SEC-KMS-ROTATION-001",
        "SEC08-BP01",
        Some("KMS.4"),
        Some("cmk-backing-key-rotation-enabled"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html",
        CONFIG,
    ),
];
'@
Assert-ZeroViolations -TestName "Gate11-Positive-WellArchitectedAuthorityParity" `
    -Violations @(Test-WellArchitectedAuthorityParity -RegistrySrc $waRegOk -AuthoritySrc $waAuthOk -RuleImplSources $waRuleImplsOk)

$waAuthMissingRule = @'
pub(crate) const BUILTIN_RULE_AUTHORITIES: &[BuiltinRuleAuthorityEntry] = &[
    auth(
        "SEC-S3-PUBLIC-001",
        "SEC08-BP04",
        Some("S3.8"),
        Some("s3-bucket-level-public-access-prohibited"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html",
        CONFIG,
    ),
];
'@
Assert-HasViolation -TestName "Gate11-Negative-WellArchitectedAuthorityMissingRule" `
    -Violations @(Test-WellArchitectedAuthorityParity -RegistrySrc $waRegOk -AuthoritySrc $waAuthMissingRule -RuleImplSources $waRuleImplsOk) `
    -ExpectedPattern "registered rule 'SEC-KMS-ROTATION-001' is missing"

$waAuthBadUrl = $waAuthOk.Replace("https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html", "https://example.com/fake-aws-doc")
Assert-HasViolation -TestName "Gate11-Negative-WellArchitectedAuthorityInvalidDocUrl" `
    -Violations @(Test-WellArchitectedAuthorityParity -RegistrySrc $waRegOk -AuthoritySrc $waAuthBadUrl -RuleImplSources $waRuleImplsOk) `
    -ExpectedPattern "unsafe/non-canonical aws_doc_url 'https://example\.com/fake-aws-doc'"

$waAuthMarkdownUrl = $waAuthOk.Replace("https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html", "https://docs.aws.amazon.com/path/)[click](https://attacker.example")
Assert-HasViolation -TestName "Gate11-Negative-WellArchitectedAuthorityMarkdownUrl" `
    -Violations @(Test-WellArchitectedAuthorityParity -RegistrySrc $waRegOk -AuthoritySrc $waAuthMarkdownUrl -RuleImplSources $waRuleImplsOk) `
    -ExpectedPattern "unsafe/non-canonical aws_doc_url"

$waAuthMalformedId = $waAuthOk.Replace("SEC08-BP04", "made-up-control")
Assert-HasViolation -TestName "Gate11-Negative-WellArchitectedAuthorityMalformedId" `
    -Violations @(Test-WellArchitectedAuthorityParity -RegistrySrc $waRegOk -AuthoritySrc $waAuthMalformedId -RuleImplSources $waRuleImplsOk) `
    -ExpectedPattern "malformed Well-Architected best-practice ID 'made-up-control'"

if ($script:FailedCases.Count -gt 0) {
    throw ("ARCHITECTURE GATE SELF-TESTS FAILED ($($script:FailedCases.Count) failure(s)):`n" + ($script:FailedCases -join "`n"))
}

Write-Output "ALL_ARCHITECTURE_GATE_SELF_TESTS_PASSED ($($script:PassedCount) cases)"
