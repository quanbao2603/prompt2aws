use p2a_catalog::{AwsServiceDescriptor, CatalogRegistry, ServiceRole};
use p2a_ports::NeverCancelled;
use p2a_schema::parse_yaml;
use p2a_simulation::{
    simulate_architecture, simulate_architecture_with_catalog, simulate_architecture_with_registry,
    SimulationConfig, SimulationProfileDefaults, SimulationProfileRegistry,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn catalog_seeded_and_custom_registered_simulation_profiles_work() -> TestResult {
    let mut catalog = CatalogRegistry::from_embedded()?;
    catalog.register_descriptor(AwsServiceDescriptor {
        id: "amazon-q-sim".to_string(),
        slug: "amazon-q-sim".to_string(),
        service_role: ServiceRole::AiMl,
        default_simulation_profile: Some(SimulationProfileDefaults {
            latency_ms: Some(125.0),
            cold_start_enabled: Some(false),
            concurrency_limit: Some(10),
            requests_per_second: Some(50.0),
            ..Default::default()
        }),
        ..Default::default()
    });

    let doc = parse_yaml(GOLDEN_AWS)?;
    let cfg = SimulationConfig::default();

    let run_default = simulate_architecture(&doc, &cfg, &NeverCancelled)?;
    let run_cat = simulate_architecture_with_catalog(&doc, &cfg, &catalog, &NeverCancelled)?;
    assert_eq!(run_default, run_cat);

    let mut custom_profiles = SimulationProfileRegistry::from_catalog(&catalog);
    custom_profiles.register_profile(
        "aws-lambda",
        SimulationProfileDefaults {
            latency_ms: Some(250.0),
            cold_start_enabled: Some(true),
            concurrency_limit: Some(5),
            requests_per_second: Some(20.0),
            ..Default::default()
        },
    );
    let run_custom =
        simulate_architecture_with_registry(&doc, &cfg, &custom_profiles, &NeverCancelled)?;
    assert!(run_custom.metrics["events_processed"].as_u64().unwrap_or(0) > 0);
    Ok(())
}
