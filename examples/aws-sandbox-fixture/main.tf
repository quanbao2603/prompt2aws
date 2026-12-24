terraform {
  required_version = ">= 1.5.0"

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = ">= 5.0, < 6.0"
    }
    archive = {
      source  = "hashicorp/archive"
      version = ">= 2.4"
    }
    random = {
      source  = "hashicorp/random"
      version = ">= 3.5"
    }
  }
}

provider "aws" {
  region  = var.aws_region
  profile = var.aws_profile

  default_tags {
    tags = {
      Project    = "prompt2aws-sandbox"
      ManagedBy  = "terraform"
      Ephemeral  = "true"
      Owner      = var.owner
      TTLHours   = tostring(var.ttl_hours)
      NamePrefix = var.name_prefix
    }
  }
}

data "aws_availability_zones" "available" {
  state = "available"
}

resource "random_id" "suffix" {
  byte_length = 3
}

locals {
  prefix = "${var.name_prefix}-${random_id.suffix.hex}"
}

# ---------------------------------------------------------------------------
# 1. QueryXml (EC2): VPC + Public/Private Subnets + Internet Gateway
#    (0 NAT Gateways, 0 EC2 instances, 0 RDS to avoid fixed hourly charges)
# ---------------------------------------------------------------------------
resource "aws_vpc" "sandbox" {
  cidr_block           = "10.99.0.0/16"
  enable_dns_support   = true
  enable_dns_hostnames = true

  tags = {
    Name = "${local.prefix}-vpc"
  }
}

resource "aws_internet_gateway" "sandbox" {
  vpc_id = aws_vpc.sandbox.id

  tags = {
    Name = "${local.prefix}-igw"
  }
}

resource "aws_subnet" "public_a" {
  vpc_id                  = aws_vpc.sandbox.id
  cidr_block              = "10.99.1.0/24"
  availability_zone       = data.aws_availability_zones.available.names[0]
  map_public_ip_on_launch = false

  tags = {
    Name = "${local.prefix}-public-a"
  }
}

resource "aws_subnet" "private_b" {
  vpc_id                  = aws_vpc.sandbox.id
  cidr_block              = "10.99.2.0/24"
  availability_zone       = data.aws_availability_zones.available.names[1]
  map_public_ip_on_launch = false

  tags = {
    Name = "${local.prefix}-private-b"
  }
}

resource "aws_route_table" "public" {
  vpc_id = aws_vpc.sandbox.id

  route {
    cidr_block = "0.0.0.0/0"
    gateway_id = aws_internet_gateway.sandbox.id
  }

  tags = {
    Name = "${local.prefix}-public-rt"
  }
}

resource "aws_route_table_association" "public_a" {
  subnet_id      = aws_subnet.public_a.id
  route_table_id = aws_route_table.public.id
}

# ---------------------------------------------------------------------------
# 2. RestXml (S3): Bucket + Public Access Block + Server-Side Encryption
# ---------------------------------------------------------------------------
resource "aws_s3_bucket" "sandbox" {
  bucket        = local.prefix
  force_destroy = true
}

resource "aws_s3_bucket_public_access_block" "sandbox" {
  bucket                  = aws_s3_bucket.sandbox.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_server_side_encryption_configuration" "sandbox" {
  bucket = aws_s3_bucket.sandbox.id

  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

# ---------------------------------------------------------------------------
# 3. JsonRpc (DynamoDB + EventBridge): PAY_PER_REQUEST table & custom bus
# ---------------------------------------------------------------------------
resource "aws_dynamodb_table" "sandbox" {
  name         = "${local.prefix}-items"
  billing_mode = "PAY_PER_REQUEST"
  hash_key     = "pk"

  attribute {
    name = "pk"
    type = "S"
  }
}

resource "aws_cloudwatch_event_bus" "sandbox" {
  name = "${local.prefix}-bus"
}

# ---------------------------------------------------------------------------
# 4. QueryXml (SQS + SNS): Queue & Topic
# ---------------------------------------------------------------------------
resource "aws_sqs_queue" "sandbox" {
  name = "${local.prefix}-jobs"
}

resource "aws_sns_topic" "sandbox" {
  name = "${local.prefix}-alerts"
}

# ---------------------------------------------------------------------------
# 5. RestJson (Lambda + HTTP API Gateway v2)
# ---------------------------------------------------------------------------
data "archive_file" "lambda_zip" {
  type                    = "zip"
  source_content          = "def handler(event, context):\n    return {'statusCode': 200, 'body': 'ok'}\n"
  source_content_filename = "index.py"
  output_path             = "${path.module}/.terraform/lambda_payload.zip"
}

resource "aws_iam_role" "lambda_exec" {
  name = "${local.prefix}-lambda-role"

  assume_role_policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      {
        Action = "sts:AssumeRole"
        Effect = "Allow"
        Principal = {
          Service = "lambda.amazonaws.com"
        }
      }
    ]
  })
}

resource "aws_iam_role_policy_attachment" "lambda_basic" {
  role       = aws_iam_role.lambda_exec.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AWSLambdaBasicExecutionRole"
}

resource "aws_lambda_function" "sandbox" {
  function_name    = "${local.prefix}-echo"
  role             = aws_iam_role.lambda_exec.arn
  runtime          = "python3.12"
  handler          = "index.handler"
  filename         = data.archive_file.lambda_zip.output_path
  source_code_hash = data.archive_file.lambda_zip.output_base64sha256
  memory_size      = 128
  timeout          = 3
}

resource "aws_apigatewayv2_api" "sandbox" {
  name          = "${local.prefix}-http-api"
  protocol_type = "HTTP"
}

resource "aws_apigatewayv2_integration" "lambda" {
  api_id                 = aws_apigatewayv2_api.sandbox.id
  integration_type       = "AWS_PROXY"
  integration_uri        = aws_lambda_function.sandbox.invoke_arn
  payload_format_version = "2.0"
}

resource "aws_apigatewayv2_route" "health" {
  api_id    = aws_apigatewayv2_api.sandbox.id
  route_key = "GET /health"
  target    = "integrations/${aws_apigatewayv2_integration.lambda.id}"
}

resource "aws_apigatewayv2_stage" "default" {
  api_id      = aws_apigatewayv2_api.sandbox.id
  name        = "$default"
  auto_deploy = true
}

resource "aws_lambda_permission" "apigw" {
  statement_id  = "AllowExecutionFromApiGateway"
  action        = "lambda:InvokeFunction"
  function_name = aws_lambda_function.sandbox.function_name
  principal     = "apigateway.amazonaws.com"
  source_arn    = "${aws_apigatewayv2_api.sandbox.execution_arn}/*/*"
}
