//! Indexed service descriptor store and `is_non_aws_with_rules` matching (`S3-1`).

use std::collections::BTreeMap;

use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::layout::ThemePreset;

use crate::descriptors::{
    embedded_descriptor_document, AwsServiceDescriptor, ClassifierRules, CloudResourceMapping,
    ContainerGroupKind, ContainerGroupSpec, NonAwsExternalRules, ServiceDescriptorDocument,
};
use crate::registry::CatalogRegistry;
use crate::text_match::normalize_words;

/// Indexed descriptor tables embedded inside [`CatalogRegistry`].
#[derive(Debug, Clone)]
pub(crate) struct DescriptorIndex {
    pub(crate) descriptors: Vec<AwsServiceDescriptor>,
    pub(crate) by_id: BTreeMap<String, usize>,
    pub(crate) by_entry_id: BTreeMap<String, usize>,
    pub(crate) by_slug: BTreeMap<String, usize>,
    pub(crate) by_iac_type: BTreeMap<String, usize>,
    pub(crate) container_groups: BTreeMap<ContainerGroupKind, ContainerGroupSpec>,
    pub(crate) cloud_mappings: BTreeMap<(String, String), CloudResourceMapping>,
    pub(crate) cloud_mappings_by_kind: BTreeMap<String, CloudResourceMapping>,
    pub(crate) classifier_rules: ClassifierRules,
}

impl DescriptorIndex {
    /// Builds an index from a parsed [`ServiceDescriptorDocument`].
    pub(crate) fn from_document(doc: &ServiceDescriptorDocument) -> Self {
        let mut idx = Self {
            descriptors: Vec::with_capacity(doc.services.len()),
            by_id: BTreeMap::new(),
            by_entry_id: BTreeMap::new(),
            by_slug: BTreeMap::new(),
            by_iac_type: BTreeMap::new(),
            container_groups: BTreeMap::new(),
            cloud_mappings: BTreeMap::new(),
            cloud_mappings_by_kind: BTreeMap::new(),
            classifier_rules: doc.classifier_rules.clone(),
        };
        for desc in &doc.services {
            idx.insert(desc.clone());
        }
        for grp in &doc.container_groups {
            idx.container_groups.insert(grp.kind, grp.clone());
        }
        for mapping in &doc.cloud_resource_mappings {
            let svc = mapping.service.trim().to_ascii_lowercase();
            let kind = mapping.kind.trim().to_ascii_lowercase();
            idx.cloud_mappings
                .insert((svc, kind.clone()), mapping.clone());
            idx.cloud_mappings_by_kind
                .entry(kind)
                .or_insert_with(|| mapping.clone());
        }
        idx
    }

    pub(crate) fn from_embedded_or_empty() -> Self {
        match embedded_descriptor_document() {
            Ok(doc) => Self::from_document(doc),
            Err(_) => Self {
                descriptors: Vec::new(),
                by_id: BTreeMap::new(),
                by_entry_id: BTreeMap::new(),
                by_slug: BTreeMap::new(),
                by_iac_type: BTreeMap::new(),
                container_groups: BTreeMap::new(),
                cloud_mappings: BTreeMap::new(),
                cloud_mappings_by_kind: BTreeMap::new(),
                classifier_rules: ClassifierRules::default(),
            },
        }
    }

    pub(crate) fn insert(&mut self, desc: AwsServiceDescriptor) {
        let pos = if let Some(&existing) = self.by_id.get(&desc.id.to_ascii_lowercase()) {
            self.descriptors[existing] = desc.clone();
            existing
        } else {
            let p = self.descriptors.len();
            self.descriptors.push(desc.clone());
            p
        };

        if !desc.id.trim().is_empty() {
            self.by_id.insert(desc.id.to_ascii_lowercase(), pos);
        }
        if let Some(eid) = desc.entry_id.as_deref().filter(|s| !s.trim().is_empty()) {
            self.by_entry_id.insert(eid.to_ascii_lowercase(), pos);
        }
        if !desc.slug.trim().is_empty() {
            self.by_slug.insert(desc.slug.to_ascii_lowercase(), pos);
        }
        for alias in &desc.aliases {
            let key = alias.trim().to_ascii_lowercase();
            if !key.is_empty() {
                self.by_slug.entry(key).or_insert(pos);
            }
        }
        for iac_t in &desc.iac_types {
            let key = iac_t.trim().to_ascii_lowercase();
            if !key.is_empty() {
                self.by_iac_type.insert(key, pos);
            }
        }
    }

    pub(crate) fn get_by_key(&self, key: &str) -> Option<&AwsServiceDescriptor> {
        let lower = key.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        if let Some(&pos) = self.by_entry_id.get(&lower) {
            return self.descriptors.get(pos);
        }
        if let Some(&pos) = self.by_id.get(&lower) {
            return self.descriptors.get(pos);
        }
        if let Some(&pos) = self.by_slug.get(&lower) {
            return self.descriptors.get(pos);
        }
        if let Some(tail) = lower.rsplit(':').next().filter(|s| !s.is_empty()) {
            if let Some(&pos) = self.by_slug.get(tail) {
                return self.descriptors.get(pos);
            }
            if let Some(&pos) = self.by_id.get(tail) {
                return self.descriptors.get(pos);
            }
        }
        None
    }
}

pub(crate) fn is_non_aws_with_rules(label: &str, rules: &NonAwsExternalRules) -> bool {
    let norm = normalize_words(label);
    if norm.is_empty()
        || rules
            .aws_bypass_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
    {
        return false;
    }
    if rules.exact_tools.iter().any(|t| t == &norm)
        || rules
            .vcs_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
        || rules.synthetic_exact.iter().any(|t| t == &norm)
        || rules
            .synthetic_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
        || rules
            .synthetic_suffixes
            .iter()
            .any(|s| norm.ends_with(s.as_str()))
        || rules
            .external_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
        || rules
            .external_suffixes
            .iter()
            .any(|s| norm.ends_with(s.as_str()))
        || rules.external_exact.iter().any(|t| t == &norm)
    {
        return true;
    }
    if !rules.test_caller_prefix.is_empty()
        && !rules.test_caller_suffix.is_empty()
        && norm.starts_with(rules.test_caller_prefix.as_str())
        && norm.ends_with(rules.test_caller_suffix.as_str())
    {
        return true;
    }
    !rules.other_channels_suffix.is_empty()
        && rules
            .other_channels_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
        && norm.ends_with(rules.other_channels_suffix.as_str())
}

pub(crate) fn push_unique_asset(out: &mut Vec<String>, candidate: impl Into<String>) {
    let c = candidate.into();
    if !c.is_empty() && !out.contains(&c) {
        out.push(c);
    }
}

fn theme_group_asset(entry: &CatalogIconEntry, preset: ThemePreset) -> &str {
    match preset {
        ThemePreset::Dark => entry.asset_dark.as_deref().unwrap_or(&entry.asset),
        ThemePreset::AwsOfficial | ThemePreset::MinimalBw => &entry.asset,
    }
}

pub(crate) fn append_group_entry(
    out: &mut Vec<String>,
    registry: &CatalogRegistry,
    entry_id: &str,
    preset: ThemePreset,
) {
    if let Some(entry) = registry.get(entry_id) {
        push_unique_asset(out, theme_group_asset(entry, preset));
        if preset == ThemePreset::Dark {
            push_unique_asset(out, &entry.asset);
        }
    }
}
