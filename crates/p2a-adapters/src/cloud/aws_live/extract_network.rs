//! Extraction helpers for AWS networking and edge discovery actions
//! (RouteTables, VPCs, Subnets, NAT/Internet Gateways, ELBv2, CloudFront).

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{DiscoveredRelation, DiscoveredResource};
use serde_json::{json, Value};

use super::discovery_extract::{
    array_at, extract_tag_name, insert_bool_attr, insert_str_attr, insert_u64_attr, str_field,
    values_at, ExtractionAccumulator,
};

/// Identifies subnets whose route table contains a `0.0.0.0/0` route targeting an `igw-*` gateway.
pub(super) fn collect_public_subnets_from_route_tables(val: &Value, out: &mut BTreeSet<String>) {
    let Some(tables) = array_at(
        val,
        &[
            &["RouteTables"],
            &["DescribeRouteTablesResponse", "routeTableSet", "item"],
        ],
    ) else {
        return;
    };
    for rt in tables {
        let has_igw_default =
            array_at(rt, &[&["Routes"], &["routeSet", "item"]]).is_some_and(|routes| {
                routes.iter().any(|r| {
                    let dst = str_field(r, &["DestinationCidrBlock", "destinationCidrBlock"])
                        .unwrap_or_default();
                    let gw = str_field(r, &["GatewayId", "gatewayId"]).unwrap_or_default();
                    dst == "0.0.0.0/0" && gw.starts_with("igw-")
                })
            });
        if !has_igw_default {
            continue;
        }
        if let Some(assocs) = array_at(rt, &[&["Associations"], &["associationSet", "item"]]) {
            for a in assocs {
                if let Some(sid) = str_field(a, &["SubnetId", "subnetId"]) {
                    out.insert(sid.to_string());
                }
            }
        }
    }
}

pub(super) fn extract_vpcs(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for v in array_at(
        val,
        &[&["Vpcs"], &["DescribeVpcsResponse", "vpcSet", "item"]],
    )
    .into_iter()
    .flatten()
    {
        let Some(id) = str_field(v, &["VpcId", "vpcId"]) else {
            continue;
        };
        let name = extract_tag_name(v).unwrap_or_else(|| id.to_string());
        let mut attributes = BTreeMap::new();
        insert_str_attr(
            &mut attributes,
            "cidr_block",
            str_field(v, &["CidrBlock", "cidrBlock"]),
        );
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
            attributes,
        });
    }
}

pub(super) fn extract_subnets(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for s in array_at(
        val,
        &[
            &["Subnets"],
            &["DescribeSubnetsResponse", "subnetSet", "item"],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(id) = str_field(s, &["SubnetId", "subnetId"]) else {
            continue;
        };
        let is_pub = acc.public_subnets.contains(id)
            || s.get("MapPublicIpOnLaunch")
                .or_else(|| s.get("mapPublicIpOnLaunch"))
                .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
        let mut attributes = BTreeMap::new();
        insert_str_attr(
            &mut attributes,
            "availability_zone",
            str_field(s, &["AvailabilityZone", "availabilityZone"]),
        );
        insert_str_attr(
            &mut attributes,
            "cidr_block",
            str_field(s, &["CidrBlock", "cidrBlock"]),
        );
        acc.push_resource(DiscoveredResource {
            resource_id: id.to_string(),
            arn: None,
            resource_kind: "subnet".to_string(),
            catalog_entry_id: None,
            name: extract_tag_name(s).unwrap_or_else(|| id.to_string()),
            region: acc.region.to_string(),
            vpc_id: str_field(s, &["VpcId", "vpcId"]).map(str::to_string),
            subnet_id: Some(id.to_string()),
            is_public_subnet: Some(is_pub),
            tags: BTreeMap::new(),
            attributes,
        });
    }
}

pub(super) fn extract_nat_gateways(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for nat in array_at(
        val,
        &[
            &["NatGateways"],
            &["DescribeNatGatewaysResponse", "natGatewaySet", "item"],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(id) = str_field(nat, &["NatGatewayId", "natGatewayId"]) else {
            continue;
        };
        acc.push_resource(
            DiscoveredResource {
                resource_id: id.to_string(),
                arn: None,
                resource_kind: "nat_gateway".to_string(),
                catalog_entry_id: None,
                name: extract_tag_name(nat).unwrap_or_else(|| id.to_string()),
                region: acc.region.to_string(),
                vpc_id: str_field(nat, &["VpcId", "vpcId"]).map(str::to_string),
                subnet_id: str_field(nat, &["SubnetId", "subnetId"]).map(str::to_string),
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            }
            .with_cloud_resource_kind("vpc", "nat_gateway"),
        );
    }
}

pub(super) fn extract_internet_gateways(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for igw in array_at(
        val,
        &[
            &["InternetGateways"],
            &[
                "DescribeInternetGatewaysResponse",
                "internetGatewaySet",
                "item",
            ],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(id) = str_field(igw, &["InternetGatewayId", "internetGatewayId"]) else {
            continue;
        };
        let vpc_id = array_at(igw, &[&["Attachments"], &["attachmentSet", "item"]])
            .and_then(|arr| arr.first())
            .and_then(|att| str_field(att, &["VpcId", "vpcId"]))
            .map(str::to_string);
        acc.push_resource(
            DiscoveredResource {
                resource_id: id.to_string(),
                arn: None,
                resource_kind: "igw".to_string(),
                catalog_entry_id: None,
                name: extract_tag_name(igw).unwrap_or_else(|| id.to_string()),
                region: acc.region.to_string(),
                vpc_id,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            }
            .with_cloud_resource_kind("vpc", "igw"),
        );
    }
}

pub(super) fn extract_load_balancers(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for lb in array_at(
        val,
        &[
            &["LoadBalancers"],
            &[
                "DescribeLoadBalancersResponse",
                "DescribeLoadBalancersResult",
                "LoadBalancers",
                "member",
            ],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(id) = str_field(lb, &["LoadBalancerArn", "LoadBalancerName"]) else {
            continue;
        };
        let name = str_field(lb, &["LoadBalancerName"])
            .unwrap_or(id)
            .to_string();
        let az_entries = array_at(
            lb,
            &[&["AvailabilityZones", "member"], &["AvailabilityZones"]],
        );
        let subnet_id = az_entries
            .and_then(|arr| arr.first())
            .and_then(|az| str_field(az, &["SubnetId"]))
            .map(str::to_string);
        let lb_kind = match str_field(lb, &["Type"]) {
            Some("network") => "nlb",
            Some("application") => "alb",
            _ => "alb",
        };
        let mut attributes = BTreeMap::new();
        insert_str_attr(&mut attributes, "scheme", str_field(lb, &["Scheme"]));
        if let Some(arr) = az_entries {
            let distinct_azs: BTreeSet<&str> = arr
                .iter()
                .filter_map(|az| str_field(az, &["ZoneName"]))
                .collect();
            if !distinct_azs.is_empty() {
                insert_u64_attr(&mut attributes, "az_count", Some(distinct_azs.len() as u64));
                insert_bool_attr(&mut attributes, "multi_az", Some(distinct_azs.len() >= 2));
            }
        }
        acc.push_resource(
            DiscoveredResource {
                resource_id: id.to_string(),
                arn: str_field(lb, &["LoadBalancerArn"]).map(str::to_string),
                resource_kind: lb_kind.to_string(),
                catalog_entry_id: None,
                name,
                region: acc.region.to_string(),
                vpc_id: str_field(lb, &["VpcId"]).map(str::to_string),
                subnet_id,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes,
            }
            .with_cloud_resource_kind("elb", lb_kind),
        );
    }
}

pub(super) fn extract_target_groups(val: &Value) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for tg in array_at(
        val,
        &[
            &["TargetGroups"],
            &[
                "DescribeTargetGroupsResponse",
                "DescribeTargetGroupsResult",
                "TargetGroups",
                "member",
            ],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(tg_arn) = str_field(tg, &["TargetGroupArn"]) else {
            continue;
        };
        let lb_arns: Vec<String> = array_at(
            tg,
            &[&["LoadBalancerArns", "member"], &["LoadBalancerArns"]],
        )
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
        out.push((tg_arn.to_string(), lb_arns));
    }
    out
}

pub(super) fn extract_target_health(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    extract_target_health_for_lbs(acc, val, &[]);
}

pub(super) fn extract_target_health_for_lbs(
    acc: &mut ExtractionAccumulator<'_>,
    val: &Value,
    lb_arns: &[String],
) {
    for link in array_at(
        val,
        &[
            &["TargetHealthDescriptions"],
            &[
                "DescribeTargetHealthResponse",
                "DescribeTargetHealthResult",
                "TargetHealthDescriptions",
                "member",
            ],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(to) = link.get("Target").and_then(|t| str_field(t, &["Id", "id"])) else {
            continue;
        };
        if let Some(explicit_from) = str_field(link, &["LoadBalancerArn"]) {
            acc.relations.push(DiscoveredRelation {
                from_resource_id: explicit_from.to_string(),
                to_resource_id: to.to_string(),
                label: Some("Target Group".to_string()),
                protocol: Some("HTTP".to_string()),
            });
        } else {
            for lb_arn in lb_arns {
                acc.relations.push(DiscoveredRelation {
                    from_resource_id: lb_arn.clone(),
                    to_resource_id: to.to_string(),
                    label: Some("Target Group".to_string()),
                    protocol: Some("HTTP".to_string()),
                });
            }
        }
    }
}

pub(super) fn extract_cloudfront_distributions(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = array_at(
        val,
        &[
            &["DistributionList", "Items", "DistributionSummary"],
            &["DistributionList", "Items"],
            &["Distributions"],
        ],
    );
    for dist in items.into_iter().flatten() {
        let Some(id) = str_field(dist, &["Id", "id"]) else {
            continue;
        };
        let name = str_field(dist, &["DomainName", "domainName"])
            .unwrap_or(id)
            .to_string();
        let mut attributes = BTreeMap::new();
        if let Some(acl) = str_field(dist, &["WebACLId", "webACLId"]) {
            attributes.insert("waf_web_acl_id".to_string(), json!(acl));
            attributes.insert("waf_enabled".to_string(), json!(true));
        }
        for origin in values_at(
            dist,
            &[
                &["Origins", "Items", "Origin"],
                &["Origins", "Items"],
                &["Origins"],
            ],
        ) {
            if let Some(oac) =
                str_field(origin, &["OriginAccessControlId", "originAccessControlId"])
            {
                attributes.insert("origin_access_control".to_string(), json!(oac));
                attributes.insert("oac_enabled".to_string(), json!(true));
                break;
            }
        }
        if let Some(vpp) = dist
            .get("DefaultCacheBehavior")
            .and_then(|b| str_field(b, &["ViewerProtocolPolicy", "viewerProtocolPolicy"]))
        {
            if vpp.eq_ignore_ascii_case("redirect-to-https")
                || vpp.eq_ignore_ascii_case("https-only")
            {
                attributes.insert("https_only".to_string(), json!(true));
            } else if vpp.eq_ignore_ascii_case("allow-all") {
                attributes.insert("https_only".to_string(), json!(false));
            }
        }
        acc.push_resource(
            DiscoveredResource {
                resource_id: format!("cf:{id}"),
                arn: str_field(dist, &["ARN", "Arn", "arn"]).map(str::to_string),
                resource_kind: "cloudfront".to_string(),
                catalog_entry_id: None,
                name,
                region: "global".to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes,
            }
            .with_cloud_resource_kind("cloudfront", "distribution"),
        );
    }
}
