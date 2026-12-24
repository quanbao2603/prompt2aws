//! Unit & contract tests for Wave R12b `p2a-application` use-case services (`P0-6`, `P1-3`).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use p2a_application::{
    ApplicationError, CatalogService, ExportArchitectureRequest, ExportFormat, IacService,
    MetadataOnlyIconResolver, PricingService, PureAppServices, RenderArchitectureRequest,
    SampleDocumentService,
};
use p2a_catalog::{
    compute_catalog_content_hash, CatalogAssetMode, CatalogRegistry,
    GENERATED_CATALOG_SCHEMA_VERSION,
};
use p2a_ports::{
    AtomicCancelFlag, BoxFuture, CancellationCheck, CatalogCacheReader, CatalogRemoteSyncer,
    CatalogSyncResult, CloudPricingPort, CloudTargetKind, IacCliValidationOutcome,
    IacCliValidationRequest, IacCliValidatorPort, NeverCancelled, PortError, PriceQuote,
    PriceQuoteRequest,
};
use p2a_schema::catalog::{
    CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
};
use p2a_schema::CatalogEntryKind;
use p2a_simulation::SimulationConfig;
use p2a_validator::ValidatorOptions;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
    let mut fut = Box::pin(fut);
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    match Pin::as_mut(&mut fut).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("future unexpectedly returned Poll::Pending in pure unit test".into()),
    }
}

struct StubCatalogSyncPort {
    result: CatalogSyncResult,
}

impl CatalogCacheReader for StubCatalogSyncPort {
    fn load_cached_catalog(&self) -> Result<Option<CatalogSyncResult>, PortError> {
        Ok(Some(self.result.clone()))
    }
}

impl CatalogRemoteSyncer for StubCatalogSyncPort {
    fn sync_official_aws_icons(
        &self,
        cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncResult, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        Ok(self.result.clone())
    }
}

struct CountingIacCliValidator {
    calls: AtomicUsize,
}

impl CountingIacCliValidator {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
        }
    }
}

impl IacCliValidatorPort for CountingIacCliValidator {
    fn validate_hcl(
        &self,
        request: &IacCliValidationRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacCliValidationOutcome, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(IacCliValidationOutcome {
            valid: !request.files.is_empty(),
            exit_code: 0,
            stdout_redacted: "{\"valid\":true}".to_string(),
            stderr_redacted: String::new(),
            runner_version: "mock-terraform/1.0".to_string(),
        })
    }
}

struct StubCloudPricingPort {
    can_price: bool,
}

impl CloudPricingPort for StubCloudPricingPort {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn can_price(&self) -> bool {
        self.can_price
    }

    fn quote_service<'a>(
        &'a self,
        request: PriceQuoteRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Option<PriceQuote>, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            if request.service_code.to_ascii_lowercase().contains("rds") {
                return Ok(Some(PriceQuote {
                    service_code: request.service_code,
                    region: request.region,
                    hourly_usd: 0.25,
                    monthly_usd_est: 182.5,
                    source: "stub_live_aws_pricing".to_string(),
                    effective_date: "2026-12-05".to_string(),
                    unit: p2a_ports::PriceUnit::PerHour,
                    unit_price_usd: 0.25,
                    ..Default::default()
                }));
            }
            Ok(None)
        })
    }
}

#[test]
fn pure_app_services_executes_validation_simulation_iac_samples_and_cancellation() -> TestResult {
    let pure = PureAppServices::from_embedded()?;

    // Verify all 51 canonical samples resolve, parse, validate, and render cleanly.
    assert_eq!(SampleDocumentService::list_sample_keys().len(), 51);
    for key in SampleDocumentService::list_sample_keys() {
        let (spec, doc) = SampleDocumentService::parse_sample(key)?;
        assert_eq!(spec.key, *key);
        let report = pure.validator.validate_document_default(&doc);
        assert!(
            !report.has_errors(),
            "canonical sample '{key}' must validate without errors"
        );
        let rendered =
            pure.render_architecture(&doc, &RenderArchitectureRequest::default(), &NeverCancelled)?;
        assert_eq!(rendered.layouts.len(), doc.pages.len());
    }
    let catalog = p2a_application::list_sample_template_catalog();
    assert_eq!(catalog.len(), 50);
    for cat in [
        "Web & App",
        "Serverless",
        "Containers",
        "Data & AI",
        "Enterprise",
    ] {
        assert_eq!(
            catalog.iter().filter(|e| e.category == cat).count(),
            10,
            "category {cat}"
        );
    }
    for entry in &catalog {
        if entry.id != "logical_architecture" {
            assert!(
                !entry.primary_icons.is_empty(),
                "template {} missing primary icons",
                entry.id
            );
        }
        assert!(
            entry.primary_icons.len() <= 4,
            "template {} has >4 icons",
            entry.id
        );
    }

    let (_, ha_doc) = SampleDocumentService::parse_sample("ha_three_tier")?;

    // SimulationService runs validated deterministic simulation with provenance.
    let sim = pure.simulation.simulate_architecture(
        &ha_doc,
        &SimulationConfig {
            seed: 99,
            initial_requests: 50,
            max_events: 5_000,
            ..Default::default()
        },
        ValidatorOptions::default(),
        &NeverCancelled,
    )?;
    assert_eq!(sim.provenance.document_id, ha_doc.meta.id);
    assert_eq!(sim.provenance.seed, 99);
    assert!(!sim.validation.has_errors());

    // IacService generates Terraform bundle + passes offline validation on event_driven_eda.
    let (_, eda_doc) = SampleDocumentService::parse_sample("event_driven_eda")?;
    let (bundle, offline_hcl) =
        pure.iac
            .generate_and_validate_offline(&eda_doc, None, ValidatorOptions::default())?;
    assert!(bundle.requires_approval);
    assert!(bundle.files.contains_key("main.tf"));
    assert!(
        offline_hcl.valid,
        "diagnostics: {:?}",
        offline_hcl.diagnostics
    );

    // Unified cancellation on PureAppServices render/export stops cleanly when already cancelled.
    let cancelled = AtomicCancelFlag::new();
    cancelled.cancel();
    let render_res =
        pure.render_architecture(&ha_doc, &RenderArchitectureRequest::default(), &cancelled);
    assert!(render_res.is_err());

    let export_ok = pure.export_architecture(
        &ha_doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Svg,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(export_ok.output.format, "svg");
    Ok(())
}

#[test]
fn iac_service_runs_offline_preflight_before_invoking_sandbox_cli_port() -> TestResult {
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let cli_stub = Arc::new(CountingIacCliValidator::new());
    let iac = IacService::new(
        catalog,
        Some(Arc::clone(&cli_stub) as Arc<dyn IacCliValidatorPort>),
    );

    // Malicious HCL with local-exec provisioner MUST be blocked by offline pre-flight BEFORE CLI runs!
    let mut bad_files = BTreeMap::new();
    bad_files.insert(
        "main.tf".to_string(),
        r#"resource "null_resource" "bad" {
  provisioner "local-exec" {
    command = "echo pwned"
  }
}"#
        .to_string(),
    );
    let err = match iac.validate_hcl_with_sandbox(&bad_files, None, &NeverCancelled) {
        Ok(_) => return Err("expected offline HCL pre-flight to block local-exec".into()),
        Err(e) => e,
    };
    assert_eq!(err.error_code(), "IAC_OFFLINE_VALIDATION_FAILED");
    assert_eq!(
        cli_stub.calls.load(Ordering::SeqCst),
        0,
        "sandboxed CLI port must NEVER be called when offline pre-flight fails"
    );

    // Valid HCL passes pre-flight and invokes the sandbox CLI port exactly once.
    let mut good_files = BTreeMap::new();
    good_files.insert(
        "main.tf".to_string(),
        r#"resource "aws_s3_bucket" "assets" {
  bucket = "example-assets"
}"#
        .to_string(),
    );
    let outcome = iac.validate_hcl_with_sandbox(&good_files, None, &NeverCancelled)?;
    assert!(outcome.offline.valid);
    assert!(outcome.cli.valid);
    assert_eq!(cli_stub.calls.load(Ordering::SeqCst), 1);
    Ok(())
}

#[test]
fn catalog_service_sync_atomically_swaps_shared_registry_for_all_consumers() -> TestResult {
    let mut assets = BTreeMap::new();
    assets.insert(
        "icons/services/quantum/aws-braket.svg".to_string(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>".to_vec(),
    );
    let mut synced_catalog = GeneratedCatalog {
        schema_version: GENERATED_CATALOG_SCHEMA_VERSION,
        source: CatalogSource {
            page_url: "https://aws.amazon.com/architecture/icons/".to_string(),
            archive_url: None,
            archive_sha256: "sha256:test-archive".to_string(),
            release_date: Some("2026-12-01".to_string()),
            retrieved_at: None,
        },
        content_hash: String::new(),
        counts: CatalogCounts {
            categories: 1,
            services: 1,
            resources: 0,
            groups: 0,
        },
        categories: vec![CatalogCategory {
            slug: "quantum".to_string(),
            name: "Quantum Technologies".to_string(),
        }],
        icons: vec![CatalogIconEntry {
            id: "service:quantum:aws-braket".to_string(),
            kind: CatalogEntryKind::Service,
            name: "Amazon Braket".to_string(),
            full_name: None,
            slug: "aws-braket".to_string(),
            category: Some("quantum".to_string()),
            service_entry_id: None,
            aka: None,
            asset: "icons/services/quantum/aws-braket.svg".to_string(),
            asset_dark: None,
        }],
    };
    synced_catalog.content_hash = compute_catalog_content_hash(&synced_catalog, &assets)?;

    let sync_port = Arc::new(StubCatalogSyncPort {
        result: CatalogSyncResult {
            total_icons: 1,
            svg_assets_count: 1,
            archive_sha256: synced_catalog.source.archive_sha256.clone(),
            content_hash: synced_catalog.content_hash.clone(),
            release_date: synced_catalog.source.release_date.clone(),
            cache_location: "stub-cache".to_string(),
            asset_mode: CatalogAssetMode::WithAssets.as_str().to_string(),
            unchanged: false,
            catalog: synced_catalog,
            assets,
        },
    });

    let initial = Arc::new(CatalogRegistry::from_embedded()?);
    let svc = Arc::new(CatalogService::new(
        initial,
        Some(Arc::clone(&sync_port) as Arc<dyn CatalogCacheReader>),
        Some(sync_port),
        Arc::new(MetadataOnlyIconResolver),
    ));

    assert_eq!(svc.asset_mode(), CatalogAssetMode::MetadataOnly);
    assert!(svc.get("service:quantum:aws-braket").is_none());

    let summary = svc.sync_official_icons(&NeverCancelled)?;
    assert_eq!(summary.asset_mode, "with-assets");
    assert_eq!(summary.total_icons, 1);

    // Every consumer reading `svc.snapshot()` immediately observes the swapped catalog!
    assert_eq!(svc.asset_mode(), CatalogAssetMode::WithAssets);
    assert!(svc.get("service:quantum:aws-braket").is_some());
    assert_eq!(svc.search("braket", 5).len(), 1);
    Ok(())
}

#[test]
fn pricing_service_combines_online_quotes_with_offline_baseline_and_discrepancy() -> TestResult {
    let (_, ha_doc) = SampleDocumentService::parse_sample("ha_three_tier")?;
    let pricing = PricingService::new();

    // Provider with `can_price == false` MUST return honest UnsupportedCapability error.
    let disabled = StubCloudPricingPort { can_price: false };
    let unsupported = block_on_ready(pricing.estimate_online_cost(
        &ha_doc,
        Some("us-east-1"),
        &disabled,
        &NeverCancelled,
    ))?;
    assert!(matches!(unsupported, Err(ApplicationError::Port(_))));

    // Active provider overrides RDS with live quote and keeps offline baseline for others.
    let active = StubCloudPricingPort { can_price: true };
    let outcome = block_on_ready(pricing.estimate_online_cost(
        &ha_doc,
        Some("us-east-1"),
        &active,
        &NeverCancelled,
    ))??;
    assert!(outcome.live_quoted_nodes.iter().any(|n| n == "rds_primary"));
    assert!(!outcome.fallback_nodes.is_empty());
    assert!(outcome.discrepancy.delta_monthly_usd_est > 0.0);
    assert_eq!(outcome.report.price_source, "stub_live_aws_pricing");
    Ok(())
}
