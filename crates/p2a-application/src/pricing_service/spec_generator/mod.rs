//! Deterministic offline Markdown Architecture Specification generator (Sơ đồ -> Tài liệu kỹ thuật).
//!
//! Pure core (zero OS, network, clock, or DB dependencies).

mod review_bom_sections;
mod topology_sections;

use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_ports::BulkPricingSnapshotData;
use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};

use crate::pricing_service::{
    estimate_offline_for_page_with_snapshot, PricingEstimateOptions, PricingReport,
};
use crate::ApplicationError;

/// Request for generating an Architecture Specification from a diagram.
#[derive(Debug, Clone)]
pub struct GenerateSpecRequest {
    pub page_id: Option<String>,
    pub region: Option<String>,
    pub include_pricing: bool,
    pub include_findings: bool,
    pub now_epoch_secs: u64,
}

impl Default for GenerateSpecRequest {
    fn default() -> Self {
        Self {
            page_id: None,
            region: None,
            include_pricing: true,
            include_findings: true,
            now_epoch_secs: 0,
        }
    }
}

/// Output payload of Architecture Specification generation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedArchitectureSpec {
    pub document_id: String,
    pub document_title: String,
    pub mode: String,
    pub markdown: String,
    pub page_count: usize,
    pub node_count: usize,
    pub edge_count: usize,
    pub estimated_monthly_usd: Option<f64>,
    pub open_findings_count: usize,
    pub model_used: Option<String>,
}

/// Generates a comprehensive deterministic Markdown Architecture Specification from `doc`.
pub fn generate_offline_architecture_spec(
    doc: &ArchitectureDocument,
    catalog: &CatalogRegistry,
    req: &GenerateSpecRequest,
    pricing_snapshot: Option<&BulkPricingSnapshotData>,
) -> Result<GeneratedArchitectureSpec, ApplicationError> {
    let selected_pages: Vec<_> = if let Some(ref pid) = req.page_id {
        let page = doc.pages.iter().find(|p| p.id == *pid).ok_or_else(|| {
            ApplicationError::PageNotFound {
                page_id: pid.clone(),
            }
        })?;
        vec![page]
    } else {
        doc.pages.iter().collect()
    };

    let node_count: usize = selected_pages.iter().map(|p| p.topology.nodes.len()).sum();
    let edge_count: usize = selected_pages.iter().map(|p| p.topology.edges.len()).sum();
    let container_count: usize = selected_pages
        .iter()
        .map(|p| p.topology.containers.len())
        .sum();

    let region = req
        .region
        .clone()
        .or_else(|| doc.meta.default_region.clone())
        .unwrap_or_else(|| "us-east-1".to_string());

    let mut md = String::new();
    let _ = writeln!(md, "# {} — Architecture Specification", doc.meta.title);
    md.push('\n');
    let _ = writeln!(
        md,
        "- **Document ID:** `{}` (Revision {})",
        doc.meta.id, doc.document_revision
    );
    let _ = writeln!(md, "- **Region:** `{region}`");
    let _ = writeln!(
        md,
        "- **Scope:** {} page(s) · {} service/resource node(s) · {} container(s) · {} connection(s)",
        selected_pages.len(),
        node_count,
        container_count,
        edge_count
    );
    if let Some(ref desc) = doc.meta.description {
        if !desc.trim().is_empty() {
            let _ = writeln!(md, "- **Description:** {}", desc.trim());
        }
    }
    md.push('\n');

    topology_sections::write_executive_overview(
        &mut md,
        doc,
        &selected_pages,
        node_count,
        container_count,
        edge_count,
    );
    topology_sections::write_topology_and_flows(&mut md, &selected_pages);

    let pricing_opts = PricingEstimateOptions {
        region: Some(region),
        page_id: req.page_id.clone(),
        ..Default::default()
    };
    let pricing_opt: Option<PricingReport> = if req.include_findings || req.include_pricing {
        estimate_offline_for_page_with_snapshot(doc, &pricing_opts, pricing_snapshot).ok()
    } else {
        None
    };

    let open_findings_count = if req.include_findings {
        review_bom_sections::write_review_section(&mut md, doc, catalog, req, pricing_opt.as_ref())
    } else {
        0
    };
    let estimated_monthly_usd = if req.include_pricing {
        review_bom_sections::write_bom_section(&mut md, pricing_opt)
    } else {
        None
    };
    review_bom_sections::write_checklist_section(&mut md);

    Ok(GeneratedArchitectureSpec {
        document_id: doc.meta.id.clone(),
        document_title: doc.meta.title.clone(),
        mode: "offline".to_string(),
        markdown: md,
        page_count: selected_pages.len(),
        node_count,
        edge_count,
        estimated_monthly_usd,
        open_findings_count,
        model_used: None,
    })
}

#[cfg(test)]
mod tests {
    use super::{generate_offline_architecture_spec, GenerateSpecRequest};
    use p2a_catalog::CatalogRegistry;
    use p2a_schema::parse_yaml;

    #[test]
    fn deterministic_offline_spec_contains_topology_findings_and_bom(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let yaml = include_str!("../../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
        let doc = parse_yaml(yaml)?;
        let reg = CatalogRegistry::from_embedded()?;
        let spec = generate_offline_architecture_spec(
            &doc,
            &reg,
            &GenerateSpecRequest {
                now_epoch_secs: 1_700_000_000,
                ..Default::default()
            },
            None,
        )?;
        assert_eq!(spec.mode, "offline");
        assert!(spec.markdown.contains("## 1. Executive Overview"));
        assert!(spec
            .markdown
            .contains("## 2. Architecture Topology & Components"));
        assert!(spec
            .markdown
            .contains("## 4. Well-Architected & Security Review"));
        assert!(spec
            .markdown
            .contains("## 5. Monthly AWS Cost Breakdown (BOM)"));
        assert!(spec.node_count > 0);
        assert!(spec.estimated_monthly_usd.is_some());
        Ok(())
    }
}
