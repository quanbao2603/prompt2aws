//! Extraction helpers for AWS networking and edge discovery actions
//! (RouteTables, VPCs, Subnets, NAT/Internet Gateways, ELBv2, CloudFront).

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{DiscoveredRelation, DiscoveredResource};
use serde_json::Value;

use super::discovery_extract::{extract_tag_name, ExtractionAccumulator};

/// Identifies subnets whose route table contains a `0.0.0.0/0` route targeting an `igw-*` gateway.
pub(super) fn collect_public_subnets_from_route_tables(val: &Value, out: &mut BTreeSet<String>) {
    let Some(tables) = val.get("RouteTables").and_then(Value::as_array) else {
        return;
    };
    for rt in tables {
        let has_igw_default = rt
            .get("Routes")
            .and_then(Value::as_array)
            .is_some_and(|routes| {
                routes.iter().any(|r| {
                    let dst = r
                        .get("DestinationCidrBlock")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let gw = r
                        .get("GatewayId")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    dst == "0.0.0.0/0" && gw.starts_with("igw-")
                })
            });
        if !has_igw_default {
            continue;
        }
        if let Some(assocs) = rt.get("Associations").and_then(Value::as_array) {
            for a in assocs {
                if let Some(sid) = a.get("SubnetId").and_then(Value::as_str) {
                    out.insert(sid.to_string());
                }
            }
        }
    }
}

pub(super) fn extract_vpcs(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for v in val
        .get("Vpcs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = v.get("VpcId").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let name = extract_tag_name(v).unwrap_or_else(|| id.to_string());
        acc.push_resource(DiscoveredResource {
            resource_id: id.to_string(),
            arn: None,
            resource_kind: "vpc".to_string(),
            catalog_entry_id: None,
            name,
            region: acc.region.to_string(),
            vpc_id: Some(id.to_string()),
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_subnets(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for s in val
        .get("Subnets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = s
            .get("SubnetId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let is_pub = acc.public_subnets.contains(id)
            || s.get("MapPublicIpOnLaunch")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        acc.push_resource(DiscoveredResource {
            resource_id: id.to_string(),
            arn: None,
            resource_kind: "subnet".to_string(),
            catalog_entry_id: None,
            name: extract_tag_name(s).unwrap_or_else(|| id.to_string()),
            region: acc.region.to_string(),
            vpc_id: s.get("VpcId").and_then(Value::as_str).map(str::to_string),
            subnet_id: Some(id.to_string()),
            is_public_subnet: Some(is_pub),
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_nat_gateways(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for nat in val
        .get("NatGateways")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = nat
            .get("NatGatewayId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        acc.push_resource(DiscoveredResource {
            resource_id: id.to_string(),
            arn: None,
            resource_kind: "nat_gateway".to_string(),
            catalog_entry_id: Some(
                "resource:networking-content-delivery:vpc-nat-gateway".to_string(),
            ),
            name: extract_tag_name(nat).unwrap_or_else(|| id.to_string()),
            region: acc.region.to_string(),
            vpc_id: nat.get("VpcId").and_then(Value::as_str).map(str::to_string),
            subnet_id: nat
                .get("SubnetId")
                .and_then(Value::as_str)
                .map(str::to_string),
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_internet_gateways(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for igw in val
        .get("InternetGateways")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = igw
            .get("InternetGatewayId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let vpc_id = igw
            .get("Attachments")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|att| att.get("VpcId"))
            .and_then(Value::as_str)
            .map(str::to_string);
        acc.push_resource(DiscoveredResource {
            resource_id: id.to_string(),
            arn: None,
            resource_kind: "igw".to_string(),
            catalog_entry_id: Some(
                "resource:networking-content-delivery:vpc-internet-gateway".to_string(),
            ),
            name: extract_tag_name(igw).unwrap_or_else(|| id.to_string()),
            region: acc.region.to_string(),
            vpc_id,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_load_balancers(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for lb in val
        .get("LoadBalancers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = lb
            .get("LoadBalancerArn")
            .or_else(|| lb.get("LoadBalancerName"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let name = lb
            .get("LoadBalancerName")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        let subnet_id = lb
            .get("AvailabilityZones")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|az| az.get("SubnetId"))
            .and_then(Value::as_str)
            .map(str::to_string);
        acc.push_resource(DiscoveredResource {
            resource_id: id.to_string(),
            arn: lb
                .get("LoadBalancerArn")
                .and_then(Value::as_str)
                .map(str::to_string),
            resource_kind: "alb".to_string(),
            catalog_entry_id: Some(
                "service:networking-content-delivery:elastic-load-balancing".to_string(),
            ),
            name,
            region: acc.region.to_string(),
            vpc_id: lb.get("VpcId").and_then(Value::as_str).map(str::to_string),
            subnet_id,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_target_health(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for link in val
        .get("TargetHealthDescriptions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let from = link
            .get("LoadBalancerArn")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let to = link
            .get("Target")
            .and_then(|t| t.get("Id"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !from.is_empty() && !to.is_empty() {
            acc.relations.push(DiscoveredRelation {
                from_resource_id: from.to_string(),
                to_resource_id: to.to_string(),
                label: Some("Target Group".to_string()),
                protocol: Some("HTTP".to_string()),
            });
        }
    }
}

pub(super) fn extract_cloudfront_distributions(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = val
        .get("DistributionList")
        .and_then(|dl| dl.get("Items"))
        .or_else(|| val.get("Distributions"))
        .and_then(Value::as_array);
    for dist in items.into_iter().flatten() {
        let id = dist.get("Id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let name = dist
            .get("DomainName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        acc.push_resource(DiscoveredResource {
            resource_id: format!("cf:{id}"),
            arn: dist
                .get("ARN")
                .or_else(|| dist.get("Arn"))
                .and_then(Value::as_str)
                .map(str::to_string),
            resource_kind: "cloudfront".to_string(),
            catalog_entry_id: Some(
                "service:networking-content-delivery:amazon-cloudfront".to_string(),
            ),
            name,
            region: "global".to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}
