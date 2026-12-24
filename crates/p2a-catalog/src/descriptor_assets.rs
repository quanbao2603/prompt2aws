//! Asset & fallback role resolution helpers for `CatalogRegistry` (`S3-1`).

use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::layout::ThemePreset;
use p2a_schema::{is_aws_catalog_id, ContainerKind, Node, NodeKind};

use crate::descriptor_index::{push_unique_asset, theme_group_asset};
use crate::descriptors::{ContainerGroupKind, FallbackIconRole};
use crate::registry::CatalogRegistry;
use crate::text_norm::is_non_aws_with_rules;

fn append_group_entry(
    out: &mut Vec<String>,
    entry: Option<&CatalogIconEntry>,
    preset: ThemePreset,
) {
    if let Some(entry) = entry {
        push_unique_asset(out, theme_group_asset(entry, preset));
        if preset == ThemePreset::Dark {
            push_unique_asset(out, &entry.asset);
        }
    }
}

impl CatalogRegistry {
    /// Resolves ordered group SVG candidate paths for a [`ContainerKind`] and [`ThemePreset`].
    pub fn resolve_container_group_assets(
        &self,
        kind: &ContainerKind,
        preset: ThemePreset,
    ) -> Vec<String> {
        let Some(group_kind) = ContainerGroupKind::from_container_kind(kind) else {
            return Vec::new();
        };
        let Some(spec) = self.descriptors.container_groups.get(&group_kind) else {
            return Vec::new();
        };
        let is_dark = preset == ThemePreset::Dark;
        let mut out = Vec::new();

        if spec.invert_dark_variant {
            if let Some(entry) = self.get(&spec.primary_entry_id) {
                let chosen = if is_dark {
                    entry.asset.as_str()
                } else {
                    entry.asset_dark.as_deref().unwrap_or(&entry.asset)
                };
                push_unique_asset(&mut out, chosen);
            } else if let Some(fb) = if is_dark {
                spec.fallback_dark_asset.as_deref()
            } else {
                spec.fallback_light_asset.as_deref()
            } {
                push_unique_asset(&mut out, fb);
            }
        } else {
            append_group_entry(&mut out, self.get(&spec.primary_entry_id), preset);
        }

        for secondary_id in &spec.secondary_entry_ids {
            append_group_entry(&mut out, self.get(secondary_id), preset);
        }
        for fb in &spec.fallback_assets {
            push_unique_asset(&mut out, fb);
        }
        out
    }

    /// Classifies the pure SVG fallback glyph role for a node using declarative token tables.
    pub fn classify_node_fallback_role(&self, node: &Node) -> FallbackIconRole {
        let tokens = &self.descriptors.classifier_rules.fallback_role_tokens;
        let slug = node
            .catalog_ref
            .as_ref()
            .map(|c| c.slug.as_str())
            .or_else(|| node.icon_ref.as_ref().map(|i| i.icon_id.as_str()))
            .unwrap_or_else(|| node.kind.as_str());
        let icon_ns = node
            .icon_ref
            .as_ref()
            .map(|i| i.namespace.as_str())
            .unwrap_or("");
        let is_actor_kind = matches!(node.kind, NodeKind::Actor | NodeKind::TrafficSource);
        let slug_low = slug.to_ascii_lowercase();
        let has_aws_prefix = tokens
            .aws_slug_prefixes
            .iter()
            .any(|p| slug_low.starts_with(p.as_str()));
        let is_aws_service = !is_actor_kind
            && matches!(
                node.kind,
                NodeKind::Service | NodeKind::Resource | NodeKind::Database | NodeKind::Queue
            )
            && (node
                .catalog_ref
                .as_ref()
                .is_some_and(|c| is_aws_catalog_id(&c.catalog_id))
                || has_aws_prefix);

        if is_aws_service {
            return FallbackIconRole::Badge;
        }

        let repo = &tokens.repo_tokens;
        if has_any_token(slug, repo)
            || has_any_token(icon_ns, repo)
            || has_any_token(&node.label, repo)
        {
            return FallbackIconRole::Code;
        }
        if is_actor_kind {
            return FallbackIconRole::Actor;
        }

        let sub = node.subtitle.as_deref().unwrap_or("");
        let users = &tokens.user_tokens;
        if has_any_token(slug, users)
            || has_any_token(icon_ns, users)
            || has_any_token(&node.label, users)
            || has_any_token(sub, users)
        {
            return FallbackIconRole::Actor;
        }

        let code = &tokens.code_tokens;
        if has_any_token(sub, repo)
            || has_any_token(slug, code)
            || has_any_token(icon_ns, code)
            || has_any_token(&node.label, code)
            || has_any_token(sub, code)
        {
            return FallbackIconRole::Code;
        }

        match node.kind {
            NodeKind::ExternalSystem => FallbackIconRole::ExternalSystem,
            _ => FallbackIconRole::Badge,
        }
    }

    /// Declarative check for non-AWS external tools and synthetic actors.
    pub fn is_non_aws_external_tool(&self, label: &str) -> bool {
        is_non_aws_with_rules(label, &self.descriptors.classifier_rules.non_aws_external)
    }
}

fn has_any_token(text: &str, tokens: &[String]) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .any(|word| tokens.iter().any(|tok| word.eq_ignore_ascii_case(tok)))
}
