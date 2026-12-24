# AWS Serverless Incident Remediation — Synthetic Architecture Specification

> **Document Classification:** 100% synthetic reference specification for automated diagram quality and geometry verification. Contains zero real credentials, tokens, internal endpoints, or proprietary requirements.

## 1. Purpose & Architectural Scope

This specification defines an event-driven **AWS Serverless Incident Remediation** workflow operating inside a single AWS Region (`us-east-1`) under an AWS Cloud boundary (`aws_cloud` -> `region`).

### 1.1 Boundary & Non-Goals (No Fabricated Infrastructure)

- **Regional Serverless Only:** All AWS-managed components execute as serverless or managed regional services inside `us-east-1`.
- **No VPC / Networking Layer:** Functions do not require VPC attachment; therefore, **zero** VPCs, subnets, NAT Gateways, Internet Gateways, or VPC Endpoints exist in this architecture.
- **No Unrequested Persistence or Queues:** There are **zero** Amazon DynamoDB tables, Amazon SQS queues, AWS Step Functions state machines, or Amazon API Gateway endpoints.
- **External Actors & Systems (Outside AWS Region):**
  - `Developer` (external actor triggering a synthetic failure scenario)
  - `Human Reviewer` (external actor performing mandatory pull-request review and approval)
  - `GitHub` (external source-control and pull-request platform)

## 2. Components

### 2.1 External Entities (Outside AWS Cloud / Region)

- **Developer:** Initiates a controlled invocation against `Demo Lambda` to reproduce a configuration fault.
- **GitHub:** Hosts the synthetic application repository and receives automated remediation pull requests (`Read Repo` and `Open PR` are distinct operations).
- **Human Reviewer:** Reviews proposed patches in GitHub and enforces the mandatory human approval gate before any merge or deployment.

### 2.2 Regional AWS Resources (`us-east-1`)

- **Demo Lambda:** Synthetic workload function that checks environment variable `REQUIRED_BUCKET` at startup and fails deterministically when misconfigured with the typo `REQUIRED_BUKET`.
- **Log Group Demo:** Dedicated CloudWatch Log Group (`/aws/lambda/demo`) capturing structured JSON error logs from `Demo Lambda`.
- **CloudWatch Alarm:** Monitors metric filters on `Log Group Demo` and transitions only on explicit `ALARM` state filter evaluation.
- **EventBridge Rule:** Matches CloudWatch Alarm state-change events (`state = ALARM`) and dispatches remediation triggers asynchronously.
- **Orchestrator Lambda:** Incident-remediation coordinator that reads parameters, inspects allowlisted repository files, invokes Amazon Bedrock Converse API, and opens a draft/review PR.
- **Log Group Orchestrator:** Distinct CloudWatch Log Group (`/aws/lambda/orchestrator`) recording correlation-ID-tagged audit logs for `Orchestrator Lambda` (kept strictly separate from `Log Group Demo`).
- **SSM Parameter:** AWS Systems Manager Parameter Store `SecureString` entry storing synthetic configuration/token reference metadata, retrieved at runtime via `GetParameter` with `WithDecryption=true`.
- **Bedrock Converse API:** Amazon Bedrock `Converse` runtime API invoked by `Orchestrator Lambda` to synthesize a bounded JSON remediation patch.

## 3. Caller-to-Callee API & Trigger Flows

All flows preserve explicit caller-to-callee directionality and keep trigger events distinct from synchronous API calls and repository writes:

1. **Developer -> Demo Lambda** (`Invoke Demo`): Developer invokes `Demo Lambda` to test startup environment validation (`REQUIRED_BUCKET` vs `REQUIRED_BUKET` typo).
2. **Demo Lambda -> Log Group Demo** (`Emit Error Logs`): `Demo Lambda` emits structured error logs tagged with a request `correlation_id` upon missing `REQUIRED_BUCKET`.
3. **Log Group Demo -> CloudWatch Alarm** (`Metric Filter ALARM`): CloudWatch Logs metric filter evaluates error count and triggers `CloudWatch Alarm` using an explicit `ALARM` state filter.
4. **CloudWatch Alarm -> EventBridge Rule** (`ALARM State Event`): `CloudWatch Alarm` emits a state-change event (`detail.state.value == "ALARM"`) matched by `EventBridge Rule`.
5. **EventBridge Rule -> Orchestrator Lambda** (`Trigger Orchestrator`): `EventBridge Rule` asynchronously invokes `Orchestrator Lambda` with the alarm event payload and correlation ID.
6. **Orchestrator Lambda -> Log Group Orchestrator** (`Write Audit Logs`): `Orchestrator Lambda` writes structured remediation telemetry and decision audit records to `Log Group Orchestrator` keyed by `correlation_id`.
7. **Orchestrator Lambda -> SSM Parameter** (`GetParameter (Decrypt)`): `Orchestrator Lambda` calls `ssm:GetParameter` with `WithDecryption=true` to resolve the `SecureString` credential reference at runtime without logging plaintext values.
8. **Orchestrator Lambda -> GitHub** (`Read Repo`): `Orchestrator Lambda` performs a read-only repository fetch scoped strictly to the 3-file path allowlist.
9. **Orchestrator Lambda -> Bedrock Converse API** (`Converse API`): `Orchestrator Lambda` invokes Amazon Bedrock `Converse` API with sanitized context to propose a structured JSON fix.
10. **Orchestrator Lambda -> GitHub** (`Open PR`): `Orchestrator Lambda` opens a pull request containing the validated patch and `correlation_id` (kept distinct from `Read Repo`).
11. **Human Reviewer -> GitHub** (`Review & Approve PR`): `Human Reviewer` inspects the diff and explicitly approves or rejects the PR before any merge or deployment.

## 4. Security, Validation & Logic Constraints

- **Configuration Fault Model:** `Demo Lambda` requires `REQUIRED_BUCKET`; a simulated deployment typo `REQUIRED_BUKET` causes deterministic startup failure without leaking environment dumps.
- **Alarm State Filter:** `CloudWatch Alarm` and `EventBridge Rule` trigger remediation strictly on transitions into the `ALARM` state (ignoring `OK` / `INSUFFICIENT_DATA`).
- **3-File Path Allowlist:** `Orchestrator Lambda` may read and propose changes only for three explicitly allowlisted synthetic paths (`src/handler.py`, `src/config.py`, `tests/test_handler.py`); any path outside this 3-file allowlist is rejected.
- **SecureString Runtime Decryption:** `SSM Parameter` uses `SecureString` encryption and is fetched via `GetParameter` with `WithDecryption=true` (runtime API parameter, distinct from IAM `ssm:GetParameter` / `kms:Decrypt` policy permissions).
- **Correlation ID Continuity:** Every log entry in `Log Group Demo` and `Log Group Orchestrator`, plus the opened PR description, carries the end-to-end `correlation_id`.
- **Strict JSON & Patch Validation:** Model responses from `Bedrock Converse API` are parsed as strict JSON, schema-validated against patch constraints and the 3-file allowlist, and rejected if malformed or out-of-scope.
- **Prompt-Injection Boundary:** Untrusted log lines originating from `Log Group Demo` are encapsulated strictly as untrusted data fields; directives embedded inside log messages are never interpreted as system instructions or tool commands.
- **Human Approval Gate:** Automated remediation stops at `Open PR`; `Human Reviewer -> GitHub (Review & Approve PR)` is mandatory before merge, and no automatic deployment or `terraform apply` is permitted.
