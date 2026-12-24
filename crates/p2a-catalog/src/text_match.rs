use std::cmp::Reverse;

use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::model::CatalogEntryKind;

use crate::descriptors::{embedded_descriptor_document, ClassifierRules};
use crate::text_norm::is_non_aws_with_rules;
pub(crate) use crate::text_norm::{
    contains_whole_phrase, longest_icon_phrase_match, normalize_slug, normalize_words,
};

pub(crate) fn update_best_phrase<'a>(
    best: &mut Option<(u8, Reverse<usize>, &'a CatalogIconEntry)>,
    cand: (u8, Reverse<usize>, &'a CatalogIconEntry),
) {
    let is_better = match *best {
        None => true,
        Some((bk, br, bent)) => (cand.0, cand.1, cand.2.id.as_str()) < (bk, br, bent.id.as_str()),
    };
    if is_better {
        *best = Some(cand);
    }
}

pub(crate) fn kind_from_entry_id_prefix(entry_id: &str) -> Option<CatalogEntryKind> {
    let prefix = entry_id.trim().split(':').next()?;
    match prefix.to_ascii_lowercase().as_str() {
        "service" => Some(CatalogEntryKind::Service),
        "resource" => Some(CatalogEntryKind::Resource),
        "group" => Some(CatalogEntryKind::Group),
        "category" => Some(CatalogEntryKind::Category),
        _ => None,
    }
}

pub(crate) fn kind_rank(kind: CatalogEntryKind, prefer_resource: bool) -> u8 {
    if prefer_resource {
        match kind {
            CatalogEntryKind::Resource => 0,
            CatalogEntryKind::Service => 1,
            CatalogEntryKind::Group => 2,
            CatalogEntryKind::Category => 3,
        }
    } else {
        match kind {
            CatalogEntryKind::Service => 0,
            CatalogEntryKind::Resource => 1,
            CatalogEntryKind::Group => 2,
            CatalogEntryKind::Category => 3,
        }
    }
}

pub(crate) fn is_container_image_hint(
    rules: &ClassifierRules,
    label: &str,
    subtitle: Option<&str>,
) -> bool {
    for raw in [Some(label), subtitle].into_iter().flatten() {
        let words = normalize_words(raw);
        if rules
            .container_image
            .hint_phrases
            .iter()
            .any(|phrase| contains_whole_phrase(&words, phrase))
        {
            return true;
        }
    }
    false
}

pub(crate) fn is_explicit_resource_query(
    rules: &ClassifierRules,
    entry_id: Option<&str>,
    slug: Option<&str>,
    label: &str,
    subtitle: Option<&str>,
) -> bool {
    if entry_id
        .map(str::trim)
        .is_some_and(|eid| eid.to_ascii_lowercase().starts_with("resource:"))
    {
        return true;
    }

    for raw in [entry_id, slug, Some(label), subtitle]
        .into_iter()
        .flatten()
    {
        let words = normalize_words(raw);
        if words.is_empty() {
            continue;
        }
        for phrase in &rules.explicit_resource_phrases {
            if contains_whole_phrase(&words, phrase) {
                return true;
            }
        }
    }
    false
}

/// Returns `true` when `label` normalizes to a known non-AWS external tool, human/client actor,
/// simulation input, or generic third-party data channel (and is not prefixed with `"aws "` or `"amazon "`).
///
/// Backed declaratively by `data/service_descriptors.yaml` (`classifier_rules.non_aws_external`).
pub fn is_non_aws_external_tool(label: &str) -> bool {
    let Ok(doc) = embedded_descriptor_document() else {
        return false;
    };
    is_non_aws_with_rules(label, &doc.classifier_rules.non_aws_external)
}
