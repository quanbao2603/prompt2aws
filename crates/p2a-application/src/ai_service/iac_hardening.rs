//! Deterministic offline-hardening heuristics and filenames for `EnhanceIac`.

use std::collections::BTreeMap;

use p2a_iac::IacTargetFormat;
use p2a_schema::ArchitectureDocument;

pub(super) fn valid_format_filename(name: &str, format: IacTargetFormat) -> bool {
    if name.is_empty()
        || name.len() > 192
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains(':')
        || name.contains("..")
    {
        return false;
    }
    let segments: Vec<&str> = name.split('/').collect();
    if segments.is_empty() || segments.len() > 4 {
        return false;
    }
    for seg in &segments {
        if seg.is_empty() || *seg == "." || *seg == ".." {
            return false;
        }
        let sl = seg.to_ascii_lowercase();
        if sl == ".git" || sl.starts_with(".env") || sl.contains(".env.") || sl.ends_with(".env") {
            return false;
        }
    }
    let lower = name.to_ascii_lowercase();
    match format {
        IacTargetFormat::Terraform => lower.ends_with(".tf") || lower.ends_with(".tfvars"),
        IacTargetFormat::CloudFormation => lower.ends_with(".yaml") || lower.ends_with(".yml"),
        IacTargetFormat::CdkTypeScript => {
            lower.ends_with(".ts") || lower.ends_with(".json") || lower.ends_with(".yaml")
        }
    }
}

pub(super) fn build_topology_summary(doc: &ArchitectureDocument, page_id: Option<&str>) -> String {
    let page = page_id
        .and_then(|pid| doc.pages.iter().find(|p| p.id == pid))
        .or_else(|| doc.pages.first());
    let Some(page) = page else {
        return "(empty document)".to_string();
    };
    let mut out = format!("Document: {} | Page: {}\n", doc.meta.id, page.id);
    if !page.topology.containers.is_empty() {
        out.push_str("Containers: ");
        let list: Vec<String> = page
            .topology
            .containers
            .iter()
            .take(32)
            .map(|c| format!("{}({})", c.id, c.label))
            .collect();
        out.push_str(&list.join(", "));
        out.push('\n');
    }
    if !page.topology.nodes.is_empty() {
        out.push_str("Nodes: ");
        let list: Vec<String> = page
            .topology
            .nodes
            .iter()
            .take(64)
            .map(|n| {
                let slug = n.catalog_ref.as_ref().map(|r| r.slug.as_str());
                let kind_label = format!("{:?}", n.kind).to_ascii_lowercase();
                format!("{}({}:{})", n.id, slug.unwrap_or(&kind_label), n.label)
            })
            .collect();
        out.push_str(&list.join(", "));
        out.push('\n');
    }
    out
}

fn fill_tf_main(main_tf: &mut String, highlights: &mut Vec<String>) {
    let mut updated = main_tf.clone();
    if updated.contains("# Missing input alarm fields (not fabricated): comparison_operator, metric_name, namespace, statistic, evaluation_periods, period, threshold") {
        updated = updated.replace(
            "# Missing input alarm fields (not fabricated): comparison_operator, metric_name, namespace, statistic, evaluation_periods, period, threshold",
            "comparison_operator = \"GreaterThanThreshold\"\n  evaluation_periods  = 2\n  metric_name         = \"Errors\"\n  namespace           = \"AWS/Lambda\"\n  period              = 60\n  statistic           = \"Sum\"\n  threshold           = 5\n  treat_missing_data  = \"notBreaching\"",
        );
        if !highlights.iter().any(|h| h.contains("CloudWatch alarm evaluation defaults")) {
            highlights.push("Filled CloudWatch alarm evaluation defaults (Errors > 5 in 60s)".to_string());
        }
    }
    if updated.contains(
        "# retention_in_days omitted: specify explicit retention policy (never shortened silently)",
    ) {
        updated = updated.replace(
            "# retention_in_days omitted: specify explicit retention policy (never shortened silently)",
            "retention_in_days = 30",
        );
        if !highlights
            .iter()
            .any(|h| h.contains("retention_in_days = 30"))
        {
            highlights.push("Set CloudWatch Logs retention_in_days = 30".to_string());
        }
    }
    if updated != *main_tf {
        *main_tf = updated;
    }
}

pub(super) fn mock_enhance_files(
    format: IacTargetFormat,
    baseline: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, String, Vec<String>) {
    let mut files = baseline.clone();
    let mut highlights = Vec::new();
    match format {
        IacTargetFormat::Terraform => {
            let mut tf_main_keys: Vec<String> = vec!["main.tf".to_string()];
            for key in files.keys() {
                if key.starts_with("modules/") && key.ends_with("/main.tf") {
                    tf_main_keys.push(key.clone());
                }
            }
            for key in tf_main_keys {
                let copy = files.get(&key).cloned().unwrap_or_default();
                let mut next = copy;
                fill_tf_main(&mut next, &mut highlights);
                if files.contains_key(&key) {
                    files.insert(key, next);
                }
            }
            if let Some(providers_tf) = files.get_mut("providers.tf") {
                if !providers_tf.contains("default_tags") {
                    let patched = providers_tf.replace(
                        "provider \"aws\" {\n  region = var.aws_region\n}",
                        "provider \"aws\" {\n  region = var.aws_region\n\n  default_tags {\n    tags = {\n      Project     = var.project_name\n      Environment = \"production\"\n      ManagedBy   = \"prompt2aws\"\n    }\n  }\n}",
                    );
                    if patched != *providers_tf {
                        *providers_tf = patched;
                        highlights.push(
                            "Added provider default_tags block (Project, Environment, ManagedBy)"
                                .to_string(),
                        );
                    }
                }
            }
            if let Some(vars_tf) = files.get_mut("variables.tf") {
                if !vars_tf.contains("variable \"environment\"") {
                    vars_tf.push_str("\nvariable \"environment\" {\n  type    = string\n  default = \"production\"\n}\n");
                    highlights.push("Added environment variable default".to_string());
                }
            }
        }
        IacTargetFormat::CloudFormation => {
            let note = "# AI Enhanced (offline deterministic pass): verify encryption, Multi-AZ, logging, and alarms before deploy\n";
            let keys: Vec<String> = files
                .keys()
                .filter(|k| *k == "template.yaml" || (*k).ends_with("/template.yaml"))
                .cloned()
                .collect();
            for key in keys {
                if let Some(tpl) = files.get_mut(&key) {
                    if !tpl.starts_with(note) {
                        *tpl = format!("{note}{tpl}");
                        if !highlights.iter().any(|h| h.contains("CloudFormation")) {
                            highlights.push(
                                "Annotated CloudFormation template with production hardening checklist"
                                    .to_string(),
                            );
                        }
                    }
                }
            }
        }
        IacTargetFormat::CdkTypeScript => {
            let note = "// AI Enhanced (offline deterministic pass): verify encryption, Multi-AZ, logging, and alarms before deploy\n";
            let keys: Vec<String> = files
                .keys()
                .filter(|k| (*k).ends_with("lib/architecture-stack.ts"))
                .cloned()
                .collect();
            for key in keys {
                if let Some(stack) = files.get_mut(&key) {
                    if !stack.starts_with(note) {
                        *stack = format!("{note}{stack}");
                        if !highlights.iter().any(|h| h.contains("CDK stack")) {
                            highlights.push(
                                "Annotated CDK stack with production hardening checklist"
                                    .to_string(),
                            );
                        }
                    }
                }
            }
        }
    }
    if highlights.is_empty() {
        highlights.push(
            "Baseline already satisfies default hardening checks; no offline fill needed"
                .to_string(),
        );
    }
    let summary = "Completed offline deterministic IaC enhancement. Review proposed changes and run `terraform plan` before applying.".to_string();
    (files, summary, highlights)
}
