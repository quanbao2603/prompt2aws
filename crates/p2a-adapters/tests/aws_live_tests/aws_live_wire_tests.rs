//! Offline loopback HTTP wire tests for `AwsLiveDiscoveryAdapter`, `AwsLiveLogsAdapter`,
//! and `AwsOnlinePricingAdapter` (`B4-2` Real AWS Wire Protocols — zero real AWS credentials required).

#![cfg(feature = "aws-live")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use p2a_adapters::cloud::aws_live::{aws_percent_encode, classify_aws_http_status};
use p2a_adapters::{
    AwsCredentials, AwsLiveConfig, AwsLiveDiscoveryAdapter, AwsLiveLogsAdapter,
    AwsOnlinePricingAdapter,
};
use p2a_application::{compare_pricing_reports, estimate_architecture_cost_offline};
use p2a_ports::{
    CloudDiscoveryPort, CloudLogsPort, CloudPricingPort, DiscoveryRequest, LogQueryRequest,
    NeverCancelled, PortErrorCategory, PriceQuoteRequest, SecretString,
};
use p2a_schema::parse_yaml;
use p2a_security::OutboundNetPolicy;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn test_creds() -> AwsCredentials {
    AwsCredentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
        secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        session_token: None,
    }
}

async fn read_http_request(sock: &mut TcpStream) -> (String, String, String, String) {
    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0u8; 4096];
    let header_end;
    loop {
        let n = sock.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            header_end = raw.len();
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }
    let header_str = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let content_len = header_str
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while raw.len() < header_end + content_len {
        let n = sock.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let first = header_str.lines().next().unwrap_or_default().to_string();
    let method = first.split_whitespace().next().unwrap_or("GET").to_string();
    let target = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let body = String::from_utf8_lossy(&raw[header_end..raw.len().min(header_end + content_len)])
        .to_string();
    (method, target, header_str, body)
}

fn header_value(headers: &str, name: &str) -> String {
    headers
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.trim().to_string())
        })
        .unwrap_or_default()
}

async fn write_http_response(sock: &mut TcpStream, status: &str, ctype: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(resp.as_bytes()).await;
}

async fn spawn_mock_aws_wire_server() -> (String, u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let s3_attempts = Arc::new(AtomicUsize::new(0));
    let s3_attempts_clone = Arc::clone(&s3_attempts);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let s3_counter = Arc::clone(&s3_attempts_clone);
            tokio::spawn(async move {
                let (method, target, headers, req_body) = read_http_request(&mut sock).await;
                let amz_target = header_value(&headers, "X-Amz-Target");
                let content_type = header_value(&headers, "Content-Type");

                let (status, ctype, body) = if target.starts_with("/aws/ec2") {
                    assert_eq!(method, "GET");
                    assert!(target.contains("Version=2016-11-15"));
                    if target.contains("Action=DescribeVpcs") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeVpcsResponse><vpcSet><item><vpcId>vpc-111</vpcId><tagSet><item><key>Name</key><value>Prod VPC</value></item></tagSet></item></vpcSet></DescribeVpcsResponse>".to_string(),
                        )
                    } else if target.contains("Action=DescribeRouteTables") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeRouteTablesResponse><routeTableSet><item><routeSet><item><destinationCidrBlock>0.0.0.0/0</destinationCidrBlock><gatewayId>igw-999</gatewayId></item></routeSet><associationSet><item><subnetId>subnet-pub</subnetId></item></associationSet></item></routeTableSet></DescribeRouteTablesResponse>".to_string(),
                        )
                    } else if target.contains("Action=DescribeSubnets") {
                        if target.contains("NextToken=page%2B2%2Fa%3Db%26raw&Version=2016-11-15") {
                            (
                                "200 OK",
                                "text/xml",
                                "<DescribeSubnetsResponse><subnetSet><item><subnetId>subnet-priv</subnetId><vpcId>vpc-111</vpcId><mapPublicIpOnLaunch>false</mapPublicIpOnLaunch><tagSet><item><key>Name</key><value>Private Subnet A</value></item></tagSet></item></subnetSet></DescribeSubnetsResponse>".to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                "text/xml",
                                "<DescribeSubnetsResponse><subnetSet><item><subnetId>subnet-pub</subnetId><vpcId>vpc-111</vpcId><mapPublicIpOnLaunch>false</mapPublicIpOnLaunch><tagSet><item><key>Name</key><value>Public Subnet A</value></item></tagSet></item></subnetSet><nextToken>page+2/a=b&amp;raw</nextToken></DescribeSubnetsResponse>".to_string(),
                            )
                        }
                    } else if target.contains("Action=DescribeInstances") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeInstancesResponse><reservationSet><item><instancesSet><item><instanceId>i-app01</instanceId><vpcId>vpc-111</vpcId><subnetId>subnet-priv</subnetId><tagSet><item><key>Name</key><value>App EC2</value></item></tagSet></item></instancesSet></item></reservationSet></DescribeInstancesResponse>".to_string(),
                        )
                    } else {
                        ("200 OK", "text/xml", "<DescribeEmptyResponse/>".to_string())
                    }
                } else if target.starts_with("/aws/elasticloadbalancing") {
                    assert!(target.contains("Version=2015-12-01"));
                    if target.contains("Action=DescribeLoadBalancers") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeLoadBalancersResponse><DescribeLoadBalancersResult><LoadBalancers><member><LoadBalancerArn>arn:aws:elasticloadbalancing:us-east-1:123:loadbalancer/app/web/1</LoadBalancerArn><LoadBalancerName>web-alb</LoadBalancerName><VpcId>vpc-111</VpcId><AvailabilityZones><member><SubnetId>subnet-pub</SubnetId></member></AvailabilityZones></member></LoadBalancers></DescribeLoadBalancersResult></DescribeLoadBalancersResponse>".to_string(),
                        )
                    } else if target.contains("Action=DescribeTargetGroups") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeTargetGroupsResponse><DescribeTargetGroupsResult><TargetGroups><member><TargetGroupArn>arn:aws:elasticloadbalancing:us-east-1:123:targetgroup/web-tg/1</TargetGroupArn><LoadBalancerArns><member>arn:aws:elasticloadbalancing:us-east-1:123:loadbalancer/app/web/1</member></LoadBalancerArns></member></TargetGroups></DescribeTargetGroupsResult></DescribeTargetGroupsResponse>".to_string(),
                        )
                    } else if target.contains("Action=DescribeTargetHealth") {
                        assert!(target.contains("TargetGroupArn=arn%3Aaws%3Aelasticloadbalancing"));
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeTargetHealthResponse><DescribeTargetHealthResult><TargetHealthDescriptions><member><Target><Id>i-app01</Id><Port>80</Port></Target></member></TargetHealthDescriptions></DescribeTargetHealthResult></DescribeTargetHealthResponse>".to_string(),
                        )
                    } else {
                        ("400 Bad Request", "text/xml", "<Error/>".to_string())
                    }
                } else if target.starts_with("/aws/rds") {
                    assert!(target.contains("Version=2014-10-31"));
                    if target.contains("Action=DescribeDBClusters") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeDBClustersResponse><DescribeDBClustersResult><DBClusters><DBCluster><DBClusterIdentifier>aurora-cluster</DBClusterIdentifier><DBClusterArn>arn:aws:rds:us-east-1:123:cluster:aurora-cluster</DBClusterArn><Engine>aurora-postgresql</Engine><StorageEncrypted>true</StorageEncrypted></DBCluster><DBCluster><DBClusterIdentifier>graph-cluster</DBClusterIdentifier><DBClusterArn>arn:aws:rds:us-east-1:123:cluster:graph-cluster</DBClusterArn><Engine>neptune</Engine><StorageEncrypted>true</StorageEncrypted></DBCluster></DBClusters></DescribeDBClustersResult></DescribeDBClustersResponse>".to_string(),
                        )
                    } else {
                        assert!(target.contains("Action=DescribeDBInstances"));
                        (
                            "403 Forbidden",
                            "text/xml",
                            "<ErrorResponse><Error><Code>AccessDenied</Code><Message>AccessDenied</Message></Error></ErrorResponse>".to_string(),
                        )
                    }
                } else if target.starts_with("/aws/s3/") {
                    assert_eq!(method, "GET");
                    let attempt = s3_counter.fetch_add(1, Ordering::SeqCst);
                    if attempt == 0 {
                        (
                            "429 Too Many Requests",
                            "text/xml",
                            "<Error><Code>ThrottlingException</Code></Error>".to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            "application/xml",
                            "<ListAllMyBucketsResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Buckets><Bucket><Name>prod-data-bucket</Name></Bucket></Buckets></ListAllMyBucketsResult>".to_string(),
                        )
                    }
                } else if target.starts_with("/aws/cloudfront/2020-05-31/distribution") {
                    let auth = header_value(&headers, "Authorization");
                    assert!(auth.contains("/us-east-1/cloudfront/aws4_request"));
                    if target.contains("Marker=cf-page-2") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DistributionList><Marker>cf-page-2</Marker><IsTruncated>false</IsTruncated><Items><DistributionSummary><Id>E456DEF</Id><DomainName>d456.cloudfront.net</DomainName></DistributionSummary></Items></DistributionList>".to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            "text/xml",
                            "<DistributionList><Marker/><NextMarker>cf-page-2</NextMarker><IsTruncated>true</IsTruncated><Items><DistributionSummary><Id>E123ABC</Id><DomainName>d123.cloudfront.net</DomainName></DistributionSummary></Items></DistributionList>".to_string(),
                        )
                    }
                } else if target.starts_with("/aws/lambda/2015-03-31/functions") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "Functions": [{ "FunctionName": "order-worker", "FunctionArn": "arn:aws:lambda:us-east-1:123:function:order-worker" }] }).to_string(),
                    )
                } else if target.starts_with("/aws/lambda/2015-03-31/event-source-mappings") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "EventSourceMappings": [{ "EventSourceArn": "https://sqs.us-east-1.amazonaws.com/123/orders", "FunctionArn": "arn:aws:lambda:us-east-1:123:function:order-worker" }] }).to_string(),
                    )
                } else if target.starts_with("/aws/apigateway/v2/apis") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "items": [{ "apiId": "api-gw-1", "name": "public-http-api" }] })
                            .to_string(),
                    )
                } else if target.starts_with("/aws/appsync/v1/apis") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "graphqlApis": [{ "apiId": "appsync-1", "name": "orders-graphql", "arn": "arn:aws:appsync:us-east-1:123:apis/appsync-1" }] }).to_string(),
                    )
                } else if target.starts_with("/aws/ecs") {
                    assert_eq!(method, "POST");
                    assert_eq!(content_type, "application/x-amz-json-1.1");
                    if amz_target == "AmazonEC2ContainerServiceV20141113.ListClusters" {
                        (
                            "200 OK",
                            "application/x-amz-json-1.1",
                            json!({ "clusterArns": ["arn:aws:ecs:us-east-1:123:cluster/prod"] })
                                .to_string(),
                        )
                    } else if amz_target == "AmazonEC2ContainerServiceV20141113.DescribeServices" {
                        assert!(req_body.contains("cluster/prod"));
                        (
                            "200 OK",
                            "application/x-amz-json-1.1",
                            json!({
                                "services": [
                                    { "serviceArn": "arn:aws:ecs:us-east-1:123:service/prod/api-svc", "serviceName": "api-svc", "launchType": "EC2" },
                                    { "serviceArn": "arn:aws:ecs:us-east-1:123:service/prod/fargate-worker", "serviceName": "fargate-worker", "launchType": "FARGATE" }
                                ]
                            })
                            .to_string(),
                        )
                    } else {
                        assert_eq!(
                            amz_target,
                            "AmazonEC2ContainerServiceV20141113.ListServices"
                        );
                        assert!(req_body.contains("cluster/prod"));
                        (
                            "200 OK",
                            "application/x-amz-json-1.1",
                            json!({
                                "serviceArns": [
                                    "arn:aws:ecs:us-east-1:123:service/prod/api-svc",
                                    "arn:aws:ecs:us-east-1:123:service/prod/fargate-worker"
                                ]
                            })
                            .to_string(),
                        )
                    }
                } else if target.starts_with("/aws/dynamodb") {
                    assert_eq!(method, "POST");
                    assert_eq!(amz_target, "DynamoDB_20120810.ListTables");
                    assert_eq!(content_type, "application/x-amz-json-1.0");
                    (
                        "200 OK",
                        "application/x-amz-json-1.0",
                        json!({ "TableNames": ["orders-table"] }).to_string(),
                    )
                } else if target.starts_with("/aws/cognito") {
                    assert_eq!(method, "POST");
                    assert_eq!(
                        amz_target,
                        "AWSCognitoIdentityProviderService.ListUserPools"
                    );
                    assert_eq!(content_type, "application/x-amz-json-1.1");
                    assert!(req_body.contains("\"MaxResults\":60"));
                    (
                        "200 OK",
                        "application/x-amz-json-1.1",
                        json!({ "UserPools": [{ "Id": "us-east-1_pool99", "Name": "customers-pool" }] }).to_string(),
                    )
                } else if target.starts_with("/aws/eventbridge") {
                    assert_eq!(method, "POST");
                    assert_eq!(amz_target, "AWSEvents.ListEventBuses");
                    assert_eq!(content_type, "application/x-amz-json-1.1");
                    (
                        "200 OK",
                        "application/x-amz-json-1.1",
                        json!({ "EventBuses": [{ "Name": "orders-bus", "Arn": "arn:aws:events:us-east-1:123:event-bus/orders-bus" }] }).to_string(),
                    )
                } else if target.starts_with("/aws/stepfunctions") {
                    assert_eq!(method, "POST");
                    assert_eq!(amz_target, "AWSStepFunctions.ListStateMachines");
                    assert_eq!(content_type, "application/x-amz-json-1.0");
                    (
                        "200 OK",
                        "application/x-amz-json-1.0",
                        json!({ "stateMachines": [{ "stateMachineArn": "arn:aws:states:us-east-1:123:stateMachine:checkout", "name": "checkout-sm" }] }).to_string(),
                    )
                } else if target.starts_with("/aws/sqs") {
                    assert!(
                        target.contains("Action=ListQueues")
                            && target.contains("Version=2012-11-05")
                    );
                    (
                        "200 OK",
                        "text/xml",
                        "<ListQueuesResponse><ListQueuesResult><QueueUrl>https://sqs.us-east-1.amazonaws.com/123/orders</QueueUrl></ListQueuesResult></ListQueuesResponse>".to_string(),
                    )
                } else if target.starts_with("/aws/sns") {
                    assert!(
                        target.contains("Action=ListTopics")
                            && target.contains("Version=2010-03-31")
                    );
                    (
                        "200 OK",
                        "text/xml",
                        "<ListTopicsResponse><ListTopicsResult><Topics><member><TopicArn>arn:aws:sns:us-east-1:123:alerts</TopicArn></member></Topics></ListTopicsResult></ListTopicsResponse>".to_string(),
                    )
                } else if target.starts_with("/aws/logs") {
                    (
                        "200 OK",
                        "application/json",
                        json!({
                            "events": [{
                                "timestamp": 1700000001000u64,
                                "logStreamName": "app/1",
                                "message": "Request ok with leaked key AKIAIOSFODNN7EXAMPLE and Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abc1234567890"
                            }]
                        }).to_string(),
                    )
                } else if target.starts_with("/aws/pricing") {
                    (
                        "200 OK",
                        "application/json",
                        json!({
                            "EffectiveDate": "2026-12-03",
                            "PriceList": [{
                                "product": {
                                    "attributes": {
                                        "operatingSystem": "Linux",
                                        "tenancy": "Shared",
                                        "preInstalledSw": "NA",
                                        "capacitystatus": "Used"
                                    }
                                },
                                "terms": {
                                    "OnDemand": {
                                        "OFFER": {
                                            "priceDimensions": {
                                                "DIM": {
                                                    "unit": "Hrs",
                                                    "pricePerUnit": { "USD": "0.05" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }]
                        })
                        .to_string(),
                    )
                } else {
                    (
                        "404 Not Found",
                        "text/plain",
                        format!("Unhandled: {target}"),
                    )
                };

                write_http_response(&mut sock, status, ctype, &body).await;
            });
        }
    });

    (format!("http://{addr}"), addr.port(), s3_attempts)
}

#[tokio::test]
async fn aws_live_wire_pagination_subnet_classification_edges_partial_failures_retry_logs_and_pricing(
) {
    let (base_url, port, s3_attempts) = spawn_mock_aws_wire_server().await;
    let cfg = AwsLiveConfig::new("us-east-1", Some("sandbox-ro".to_string()))
        .with_endpoint_override(&base_url)
        .with_net_policy(OutboundNetPolicy::for_loopback_test(port))
        .with_test_credentials(test_creds());

    let discovery = AwsLiveDiscoveryAdapter::new(cfg.clone());
    let graph = discovery
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());

    let pub_sub = graph
        .resources
        .iter()
        .find(|r| r.resource_id == "subnet-pub")
        .unwrap_or_else(|| unreachable!());
    let priv_sub = graph
        .resources
        .iter()
        .find(|r| r.resource_id == "subnet-priv")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(pub_sub.is_public_subnet, Some(true));
    assert_eq!(priv_sub.is_public_subnet, Some(false));

    assert!(graph
        .relations
        .iter()
        .any(|e| e.from_resource_id.contains("web/1") && e.to_resource_id == "i-app01"));
    assert!(graph.relations.iter().any(
        |e| e.from_resource_id.contains("orders") && e.to_resource_id.contains("order-worker")
    ));

    assert!(graph
        .partial_failures
        .iter()
        .any(|msg| msg.contains("AccessDenied") && msg.contains("rds")));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "s3:prod-data-bucket"));
    assert!(s3_attempts.load(Ordering::SeqCst) >= 2);

    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "ecs" && r.name == "api-svc"));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "fargate"
            && r.name == "fargate-worker"
            && r.cloud_resource_kind()
                == Some(p2a_ports::CloudResourceKind::new("fargate", "service"))
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "aurora"
            && r.name == "aurora-cluster"
            && r.cloud_resource_kind()
                == Some(p2a_ports::CloudResourceKind::new("aurora", "cluster"))
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "neptune"
            && r.name == "graph-cluster"
            && r.cloud_resource_kind()
                == Some(p2a_ports::CloudResourceKind::new("neptune", "cluster"))
    }));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "sns" && r.name == "alerts"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "sqs" && r.name == "orders"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "dynamodb" && r.name == "orders-table"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "cloudfront" && r.resource_id == "cf:E123ABC"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "cloudfront" && r.resource_id == "cf:E456DEF"));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "apigateway"
            && r.resource_id == "apigw:api-gw-1"
            && r.catalog_entry_id.is_none()
            && r.cloud_resource_kind() == Some(p2a_ports::CloudResourceKind::new("apigw", "api"))
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "cognito"
            && r.resource_id == "cognito:us-east-1_pool99"
            && r.catalog_entry_id.is_none()
            && r.cloud_resource_kind()
                == Some(p2a_ports::CloudResourceKind::new("cognito", "user_pool"))
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "eventbridge"
            && r.name == "orders-bus"
            && r.catalog_entry_id.is_none()
            && r.cloud_resource_kind()
                == Some(p2a_ports::CloudResourceKind::new("eventbridge", "bus"))
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "stepfunctions"
            && r.name == "checkout-sm"
            && r.catalog_entry_id.is_none()
            && r.cloud_resource_kind()
                == Some(p2a_ports::CloudResourceKind::new("sfn", "state_machine"))
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "appsync"
            && r.name == "orders-graphql"
            && r.catalog_entry_id.is_none()
            && r.cloud_resource_kind()
                == Some(p2a_ports::CloudResourceKind::new("appsync", "graphql_api"))
    }));

    let caps = p2a_adapters::aws_live_capabilities();
    for svc_key in [
        "apigateway",
        "cognito",
        "eventbridge",
        "stepfunctions",
        "appsync",
    ] {
        assert!(caps.get(svc_key).is_some_and(|c| c.can_discover));
    }
    let catalog = p2a_catalog::CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let app_svc = p2a_application::CloudDiscoveryService::new(&catalog);
    let ext_preview = app_svc
        .discover_preview(
            &discovery,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec![
                    "apigateway".to_string(),
                    "cognito".to_string(),
                    "eventbridge".to_string(),
                    "stepfunctions".to_string(),
                    "appsync".to_string(),
                ],
                ..Default::default()
            },
            None,
            "aws_ext_doc",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(ext_preview.unknown_resource_ids.is_empty());
    let mapped_entries: std::collections::BTreeSet<&str> = ext_preview.proposed_document.pages[0]
        .topology
        .nodes
        .iter()
        .filter_map(|n| n.catalog_ref.as_ref().map(|c| c.entry_id.as_str()))
        .collect();
    for expected in [
        "service:networking-content-delivery:amazon-api-gateway",
        "service:security-identity:amazon-cognito",
        "service:application-integration:amazon-eventbridge",
        "service:application-integration:aws-step-functions",
        "service:application-integration:aws-appsync",
    ] {
        assert!(
            mapped_entries.contains(expected),
            "missing mapped catalog entry '{expected}' in {mapped_entries:?}"
        );
    }
    assert_eq!(
        ext_preview.proposed_document.pages[0].topology.nodes.len(),
        5
    );

    let truncated = discovery
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                max_resources: 2,
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(truncated.truncated_at_limit);
    assert_eq!(truncated.resources.len(), 2);

    let logs = AwsLiveLogsAdapter::new(cfg.clone());
    let log_res = logs
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/ecs/prod".to_string(),
                filter_pattern: None,
                max_events: 50,
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(log_res.events.len(), 1);
    assert!(log_res.redactions_applied >= 2);
    assert!(!log_res.events[0].message.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!log_res.events[0].message.contains("eyJhbGci"));

    let pricing = AwsOnlinePricingAdapter::new(cfg);
    let quote = pricing
        .quote_service(
            PriceQuoteRequest {
                region: "us-east-1".to_string(),
                service_code: "AmazonEC2".to_string(),
                instance_type_hint: Some("t3.medium".to_string()),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!())
        .unwrap_or_else(|| unreachable!());
    assert!((quote.monthly_usd_est - 36.5).abs() < 0.01);

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let offline = estimate_architecture_cost_offline(&doc, Some("us-east-1"))
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut online_sim = offline.clone();
    online_sim.price_source = quote.source;
    online_sim.total_monthly_usd_est += quote.monthly_usd_est;
    let delta = compare_pricing_reports(&offline, &online_sim);
    assert!((delta.delta_monthly_usd_est - 36.5).abs() < 0.01);
}

#[tokio::test]
async fn aws_live_zero_resource_short_circuits_rds_subnet_group_sqs_sns_json_and_elb_access_denied()
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let ecs_list_services_calls = Arc::new(AtomicUsize::new(0));
    let elb_tg_calls = Arc::new(AtomicUsize::new(0));
    let ecs_calls_c = Arc::clone(&ecs_list_services_calls);
    let elb_calls_c = Arc::clone(&elb_tg_calls);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let ecs_c = Arc::clone(&ecs_calls_c);
            let elb_c = Arc::clone(&elb_calls_c);
            tokio::spawn(async move {
                let (_, target, headers, _) = read_http_request(&mut sock).await;
                let amz_target = header_value(&headers, "X-Amz-Target");
                let (status, ctype, body) = if target.starts_with("/aws/ecs") {
                    if amz_target == "AmazonEC2ContainerServiceV20141113.ListServices" {
                        ecs_c.fetch_add(1, Ordering::SeqCst);
                    }
                    (
                        "200 OK",
                        "application/json",
                        json!({ "clusterArns": [] }).to_string(),
                    )
                } else if target.starts_with("/aws/elasticloadbalancing") {
                    if target.contains("Action=DescribeTargetGroups") {
                        elb_c.fetch_add(1, Ordering::SeqCst);
                    }
                    (
                        "200 OK",
                        "text/xml",
                        "<DescribeLoadBalancersResponse><DescribeLoadBalancersResult><LoadBalancers/></DescribeLoadBalancersResult></DescribeLoadBalancersResponse>".to_string(),
                    )
                } else if target.starts_with("/aws/s3/") {
                    (
                        "200 OK",
                        "text/xml",
                        "<ListAllMyBucketsResult><Buckets/></ListAllMyBucketsResult>".to_string(),
                    )
                } else if target.starts_with("/aws/rds") {
                    (
                        "200 OK",
                        "text/xml",
                        "<DescribeDBInstancesResponse><DescribeDBInstancesResult><DBInstances><DBInstance><DBInstanceIdentifier>prod-pg</DBInstanceIdentifier><DBInstanceArn>arn:aws:rds:eu-west-1:123:db:prod-pg</DBInstanceArn><DBSubnetGroup><VpcId>vpc-rds</VpcId><Subnets><Subnet><SubnetIdentifier>subnet-db-1</SubnetIdentifier></Subnet></Subnets></DBSubnetGroup></DBInstance></DBInstances></DescribeDBInstancesResult></DescribeDBInstancesResponse>".to_string(),
                    )
                } else if target.starts_with("/aws/sqs") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "ListQueuesResponse": { "ListQueuesResult": { "queueUrls": null } } }).to_string(),
                    )
                } else if target.starts_with("/aws/sns") {
                    if target.contains("NextToken=sns-2") {
                        (
                            "200 OK",
                            "application/json",
                            json!({ "ListTopicsResponse": { "ListTopicsResult": { "topics": [{ "topicArn": "arn:aws:sns:eu-west-1:123:topic-2" }] } } }).to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            "application/json",
                            json!({ "ListTopicsResponse": { "ListTopicsResult": { "topics": [{ "topicArn": "arn:aws:sns:eu-west-1:123:topic-1" }], "nextToken": "sns-2" } } }).to_string(),
                        )
                    }
                } else if target.starts_with("/aws/cloudfront/2020-05-31/distribution") {
                    let auth = header_value(&headers, "Authorization");
                    assert!(auth.contains("/us-east-1/cloudfront/aws4_request"));
                    (
                        "200 OK",
                        "text/xml",
                        "<DistributionList><Marker>stale</Marker><IsTruncated>false</IsTruncated><Items><DistributionSummary><Id>E999</Id><DomainName>d999.cloudfront.net</DomainName></DistributionSummary></Items></DistributionList>".to_string(),
                    )
                } else {
                    ("200 OK", "application/json", "{}".to_string())
                };
                write_http_response(&mut sock, status, ctype, &body).await;
            });
        }
    });

    let cfg = AwsLiveConfig::new("eu-west-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_test_credentials(test_creds());
    let graph = AwsLiveDiscoveryAdapter::new(cfg)
        .discover(
            DiscoveryRequest {
                region: "eu-west-1".to_string(),
                requested_services: vec![
                    "ecs".to_string(),
                    "elasticloadbalancing".to_string(),
                    "s3".to_string(),
                    "rds".to_string(),
                    "sqs".to_string(),
                    "sns".to_string(),
                    "cloudfront".to_string(),
                ],
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert!(graph.partial_failures.is_empty());
    assert_eq!(ecs_list_services_calls.load(Ordering::SeqCst), 0);
    assert_eq!(elb_tg_calls.load(Ordering::SeqCst), 0);

    let rds = graph
        .resources
        .iter()
        .find(|r| r.resource_id == "prod-pg")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rds.vpc_id.as_deref(), Some("vpc-rds"));
    assert_eq!(rds.subnet_id.as_deref(), Some("subnet-db-1"));

    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "arn:aws:sns:eu-west-1:123:topic-1"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "arn:aws:sns:eu-west-1:123:topic-2"));
    assert!(graph.resources.iter().any(|r| r.resource_id == "cf:E999"));

    // Separate test: ELB DescribeTargetGroups AccessDenied isolated into partial_failures when >0 LBs
    let elb_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let elb_addr = elb_listener
        .local_addr()
        .ok()
        .unwrap_or_else(|| unreachable!());
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = elb_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (_, target, _, _) = read_http_request(&mut sock).await;
                if target.contains("Action=DescribeLoadBalancers") {
                    write_http_response(
                        &mut sock,
                        "200 OK",
                        "text/xml",
                        "<DescribeLoadBalancersResponse><DescribeLoadBalancersResult><LoadBalancers><member><LoadBalancerArn>arn:aws:elasticloadbalancing:us-east-1:123:loadbalancer/app/web/1</LoadBalancerArn><LoadBalancerName>web</LoadBalancerName></member></LoadBalancers></DescribeLoadBalancersResult></DescribeLoadBalancersResponse>",
                    )
                    .await;
                } else {
                    write_http_response(
                        &mut sock,
                        "403 Forbidden",
                        "text/xml",
                        "<ErrorResponse><Error><Code>AccessDenied</Code></Error></ErrorResponse>",
                    )
                    .await;
                }
            });
        }
    });
    let elb_cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{elb_addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(elb_addr.port()))
        .with_test_credentials(test_creds());
    let elb_graph = AwsLiveDiscoveryAdapter::new(elb_cfg)
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec!["elasticloadbalancing".to_string()],
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(elb_graph.resources.len(), 1);
    assert!(elb_graph
        .partial_failures
        .iter()
        .any(|m| m.contains("AccessDenied") && m.contains("DescribeTargetGroups")));
}

#[tokio::test]
async fn aws_live_blocks_ssrf_redirects_and_rediscovery_preserves_user_pins() {
    for hostile in [
        "http://169.254.169.254/latest/meta-data/",
        "https://169.254.169.254/",
        "http://10.0.0.5:4566",
        "http://127.0.0.1:47831",
        "http://127.0.0.1.evil.com:4566",
        "http://user:pass@127.0.0.1:4566",
    ] {
        let cfg = AwsLiveConfig::new("us-east-1", None)
            .with_endpoint_override(hostile)
            .with_test_credentials(test_creds());
        assert!(
            cfg.validate_endpoint_override().is_err(),
            "SSRF endpoint '{hostile}' must be rejected"
        );
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let resp = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    let redir_cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_test_credentials(test_creds());
    let redir_graph = AwsLiveDiscoveryAdapter::new(redir_cfg)
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(redir_graph.resources.is_empty());

    let (base_url, port, _) = spawn_mock_aws_wire_server().await;
    let cfg = AwsLiveConfig::new("us-east-1", Some("sandbox-ro".to_string()))
        .with_endpoint_override(&base_url)
        .with_net_policy(OutboundNetPolicy::for_loopback_test(port))
        .with_test_credentials(test_creds());
    let discovery = AwsLiveDiscoveryAdapter::new(cfg);
    let catalog = p2a_catalog::CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let svc = p2a_application::CloudDiscoveryService::new(&catalog);

    let first = svc
        .discover_preview(
            &discovery,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            None,
            "cli-user",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut existing = first.proposed_document;
    let pinned_node_id = existing.pages[0].topology.nodes[0].id.clone();
    existing.pages[0].layout_overrides.nodes.insert(
        pinned_node_id.clone(),
        p2a_schema::layout::NodeLayoutOverride {
            x: Some(512.0),
            y: Some(256.0),
            pinned: true,
            ..Default::default()
        },
    );

    let second = svc
        .discover_preview(
            &discovery,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            Some(&existing),
            "cli-user",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let preserved = second.proposed_document.pages[0]
        .layout_overrides
        .nodes
        .get(&pinned_node_id)
        .unwrap_or_else(|| unreachable!());
    assert!(preserved.pinned);
    assert_eq!(preserved.x, Some(512.0));
    assert_eq!(preserved.y, Some(256.0));
}

#[tokio::test]
async fn aws_live_enforces_streaming_byte_caps_url_encoding_and_http_error_classification() {
    assert_eq!(
        aws_percent_encode("tok+1/2=3&Action=Evil~._-"),
        "tok%2B1%2F2%3D3%26Action%3DEvil~._-"
    );

    let e403 = classify_aws_http_status("logs", "FilterLogEvents", 403, b"AKIAIOSFODNN7EXAMPLE");
    assert_eq!(e403.category, PortErrorCategory::Auth);
    assert!(!e403.is_retryable());
    assert!(!e403.message.contains("AKIAIOSFODNN7EXAMPLE"));

    let e429 = classify_aws_http_status("pricing", "GetProducts", 429, b"slow down");
    assert_eq!(e429.category, PortErrorCategory::RateLimited);
    assert!(e429.is_retryable());

    let e503 = classify_aws_http_status("logs", "FilterLogEvents", 503, b"unavailable");
    assert_eq!(e503.category, PortErrorCategory::Network);
    assert!(e503.is_retryable());

    let e400 = classify_aws_http_status("pricing", "GetProducts", 400, b"bad filter");
    assert_eq!(e400.category, PortErrorCategory::InvalidResponse);
    assert!(!e400.is_retryable());

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let huge = format!(
                    "<DescribeVpcsResponse><payload>{}</payload></DescribeVpcsResponse>",
                    "x".repeat(4096)
                );
                write_http_response(&mut sock, "200 OK", "text/xml", &huge).await;
            });
        }
    });

    let capped_cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_max_body_bytes(256)
        .with_test_credentials(test_creds());

    let disc_err = AwsLiveDiscoveryAdapter::new(capped_cfg.clone())
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec!["ec2".to_string()],
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(disc_err.category, PortErrorCategory::SizeLimit);

    let logs_err = AwsLiveLogsAdapter::new(capped_cfg.clone())
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/test".to_string(),
                filter_pattern: None,
                max_events: 10,
            },
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(logs_err.category, PortErrorCategory::SizeLimit);

    let price_err = AwsOnlinePricingAdapter::new(capped_cfg)
        .quote_service(
            PriceQuoteRequest {
                region: "us-east-1".to_string(),
                service_code: "AmazonEC2".to_string(),
                instance_type_hint: None,
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(price_err.category, PortErrorCategory::SizeLimit);
}

#[tokio::test]
async fn aws_live_session_token_signs_all_four_wire_protocols_retries_429_and_redacts_secrets() {
    const SESSION_TOK: &str = "FwoGZXIvYXdzEBYaDExampleSessionToken999";
    const TEMP_AK: &str = "ASIAIOSFODNN7EXAMPLE";

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());

    let observed = Arc::new(tokio::sync::Mutex::new(Vec::<(String, bool, bool)>::new()));
    let observed_srv = Arc::clone(&observed);
    let apigw_attempts = Arc::new(AtomicUsize::new(0));
    let apigw_srv = Arc::clone(&apigw_attempts);
    let logs_attempts = Arc::new(AtomicUsize::new(0));
    let logs_srv = Arc::clone(&logs_attempts);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let obs = Arc::clone(&observed_srv);
            let apigw_c = Arc::clone(&apigw_srv);
            let logs_c = Arc::clone(&logs_srv);
            tokio::spawn(async move {
                let (_method, target, headers, _body) = read_http_request(&mut sock).await;
                let auth = header_value(&headers, "Authorization");
                let sec_tok = header_value(&headers, "x-amz-security-token");
                let signed_ok = auth.starts_with("AWS4-HMAC-SHA256 ")
                    && auth.contains(&format!("Credential={TEMP_AK}/"))
                    && auth.contains(
                        "SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token",
                    );
                let token_ok = sec_tok == SESSION_TOK;
                let proto = if target.starts_with("/aws/ec2") || target.starts_with("/aws/sqs") {
                    "QueryXml"
                } else if target.starts_with("/aws/s3") {
                    "RestXml"
                } else if target.starts_with("/aws/apigateway") || target.starts_with("/aws/lambda")
                {
                    "RestJson"
                } else if target.starts_with("/aws/dynamodb")
                    || target.starts_with("/aws/ecs")
                    || target.starts_with("/aws/logs")
                {
                    "JsonRpc"
                } else {
                    "Other"
                };
                obs.lock()
                    .await
                    .push((proto.to_string(), signed_ok, token_ok));

                let (status, ctype, body) = if target.starts_with("/aws/ec2") {
                    if target.contains("Action=DescribeVpcs") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeVpcsResponse><vpcSet><item><vpcId>vpc-st1</vpcId></item></vpcSet></DescribeVpcsResponse>".to_string(),
                        )
                    } else {
                        ("200 OK", "text/xml", "<DescribeEmptyResponse/>".to_string())
                    }
                } else if target.starts_with("/aws/sqs") {
                    (
                        "200 OK",
                        "text/xml",
                        "<ListQueuesResponse><ListQueuesResult><QueueUrl>https://sqs.us-east-1.amazonaws.com/123/st-q</QueueUrl></ListQueuesResult></ListQueuesResponse>".to_string(),
                    )
                } else if target.starts_with("/aws/s3/") {
                    (
                        "200 OK",
                        "application/xml",
                        "<ListAllMyBucketsResult><Buckets><Bucket><Name>st-bucket</Name></Bucket></Buckets></ListAllMyBucketsResult>".to_string(),
                    )
                } else if target.starts_with("/aws/apigateway/v2/apis") {
                    let n = apigw_c.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        (
                            "429 Too Many Requests",
                            "application/json",
                            json!({ "message": format!("TooManyRequests x-amz-security-token: {SESSION_TOK}") }).to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            "application/json",
                            json!({ "items": [{ "apiId": "st-api", "name": "st-http-api" }] })
                                .to_string(),
                        )
                    }
                } else if target.starts_with("/aws/lambda/2015-03-31/functions") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "Functions": [{ "FunctionName": "st-fn", "FunctionArn": "arn:aws:lambda:us-east-1:123:function:st-fn" }] }).to_string(),
                    )
                } else if target.starts_with("/aws/dynamodb") {
                    (
                        "200 OK",
                        "application/x-amz-json-1.0",
                        json!({ "TableNames": ["st-table"] }).to_string(),
                    )
                } else if target.starts_with("/aws/ecs") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "clusterArns": [] }).to_string(),
                    )
                } else if target.starts_with("/aws/sns") {
                    (
                        "403 Forbidden",
                        "text/xml",
                        format!("<ErrorResponse><Error><Message>Denied {TEMP_AK} AWS_SESSION_TOKEN={SESSION_TOK} raw={SESSION_TOK}</Message></Error></ErrorResponse>"),
                    )
                } else if target.starts_with("/aws/logs") {
                    let n = logs_c.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        (
                            "429 Too Many Requests",
                            "application/json",
                            json!({ "message": format!("Throttled {SESSION_TOK}") }).to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            "application/json",
                            json!({
                                "events": [{
                                    "timestamp": 1700000002000u64,
                                    "logStreamName": "st/1",
                                    "message": format!("Caller {TEMP_AK} AWS_SESSION_TOKEN={SESSION_TOK} x-amz-security-token: {SESSION_TOK}")
                                }]
                            })
                            .to_string(),
                        )
                    }
                } else {
                    ("200 OK", "application/json", "{}".to_string())
                };
                write_http_response(&mut sock, status, ctype, &body).await;
            });
        }
    });

    let creds = AwsCredentials {
        access_key_id: TEMP_AK.to_string(),
        secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        session_token: Some(SecretString::new(SESSION_TOK)),
    };
    let cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_test_credentials(creds);

    let graph = AwsLiveDiscoveryAdapter::new(cfg.clone())
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec![
                    "ec2".to_string(),
                    "sqs".to_string(),
                    "s3".to_string(),
                    "apigateway".to_string(),
                    "lambda".to_string(),
                    "dynamodb".to_string(),
                    "ecs".to_string(),
                    "sns".to_string(),
                ],
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert!(apigw_attempts.load(Ordering::SeqCst) >= 2);
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "apigw:st-api"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "s3:st-bucket"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "ddb:st-table"));
    assert!(!graph.partial_failures.is_empty());
    for pf in &graph.partial_failures {
        assert!(!pf.contains(TEMP_AK));
        assert!(!pf.contains(SESSION_TOK));
    }

    let log_res = AwsLiveLogsAdapter::new(cfg)
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/sandbox/echo".to_string(),
                filter_pattern: None,
                max_events: 10,
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(logs_attempts.load(Ordering::SeqCst) >= 2);
    assert_eq!(log_res.events.len(), 1);
    assert!(!log_res.events[0].message.contains(TEMP_AK));
    assert!(!log_res.events[0].message.contains(SESSION_TOK));
    assert!(log_res.redactions_applied >= 3);

    let obs = observed.lock().await;
    for expected_proto in ["QueryXml", "RestXml", "RestJson", "JsonRpc"] {
        assert!(
            obs.iter().any(|(p, _, _)| p == expected_proto),
            "expected protocol {expected_proto} to be exercised"
        );
    }
    for (proto, signed_ok, token_ok) in obs.iter() {
        assert!(
            *signed_ok && *token_ok,
            "protocol {proto} missing signed x-amz-security-token header"
        );
    }
}

#[tokio::test]
async fn aws_live_empty_ecs_cloudfront_apigw_appsync_and_multi_vs_single_xml_lists() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let ecs_list_services_calls = Arc::new(AtomicUsize::new(0));
    let ecs_describe_services_calls = Arc::new(AtomicUsize::new(0));
    let ecs_list_c = Arc::clone(&ecs_list_services_calls);
    let ecs_desc_c = Arc::clone(&ecs_describe_services_calls);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let list_c = Arc::clone(&ecs_list_c);
            let desc_c = Arc::clone(&ecs_desc_c);
            tokio::spawn(async move {
                let (_, target, headers, _) = read_http_request(&mut sock).await;
                let amz_target = header_value(&headers, "X-Amz-Target");
                let (status, ctype, body) = if target.starts_with("/aws/ecs") {
                    if amz_target == "AmazonEC2ContainerServiceV20141113.ListServices" {
                        list_c.fetch_add(1, Ordering::SeqCst);
                    } else if amz_target == "AmazonEC2ContainerServiceV20141113.DescribeServices" {
                        desc_c.fetch_add(1, Ordering::SeqCst);
                    }
                    (
                        "200 OK",
                        "application/json",
                        json!({ "clusterArns": [] }).to_string(),
                    )
                } else if target.starts_with("/aws/cloudfront/2020-05-31/distribution") {
                    (
                        "200 OK",
                        "text/xml",
                        "<DistributionList><Marker/><MaxItems>100</MaxItems><IsTruncated>false</IsTruncated><Quantity>0</Quantity></DistributionList>".to_string(),
                    )
                } else if target.starts_with("/aws/apigateway/v2/apis") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "items": [] }).to_string(),
                    )
                } else if target.starts_with("/aws/appsync/v1/apis") {
                    (
                        "200 OK",
                        "application/json",
                        json!({ "graphqlApis": [] }).to_string(),
                    )
                } else if target.starts_with("/aws/ec2") {
                    if target.contains("Action=DescribeVpcs") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeVpcsResponse><vpcSet><item><vpcId>vpc-a</vpcId></item><item><vpcId>vpc-b</vpcId></item></vpcSet></DescribeVpcsResponse>".to_string(),
                        )
                    } else if target.contains("Action=DescribeSubnets") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeSubnetsResponse><subnetSet><item><subnetId>subnet-single</subnetId><vpcId>vpc-a</vpcId></item></subnetSet></DescribeSubnetsResponse>".to_string(),
                        )
                    } else if target.contains("Action=DescribeRouteTables") {
                        (
                            "200 OK",
                            "text/xml",
                            "<DescribeRouteTablesResponse><routeTableSet><item><routeSet><item><destinationCidrBlock>10.0.0.0/16</destinationCidrBlock><gatewayId>local</gatewayId></item><item><destinationCidrBlock>0.0.0.0/0</destinationCidrBlock><gatewayId>igw-1</gatewayId></item></routeSet><associationSet><item><subnetId>subnet-single</subnetId></item></associationSet></item></routeTableSet></DescribeRouteTablesResponse>".to_string(),
                        )
                    } else {
                        ("200 OK", "text/xml", "<DescribeEmptyResponse/>".to_string())
                    }
                } else if target.starts_with("/aws/sqs") {
                    (
                        "200 OK",
                        "text/xml",
                        "<ListQueuesResponse><ListQueuesResult><QueueUrl>https://sqs.us-east-1.amazonaws.com/123/q1</QueueUrl><QueueUrl>https://sqs.us-east-1.amazonaws.com/123/q2</QueueUrl></ListQueuesResult></ListQueuesResponse>".to_string(),
                    )
                } else if target.starts_with("/aws/sns") {
                    (
                        "200 OK",
                        "text/xml",
                        "<ListTopicsResponse><ListTopicsResult><Topics><member><TopicArn>arn:aws:sns:us-east-1:123:only-topic</TopicArn></member></Topics></ListTopicsResult></ListTopicsResponse>".to_string(),
                    )
                } else {
                    ("200 OK", "application/json", "{}".to_string())
                };
                write_http_response(&mut sock, status, ctype, &body).await;
            });
        }
    });

    let cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_test_credentials(test_creds());
    let graph = AwsLiveDiscoveryAdapter::new(cfg)
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec![
                    "ecs".to_string(),
                    "cloudfront".to_string(),
                    "apigateway".to_string(),
                    "appsync".to_string(),
                    "ec2".to_string(),
                    "sqs".to_string(),
                    "sns".to_string(),
                ],
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert!(graph.partial_failures.is_empty());
    assert_eq!(ecs_list_services_calls.load(Ordering::SeqCst), 0);
    assert_eq!(ecs_describe_services_calls.load(Ordering::SeqCst), 0);

    assert!(graph.resources.iter().any(|r| r.resource_id == "vpc-a"));
    assert!(graph.resources.iter().any(|r| r.resource_id == "vpc-b"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "subnet-single" && r.is_public_subnet == Some(true)));
    assert_eq!(
        graph
            .resources
            .iter()
            .filter(|r| r.resource_kind == "sqs")
            .count(),
        2
    );
    assert_eq!(
        graph
            .resources
            .iter()
            .filter(|r| r.resource_kind == "sns")
            .count(),
        1
    );
}
