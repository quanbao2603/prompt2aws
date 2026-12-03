# ADR-006: Read-Only AWS Discovery, MiniStack Capability Matrix & Redacted Cloud Logs

- **Trạng thái:** Accepted (Automated Offline DoD verified in Phase 7A–7D)
- **Ngày:** 2026-12-03
- **Liên quan:** [phase-7-aws-discovery-ministack.md](file:///d:/Project/prompt2aws/documents/plans/phase-7-aws-discovery-ministack.md), `.agents/AGENTS.md` (§8, §12, §13.5, §15)

---

## Các quyết định đã chốt (C1)

1. **Read-only tuyệt đối & không lưu credential AWS:** `CloudDiscoveryPort` và `CloudLogsPort` chỉ thực thi truy vấn đọc, giới hạn `MAX_DISCOVERED_RESOURCES = 2_000`, `MAX_LOG_EVENTS = 200`, `MAX_LOG_BYTES = 256 KiB`. Không bao giờ ghi access key hoặc session token vào `.p2a.yaml`, SQLite hay fixture.
2. **Capability Matrix trung thực tách bạch AWS Live vs MiniStack:** `aws_live_capabilities()` và `ministack_capabilities()` là hai bảng riêng biệt. MiniStack chỉ bật `can_discover` cho các dịch vụ thực sự hỗ trợ local (`vpc`, `subnet`, `ec2`, `lambda`, `s3`, `dynamodb`, `sqs`, `sns`) và trả lỗi có cấu trúc `UnsupportedCapability` cho `cloudfront`, `aurora`, `neptune`, `ecs`, `fargate`, `alb`, `rds`.
3. **Pure 4-level Mapper & Merge bảo toàn `layout_overrides`:** `map_discovered_graph_to_document` và `merge_discovered_into_existing` nằm trong `p2a-application` (thuần Rust, WASM-clean), ánh xạ 4 cấp `AwsCloud → Region → VPC → Public/Private Subnet → Service Nodes`, ghép định danh theo `aws_ref.arn`/`resource_id` để giữ nguyên 100% tọa độ ghim tay và ghi nhận `stale_candidates` thay vì tự xóa node.
4. **Loopback SSRF guard cho MiniStack & Redaction cho Cloud Logs:** `MiniStackDiscoveryAdapter` chặn mọi URL ngoài `127.0.0.1`/`localhost` (tắt redirect). `CloudDiscoveryService::read_logs` lọc 100% log events qua `p2a_security::Redactor` trước khi trả về.
5. **Tách Automated Offline DoD với Manual Live Verification:** Toàn bộ test và quality gate chạy 100% offline không cần tài khoản AWS.
