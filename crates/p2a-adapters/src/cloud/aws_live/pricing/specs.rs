//! Open/Closed declarative AWS Price List API `GetProducts` query specifications (Wave P2).
//!
//! Defines per-service canonical filter builders (`ServicePricingQuerySpec`) so EC2/RDS/S3/etc.
//! send accurate On-Demand/Linux/Shared/region/engine filters with `MaxResults: 100`.

use p2a_ports::PriceQuoteRequest;
use serde_json::{json, Value};

/// Maximum results requested per `GetProducts` page (`Wave P2`).
pub const MAX_GET_PRODUCTS_RESULTS: u32 = 100;
/// Maximum pages fetched when first page lacks a preferred SKU (`Wave P2`).
pub const MAX_GET_PRODUCTS_PAGES: usize = 3;

/// Declarative filter-building spec for one AWS Price List `ServiceCode`.
#[derive(Debug, Clone, Copy)]
pub struct ServicePricingQuerySpec {
    pub service_code: &'static str,
    pub product_family: Option<&'static str>,
    pub include_linux_shared: bool,
    pub include_rds_deployment: bool,
    pub include_rds_engine: bool,
    pub include_s3_storage_class: bool,
    pub include_elb_type: bool,
    pub include_nat_family: bool,
}

impl ServicePricingQuerySpec {
    pub fn for_service(service_code: &str) -> Option<Self> {
        let code_trimmed = service_code.trim();
        ALL_SPECS
            .iter()
            .find(|spec| spec.service_code.eq_ignore_ascii_case(code_trimmed))
            .copied()
    }

    pub fn build_filters(self, request: &PriceQuoteRequest) -> Vec<Value> {
        let mut filters = vec![term_match("regionCode", request.region.trim())];

        if let Some(pf) = self.product_family {
            filters.push(term_match("productFamily", pf));
        }
        if self.include_linux_shared {
            filters.push(term_match("operatingSystem", "Linux"));
            filters.push(term_match("tenancy", "Shared"));
            filters.push(term_match("preInstalledSw", "NA"));
            filters.push(term_match("capacitystatus", "Used"));
        }
        if self.include_rds_deployment {
            let deploy = if request.multi_az.unwrap_or(false) {
                "Multi-AZ"
            } else {
                "Single-AZ"
            };
            filters.push(term_match("deploymentOption", deploy));
        }
        if self.include_rds_engine {
            let engine = request
                .database_engine
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("PostgreSQL");
            filters.push(term_match("databaseEngine", engine));
        }
        if self.include_s3_storage_class {
            filters.push(term_match("storageClass", "General Purpose"));
        }
        if self.include_elb_type {
            let usage = request
                .usage_hint
                .as_deref()
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let family = if usage.contains("nlb") {
                "Network Load Balancer"
            } else {
                "Application Load Balancer"
            };
            filters.push(term_match("productFamily", family));
        }
        if self.include_nat_family {
            filters.push(term_match("productFamily", "NAT Gateway"));
        }
        if let Some(hint) = request
            .instance_type_hint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let field = if self.service_code == "AWSLambda" {
                "group"
            } else {
                "instanceType"
            };
            filters.push(term_match(field, hint));
        }
        filters
    }
}

fn term_match(field: &str, value: &str) -> Value {
    json!({
        "Type": "TERM_MATCH",
        "Field": field,
        "Value": value
    })
}

/// OCP declarative registry of canonical AWS Price List API service query specs (`Wave P2`).
pub const ALL_SPECS: &[ServicePricingQuerySpec] = &[
    ServicePricingQuerySpec {
        service_code: "AmazonEC2",
        product_family: Some("Compute Instance"),
        include_linux_shared: true,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonRDS",
        product_family: Some("Database Instance"),
        include_linux_shared: false,
        include_rds_deployment: true,
        include_rds_engine: true,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonElastiCache",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonS3",
        product_family: Some("Storage"),
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: true,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AWSLambda",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonDynamoDB",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonVPC",
        product_family: Some("NAT Gateway"),
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: true,
    },
    ServicePricingQuerySpec {
        service_code: "AWSELB",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: true,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonEKS",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonECS",
        product_family: Some("Compute"),
        include_linux_shared: true,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonCloudFront",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonApiGateway",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonBedrock",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
    ServicePricingQuerySpec {
        service_code: "AmazonCloudWatch",
        product_family: None,
        include_linux_shared: false,
        include_rds_deployment: false,
        include_rds_engine: false,
        include_s3_storage_class: false,
        include_elb_type: false,
        include_nat_family: false,
    },
];

/// Builds an AWS Price List `GetProducts` JSON request payload (with optional pagination token).
pub fn build_get_products_payload_with_token(
    request: &PriceQuoteRequest,
    next_token: Option<&str>,
) -> String {
    let filters = match ServicePricingQuerySpec::for_service(&request.service_code) {
        Some(spec) => spec.build_filters(request),
        None => {
            let mut fallback = vec![term_match("regionCode", request.region.trim())];
            if let Some(hint) = request
                .instance_type_hint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                fallback.push(term_match("instanceType", hint));
            }
            fallback
        }
    };
    let mut payload = json!({
        "ServiceCode": request.service_code,
        "FormatVersion": "aws_v1",
        "MaxResults": MAX_GET_PRODUCTS_RESULTS,
        "Filters": filters
    });
    if let Some(tok) = next_token.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("NextToken".to_string(), Value::String(tok.to_string()));
        }
    }
    payload.to_string()
}

/// Builds an AWS Price List `GetProducts` JSON request payload (first page).
pub fn build_get_products_payload(request: &PriceQuoteRequest) -> String {
    build_get_products_payload_with_token(request, None)
}
