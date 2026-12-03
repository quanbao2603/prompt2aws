# Kế hoạch triển khai Giai đoạn 8: Terraform Baseline, AWS Pricing & Local Simulation

- **Trạng thái:** **HOÀN TẤT & ĐÃ XÁC MINH** (Phase 8A–8D đã triển khai đầy đủ; `p2a-iac` map 26 AWS Terraform resources từ Golden #1 + secret hygiene, `pricing_service` offline snapshot \$580/tháng trên Golden #1, `p2a-simulation` cycle-safe deterministic, CLI `terraform`/`price`/`simulate`, 11 pure crates WASM, `fmt`, `clippy -D warnings`, tests, `audit`, `deny` và ADR-007 đều PASS ngày 2026-12-03).
- **Revision:** `phase-8-review.1` (implemented; ADR-007 accepted).
- **Ngày soạn:** 2026-12-02.
- **Phạm vi:** Hoàn thiện 3 năng lực Cloud Workbench cốt lõi kế thừa và nâng cấp từ `OpenArchFlow` nhưng trên nền Rust Hexagonal an toàn: (1) **Sinh mã Terraform HCL baseline** có kiểm soát plan/approval (`GenerateTerraform`), (2) **Ước tính chi phí AWS** kết hợp bảng giá offline baseline + online pricing port (`EstimateArchitectureCost`), và (3) **Mô phỏng kiến trúc local có giới hạn** lưu kết quả ngoài tài liệu qua `SimulationRun` (`SimulateArchitecture`).

### 0.1. Chốt bổ sung sau rà soát

1. Chọn owner riêng `crates/p2a-iac` cho Terraform và `crates/p2a-simulation` cho pure simulation; `p2a-export` chỉ giữ projection/export format.
2. Phase 8A/8B offline/8C pure có thể triển khai sau Phase 5; Phase 7 chỉ bắt buộc cho online pricing, MiniStack hybrid và discovery-aware bindings.
3. Terraform output phải có provenance: document revision/full fingerprint, catalog/rules hash, generator version, mapping warnings và atomic bundle write/rollback.
4. Pricing snapshot phải có currency, region, effective date, source/hash, TTL/freshness và confidence; online result không được âm thầm ghi đè offline baseline.
5. Simulation run phải có bounded trace/metrics, status terminal (`succeeded`, `cancelled`, `timeout`, `limit_exceeded`, `failed`), engine version/seed/fingerprint và retention policy.
- **Phụ thuộc đầu vào:** Bước 0–7 phải có artifact gate đã xác minh. Trong `p2a-schema` đã có sẵn đầy đủ contract slots: `IacProfileConfig`, `NodeIacSlot`, `ContainerIacSlot`, `CuratedServiceRule.terraform_resource`, `PricingProfileConfig`, `NodePricingSlot`, `SimulationProfileConfig`, `SimulationMode`, `NodeSimProfile`, `EdgeSimAction`, `SimulationRun`.
- **Tài liệu tuân thủ:** `.agents/AGENTS.md` (§4, §8, §9 local-first, §12 giới hạn simulation & không retry deploy, §13.4, §15.6, §18 cấm tự `terraform apply`).

---

## 1. Bất biến an toàn & Local-first

1. **Tuyệt đối không tự gọi `terraform apply` hoặc `terraform destroy` (`AGENTS.md` §8 & §18):**
   - `GenerateTerraform` chỉ sinh bộ file HCL (`main.tf`, `variables.tf`, `outputs.tf`, `providers.tf`) dạng preview/artifact có kiểm tra trước bởi `p2a-validator`.
   - Mọi lệnh thực thi `terraform plan` (nếu người dùng cài CLI Terraform local và bật opt-in) chỉ chạy chế độ chỉ đọc có timeout; `apply`/`destroy` **bị khóa mặc định** và luôn yêu cầu quy trình approval tách biệt, audit đầy đủ, không retry tự động.
2. **Local-first hoàn toàn cho cả 3 năng lực (`AGENTS.md` §9):**
   - Sinh Terraform baseline: **100% offline** (pure Rust HCL generator).
   - Ước tính chi phí: có **bảng giá tham khảo offline (snapshot kèm ngày cập nhật & cảnh báo ước lượng)** và chế độ `online-optional` gọi `CloudPricingPort` (AWS Price List API) khi có mạng.
   - Mô phỏng kiến trúc (`SimulationMode::Pure`): **100% offline**, tất định theo `seed: u64`, chạy hoàn toàn trong bộ nhớ Rust.
3. **Kết quả runtime KHÔNG ghi vào `.p2a.yaml` (`schema-dsl-spec.md` §7):**
   - `SimulationRun` (traces, latencies, error counts, queue depths) và `PricingEstimateReport` là runtime artifact lưu trong SQLite `runtime_runs` (của `p2a-persistence`), tuyệt đối không ghi ngược vào file `.p2a.yaml` (đã bị `FORBIDDEN_RUNTIME_METRIC_KEYS` trong `p2a-schema` chặn).
4. **Giới hạn tài nguyên chặt cho Simulation (`AGENTS.md` §12):**
   - Trần bắt buộc: `max_events` (mặc định `50_000`, trần cứng `500_000`), `timeout_ms` (mặc định `5_000 ms`, trần cứng `30_000 ms`), `max_queue_memory`, `max_concurrency`, và hỗ trợ `CancellationToken`. Không bao giờ treo CPU/RAM trên đồ thị có vòng lặp traffic!

---

## 2. Thiết kế chi tiết 3 Phân hệ

### 2.1. Phân hệ IaC — Terraform Baseline Generator (`crates/p2a-iac`)

**Quyết định ownership:** dùng crate `p2a-iac` riêng, chỉ phụ thuộc `p2a-schema` + catalog contract. Không đặt Terraform trong `p2a-export`, để `p2a-export` không trở thành crate chứa mọi projection/runtime.

- **Đầu vào:** `ArchitectureDocument` (đã pass `p2a-validator`, 0 blocking error) + `CatalogRegistry` (`CuratedServiceRule.terraform_resource`).
- **Sinh HCL deterministic:**
  - `providers.tf`: `terraform { required_version ... }`, `provider "aws" { region = var.aws_region }`.
  - `variables.tf`: `aws_region`, `project_name`, cộng các `profiles.iac.variables`.
  - `main.tf`:
    - Container `vpc` → `aws_vpc`, `public_subnet`/`private_subnet` → `aws_subnet` gắn `vpc_id = aws_vpc.<id>.id`, `security_group` → `aws_security_group`.
    - Node có `terraform_resource` (vd: `aws_s3_bucket`, `aws_lambda_function`, `aws_dynamodb_table`, `aws_db_instance`, `aws_ecs_cluster`, `aws_sqs_queue`, `aws_cloudfront_distribution`...) → sinh block resource hợp lệ kèm `depends_on` suy ra từ cạnh có `iac_dependency == Some(true)` và `custom_args` từ `NodeIacSlot`.
    - Mọi node chưa có template Terraform → phát `IacWarning::UnsupportedResource` (không sinh HCL lỗi cú pháp hay âm thầm bỏ qua).
    - **Kiểm tra vệ sinh secret:** chặn ghi plaintext secret vào `custom_args`/`variables` trước khi xuất.
  - `outputs.tf`: xuất ID/ARN cơ bản.
- **Đầu ra:** `TerraformBundle { files: BTreeMap<String, String>, mapped_resources, unmapped_ids, warnings, requires_approval: true }` kèm `document_revision`, fingerprints, catalog/rules hash, generator version và atomic-write/rollback metadata.

### 2.2. Phân hệ Pricing — `CloudPricingPort` & Cost Estimator
- **Port trong `p2a-ports`:** `CloudPricingPort::quote(req: PricingQuoteRequest, cancel) -> Result<PricingQuote, PortError>`.
- **Adapter offline (`OfflineBaselinePricingAdapter`):** Bảng đơn giá tham khảo cho ~30 dịch vụ AWS cốt lõi theo region (EC2, Fargate, Lambda, S3, DynamoDB, RDS, Aurora, Neptune, OpenSearch, CloudFront, NAT Gateway, ALB, SQS, SNS, ElastiCache...), ghi rõ `price_source = "offline_snapshot:<date>"` và độ tin cậy `Estimated`.
- **Adapter online (`AwsPriceListAdapter`, opt-in):** Tra cứu giá theo SKU/region qua HTTPS allowlist có cache local + timeout.
- **Báo cáo chi phí (`PricingReport`):** Chi tiết theo từng node (`monthly_usd_min`, `monthly_usd_est`, `monthly_usd_max`, giả định usage từ `NodePricingSlot`), tổng theo container/VPC, danh sách node chưa có dữ liệu giá (`unpriced_node_ids`).

### 2.3. Phân hệ Simulation — Bounded Discrete-Event Engine (`crates/p2a-simulation`)

**Quyết định ownership:** dùng crate `p2a-simulation` riêng, pure/WASM-compatible; MiniStack hybrid nằm ở adapter/application, không kéo AWS SDK vào engine.
- **Thuần Rust, WASM-compatible, xác định theo `seed: u64`:**
  - Dùng hàng đợi ưu tiên sự kiện `BinaryHeap<Reverse<SimEvent>>` + PRNG `xorshift64` theo `seed` (tái chạy cùng seed ra cùng kết quả!).
  - Đọc `SimulationProfileConfig`, `NodeSimProfile` (`latency_ms`, `failure_rate_pct`, `concurrency_limit`, `cache_hit_rate_pct`, `queue_max_depth`, `cold_start_enabled`, `requests_per_second`, `endpoints`), và `EdgeSimAction` (`Read | Write | Trigger`).
  - Xử lý đồ thị có vòng lặp bằng giới hạn `max_hop_depth = 32` và trần `max_events` + `timeout_ms` + `should_cancel`.
  - Xuất kết quả đúng chuẩn `p2a_schema::profiles::SimulationRun` (`run_id`, `document_revision`, `mode`, `status`, `metrics`: p50/p95/p99 latency, throughput, error rate, throttles, cache hit rate, bottleneck node IDs, và `traces` giới hạn mẫu).
  - Chế độ `SimulationMode::MinistackHybrid` (tùy chọn khi MiniStack đang bật): đối chiếu khả năng thực thi thực tế qua `MiniStack` và báo rõ capability thiếu nếu có.

---

## 3. Tích hợp `p2a-application`, Persistence & Cửa vào

- **Use cases mới trong `p2a-application`:**
  - `GenerateTerraform` (validate → sinh HCL bundle → yêu cầu approval trước khi ghi file ra thư mục đích).
  - `EstimateCost` (chạy offline hoặc online pricing → lưu `PricingReport` vào `runtime_runs`).
  - `SimulateArchitecture` (validate → chạy discrete-event engine có trần thời gian/sự kiện → lưu `SimulationRun` vào SQLite `runtime_runs` → stream tiến độ qua SSE cho UI).
- **CLI:**
  - `prompt2aws terraform generate <file> --out <dir> [--dry-run] [--yes]`
  - `prompt2aws price <file> [--region us-east-1] [--online] [--json]`
  - `prompt2aws simulate <file> [--seed 42] [--max-events 10000] [--timeout-ms 5000] [--json]`
- **Web Canvas (`frontend/web`):** Tab **Terraform** (xem diff từng file `.tf`, copy/export), tab **Cost** (bảng chi phí theo node/container + biểu đồ breakdown), tab **Simulate** (nút Run/Cancel, heatmap bottleneck trên Canvas, p50/p95/p99 & trace viewer).
- **MCP:** Tools `p2a_generate_terraform_preview`, `p2a_estimate_cost`, `p2a_simulate_architecture` (tất cả read-only/preview hoặc `requires_approval`).

---

## 4. Chặng triển khai (8A → 8D) & Kế hoạch Test

### Gate xuyên suốt của Bước 8

Terraform/pricing/simulation artifacts phải chứa provenance và không làm dirty canonical document. Test bắt buộc gồm atomic output/rollback, HCL escaping/injection, pricing freshness/hash, runtime-run retention, cancellation/timeout/limit status, deterministic native/WASM và approval token bind fingerprint/revision.

| Chặng | Nội dung | Điều kiện hoàn tất (DoD) |
| :--- | :--- | :--- |
| **8A** | Terraform HCL generator thuần Rust + `GenerateTerraform` use case + secret hygiene guard | Golden Fixture #1 sinh `main.tf`/`variables.tf`/`outputs.tf` deterministic, không chứa secret, báo rõ `unmapped_ids`; test `terraform validate` (nếu binary có trên máy) hoặc parser HCL test |
| **8B** | `CloudPricingPort`, `OfflineBaselinePricingAdapter`, `EstimateCost` use case | Test ước tính chi phí Golden #1 offline 100%, minh bạch `unpriced_node_ids`, không ghi giá vào `.p2a.yaml` |
| **8C** | Discrete-event simulation engine thuần Rust (seeded, bounded `max_events`/`timeout_ms`/`cancel`) + `SimulateArchitecture` + lưu `SimulationRun` vào SQLite | Test tính xác định theo seed, test dừng an toàn trên đồ thị có chu trình (không treo), test hủy (`Cancelled`), test p95 latency tăng khi bật `failure_rate_pct` / `concurrency_limit` |
| **8D** | Nối CLI, Web Server, Frontend tabs (Terraform/Cost/Simulate), MCP tools, ADR-007, Quality Gates | Toàn bộ `fmt`, `clippy -D warnings`, `test --workspace --all-features`, WASM pure crates, frontend tests, `audit`, `deny` PASS |

---

## 5. Tiêu chí nghiệm thu (AGENTS §8, §9, §12)
- [x] Không tồn tại bất kỳ đường code nào tự gọi `terraform apply` / `terraform destroy`.
- [x] Cả 3 chức năng Terraform baseline, Pricing baseline và Pure Simulation chạy 100% offline không cần Internet/Docker/AWS.
- [x] Simulation trên đồ thị có vòng lặp kết thúc sạch đúng giới hạn `max_events` / `MAX_HOP_DEPTH`, trả `SimulationRun` hợp lệ, không rò rỉ bộ nhớ.
- [x] `.p2a.yaml` sau khi chạy pricing/simulation/terraform vẫn giữ nguyên `fingerprint_full` (0 dữ liệu runtime bị ghi lậu vào file kiến trúc).
