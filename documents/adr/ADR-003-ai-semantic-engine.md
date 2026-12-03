# ADR-003: AI Semantic Engine, BYOK Security & Edit Gate (`p2a-ports`, `p2a-security`, `p2a-ai`, `p2a-adapters`)

- **Trạng thái:** Accepted (implemented in Phase 4A–4D)
- **Ngày:** 2026-12-03
- **Liên quan:** [phase-4-ai-semantic-engine.md](file:///d:/Project/prompt2aws/documents/plans/phase-4-ai-semantic-engine.md), `.agents/AGENTS.md` (§3, §4, §5.3–5.4, §7, §15, §16.0)

---

## Bối cảnh

Để người dùng sinh kiến trúc mới (`generate`) hoặc sửa kiến trúc hiện có (`edit`) bằng ngôn ngữ tự nhiên mà **không đánh mất tọa độ ghim tay (`layout_overrides`)**, **không rò rỉ API key/secret**, và **không bao giờ tự commit kiến trúc sai luật AWS**, hệ thống cần tách rạch ròi 4 lớp theo Hexagonal Architecture: ports thuần, bảo mật BYOK/redaction, lõi semantic AI thuần WASM, và các adapter provider bất đồng bộ.

---

## Các quyết định đã chốt

| Mã | Quyết định | Lý do & Hệ quả |
| :--- | :--- | :--- |
| **A1** | **`p2a-ports` & `p2a-ai` thuần Rust (0 Tokio/HTTP/OS); `p2a-adapters` dùng `reqwest` (`rustls-tls`) + `tokio`** | `p2a-ports` định nghĩa `BoxFuture` + `CancellationCheck` thuần nên `p2a-ports`, `p2a-security`, `p2a-ai` và `p2a-application` đều biên dịch sạch `wasm32-unknown-unknown`. Mọi adapter mạng nằm gói gọn trong `p2a-adapters` và chỉ được lắp tại composition root (`apps/prompt2aws-cli/src/composition.rs`). |
| **A2** | **Vòng self-healing giới hạn cứng `1..=5` (mặc định `3`) + tường lửa `parse_ai_wire_response`** | Mọi output LLM đều bị chặn tuyệt đối nếu chứa `x/y/w/h/waypoints/layout_overrides/raw_xml/<mxCell>`. Lỗi schema/AWS chỉ gửi lại danh sách `ValidationIssue` ngắn gọn (tối đa 12 lỗi). Hết vòng vẫn lỗi → trả `SemanticHealStatus::ValidationFailed` và không bao giờ commit. |
| **BYOK & Redaction** | **`SecretString` zeroize-on-drop + `Redactor` tuyến tính chống ReDoS + `OutboundNetPolicy`** | `SecretString` luôn in `[REDACTED]` ở `Debug`/`Display` và không `Serialize`. `Redactor` che AKIA/ASIA, JWT, Bearer, PEM, `sk-*`, `AIza*`, password/token trước khi gửi AI hoặc ghi log lỗi. `OutboundNetPolicy` chặn mọi SSRF (`169.254.169.254`, IP nội bộ, userinfo, non-HTTPS) và chỉ mở loopback cho `OllamaAdapter`. |
| **Edit Gate & Approval Token** | **Mọi commit đi qua `AiArchitectureService::commit_proposal` kiểm tra revision, `topology_fingerprint` và `ApprovalToken`** | `ProposalProvenance` bind `proposal_id`, `document_id`, `page_id`, `base_document_revision`, `base_topology_fingerprint`, `provider_id`, `model_id`, `expires_at_epoch_secs` và `nonce`. Nếu tài liệu đã bị sửa đồng thời → trả `EditGateConflict`, không merge destructive âm thầm. `--yes` chỉ cấp token xác nhận cho CLI user, không bypass Edit Gate hay validation. |

---

## Hệ quả kiến trúc

- Đã mở rộng pure WASM bar lên **9 pure crates** (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export --no-default-features`, `p2a-ports`, `p2a-security`, `p2a-ai`, `p2a-application --no-default-features`).
- Đường chạy offline (`MockAiAdapter`, `OllamaAdapter` loopback) hoạt động 100% không cần khóa API cloud.
