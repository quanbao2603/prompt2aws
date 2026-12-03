# Kế hoạch triển khai Giai đoạn 7: AWS Discovery, MiniStack & Cloud Logs

- **Trạng thái:** **HOÀN TẤT AUTOMATED OFFLINE DoD & ĐÃ XÁC MINH** (Phase 7A–7D đã triển khai đầy đủ không cần credential AWS; `fmt`, `clippy -D warnings`, offline mapper/contract/MiniStack/log-redaction tests, WASM 9 pure crates, `cargo audit`, `cargo deny check` và ADR-006 đều PASS ngày 2026-12-03; mục 4.2 Manual Live Verification là tùy chọn khi người dùng có tài khoản AWS).
- **Revision:** `phase-7-review.1` (implemented; ADR-006 accepted).
- **Ngày soạn:** 2026-12-02.
- **Phạm vi:** Quét tài nguyên AWS thật hoặc MiniStack local (chỉ đọc — read-only) để sinh/đối chiếu kiến trúc canonical (`DiscoverAwsResources`) và đọc log dịch vụ cơ bản (`ReadCloudLogs`) theo **Capability Matrix tường minh**, tuân thủ tuyệt đối cổng Preview + Approval trước khi nhập vào tài liệu đang có.

### 0.1. Chốt bổ sung sau rà soát

1. Discovery result phải có `scan_id`, target/provider/region/account alias, catalog content hash, document revision, capability snapshot và timestamp; không lưu credential.
2. Merge identity phải có policy khi ARN/resource ID đổi, resource bị xóa, duplicate resource hoặc cross-region; không tự xóa node chỉ vì lần scan hiện tại không thấy.
3. AWS SDK feature phải được tách khỏi pure mapper/application core; mock wire fixtures phải bao phủ pagination, throttling, AccessDenied, partial service failure và retry/cancellation.
4. Logs phải có retention/max events/max bytes, redaction trước persistence/response và không trả stream vô hạn qua CLI/MCP.
5. MiniStack endpoint allowlist phải chặn DNS rebinding/redirect ngoài loopback; capability matrix phải được version/provenance.
6. Discovery preview không được gọi layout/export trên dữ liệu chưa qua catalog/schema validation; unsupported/unknown resources phải giữ opaque/unknown binding và warning.
- **Phụ thuộc đầu vào:** Bước 0–6 phải có artifact gate đã xác minh. Trong `p2a-schema` đã có sẵn `CapabilityMatrix`, `AwsResourceRef`, `AwsRefSource` (`manual | aws_discovery | ministack`), `MiniStackProfileConfig`.
- **Tài liệu tuân thủ:** `.agents/AGENTS.md` (§3, §4 `p2a-ports`/`p2a-adapters`, §8 AWS-first & capability rules, §12 timeout/cancellation, §13.5 contract test AWS/MiniStack, §15 bảo mật).

---

## 1. Bất biến nghiệp vụ & Bảo mật Cloud

1. **Read-only tuyệt đối cho Discovery & Logs:** Adapter discovery và logs chỉ gọi API `Describe*` / `List*` / `Get*` / `FilterLogEvents`. Không bao giờ thay đổi hạ tầng trong quá trình quét.
2. **Capability Matrix trung thực (`AGENTS.md` §8):**
   - AWS thật và MiniStack dùng chung port `CloudDiscoveryPort` / `CloudLogsPort`, nhưng **tuyệt đối không giả định MiniStack hỗ trợ toàn bộ capability của AWS thật**.
   - Nếu một dịch vụ không có `can_discover = true` hoặc MiniStack không hỗ trợ → trả lỗi có cấu trúc `PortError::UnsupportedCapability { provider, service, capability }`, không im lặng bỏ qua hay giả vờ thành công.
3. **Không tự ghi đè tài liệu (`AGENTS.md` §8):**
   - `DiscoverAwsResources` trả về `DiscoveryPreview` gồm: `scan_id`, target/provider/region/account alias, catalog/capability provenance, topology phát hiện được, diff với tài liệu hiện tại (nếu merge), danh sách tài nguyên không nhận diện được, stale/deleted candidates và `requires_approval = true`.
   - Khi merge vào tài liệu đã có `layout_overrides`, ghép theo `aws_ref.arn` / `aws_ref.resource_id` để **giữ nguyên ổn định ID và tọa độ người dùng đã ghim**.
4. **An toàn credential & endpoint (`AGENTS.md` §7.3 & §15):**
   - AWS thật dùng chuỗi credential chuẩn của OS/AWS SDK (profile/SSO/env/keyring), **không bao giờ lưu access key hay session token trong `.p2a.yaml` hoặc SQLite**.
   - MiniStack endpoint phải được cấu hình tường minh (`MiniStackProfileConfig`), mặc định chỉ cho phép `127.0.0.1` / `localhost` (chống SSRF); không tự động bật Docker socket mặc định (`AGENTS.md` §15.10).
5. **Giới hạn tài nguyên (`AGENTS.md` §12):** Mọi API call có timeout (`20s`/page, tổng scan ≤ `120s`), hỗ trợ `CancellationToken`, giới hạn tối đa `max_discovered_resources = 2_000` để tránh tài khoản AWS quá lớn gây OOM.

---

## 2. Thiết kế Ports, Adapters & Use Cases

### 2.1. Bổ sung vào `crates/p2a-ports`
- `CloudDiscoveryPort`:
  - `fn provider_kind(&self) -> CloudTargetKind` (`AwsLive | MiniStack | Mock`).
  - `fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix>` (khóa theo `catalog.entry_id`).
  - `async fn discover(&self, req: DiscoveryRequest, cancel: CancellationToken) -> Result<DiscoveredGraph, PortError>`.
- `CloudLogsPort`:
  - `async fn query_logs(&self, req: LogQueryRequest, cancel: CancellationToken) -> Result<LogQueryResponse, PortError>`.

### 2.2. Mở rộng `crates/p2a-adapters` (sau feature flags `aws-sdk` và `ministack`)
```text
crates/p2a-adapters/src/cloud/
├── mod.rs
├── capabilities.rs     # Bảng CapabilityMatrix riêng cho AwsLive vs MiniStack (đối chiếu rules.curated.yaml)
├── aws_discovery.rs    # #[cfg(feature = "aws-sdk")] Quét dịch vụ cốt lõi theo từng region:
│                       #   VPC, Subnets (public/private theo route table IGW), Security Groups,
│                       #   EC2, ALB/NLB, RDS/Aurora, Lambda, S3, DynamoDB, SQS, SNS, ECS/Fargate, CloudFront (us-east-1)
├── aws_logs.rs         # #[cfg(feature = "aws-sdk")] Đọc CloudWatch Logs (giới hạn max_events=200, redact secret trước khi trả)
├── ministack.rs        # Adapter MiniStack local dùng chung AWS protocol với endpoint override + capability matrix thu hẹp
├── mapper.rs           # Thuần Rust: ánh xạ DiscoveredGraph -> Topology canonical (containers phân cấp Cloud->Region->VPC->Subnet + nodes + inferred edges + AwsResourceRef)
└── mock_cloud.rs       # MockCloudDiscoveryAdapter & MockCloudLogsAdapter cho CI offline
```
- **Lưu ý quan trọng về `mapper.rs`:** Logic suy luận phân cấp (`VPC → Public/Private Subnet → EC2/RDS/Lambda`) và nối cạnh (ví dụ: ALB target group → EC2/ECS, Lambda event source → SQS/DynamoDB, route table → NAT/IGW) đặt ở tầng thuần, tách khỏi AWS SDK để unit test 100% offline không cần tài khoản AWS.

### 2.3. Use case trong `crates/p2a-application`
- `DiscoverAwsResources`:
  1. Kiểm tra `capabilities()` của adapter trước khi gọi các dịch vụ được yêu cầu.
  2. Gọi `CloudDiscoveryPort::discover(...)` (có timeout & cancellation).
  3. Chạy `mapper` → chuẩn hóa → chạy `p2a-validator` → chạy `p2a-layout` preview.
  4. So sánh với tài liệu đích (nếu đang mở) → trả `DiscoveryPreview { proposed_doc, diff, warnings, unsupported_services, requires_approval: true }`.
  5. Chỉ commit vào `DocumentRepository` + `VersionRepository` + `AuditLogPort` khi user duyệt.
- `ReadCloudLogs`: kiểm tra `can_read_logs`, truy vấn bounded events, chạy qua `p2a-security::Redactor` trước khi trả cho CLI/UI/MCP.

### 2.4. Tích hợp 3 cửa vào (CLI, Web Server, MCP)
- **CLI:** `prompt2aws discover --target <aws|ministack|mock> --region <region> [--profile <name>] [--services vpc,ec2,rds,s3,lambda] [--out <file.p2a.yaml>] [--dry-run] [--yes]`.
- **Web Server / Canvas:** Nút **Discover AWS / MiniStack** mở modal chọn target/region/services → hiển thị capability matrix rõ dịch vụ nào hỗ trợ/không hỗ trợ → xem Preview + Diff → bấm **Approve & Import**.
- **MCP:** Tool `p2a_discover_aws_preview` (chỉ trả preview + `requires_approval`, không tự ghi đè).

---

## 3. Chặng triển khai (7A → 7D) & Kế hoạch Test

### Gate xuyên suốt của Bước 7

Mỗi discovery/merge/log artifact phải có provenance, bounded size, capability snapshot, redaction status và rollback/approval status. Contract tests phải dùng mock responses có pagination/partial failure/throttle; không dùng tài khoản AWS thật làm bằng chứng duy nhất.

| Chặng | Nội dung | Điều kiện hoàn tất (DoD) |
| :--- | :--- | :--- |
| **7A** | Ports (`CloudDiscoveryPort`, `CloudLogsPort`), `capabilities.rs` (AWS vs MiniStack matrix), `mapper.rs` thuần Rust + `MockCloudDiscoveryAdapter` | Unit tests offline: map đúng 4 cấp `AwsCloud → Region → VPC → Subnet → Nodes`, suy luận đúng public vs private subnet, bảo toàn `layout_overrides` khi re-discover |
| **7B** | Use cases `DiscoverAwsResources` & `ReadCloudLogs` trong `p2a-application`, kiểm soát capability & approval policy | Test xác nhận MiniStack trả `UnsupportedCapability` cho dịch vụ không hỗ trợ; test discovery preview không tự commit |
| **7C** | Adapters `aws_discovery.rs`, `aws_logs.rs`, `ministack.rs` (feature-gated `aws-sdk`) + redaction log + timeout/cancellation | Contract tests với mock HTTP/wire response cho AWS & MiniStack; kiểm tra `cargo deny` & `cargo audit` với `aws-sdk-*` |
| **7D** | Nối CLI `discover`, Web UI Discovery/Logs modal, MCP `p2a_discover_aws_preview`, ADR-006, Quality Gates | Toàn bộ `fmt`, `clippy -D warnings`, `test --workspace --all-features`, WASM pure crates (không kéo `aws-sdk` vào pure crates!), `audit`, `deny` PASS |

---

## 4. Tiêu chí nghiệm thu (AGENTS §8 & §13.5)

> **Nguyên tắc tách bạch kiểm thử:** Mã nguồn `prompt2aws` **không bao giờ chứa, lưu hay yêu cầu credential AWS** để biên dịch, chạy test hoặc hoàn tất Bước 7. Việc nghiệm thu được tách làm 2 tầng rõ ràng:

### 4.1. Automated DoD (Bắt buộc — đội AI tự hoàn thành 100% offline, không cần tài khoản AWS)
- [x] Capability matrix của AWS thật và MiniStack tách biệt rõ và có contract test xác minh `UnsupportedCapability` cho các dịch vụ MiniStack không hỗ trợ.
- [x] Unit tests cho pure 4-level mapper xác minh ánh xạ 4 cấp (`AwsCloud → Region → VPC → Public/Private Subnet → Nodes`), suy luận cạnh, và bảo toàn `layout_overrides` khi re-discover.
- [x] Wire/Mock contract tests xác minh timeout, cancellation, giới hạn `max_discovered_resources`, loopback SSRF guard cho MiniStack, và `p2a-security::Redactor` lọc sạch secret trong logs.
- [x] Pure crates (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-application`, `p2a-export --no-default-features`, `p2a-ports`, `p2a-security`, `p2a-ai`) **không kéo** `aws-sdk-*` và biên dịch sạch `--target wasm32-unknown-unknown`.
- [x] Toàn bộ quality gate (`cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test`, `cargo audit`, `cargo deny check`) PASS.

### 4.2. Manual Live Verification (Tùy chọn — người dùng tự chạy khi có tài khoản AWS, KHÔNG chặn việc chốt Bước 7)
- [ ] *(Tùy chọn)* Người dùng tự đăng nhập AWS CLI/SSO trên máy cá nhân và chạy `prompt2aws discover --target aws --region <region> --dry-run` để kiểm chứng thực tế chỉ đọc trên tài khoản thật.
- [ ] *(Tùy chọn)* Chạy smoke test với MiniStack local đang bật để kiểm tra luồng discovery & logs thực tế.
