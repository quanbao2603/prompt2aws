use schemars::schema::RootSchema;
use schemars::schema_for;

use crate::catalog::{CuratedRulesDocument, GeneratedCatalog};
use crate::error::{error_codes, SchemaError};
use crate::model::ArchitectureDocument;
use crate::patch::{LayoutPatch, TopologyPatch};
use crate::profiles::SimulationRun;
use crate::wire::AiWireRequest;

/// Generated JSON Schema projection for `ArchitectureDocument` (derived from canonical Rust types).
pub fn document_json_schema() -> RootSchema {
    schema_for!(ArchitectureDocument)
}

/// Generated JSON Schema projection for `TopologyPatch`.
pub fn topology_patch_json_schema() -> RootSchema {
    schema_for!(TopologyPatch)
}

/// Generated JSON Schema projection for `LayoutPatch`.
pub fn layout_patch_json_schema() -> RootSchema {
    schema_for!(LayoutPatch)
}

/// Generated JSON Schema projection for `AiWireRequest`.
pub fn ai_wire_request_json_schema() -> RootSchema {
    schema_for!(AiWireRequest)
}

/// Generated JSON Schema projection for `GeneratedCatalog`.
pub fn generated_catalog_json_schema() -> RootSchema {
    schema_for!(GeneratedCatalog)
}

/// Generated JSON Schema projection for `CuratedRulesDocument`.
pub fn curated_rules_json_schema() -> RootSchema {
    schema_for!(CuratedRulesDocument)
}

/// Generated JSON Schema projection for out-of-document `SimulationRun`.
pub fn simulation_run_json_schema() -> RootSchema {
    schema_for!(SimulationRun)
}

/// Serializes any generated `RootSchema` into pretty JSON string.
pub fn schema_to_pretty_json(schema: &RootSchema) -> Result<String, SchemaError> {
    serde_json::to_string_pretty(schema).map_err(|err| SchemaError::Serialization {
        code: error_codes::PARSE_JSON_FAILED,
        message: err.to_string(),
    })
}
