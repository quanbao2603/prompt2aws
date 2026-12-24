# Ephemeral AWS Sandbox Discovery Fixture (`prompt2aws`)

This Terraform fixture provisions a **minimal, ephemeral AWS resource set** covering all **4 AWS wire protocols** exercised by `prompt2aws` read-only discovery (`aws-live`):

| Wire Protocol | Provisioned Resources | Read-Only IAM Actions Exercised |
| :--- | :--- | :--- |
| **QueryXml** | `aws_vpc`, 2× `aws_subnet` (public + private), `aws_internet_gateway`, `aws_route_table`, `aws_sqs_queue`, `aws_sns_topic` | `ec2:DescribeVpcs`, `ec2:DescribeSubnets`, `ec2:DescribeRouteTables`, `ec2:DescribeInternetGateways`, `sqs:ListQueues`, `sns:ListTopics` |
| **RestXml** | `aws_s3_bucket` + Public Access Block + AES256 encryption | `s3:ListAllMyBuckets` |
| **RestJson** | `aws_lambda_function` (Python 3.12, 128 MB) + `aws_apigatewayv2_api` (HTTP) | `lambda:ListFunctions`, `apigateway:GET` |
| **JsonRpc** | `aws_dynamodb_table` (`PAY_PER_REQUEST`) + `aws_cloudwatch_event_bus` | `dynamodb:ListTables`, `events:ListEventBuses` |

## Cost & Billing Policy (Read Before `terraform apply`)

- **Account-owner approval is mandatory** before running `terraform apply`.
- This fixture intentionally **excludes** fixed-hourly-charge or slow-to-provision resources (**0 NAT Gateways**, **0 RDS instances**, **0 EC2 instances**, **0 CloudFront distributions**).
- **Do not assume `$0` or universal free-tier coverage:** API Gateway, Lambda, CloudWatch Logs, S3, DynamoDB, SQS/SNS, and EventBridge can incur usage-based charges depending on AWS account age, region, request volume, and current AWS pricing.
- Every resource is tagged with `Project=prompt2aws-sandbox`, `ManagedBy=terraform`, `Ephemeral=true`, `Owner`, `TTLHours`, and `NamePrefix` for cost attribution and cleanup audits.
- Configure an **AWS Budgets** alert on the sandbox account before testing, and **never commit** `.terraform/`, `*.tfstate*`, or `terraform.tfvars` to Git.

## Quick Usage

See [docs/AWS_LIVE_SANDBOX_RUNBOOK.md](../../docs/AWS_LIVE_SANDBOX_RUNBOOK.md) for the complete 4-step acceptance workflow.

```powershell
cd examples/aws-sandbox-fixture
terraform init
terraform plan -var="aws_region=us-east-1" -var="owner=your-handle" -var="ttl_hours=4"
terraform apply -var="aws_region=us-east-1" -var="owner=your-handle" -var="ttl_hours=4"
```

### Mandatory Cleanup

Always destroy the ephemeral fixture immediately after verification and confirm empty Terraform state:

```powershell
cd examples/aws-sandbox-fixture
terraform destroy -var="aws_region=us-east-1" -var="owner=your-handle" -var="ttl_hours=4"
terraform state list
```
