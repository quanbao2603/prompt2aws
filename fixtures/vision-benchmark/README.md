# Vision Reconstruction Benchmark Fixtures (`u3-vision-bench`)

This directory contains offline, deterministic synthetic ground-truth benchmarks for evaluating Vision-to-`ArchitectureDocument` reconstruction quality using `p2a_ai::VisionBenchmarkScorer`.

## Included Synthetic Ground Truths

| File | Case ID | Focus |
|---|---|---|
| `synthetic-3tier.expected.json` | `synthetic-3tier` | Classic 3-tier AWS web app (`Users -> CloudFront -> WAF -> ALB -> EC2 -> RDS` + `S3` static origin) across `aws_cloud`, `vpc`, `public_subnet`, and `private_subnet`. |
| `synthetic-eda.expected.json` | `synthetic-eda` | Event-driven serverless pipeline (`Users -> API Gateway -> EventBridge -> SNS -> SQS -> Lambda -> DynamoDB`) grouped into `Order Ingestion` and `Async Workers` component groups. |
| `synthetic-discovery.expected.json` | `synthetic-discovery` | Multi-group workload discovery topology (`CloudFront`, `S3`, `WAF`, `AppSync`, `Cognito`, `Lambda`, `DynamoDB`, `Neptune`, `Fargate`, `ECS`, `ECR`, `AWS Config`) testing disambiguation of shared-slug nodes and directional edge sanity. |

## Scoring Metrics

`VisionBenchmarkScorer::score(&predicted, &ground_truth)` computes:

- **Containers (P/R/F1):** 1-to-1 greedy bipartite match by `ContainerKind` + normalized label/alias.
- **Nodes (P/R/F1):** 1-to-1 greedy bipartite match by normalized `catalog_ref.slug` (with AWS prefix & service alias normalization) + normalized label/subtitle/alias.
- **Directed Edges (P/R/F1):** 1-to-1 match on `(matched_source_node, matched_target_node)`.
- **Direction Warnings:** Emitted when a predicted edge reverses an expected directed edge OR when a passive storage/audit/config node (`dynamodb`, `s3`, `rds`, `aws-config`, etc.) originates a `one_way` edge toward compute/API (`appsync`, `fargate`, `ecs`, `lambda`, etc.).
- **Isolated Node Count:** Active-page nodes with zero incident edges.
- **Overall F1:** Mean of container, node, and edge F1 scores.

## Plan B3 Path (Real AWS Diagram Images)

These JSON ground truths are repository-committed and run 100% offline in `cargo test` with zero external API keys or binary image assets. To evaluate live Vision providers (Bedrock Converse / OpenAI / Anthropic / Gemini) under Plan B3:

1. Pair real AWS architecture PNG/WebP images with matching `VisionBenchmarkCase` `.expected.json` files outside or alongside this suite.
2. Run the 2-pass Vision reconstruction pipeline (`run_semantic_healing_with_progress`) with image attachments.
3. Pass the resulting `ArchitectureDocument` to `VisionBenchmarkScorer::score` to track F1 regressions, missing services (e.g., omitted ECR), isolated nodes, and edge-direction errors across prompt/model revisions.
