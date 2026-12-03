# Security Policy

## Security Architecture & Local-First Trust Model

`prompt2aws` is designed with defense-in-depth for local developer workstations and AI-assisted infrastructure workflows:

1. **Loopback-Only Local Server:** `prompt2aws-server` binds exclusively to `127.0.0.1` by default, rejects foreign `Host` (DNS rebinding) and `Origin` (CSRF) headers, and requires a per-process cryptographic `X-P2A-Token` header (query-string tokens are strictly rejected).
2. **BYOK Credential Isolation:**
   - API keys are stored in the **OS Keyring** (`prompt2aws auth set`, via `p2a-security/os-keyring`), environment variables, or ephemeral server RAM-only sessions (`POST /api/v1/session/byok`).
   - Keys are **never** written to `localStorage`, `sessionStorage`, `.p2a.yaml`, SQLite databases, audit logs, stdout, or stderr.
   - All outbound prompts, error messages, and audit records pass through `p2a_security::Redactor`.
3. **AI Wire Firewall & Prompt Injection Defense:**
   - AI providers receive coordinate-free, redacted JSON contexts (`AiWireRequest`) with untrusted node labels/metadata sanitized against prompt-injection directives.
   - AI responses containing coordinates, waypoints, or raw XML are rejected before validation.
   - AI output is **never** auto-committed; every commit requires an explicit human approval decision and a one-time HMAC-signed `ApprovalToken` bound to `document_id`, `expected_revision`, `topology_fingerprint`, `actor`, `nonce`, and expiry.
4. **No Automatic Cloud Execution:** `prompt2aws` never runs `terraform apply`, `terraform destroy`, or cloud write operations from AI output. All Terraform HCL bundles and discovery previews return `requires_approval: true`.
5. **SSRF, Path Traversal & Resource Ceilings:**
   - Outbound HTTP adapters enforce `OutboundNetPolicy` (HTTPS allowlists, loopback-only Ollama, private IP blocking, redirect limits, timeouts, and response byte caps).
   - Archive extraction and static asset serving enforce canonical path confinement and zip-bomb limits.

---

## Reporting a Vulnerability

If you discover a security issue in `prompt2aws`:

1. **Do not** open a public GitHub issue containing exploit details or live credentials.
2. Report privately via GitHub Security Advisories (**Security → Advisories → Report a vulnerability**) on this repository.
3. Include reproduction steps, affected crate/version, and impact assessment.

We aim to acknowledge reports within **48 hours** and provide a coordinated remediation plan for confirmed vulnerabilities.
