//! VPC, Subnet, RouteTable, NAT Gateway, Internet Gateway, ELBv2, and CloudFront discoverers (`S3-4`).

use std::sync::Arc;

use p2a_ports::{BoxFuture, CancellationCheck, PortError};
use serde_json::Value;

use super::elb_health::run_elb_target_health;
use crate::cloud::aws_live::actions::{
    AwsDiscovererRegistry, AwsResourceDiscoverer, DiscovererFetchContext, DiscovererFetchOutput,
    HostStyle, JsonCursorField, PaginatedDiscoverer, PaginatedDiscovererSpec, WireProtocol,
};
use crate::cloud::aws_live::extract::{run_extractor, ExtractionAccumulator, ExtractorId};
use crate::cloud::aws_live::pagination::{
    cloudfront_next_token, ec2_next_token, elb_next_token, ElbTargetHealthCtx,
};

struct ElbTargetHealthDiscoverer;

impl AwsResourceDiscoverer for ElbTargetHealthDiscoverer {
    #[cfg(test)]
    fn id(&self) -> &'static str {
        "elasticloadbalancing:DescribeTargetHealth"
    }

    fn default_host(&self, region: &str) -> String {
        format!("elasticloadbalancing.{region}.amazonaws.com")
    }
    #[cfg(test)]
    fn iam_actions(&self) -> &'static [&'static str] {
        &["elasticloadbalancing:DescribeTargetHealth"]
    }

    #[cfg(test)]
    fn capability_keys(&self) -> &'static [&'static str] {
        &[]
    }

    fn matches_requested(&self, requested_trimmed: &str) -> bool {
        requested_trimmed.eq_ignore_ascii_case("alb")
            || requested_trimmed.eq_ignore_ascii_case("elasticloadbalancing")
    }

    fn is_post_pass(&self) -> bool {
        true
    }

    fn fetch_pages<'a>(
        &'a self,
        _ctx: DiscovererFetchContext<'a>,
    ) -> BoxFuture<'a, (Result<DiscovererFetchOutput, PortError>, Vec<String>)> {
        Box::pin(async { (Ok(DiscovererFetchOutput::Pages(Vec::new())), Vec::new()) })
    }

    fn extract(&self, acc: &mut ExtractionAccumulator<'_>, val: &Value) {
        run_extractor(ExtractorId::TargetHealth, acc, val);
    }

    fn run_post_pass<'a, 'r>(
        &'a self,
        health_ctx: ElbTargetHealthCtx<'a>,
        acc: &'a mut ExtractionAccumulator<'r>,
        partial_failures: &'a mut Vec<String>,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<(), PortError>>
    where
        'r: 'a,
    {
        Box::pin(
            async move { run_elb_target_health(health_ctx, acc, partial_failures, cancel).await },
        )
    }

    #[cfg(test)]
    fn sample_payload(&self) -> Value {
        serde_json::json!({ "TargetHealthDescriptions": [] })
    }
}

pub(super) fn register_network_discoverers(reg: &mut AwsDiscovererRegistry) {
    let specs: &[PaginatedDiscovererSpec] = &[
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "ec2:DescribeVpcs",
            service: "ec2",
            sigv4_service: "ec2",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeVpcs",
            protocol: WireProtocol::QueryXml {
                version: "2016-11-15",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["ec2:DescribeVpcs"],
            aliases: &["vpc"],
            #[cfg(test)]
            capability_keys: &["vpc"],
            next_token: ec2_next_token,
            extractor: ExtractorId::Vpcs,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "Vpcs": [{ "VpcId": "vpc-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "ec2:DescribeRouteTables",
            service: "ec2",
            sigv4_service: "ec2",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeRouteTables",
            protocol: WireProtocol::QueryXml {
                version: "2016-11-15",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["ec2:DescribeRouteTables"],
            aliases: &["subnet", "vpc"],
            #[cfg(test)]
            capability_keys: &[],
            next_token: ec2_next_token,
            extractor: ExtractorId::RouteTables,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "RouteTables": [] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "ec2:DescribeSubnets",
            service: "ec2",
            sigv4_service: "ec2",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeSubnets",
            protocol: WireProtocol::QueryXml {
                version: "2016-11-15",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["ec2:DescribeSubnets"],
            aliases: &["subnet"],
            #[cfg(test)]
            capability_keys: &["subnet"],
            next_token: ec2_next_token,
            extractor: ExtractorId::Subnets,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "Subnets": [{ "SubnetId": "subnet-1", "VpcId": "vpc-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "ec2:DescribeNatGateways",
            service: "ec2",
            sigv4_service: "ec2",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeNatGateways",
            protocol: WireProtocol::QueryXml {
                version: "2016-11-15",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["ec2:DescribeNatGateways"],
            aliases: &["nat_gateway"],
            #[cfg(test)]
            capability_keys: &["nat_gateway"],
            next_token: ec2_next_token,
            extractor: ExtractorId::NatGateways,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "NatGateways": [{ "NatGatewayId": "nat-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "ec2:DescribeInternetGateways",
            service: "ec2",
            sigv4_service: "ec2",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeInternetGateways",
            protocol: WireProtocol::QueryXml {
                version: "2016-11-15",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["ec2:DescribeInternetGateways"],
            aliases: &["igw"],
            #[cfg(test)]
            capability_keys: &["igw"],
            next_token: ec2_next_token,
            extractor: ExtractorId::InternetGateways,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "InternetGateways": [{ "InternetGatewayId": "igw-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "elasticloadbalancing:DescribeLoadBalancers",
            service: "elasticloadbalancing",
            sigv4_service: "elasticloadbalancing",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeLoadBalancers",
            protocol: WireProtocol::QueryXml {
                version: "2015-12-01",
            },
            cursor_param_key: "Marker",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["elasticloadbalancing:DescribeLoadBalancers"],
            aliases: &["alb"],
            #[cfg(test)]
            capability_keys: &["alb"],
            next_token: elb_next_token,
            extractor: ExtractorId::LoadBalancers,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "LoadBalancers": [{ "LoadBalancerArn": "arn:lb", "LoadBalancerName": "lb" }] }),
        },
    ];
    for &spec in specs {
        reg.register(Arc::new(PaginatedDiscoverer(spec)));
    }
    reg.register(Arc::new(ElbTargetHealthDiscoverer));
    reg.register(Arc::new(PaginatedDiscoverer(PaginatedDiscovererSpec {
        #[cfg(test)]
        id: "cloudfront:ListDistributions",
        service: "cloudfront",
        sigv4_service: "cloudfront",
        host_style: HostStyle::GlobalFixed("cloudfront.amazonaws.com"),
        is_global_us_east_1: true,
        action_name: "ListDistributions",
        protocol: WireProtocol::RestXml {
            path: "/2020-05-31/distribution",
        },
        cursor_param_key: "Marker",
        json_cursor: JsonCursorField::None,
        #[cfg(test)]
        iam_actions: &["cloudfront:ListDistributions"],
        aliases: &[],
        #[cfg(test)]
        capability_keys: &["cloudfront"],
        next_token: cloudfront_next_token,
        extractor: ExtractorId::CloudfrontDistributions,
        #[cfg(test)]
        sample_payload: || {
            serde_json::json!({
                "DistributionList": { "Items": [{ "Id": "E1", "DomainName": "d1.cloudfront.net" }] }
            })
        },
    })));
}
