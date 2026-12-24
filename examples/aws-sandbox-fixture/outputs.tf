output "vpc_id" {
  description = "VPC ID (QueryXml: ec2:DescribeVpcs)"
  value       = aws_vpc.sandbox.id
}

output "public_subnet_id" {
  description = "Public subnet ID routed to IGW (QueryXml: ec2:DescribeSubnets + ec2:DescribeRouteTables)"
  value       = aws_subnet.public_a.id
}

output "private_subnet_id" {
  description = "Private subnet ID without IGW default route (QueryXml: ec2:DescribeSubnets)"
  value       = aws_subnet.private_b.id
}

output "internet_gateway_id" {
  description = "Internet Gateway ID (QueryXml: ec2:DescribeInternetGateways)"
  value       = aws_internet_gateway.sandbox.id
}

output "s3_bucket_name" {
  description = "S3 bucket name (RestXml: s3:ListAllMyBuckets)"
  value       = aws_s3_bucket.sandbox.id
}

output "dynamodb_table_name" {
  description = "DynamoDB PAY_PER_REQUEST table name (JsonRpc: dynamodb:ListTables)"
  value       = aws_dynamodb_table.sandbox.name
}

output "sqs_queue_url" {
  description = "SQS queue URL (QueryXml: sqs:ListQueues)"
  value       = aws_sqs_queue.sandbox.url
}

output "sns_topic_arn" {
  description = "SNS topic ARN (QueryXml: sns:ListTopics)"
  value       = aws_sns_topic.sandbox.arn
}

output "event_bus_arn" {
  description = "Custom EventBridge bus ARN (JsonRpc: events:ListEventBuses)"
  value       = aws_cloudwatch_event_bus.sandbox.arn
}

output "lambda_function_arn" {
  description = "Python Lambda function ARN (RestJson: lambda:ListFunctions)"
  value       = aws_lambda_function.sandbox.arn
}

output "apigateway_id" {
  description = "HTTP API Gateway v2 ID (RestJson: apigateway:GET)"
  value       = aws_apigatewayv2_api.sandbox.id
}

output "apigateway_endpoint" {
  description = "HTTP API Gateway v2 invoke URL"
  value       = aws_apigatewayv2_api.sandbox.api_endpoint
}

output "expected_min_discovered_resources" {
  description = "Minimum count of sandbox fixture resources across all 4 AWS wire protocols"
  value       = 11
}
