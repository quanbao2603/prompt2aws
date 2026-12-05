//! Container construction and ID hygiene helpers for `WorkspaceDocumentService::add_element_atomic`.

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_schema::layout::ContainerLayoutOverride;
use p2a_schema::{ArchitectureDocument, ArchitecturePage, Container, ContainerKind};
use p2a_validator::{resolve_valid_container_parent, ArchitectureValidator, ValidatorOptions};

use super::atomic_canvas::AddElementRequest;
use super::element_builder::AddedElementOutcome;
use crate::ApplicationError;

pub(super) fn add_container_element(
    doc: &mut ArchitectureDocument,
    page_idx: usize,
    req: &AddElementRequest,
    catalog: &CatalogRegistry,
) -> Result<AddedElementOutcome, ApplicationError> {
    if req.quick_connect_from.is_some() {
        return Err(ApplicationError::InvalidInput {
            code: "APP_QUICK_CONNECT_NODE_ONLY",
            message: "quick_connect_from is only supported when element_type is 'node'".to_string(),
        });
    }
    let kind = resolve_container_kind(req)?;
    let parent = resolve_valid_container_parent(
        &kind,
        &doc.pages[page_idx].topology.containers,
        req.preferred_parent_id.as_deref(),
    )
    .map_err(|err| ApplicationError::InvalidInput {
        code: err.code(),
        message: err.message,
    })?;

    let existing_ids = collect_page_ids(&doc.pages[page_idx]);
    let container_id = next_indexed_id(&sanitize_id_base(kind.as_str(), "grp", 48), &existing_ids);
    let label = req
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| canonical_container_label(&kind).to_string());

    doc.pages[page_idx].topology.containers.push(Container {
        id: container_id.clone(),
        kind,
        label: label.clone(),
        subtitle: req.subtitle.clone(),
        parent,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    });

    let validation = ArchitectureValidator::new(catalog).validate(doc, ValidatorOptions::default());
    if validation.has_errors() {
        return Err(ApplicationError::ValidationBlocked { report: validation });
    }
    if let Some(pos) = req.pin_position {
        doc.pages[page_idx].layout_overrides.containers.insert(
            container_id.clone(),
            ContainerLayoutOverride {
                x: Some(pos.x),
                y: Some(pos.y),
                pinned: true,
                ..ContainerLayoutOverride::default()
            },
        );
    }

    Ok(AddedElementOutcome {
        summary_text: format!("Add {label} container ({container_id})"),
        added_id: container_id,
        added_edge_id: None,
        validation,
    })
}

fn resolve_container_kind(req: &AddElementRequest) -> Result<ContainerKind, ApplicationError> {
    let raw = req
        .container_kind
        .as_deref()
        .or(req.slug.as_deref())
        .or_else(|| {
            req.catalog_entry_id
                .as_deref()
                .and_then(|id| id.rsplit(':').next())
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApplicationError::InvalidInput {
            code: "APP_MISSING_CONTAINER_KIND",
            message: "container requires container_kind, slug, or catalog_entry_id".to_string(),
        })?;
    Ok(map_container_kind_alias(raw))
}

fn map_container_kind_alias(raw: &str) -> ContainerKind {
    match raw.to_ascii_lowercase().as_str() {
        "aws_cloud" | "aws-cloud" | "aws-cloud-logo" | "cloud" => ContainerKind::AwsCloud,
        "aws_account" | "aws-account" => ContainerKind::AwsAccount,
        "region" | "aws-region" | "aws_region" => ContainerKind::Region,
        "vpc" | "virtual-private-cloud-vpc" => ContainerKind::Vpc,
        "availability_zone" | "availability-zone" | "az" => ContainerKind::AvailabilityZone,
        "public_subnet" | "public-subnet" => ContainerKind::PublicSubnet,
        "private_subnet" | "private-subnet" => ContainerKind::PrivateSubnet,
        "security_group" | "security-group" => ContainerKind::SecurityGroup,
        "auto_scaling_group" | "auto-scaling-group" => ContainerKind::AutoScalingGroup,
        "component_group" | "component-group" => ContainerKind::ComponentGroup,
        "on_premises" | "on-premises" | "corporate-data-center" => ContainerKind::OnPremises,
        "external_zone" | "external-zone" => ContainerKind::ExternalZone,
        _ => ContainerKind::from_wire_str(raw),
    }
}

fn canonical_container_label(kind: &ContainerKind) -> &'static str {
    match kind {
        ContainerKind::AwsCloud => "AWS Cloud",
        ContainerKind::AwsAccount => "AWS Account",
        ContainerKind::Region => "AWS Region",
        ContainerKind::Vpc => "VPC",
        ContainerKind::AvailabilityZone => "Availability Zone",
        ContainerKind::PublicSubnet => "Public Subnet",
        ContainerKind::PrivateSubnet => "Private Subnet",
        ContainerKind::SecurityGroup => "Security Group",
        ContainerKind::AutoScalingGroup => "Auto Scaling Group",
        ContainerKind::ComponentGroup => "Component Group",
        ContainerKind::OnPremises => "On-Premises",
        ContainerKind::ExternalZone => "External Zone",
        ContainerKind::Custom(_) => "Custom Group",
    }
}

pub(super) fn collect_page_ids(page: &ArchitecturePage) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for c in &page.topology.containers {
        ids.insert(c.id.clone());
    }
    for n in &page.topology.nodes {
        ids.insert(n.id.clone());
    }
    for e in &page.topology.edges {
        ids.insert(e.id.clone());
    }
    for a in &page.topology.annotations {
        ids.insert(a.id.clone());
    }
    ids
}

pub(super) fn sanitize_id_base(raw: &str, fallback: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len));
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    if trimmed.as_bytes()[0].is_ascii_alphabetic() {
        trimmed.to_string()
    } else {
        format!("{fallback}_{trimmed}")
            .chars()
            .take(max_len)
            .collect()
    }
}

pub(super) fn next_indexed_id(base: &str, existing: &BTreeSet<String>) -> String {
    let mut idx = 1usize;
    loop {
        let candidate = format!("{base}_{idx}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        idx = idx.saturating_add(1);
    }
}
