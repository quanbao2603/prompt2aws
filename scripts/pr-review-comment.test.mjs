import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  PR_COMMENT_MARKER,
  assertConfinedPath,
  escapeMarkdown,
  main,
  redactSecrets,
  renderPrReviewComment,
} from "./pr-review-comment.mjs";

function makeBundle({
  guardrailPassed = true,
  estUsd = 120.5,
  findings = [],
  openCount = 0,
  unknownCount = 0,
  waivedCount = 0,
  blockingCount = 0,
  unpricedNodeIds = [],
} = {}) {
  return {
    review: {
      engine_version: "p2a-wa/1",
      ruleset_version: "2026-12",
      ruleset_hash: "sha256:abc",
      document_id: "doc-1",
      document_revision: 3,
      topology_fingerprint: "fp-1",
      strict_guardrails: true,
      guardrail_passed: guardrailPassed,
      summary: {
        total_findings: findings.length,
        open_count: openCount,
        unknown_count: unknownCount,
        waived_count: waivedCount,
        expired_waivers_count: 0,
        not_applicable_count: 0,
        blocking_guardrails: blockingCount,
        by_severity: {},
        by_pillar: {},
      },
      findings,
    },
    pricing: {
      total_monthly_usd_min: estUsd * 0.9,
      total_monthly_usd_est: estUsd,
      total_monthly_usd_max: estUsd * 1.15,
      unpriced_node_ids: unpricedNodeIds,
    },
    markdown_report: "",
  };
}

test("(a) PASS with 0 findings", () => {
  const bundle = makeBundle({ guardrailPassed: true, estUsd: 85.0, findings: [] });
  const md = renderPrReviewComment({
    diagramPath: "fixtures/3tier.p2a.yaml",
    iacPath: "infra/main.tf",
    iacKind: "terraform",
    budgetUsd: 200,
    strictGuardrails: true,
    reviewBundle: bundle,
    guardrailsReport: bundle.review,
    driftReport: {
      policy: "manual_approval_merge",
      in_sync_count: 6,
      items: [],
      stale_candidates: [],
      requires_approval: false,
    },
  });

  assert.ok(md.startsWith(PR_COMMENT_MARKER));
  assert.match(md, /\*\*PASS\*\*/);
  assert.match(md, /\*\*100\/100\*\*/);
  assert.match(md, /\$85\.00\/mo vs \$200\.00\/mo — Within budget/);
  assert.match(md, /No open Well-Architected or guardrail findings\./);
  assert.match(md, /In Sync:\*\* 6/);
});

test("(b) BLOCKED guardrail and budget exceeded", () => {
  const findings = [
    {
      rule_id: "SEC-PUBLIC-DATABASE-001",
      pillar: "security",
      severity: "critical",
      status: "open",
      title: "RDS database is publicly accessible",
      affected_ids: ["rds_primary"],
    },
    {
      rule_id: "COST-BUDGET-EXCEEDED-001",
      pillar: "cost_optimization",
      severity: "high",
      status: "open",
      title: "Estimated monthly spend exceeds configured budget",
      affected_ids: ["doc-1"],
    },
  ];
  const bundle = makeBundle({
    guardrailPassed: false,
    estUsd: 450.0,
    findings,
    openCount: 2,
    blockingCount: 2,
  });

  const md = renderPrReviewComment({
    diagramPath: "arch/prod.p2a.yaml",
    iacPath: "infra/",
    iacKind: "terraform",
    budgetUsd: 300,
    strictGuardrails: true,
    reviewBundle: bundle,
    guardrailsReport: bundle.review,
  });

  assert.match(md, /\*\*BLOCKED\*\*/);
  assert.match(md, /\*\*60\/100\*\*/);
  assert.match(md, /\$450\.00\/mo vs \$300\.00\/mo — \*\*EXCEEDED\*\* by \$150\.00/);
  assert.match(md, /SEC-PUBLIC-DATABASE-001/);
  assert.match(md, /COST-BUDGET-EXCEEDED-001/);
});

test("(c) Drift items and stale_candidates present", () => {
  const bundle = makeBundle({ guardrailPassed: true, estUsd: 50 });
  const driftReport = {
    policy: "manual_approval_merge",
    in_sync_count: 4,
    requires_approval: true,
    stale_candidates: ["aws_sqs_queue.legacy_dlq", "aws_s3_bucket.archive"],
    items: [
      {
        identity_key: "aws_db_instance.orders",
        resource_type: "aws_db_instance",
        kind: "changed_in_source",
        stale_candidate: false,
        recommended_action: "Update diagram DB instance class",
      },
      {
        identity_key: "aws_sqs_queue.legacy_dlq",
        resource_type: "aws_sqs_queue",
        kind: "removed_from_source",
        stale_candidate: true,
        recommended_action: "Mark stale candidate for manual review",
      },
    ],
  };

  const md = renderPrReviewComment({
    diagramPath: "arch/app.p2a.yaml",
    iacPath: "terraform/app.tf",
    iacKind: "terraform",
    reviewBundle: bundle,
    driftReport,
  });

  assert.match(md, /Drift Items:\*\* 2/);
  assert.match(md, /Stale Candidates:\*\* 2/);
  assert.match(md, /Requires Approval:\*\* true/);
  assert.match(md, /aws\\_db\\_instance\.orders/);
  assert.match(md, /Stale Candidates \(Preserved — Manual Approval Required\)/);
  assert.match(md, /aws\\_sqs\\_queue\.legacy\\_dlq/);
  assert.match(md, /aws\\_s3\\_bucket\.archive/);
});

test("(d) Missing iac_path skips drift check gracefully", () => {
  const bundle = makeBundle({ guardrailPassed: true, estUsd: 42.25 });
  const md = renderPrReviewComment({
    diagramPath: "diagrams/only.p2a.yaml",
    iacPath: "",
    reviewBundle: bundle,
  });

  assert.match(md, /\*\*IaC Source:\*\* None \(diagram-only review\)/);
  assert.match(md, /IaC drift check skipped \(no `iac_path` provided\)\./);
});

test("(e) Secret redaction, Markdown/HTML sanitization, and path traversal rejection", () => {
  const fakeAwsKey = "AKIA" + "IOSFODNN7EXAMPLE";
  const fakeBearer = "Bearer " + "super-secret-jwt-token-value";
  const fakeKv = "aws_secret_access_key=" + "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
  const fakePem = "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA123456\n-----END RSA PRIVATE KEY-----";

  const redacted = redactSecrets(`${fakeAwsKey} ${fakeBearer} ${fakeKv}\n${fakePem}`);
  assert.equal(redacted.includes("IOSFODNN7EXAMPLE"), false);
  assert.equal(redacted.includes("super-secret-jwt-token-value"), false);
  assert.equal(redacted.includes("wJalrXUtnFEMI"), false);
  assert.equal(redacted.includes("MIIEowIBAAKCAQEA123456"), false);

  const sanitized = escapeMarkdown('<script>alert(1)</script> [phish](https://evil.test) | col\nnext');
  assert.equal(sanitized.includes("<script>"), false);
  assert.equal(sanitized.includes("\n"), false);
  assert.match(sanitized, /&lt;script&gt;/);
  assert.match(sanitized, /\\\[phish\\\]\\\(https:\/\/evil\.test\\\)/);
  assert.match(sanitized, /\\\| col next/);

  const bundle = makeBundle({
    guardrailPassed: false,
    estUsd: 10,
    findings: [
      {
        rule_id: "SEC-TEST-001",
        pillar: "security",
        severity: "high",
        status: "open",
        title: `Bad <img src=x> | ${fakeAwsKey}`,
        affected_ids: ["node_[evil]"],
      },
    ],
    openCount: 1,
    blockingCount: 1,
  });

  const md = renderPrReviewComment({
    diagramPath: `arch/${fakeBearer}.p2a.yaml`,
    reviewBundle: bundle,
  });
  assert.equal(md.includes("IOSFODNN7EXAMPLE"), false);
  assert.equal(md.includes("super-secret-jwt-token-value"), false);
  assert.equal(md.includes("<img"), false);

  const tmpWs = fs.mkdtempSync(path.join(os.tmpdir(), "p2a-pr-comment-test-"));
  try {
    assert.throws(() => assertConfinedPath("../outside.md", tmpWs), /Path traversal rejected/);
    assert.throws(() => assertConfinedPath("a/../../outside.md", tmpWs), /Path traversal rejected/);
    assert.throws(() => assertConfinedPath("bad\0path.md", tmpWs), /null byte/);
    assert.throws(() => assertConfinedPath(path.resolve(tmpWs, "..", "escape.md"), tmpWs), /escapes workspace/);

    const reviewPath = path.join(tmpWs, "review.json");
    fs.writeFileSync(reviewPath, JSON.stringify(bundle), "utf8");
    const outFile = main([
      "--workspace",
      tmpWs,
      "--diagram",
      "arch/sample.p2a.yaml",
      "--review-json",
      "review.json",
      "--out",
      "out/pr-comment.md",
    ]);
    assert.equal(outFile, path.join(tmpWs, "out", "pr-comment.md"));
    const written = fs.readFileSync(outFile, "utf8");
    assert.ok(written.startsWith(PR_COMMENT_MARKER));
    assert.equal(written.includes("IOSFODNN7EXAMPLE"), false);
  } finally {
    fs.rmSync(tmpWs, { recursive: true, force: true });
  }
});

test("(f) Underscore-adjacent secrets are redacted in redactSecrets and renderPrReviewComment", () => {
  const awsUnderscore = "node_" + "AKIA" + "1234567890ABCDEF";
  const ghpUnderscore = "id_" + "ghp_" + "AbCdEf1234567890GhIjKlMn";
  const skUnderscore = "key_" + "sk-proj-" + "AbCdEf1234567890GhIj";
  const benign = "disk-throughput-monitor-v2";

  const redacted = redactSecrets(`${awsUnderscore} ${ghpUnderscore} ${skUnderscore} ${benign}`);
  assert.equal(redacted.includes("1234567890ABCDEF"), false);
  assert.equal(redacted.includes("AbCdEf1234567890GhIjKlMn"), false);
  assert.equal(redacted.includes("AbCdEf1234567890GhIj"), false);
  assert.equal(redacted, `node_[REDACTED] id_[REDACTED] key_[REDACTED] ${benign}`);

  const bundle = makeBundle({
    guardrailPassed: false,
    estUsd: 25,
    unpricedNodeIds: [awsUnderscore, ghpUnderscore],
    findings: [
      {
        rule_id: "SEC-TEST-002",
        pillar: "security",
        severity: "high",
        status: "open",
        title: `Leaked ${skUnderscore}`,
        affected_ids: [awsUnderscore],
      },
    ],
    openCount: 1,
    blockingCount: 1,
  });

  const md = renderPrReviewComment({
    diagramPath: `arch/my_${"AKIA"}IOSFODNN7EXAMPLE.p2a.yaml`,
    reviewBundle: bundle,
  });

  assert.equal(md.includes("1234567890ABCDEF"), false);
  assert.equal(md.includes("AbCdEf1234567890GhIjKlMn"), false);
  assert.equal(md.includes("AbCdEf1234567890GhIj"), false);
  assert.equal(md.includes("IOSFODNN7EXAMPLE"), false);
  assert.match(md, /\\\[REDACTED\\\]/);
});
