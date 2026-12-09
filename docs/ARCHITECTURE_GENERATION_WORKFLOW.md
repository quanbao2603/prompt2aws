# Architecture Generation Workflow (`p2a-ai-prompt/8`)

For real cloud repositories, the highest-fidelity results come from pairing deterministic **Terraform Import** with targeted **AI Patch** edits, or following the 4-part prompt checklist when generating a new diagram from scratch.

---

## 1. Recommended Workflow: `Import -> Terraform` + `AI Patch`

1. **Bootstrap the infrastructure skeleton from Terraform (`Import -> Terraform`):**
   - Import your project's `.tf` directory or files (`prompt2aws import path/to/terraform --from terraform`, or **Import -> Terraform** in the Local Web Canvas / Desktop app).
   - `p2a-iac` deterministically extracts real resources and wiring directly from code without hallucination:
     - Separate least-privilege IAM roles (e.g., per-function execution roles).
     - Distinct CloudWatch Log Groups per workload (including audit log groups with `correlation_id`).
     - Independent CloudWatch Metric Alarms and EventBridge rules/targets (`aws_cloudwatch_event_rule` / `aws_cloudwatch_event_target` / `aws_lambda_permission`).
2. **Enrich non-Terraform runtime & external actors via AI `Patch` mode:**
   - Run AI in **Patch** mode (CLI `prompt2aws edit`, Canvas AI panel, or MCP `ai` tools) with a concise summary of the Python/application runtime code (`evidence.py`, `github_client.py`, `model_client.py`, etc.).
   - Ask the AI patch to add only the runtime and external elements Terraform does not model:
     - Entry callers/triggers on the left outside `AWS Cloud` (e.g., `Test Caller` / `Developer`).
     - External read+write flows (`GitHub Repository` with `bidirectional` or separate `Read allowlist files` and `Branch + commit + PR` edges).
     - Explicit SDK vs IAM edges (e.g., `Converse API` / `InvokeModel`), plus short human guardrail labels (`Manual review / no auto-merge`).
   - Always inspect the returned **Preview / Diff** and non-blocking validator warnings before approving.

---

## 2. Prompting Checklist for Greenfield Generation

When generating a new AWS architecture solely from a prompt (`p2a-ai-prompt/8`), structure the prompt around four short sections:

1. **Entry Triggers (Left / Root):**
   - Explicitly list who initiates requests (`Test Caller`, `Developer`, `Users`) outside `AWS Cloud` at root or in a dedicated left source group.
   - Keep entry triggers **separate** from downstream external sinks (`GitHub`, `Human Reviewer`, ticketing) — never group inbound triggers and outbound sinks in the same external container (`VALIDATOR_BP_MIXED_EXTERNAL_CONTAINER`).
2. **Parallel Observability:**
   - Specify parallel branches `Compute -> CloudWatch Logs` and `Compute -> CloudWatch Alarm` for native metrics (e.g., `AWS/Lambda Errors`).
   - Connect `CloudWatch Logs -> CloudWatch Alarm` **only** when your architecture uses an explicit **Metric Filter**, **Subscription Filter**, or **Log Filter** (`VALIDATOR_BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER`).
3. **IAM & Audit Logs:**
   - Either split least-privilege IAM roles per compute workload or ensure any shared plural `IAM Roles` node connects to **all** compute services (`Lambda`, `ECS`, `EC2`, `Fargate`) that assume those roles (`VALIDATOR_BP_PLURAL_IAM_SINGLE_TARGET`).
   - Name distinct CloudWatch Log Groups when functions require separate operational and `correlation_id` audit trails.
4. **External Read/Write, Evidence Reads & Safety Guardrails:**
   - Ensure `Orchestrator` / `Collector` / `Agent` nodes preserve **both** evidence-read and write/output edges (`Read incident logs` / `FilterLogEvents` alongside `Audit logs` on `CloudWatch Logs`, and `Read allowlist files` alongside `Branch + commit + PR` on `GitHub`, or a `bidirectional` edge — `VALIDATOR_BP_ORCHESTRATOR_MISSING_EVIDENCE_READ`).
   - Keep critical safety guardrails concise directly in `subtitle` (`<= 24` chars) or `edge.label` (`<= 42` chars) — e.g., `No auto-merge`, `Manual review` — while placing detailed IAM policies, API parameters, and path allowlists in `Edge.description`.
