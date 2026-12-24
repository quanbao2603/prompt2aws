//! Central `CatalogRegistry` classification and lookup methods (`S3-1`).

use p2a_schema::{Node, NodeKind};

use crate::descriptors::{
    AwsServiceDescriptor, ClassifierRules, CloudResourceMapping, SimulationProfileDefaults,
};
use crate::registry::CatalogRegistry;
use crate::text_match::{contains_whole_phrase, normalize_words};

impl CatalogRegistry {
    /// Returns all registered declarative [`AwsServiceDescriptor`] entries.
    pub fn descriptors(&self) -> &[AwsServiceDescriptor] {
        &self.descriptors.descriptors
    }

    /// Registers or replaces a custom [`AwsServiceDescriptor`] (OCP extension point).
    pub fn register_descriptor(&mut self, descriptor: AwsServiceDescriptor) {
        self.descriptors.insert(descriptor);
    }

    /// Builder-style helper registering an [`AwsServiceDescriptor`].
    pub fn with_descriptor(mut self, descriptor: AwsServiceDescriptor) -> Self {
        self.register_descriptor(descriptor);
        self
    }

    /// Returns the declarative classifier rules loaded into this registry.
    pub fn classifier_rules(&self) -> &ClassifierRules {
        &self.descriptors.classifier_rules
    }

    /// Looks up a service descriptor by `id`, `entry_id`, `slug`, or alias.
    pub fn descriptor(&self, key: &str) -> Option<&AwsServiceDescriptor> {
        if let Some(hit) = self.descriptors.get_by_key(key) {
            return Some(hit);
        }
        let lower = key.trim().to_ascii_lowercase();
        self.rules
            .aliases
            .get(&lower)
            .and_then(|mapped| self.descriptors.get_by_key(mapped))
    }

    /// Looks up a service descriptor by Terraform or CloudFormation resource type.
    pub fn descriptor_for_iac_type(&self, iac_type: &str) -> Option<&AwsServiceDescriptor> {
        let lower = iac_type.trim().to_ascii_lowercase();
        let pos = *self.descriptors.by_iac_type.get(&lower)?;
        self.descriptors.descriptors.get(pos)
    }

    /// Resolves the canonical [`AwsServiceDescriptor`] for a topology `Node` using IaC resource
    /// type, `catalog_ref`, sub-resource disambiguation, and declarative slug/label tokens.
    pub fn descriptor_for_node(&self, node: &Node) -> Option<&AwsServiceDescriptor> {
        if let Some(rt) = node.iac.as_ref().and_then(|i| i.resource_type.as_deref()) {
            if let Some(desc) = self.descriptor_for_iac_type(rt) {
                return Some(desc);
            }
        }

        let slug_str = node
            .catalog_ref
            .as_ref()
            .map(|c| c.slug.as_str())
            .unwrap_or_default();
        let entry_id_str = node
            .catalog_ref
            .as_ref()
            .map(|c| c.entry_id.as_str())
            .unwrap_or_default();

        if let Some(sub) = self.resolve_subresource_descriptor(node, slug_str, entry_id_str) {
            return Some(sub);
        }

        if let Some(cref) = &node.catalog_ref {
            if let Some(desc) = self.descriptor(&cref.entry_id) {
                return Some(desc);
            }
            if let Some(desc) = self.descriptor(&cref.slug) {
                return Some(desc);
            }
            if let Some(desc) = self.match_token_phrases(&cref.slug) {
                return Some(desc);
            }
        } else {
            if let Some(desc) = self.descriptor(&node.label) {
                return Some(desc);
            }
            if let Some(desc) = self.match_token_phrases(&node.label) {
                return Some(desc);
            }
        }
        None
    }

    fn resolve_subresource_descriptor(
        &self,
        node: &Node,
        slug: &str,
        entry_id: &str,
    ) -> Option<&AwsServiceDescriptor> {
        let s = slug.to_ascii_lowercase();
        let e = entry_id.to_ascii_lowercase();
        let lbl = node.label.to_ascii_lowercase();
        let sub = node
            .subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();

        if (s.contains("lambda") || e.contains("lambda"))
            && (s.contains("permission") || lbl.contains("lambda permission"))
        {
            return self.descriptor("aws-lambda-permission");
        }
        if s.contains("bedrock-guardrail")
            || s.contains("bedrock_guardrail")
            || ((s.contains("guardrail") || lbl.contains("bedrock guardrail"))
                && !s.contains("amazon-bedrock"))
        {
            return self.descriptor("amazon-bedrock-guardrail");
        }
        if s.contains("origin-access-control") || s.contains("origin_access_control") || s == "oac"
        {
            return self.descriptor("amazon-cloudfront-oac");
        }
        if s.contains("authorizer") {
            return self.descriptor("amazon-api-gateway-authorizer");
        }

        let is_eventbridge = s.contains("eventbridge")
            || e.contains("eventbridge")
            || lbl.contains("eventbridge")
            || sub.contains("eventbridge");
        if !is_eventbridge
            && (s.contains("alarm") || lbl.contains("alarm") || sub.contains("alarm"))
        {
            let cw_scoped = node.catalog_ref.is_none()
                || s.contains("cloudwatch")
                || e.contains("cloudwatch")
                || s.contains("alarm");
            if cw_scoped {
                return self.descriptor("amazon-cloudwatch-alarm");
            }
        }

        if s.contains("log-group")
            || s.contains("log_group")
            || s.contains("cloudwatch-logs")
            || (s.contains("cloudwatch") || e.contains("cloudwatch"))
                && (has_log_metadata(node) || has_log_word(&lbl) || has_log_word(&sub))
        {
            return self.descriptor("amazon-cloudwatch-logs");
        }
        if node.catalog_ref.is_none()
            && (lbl.contains("log group") || sub.contains("log group"))
            && (has_log_metadata(node) || has_log_word(&lbl) || has_log_word(&sub))
        {
            return self.descriptor("amazon-cloudwatch-logs");
        }

        let has_ssm_meta = node.metadata.contains_key("parameter_type")
            || node.metadata.contains_key("ssm_type")
            || node.metadata.contains_key("parameter_name");
        if s.contains("ssm-parameter")
            || s.contains("ssm_parameter")
            || s.contains("parameter-store")
            || s.contains("parameter_store")
            || ((s.contains("systems-manager") || s == "ssm" || s == "aws-ssm")
                && (has_ssm_meta || lbl.contains("parameter") || lbl.contains("ssm")))
            || (node.catalog_ref.is_none()
                && (lbl.contains("parameter store")
                    || lbl.contains("ssm parameter")
                    || (has_ascii_word(&lbl, "ssm") && lbl.contains("parameter"))))
        {
            return self.descriptor("aws-ssm-parameter");
        }

        None
    }

    fn match_token_phrases(&self, raw: &str) -> Option<&AwsServiceDescriptor> {
        let norm = normalize_words(raw);
        if norm.is_empty() {
            return None;
        }
        let words: Vec<&str> = norm.split(' ').collect();
        for len in (1..=words.len().min(5)).rev() {
            for start in 0..=words.len() - len {
                let phrase = words[start..start + len].join("-");
                if let Some(desc) = self.descriptor(&phrase) {
                    return Some(desc);
                }
            }
        }
        None
    }

    /// Returns `true` when `node` matches `classification_tag` (via descriptor or curated rule).
    pub fn node_has_classification(&self, node: &Node, tag: &str) -> bool {
        if let Some(desc) = self.descriptor_for_node(node) {
            if desc.has_tag(tag) {
                return true;
            }
        }
        node.catalog_ref
            .as_ref()
            .is_some_and(|c| self.has_semantic_tag(&c.entry_id, tag))
    }

    /// Canonical database predicate replacing per-crate string matching.
    pub fn is_database_node(&self, node: &Node) -> bool {
        if node.kind == NodeKind::Database {
            return true;
        }
        if let Some(desc) = self.descriptor_for_node(node) {
            if desc.is_database {
                return true;
            }
            if node.catalog_ref.as_ref().is_some_and(|c| {
                self.curated_rule(&c.entry_id).is_some()
                    && !self.has_semantic_tag(&c.entry_id, "database")
            }) {
                return false;
            }
        }
        node.catalog_ref
            .as_ref()
            .is_some_and(|c| self.has_semantic_tag(&c.entry_id, "database"))
    }

    /// Canonical relational database (RDS / Aurora) predicate.
    pub fn is_relational_database_node(&self, node: &Node) -> bool {
        self.descriptor_for_node(node)
            .is_some_and(|d| d.is_relational_database)
    }

    /// Canonical compute node predicate.
    pub fn is_compute_node(&self, node: &Node) -> bool {
        self.descriptor_for_node(node).is_some_and(|d| d.is_compute)
    }

    /// Canonical logging / observability target predicate.
    pub fn is_logging_node(&self, node: &Node) -> bool {
        self.descriptor_for_node(node).is_some_and(|d| d.is_logging)
    }

    /// Canonical IAM principal/role node predicate (excludes IAM Identity Center).
    pub fn is_iam_node(&self, node: &Node) -> bool {
        if let Some(desc) = self.descriptor_for_node(node) {
            return desc.is_iam;
        }
        let lbl = node.label.to_ascii_lowercase();
        let sub = node
            .subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        !lbl.contains("identity center")
            && (has_ascii_word(&lbl, "iam")
                || lbl.contains("iam role")
                || lbl.contains("execution role")
                || sub.contains("execution role"))
    }

    /// Canonical public ingress entry node predicate (ELB/ALB/NLB, API Gateway, CloudFront).
    pub fn is_public_entry_node(&self, node: &Node) -> bool {
        self.descriptor_for_node(node)
            .is_some_and(|d| d.is_public_entry)
    }

    /// Canonical private-subnet egress node predicate (NAT Gateway, VPC Endpoint, `"private-egress"` tag).
    pub fn is_private_egress_node(&self, node: &Node) -> bool {
        if let Some(cref) = node.catalog_ref.as_ref() {
            if self.has_semantic_tag(&cref.entry_id, "private-egress") {
                return true;
            }
        }
        self.descriptor_for_node(node)
            .is_some_and(|d| d.is_private_egress)
    }

    /// Canonical stateful storage or database predicate.
    pub fn is_stateful_node(&self, node: &Node) -> bool {
        self.is_database_node(node)
            || self
                .descriptor_for_node(node)
                .is_some_and(|d| d.is_stateful)
    }

    /// Canonical actor node predicate (`NodeKind::Actor` or actor descriptor).
    pub fn is_actor_node(&self, node: &Node) -> bool {
        node.kind == NodeKind::Actor || self.descriptor_for_node(node).is_some_and(|d| d.is_actor)
    }

    /// Returns declarative baseline simulation defaults for `node`, if any.
    pub fn default_simulation_profile_for_node(
        &self,
        node: &Node,
    ) -> Option<&SimulationProfileDefaults> {
        self.descriptor_for_node(node)
            .and_then(|d| d.default_simulation_profile.as_ref())
    }

    /// Resolves `(service, kind)` from cloud discovery into a canonical [`CloudResourceMapping`].
    pub fn resolve_cloud_resource_kind(
        &self,
        service: &str,
        kind: &str,
    ) -> Option<&CloudResourceMapping> {
        let svc = service.trim().to_ascii_lowercase();
        let k = kind.trim().to_ascii_lowercase();
        self.descriptors
            .cloud_mappings
            .get(&(svc, k.clone()))
            .or_else(|| self.descriptors.cloud_mappings_by_kind.get(&k))
    }

    /// Resolves a short discovered resource kind (e.g. `"rds"`, `"alb"`, `"s3"`) to [`CloudResourceMapping`].
    pub fn resolve_cloud_resource_by_kind(&self, kind: &str) -> Option<&CloudResourceMapping> {
        let k = kind.trim().to_ascii_lowercase();
        self.descriptors.cloud_mappings_by_kind.get(&k).or_else(|| {
            self.descriptors
                .cloud_mappings
                .iter()
                .find(|((svc, _), _)| svc == &k)
                .map(|(_, m)| m)
        })
    }
}

fn has_ascii_word(text: &str, target: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok.eq_ignore_ascii_case(target))
}

fn has_log_word(text: &str) -> bool {
    has_ascii_word(text, "log")
        || has_ascii_word(text, "logs")
        || contains_whole_phrase(&normalize_words(text), "log group")
}

fn has_log_metadata(node: &Node) -> bool {
    node.metadata.contains_key("log_group_name")
        || node.metadata.contains_key("retention_in_days")
        || node.metadata.contains_key("retention_days")
        || node.metadata.contains_key("RetentionInDays")
}
