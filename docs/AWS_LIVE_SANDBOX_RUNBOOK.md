# AWS Live Sandbox Discovery Acceptance Runbook (`prompt2aws`)

This runbook defines the end-to-end, strictly **read-only** acceptance procedure against a live AWS sandbox account, using [examples/aws-sandbox-fixture/](../examples/aws-sandbox-fixture/README.md) and [scripts/verify-aws-sandbox-readonly.ps1](../scripts/verify-aws-sandbox-readonly.ps1).

> **Account Safety Gate:**
> - **Explicit AWS account-owner approval is required** before running `terraform apply`.
> - Never commit AWS credentials, `*.tfstate*`, `terraform.tfvars`, or raw `artifacts/verification/` outputs to Git.
> - Do not run `prompt2aws` deploy/apply workflows in this sandbox acceptance check (`prompt2aws` AWS discovery is strictly read-only).

---

## Step 1: Provision Ephemeral Sandbox Fixture (With Account-Owner Approval)

The fixture provisions low-footprint resources across all 4 AWS wire protocols (**QueryXml**, **RestXml**, **RestJson**, **JsonRpc**) and intentionally omits fixed-hourly or slow resources (**0 NAT Gateways**, **0 RDS instances**, **0 EC2 instances**, **0 CloudFront distributions**).

> **Cost disclaimer:** Do not assume `$0` or universal free-tier coverage. Usage-based charges (API Gateway, Lambda, CloudWatch Logs, S3, DynamoDB, SQS/SNS, EventBridge) depend on AWS account age, region, request count, and current pricing. Ensure an AWS Budgets alert is enabled on the sandbox account before applying.

```powershell
cd examples/aws-sandbox-fixture
terraform init
terraform plan -var="aws_region=us-east-1" -var="owner=<your-handle>" -var="ttl_hours=4"
terraform apply -var="aws_region=us-east-1" -var="owner=<your-handle>" -var="ttl_hours=4"
```

---

## Step 2: Configure Least-Privilege Read-Only IAM Credentials

Create an IAM User or AssumeRole / IAM Identity Center (SSO) permission set using **only** [examples/aws-readonly-policy.json](../examples/aws-readonly-policy.json):

- `Prompt2AwsReadOnlyDiscovery` + `Prompt2AwsReadOnlyLogsAndPricing`: exact **26** read-only actions matching `DISCOVERY_IAM_ACTIONS`.
- `Prompt2AwsOptionalPreflightIdentity`: optional `sts:GetCallerIdentity` preflight for `-VerifyCallerIdentity`.

Choose **one** credential mode (neither persists secrets to `prompt2aws` DB or repository):

### Option A: Named AWS CLI profile (`~/.aws/credentials`)

```ini
[p2a-sandbox-ro]
aws_access_key_id = ...
aws_secret_access_key = ...
# Optional for STS / AssumeRole / SSO temporary credentials:
aws_session_token = ...
```

### Option B: Ephemeral STS / IAM Identity Center environment credentials

```powershell
# Example exporting temporary credentials into the current shell session only:
aws sso login --profile p2a-sandbox-sso
# Or paste temporary STS env vars:
$env:AWS_ACCESS_KEY_ID = "ASIA..."
$env:AWS_SECRET_ACCESS_KEY = "..."
$env:AWS_SESSION_TOKEN = "..."
```

---

## Step 3: Run Read-Only Acceptance Harness & Web Canvas Verification

### 3A. CLI Acceptance Harness (`verify-aws-sandbox-readonly.ps1`)

With a named profile:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify-aws-sandbox-readonly.ps1 `
  -Profile p2a-sandbox-ro `
  -Region us-east-1 `
  -VerifyCallerIdentity `
  -RequireFixtureResources
```

Or with ambient STS `AWS_SESSION_TOKEN` environment credentials:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify-aws-sandbox-readonly.ps1 `
  -UseEnvCredentials `
  -Region us-east-1 `
  -VerifyCallerIdentity `
  -RequireFixtureResources
```

What the harness verifies automatically:

1. Preflights `prompt2aws discover --help` and `prompt2aws validate --help`, plus optional `aws sts get-caller-identity` (masking account ID to `****1234` in evidence).
2. Runs `prompt2aws discover --target aws --region <region> --out artifacts/verification/<date>/aws-sandbox-preview.p2a.yaml --json-report --yes`.
3. Runs `prompt2aws validate <previewYaml> --json` and asserts `ok == true` (`error_count == 0`).
4. Verifies all expected sandbox fixture services (`vpc`, `subnet`, `igw`, `s3`, `lambda`, `apigateway`, `dynamodb`, `sqs`, `sns`, `eventbridge`) appear in the preview YAML.
5. Scans all logs, preview YAML, JSON report, and validation JSON for `AKIA*`, `ASIA*`, `aws_secret_access_key`, `aws_session_token`, and `x-amz-security-token` leaks.
6. Writes redacted acceptance evidence to `artifacts/verification/<date>/aws-manual-acceptance.json`.

### 3B. Optional Partial-Failure Tolerance Check (Explicit IAM `Deny`)

To verify real-world IAM `AccessDenied` resilience:

1. Temporarily attach an inline `Deny` on `cloudfront:ListDistributions` (or `rds:DescribeDBInstances`) to the test ReadOnly role/user.
2. Run:
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify-aws-sandbox-readonly.ps1 `
     -Profile p2a-sandbox-ro `
     -Region us-east-1 `
     -RequireFixtureResources `
     -ExpectPartialFailureService cloudfront
   ```
3. Confirm exit code `0`, `status = "PARTIAL"`, `validate_passed = true`, `expected_partial_failure_verified = true`, and remaining fixture resources still discovered.

### 3C. Local Web Canvas (`DiscoveryView`) Smoke Check

1. Start the local server (with `aws-live` compiled):
   ```powershell
   . .\scripts\windows-gnu-env.ps1
   cargo run -p prompt2aws-server --features embed-web,aws-live -- --workspace . --port 0
   ```
2. Open the printed loopback URL, navigate to **Cloud Discovery**, select target **AWS Live**, choose the ReadOnly profile (or ambient env session), run **Preview Discovery**, confirm nodes/containers render and `partial_failures` (if tested) displays cleanly without credentials, then stop the server (`Ctrl+C`).

---

## Step 4: Mandatory Cleanup & Verification of Empty State

Run cleanup immediately after Step 3 finishes (allow up to 15 minutes if Lambda ENIs or AWS eventual consistency delay deletion):

```powershell
cd examples/aws-sandbox-fixture
terraform destroy -var="aws_region=us-east-1" -var="owner=<your-handle>" -var="ttl_hours=4"
terraform state list
```

### Confirming Zero Orphaned Resources

Verify `terraform state list` returns empty output. If `terraform destroy` times out or fails partway:

1. Re-run `terraform destroy` once after 60 seconds (handles eventual-consistency IAM role / API Gateway stage teardown).
2. If any resource still remains, inspect with AWS CLI / Console filtering by tag `Project=prompt2aws-sandbox` and `NamePrefix=<name_prefix>`:
   ```powershell
   aws resourcegroupstaggingapi get-resources --region us-east-1 --tag-filters Key=Project,Values=prompt2aws-sandbox
   ```
3. Delete remaining tagged resources in reverse dependency order (`apigatewayv2` -> `lambda` + `iam_role` -> `s3` empty & delete -> `sqs` / `sns` / `events` / `dynamodb` -> `subnet` / `route_table` / `igw` -> `vpc`) and confirm `terraform state list` is empty.

---

## Criteria to Promote `aws_live_status` to `live-sandbox-verified`

In [scripts/generate-release-manifest.ps1](../scripts/generate-release-manifest.ps1), `AwsLiveStatus` defaults to `automated-wire-verified-manual-sandbox-pending`. It may be promoted to **`live-sandbox-verified`** **only after** a maintainer reviews a completed acceptance run satisfying **all** of the following:

1. `artifacts/verification/<date>/aws-manual-acceptance.json` shows:
   - `status: "PASS"` (0 partial failures on the full 26-action policy)
   - `validate_passed: true` (`validate_error_count: 0`)
   - `secret_leak_check: "PASS"`
   - `aws_live_status_eligible: true`
   - `missing_fixture_services: []` (all 10 fixture service groups present across all 4 wire protocols)
   - `git_commit` matches the tested commit / release candidate.
2. STS temporary credential mode (`AWS_SESSION_TOKEN` / `ASIA*`) has been verified with `secret_leak_check: "PASS"`.
3. Optional partial-failure tolerance check (`-ExpectPartialFailureService`) passed cleanly (`expected_partial_failure_verified: true`).
4. Post-run `terraform destroy` and `terraform state list` confirmed `0` remaining sandbox resources.
5. **Never** commit raw `aws-sandbox-preview.p2a.yaml`, `aws-sandbox-report.json`, or logs containing account details; retain only the reviewed, redacted acceptance summary in release review notes.
