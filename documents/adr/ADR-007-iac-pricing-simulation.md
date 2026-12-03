# ADR-007: Offline Terraform Baseline (`p2a-iac`), AWS Cost Estimator & Pure Simulation (`p2a-simulation`)

- **Trạng thái:** Accepted (implemented in Phase 8A–8D)
- **Ngày:** 2026-12-03
- **Liên quan:** [phase-8-terraform-pricing-simulation.md](file:///d:/Project/prompt2aws/documents/plans/phase-8-terraform-pricing-simulation.md), `.agents/AGENTS.md` (§4, §8, §9, §12, §15.6)

---

## Các quyết định đã chốt (I1 & Ownership)

1. **Tách crate owner thuần WASM-clean:** `crates/p2a-iac` chịu trách nhiệm sinh Terraform HCL deterministic, `crates/p2a-simulation` chịu trách nhiệm mô phỏng discrete-event thuần Rust, và `p2a-application::pricing_service` cung cấp bộ ước lượng chi phí offline. Không nhồi Terraform hay Simulation vào `p2a-export`.
2. **Cấm tuyệt đối `terraform apply` / `terraform destroy` tự động:** `generate_terraform_bundle` luôn kiểm tra `p2a-validator`, quét plaintext secret qua `p2a_security::Redactor` (chặn `IAC_SECRET_HYGIENE_BLOCKED`), báo rõ `unmapped_ids`, gắn `IacProvenance` và đặt `requires_approval = true`.
3. **Ước tính chi phí offline trung thực:** Bảng giá snapshot `offline_snapshot:2026-12-01` phủ ~30 dịch vụ AWS cốt lõi, nhân hệ số theo region, tách rõ `unpriced_node_ids` và **tuyệt đối không ghi ngược chi phí vào `.p2a.yaml`**.
4. **Mô phỏng tất định, có trần cứng & chống treo vòng lặp:** `p2a-simulation` dùng `BinaryHeap<Reverse<SimEvent>>` + `xorshift64(seed)`, khóa cứng `max_events <= 500_000`, `MAX_HOP_DEPTH = 32`, `MAX_TRACE_SAMPLES = 100`, hỗ trợ `CancellationCheck` và trả đúng contract `p2a_schema::profiles::SimulationRun` (tài liệu gốc giữ nguyên `fingerprint_full`).

---

## Hệ quả kiến trúc

- Pure WASM bar mở rộng lên **11 pure crates** (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export --no-default-features`, `p2a-iac`, `p2a-simulation`, `p2a-ports`, `p2a-security`, `p2a-ai`, `p2a-application --no-default-features`).
