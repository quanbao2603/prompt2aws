/**
 * Concise AWS service descriptions for hover tooltips and short labels for the quick-connect grid.
 * Keys match normalized catalog slugs or keyword fragments.
 */

const SERVICE_DESCRIPTIONS: ReadonlyArray<[string, string]> = [
  ["simple-storage-service", "Object storage built to retrieve any amount of data from anywhere."],
  ["s3", "Object storage built to retrieve any amount of data from anywhere."],
  ["lambda", "Serverless compute that runs code in response to events with automatic scaling."],
  ["ec2", "Resizable virtual compute capacity in the cloud for running workloads."],
  ["elastic-compute-cloud", "Resizable virtual compute capacity in the cloud for running workloads."],
  ["elastic-container-service", "Fully managed container orchestration service for Docker workloads."],
  ["ecs", "Fully managed container orchestration service for Docker workloads."],
  ["elastic-kubernetes-service", "Managed Kubernetes service to run and scale containerized applications."],
  ["eks", "Managed Kubernetes service to run and scale containerized applications."],
  ["fargate", "Serverless compute engine for containers without managing EC2 servers."],
  ["api-gateway", "Fully managed service to create, publish, secure, and monitor APIs at scale."],
  ["rds", "Managed relational database service supporting PostgreSQL, MySQL, MariaDB, Oracle, and SQL Server."],
  ["aurora", "Cloud-native MySQL and PostgreSQL-compatible relational database with high availability."],
  ["dynamodb", "Serverless, fully managed NoSQL key-value and document database with single-digit ms latency."],
  ["elasticache", "Fully managed in-memory caching service compatible with Redis/Valkey and Memcached."],
  ["cloudfront", "Global content delivery network (CDN) delivering data, videos, and APIs with low latency."],
  ["elastic-load-balancing", "Automatically distributes incoming application traffic across multiple targets and AZs."],
  ["application-load-balancer", "Layer 7 HTTP/HTTPS load balancer routing traffic by path, host, and headers."],
  ["network-load-balancer", "Ultra-low latency Layer 4 TCP/UDP load balancer capable of millions of requests per second."],
  ["simple-queue-service", "Fully managed message queuing service to decouple microservices and distributed systems."],
  ["sqs", "Fully managed message queuing service to decouple microservices and distributed systems."],
  ["simple-notification-service", "Fully managed pub/sub messaging and fan-out notification service."],
  ["sns", "Fully managed pub/sub messaging and fan-out notification service."],
  ["eventbridge", "Serverless event bus connecting applications using real-time event routing rules."],
  ["step-functions", "Visual serverless workflow orchestration coordinating distributed AWS services."],
  ["route-53", "Highly available and scalable cloud Domain Name System (DNS) and traffic routing service."],
  ["certificate-manager", "Provisions, manages, and renews SSL/TLS certificates for AWS services."],
  ["acm", "Provisions, manages, and renews SSL/TLS certificates for AWS services."],
  ["waf", "Web application firewall protecting web apps and APIs from common web exploits and bots."],
  ["shield", "Managed Distributed Denial of Service (DDoS) protection for AWS applications."],
  ["amplify", "Full-stack platform to build, deploy, and host modern web and mobile applications."],
  ["appsync", "Managed serverless GraphQL and Pub/Sub API service for real-time data apps."],
  ["cognito", "Managed user directory, authentication, sign-up, and access control for web and mobile apps."],
  ["identity-and-access-management", "Fine-grained identity, roles, and permissions management across AWS resources."],
  ["iam", "Fine-grained identity, roles, and permissions management across AWS resources."],
  ["key-management-service", "Managed service to create and control cryptographic encryption keys."],
  ["kms", "Managed service to create and control cryptographic encryption keys."],
  ["secrets-manager", "Securely stores, rotates, and retrieves database credentials, API keys, and secrets."],
  ["cloudwatch", "Observability service for metrics, logs, alarms, and automated operational monitoring."],
  ["cloudtrail", "Tracks user activity and API calls across your AWS account for governance and auditing."],
  ["x-ray", "Distributed request tracing to analyze and debug production microservices."],
  ["opensearch", "Managed search, log analytics, and vector search engine built on OpenSearch."],
  ["kinesis", "Real-time streaming data ingestion, processing, and analytics at massive scale."],
  ["msk", "Fully managed Apache Kafka service for building high-throughput streaming pipelines."],
  ["glue", "Serverless data integration and ETL service to discover, prepare, and transform data."],
  ["athena", "Serverless interactive SQL query service analyzing data directly in Amazon S3."],
  ["redshift", "Fast, fully managed cloud data warehouse for petabyte-scale SQL analytics."],
  ["quicksight", "Serverless business intelligence (BI) dashboards and embedded analytics."],
  ["emr", "Managed big data platform for running Apache Spark, Hive, and Hadoop clusters."],
  ["sagemaker", "End-to-end machine learning platform to build, train, and deploy ML models."],
  ["bedrock", "Fully managed service offering foundation models via API to build generative AI apps."],
  ["elastic-file-system", "Serverless, elastic NFS file storage shared across EC2, ECS, and Lambda."],
  ["efs", "Serverless, elastic NFS file storage shared across EC2, ECS, and Lambda."],
  ["ebs", "High-performance, persistent block storage volumes attached to Amazon EC2 instances."],
  ["backup", "Centralized, automated backup and recovery management across AWS services."],
  ["vpc-endpoints", "Privately connects your VPC to supported AWS services without traversing the public internet."],
  ["nat-gateway", "Managed Network Address Translation enabling private subnets to access the internet outbound."],
  ["internet-gateway", "Horizontally scaled VPC component enabling communication between your VPC and the internet."],
  ["transit-gateway", "Central network hub connecting multiple VPCs and on-premises networks."],
  ["direct-connect", "Dedicated private network connection from your premises to AWS."],
  ["codepipeline", "Continuous delivery service automating build, test, and release pipelines."],
  ["codebuild", "Fully managed build service that compiles source code, runs tests, and produces artifacts."],
  ["codedeploy", "Automates software deployments to EC2, Fargate, Lambda, and on-premises servers."],
  ["elastic-container-registry", "Fully managed Docker and OCI container image registry."],
  ["ecr", "Fully managed Docker and OCI container image registry."],
  ["systems-manager", "Unified operational hub for parameter store, patching, automation, and fleet management."],
  ["config", "Continuously monitors and records AWS resource configurations for compliance."],
  ["guardduty", "Intelligent threat detection continuously monitoring AWS accounts and workloads."],
  ["security-hub", "Centralized cloud security posture management and security findings aggregation."],
  ["app-runner", "Fully managed service to deploy containerized web apps and APIs directly from code or image."],
  ["batch", "Fully managed batch computing service running hundreds of thousands of jobs."],
  ["elastic-beanstalk", "PaaS for quickly deploying and scaling web applications without managing infrastructure."],
  ["simple-email-service", "Scalable cloud email sending and receiving service for transactional and bulk mail."],
  ["ses", "Scalable cloud email sending and receiving service for transactional and bulk mail."],
  ["users", "External end users or client applications interacting with your AWS architecture."],
  ["client", "Client application, browser, or mobile device sending requests into the system."],
  ["internet", "Public internet traffic boundary connecting external clients to edge services."]
];

export function getAwsServiceDescription(slug: string, label: string): string {
  const normalized = `${slug} ${label}`.toLowerCase().replace(/_/g, "-");
  for (const [key, desc] of SERVICE_DESCRIPTIONS) {
    if (normalized.includes(key)) {
      return desc;
    }
  }
  const cleanLabel = label.trim() || slug.replace(/[-_]+/g, " ");
  return `Managed AWS cloud component (${cleanLabel}) integrated into your architecture.`;
}

/** Curated short labels + priority order for the Quick-Connect 3-column grid. */
export const QUICK_CONNECT_POPULAR_SLUGS: ReadonlyArray<{ match: string; shortLabel: string }> = [
  { match: "aws-lambda", shortLabel: "Lambda" },
  { match: "amazon-ec2", shortLabel: "EC2" },
  { match: "amazon-elastic-container-service", shortLabel: "ECS" },
  { match: "amazon-api-gateway", shortLabel: "API Gateway" },
  { match: "amazon-rds", shortLabel: "RDS" },
  { match: "amazon-dynamodb", shortLabel: "DynamoDB" },
  { match: "amazon-simple-storage-service", shortLabel: "S3" },
  { match: "amazon-simple-queue-service", shortLabel: "SQS" },
  { match: "amazon-simple-notification-service", shortLabel: "SNS" },
  { match: "amazon-elasticache", shortLabel: "ElastiCache" },
  { match: "amazon-cloudfront", shortLabel: "CloudFront" },
  { match: "elastic-load-balancing", shortLabel: "ELB" },
  { match: "amazon-route-53", shortLabel: "Route 53" },
  { match: "aws-amplify", shortLabel: "Amplify" },
  { match: "amazon-cognito", shortLabel: "Cognito" },
  { match: "aws-waf", shortLabel: "WAF" },
  { match: "amazon-eventbridge", shortLabel: "EventBridge" },
  { match: "aws-step-functions", shortLabel: "Step Functions" },
  { match: "amazon-cloudwatch", shortLabel: "CloudWatch" },
  { match: "amazon-elastic-kubernetes-service", shortLabel: "EKS" },
  { match: "aws-fargate", shortLabel: "Fargate" },
  { match: "aws-key-management-service", shortLabel: "KMS" },
  { match: "aws-secrets-manager", shortLabel: "Secrets Mgr" },
  { match: "amazon-opensearch-service", shortLabel: "OpenSearch" }
];

export function formatShortServiceLabel(name: string): string {
  return name
    .replace(/^(Amazon|AWS)\s+/i, "")
    .replace(/\s+Service$/i, "")
    .trim();
}
