//! Reliability pillar (`REL-*`) deterministic Auto-Fix proposals.

use serde_json::json;

use crate::autofix::{merge_node_metadata_op, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;

pub(crate) fn fix_multi_az_database(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let op = merge_node_metadata_op(node, &[("multi_az", json!(true))]);
    Ok(ctx.build_plan(
        &page.id,
        format!("Enable Multi-AZ failover on database '{}'", node.label),
        "Provides synchronous standby replication across Availability Zones for automatic failover.".to_string(),
        vec![op],
    ))
}

pub(crate) fn fix_database_backup_retention(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let op = merge_node_metadata_op(
        node,
        &[
            ("backup_retention_period", json!(7)),
            ("backup_retention_days", json!(7)),
        ],
    );
    Ok(ctx.build_plan(
        &page.id,
        format!(
            "Set automated backup retention to 7 days on '{}'",
            node.label
        ),
        "Enables 7-day automated snapshots and point-in-time recovery against data loss or corruption.".to_string(),
        vec![op],
    ))
}

pub(crate) fn fix_single_instance_compute(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let mut updates = vec![("desired_count", json!(2)), ("min_capacity", json!(2))];
    if node.metadata.contains_key("instance_count") {
        updates.push(("instance_count", json!(2)));
    }
    let op = merge_node_metadata_op(node, &updates);
    Ok(ctx.build_plan(
        &page.id,
        format!(
            "Scale compute workload '{}' to desired_count = 2",
            node.label
        ),
        "Eliminates single-instance compute SPOF by maintaining at least 2 replicas across AZs."
            .to_string(),
        vec![op],
    ))
}
