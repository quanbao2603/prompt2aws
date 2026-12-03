# Kế hoạch triển khai Giai đoạn 4: AI Semantic Engine (`p2a-ports`, `p2a-security`, `p2a-ai`, `p2a-adapters`)

- **Trạng thái:** **HOÀN TẤT & ĐÃ XÁC MINH** (Phase 4A–4D đã triển khai đầy đủ; 67/67 tests workspace, `fmt`, `clippy -D warnings`, WASM 9 pure crates, `cargo audit`, `cargo deny check`, CLI `generate`/`edit` mock E2E và ADR-003 đều PASS ngày 2026-12-03).
- **Revision:** `phase-4-review.1` (implemented; ADR-003 accepted).
- **Ngày soạn:** 2026-12-02.
- **Phạm vi:** Xây dựng lớp cổng (`p2a-ports`), bảo mật BYOK/redaction (`p2a-security`), lõi prompt/patch/self-healing thuần (`p2a-ai`), các adapter nhà cung cấp AI (`p2a-adapters`: OpenAI, Gemini, AWS Bedrock, Ollama + Mock adapter cho test), use case `GenerateTopology` & `PatchTopology` trong `p2a-application`, và lệnh CLI `prompt2aws generate` / `prompt2aws edit`.

### 0.1. Chốt bổ sung sau rà soát

1. Provider adapter không được nhận raw `ArchitectureDocument` nếu không cần; application xây `AiWireRequest` đã redacted và giới hạn context.
2. `ProposalId` phải bind với document ID, page ID, base topology/full fingerprint, provider/model, request ID, expiry và nonce; `--yes` không bỏ qua Edit Gate hoặc policy.
3. Retry/self-healing phải phân biệt provider retryable với validation retryable; không retry prompt injection/invalid schema vô hạn.
4. Provider/model capability phải được ghi vào proposal/audit: structured JSON, vision, tool call, max bytes/tokens, data residency/online state.
5. Mock adapter là đường offline chính; không làm AI cloud thành dependency để chạy validate/layout/local core.
- **Phụ thuộc đầu vào:** Bước 0–3 phải có artifact gate đã xác minh. Đã có sẵn tường lửa wire contract `AiWireRequest`, `build_ai_wire_request`, `parse_ai_wire_response`, `apply_topology_patch` (Edit Gate) trong `p2a-schema`; provider/adapter vẫn phải chạy qua mock/offline contract test.
- **Tài liệu tuân thủ:** `.agents/AGENTS.md` (§3, §4 `p2a-ai`/`p2a-ports`/`p2a-security`/`p2a-adapters`, §5.3–5.4, §7, §11, §12, §15, §18).

---

## 1. Bất biến không được vi phạm

1. **AI chỉ là trợ lý ngữ nghĩa, không phải authority:** Mọi phản hồi AI **bắt buộc** đi qua `p2a_schema::parse_ai_wire_response()` (chặn tuyệt đối `x, y, w, h, waypoints, source_port, target_port, layout_overrides, raw_xml, <mxCell`).
2. **Edit Gate chống ghi đè destructive (`AGENTS.md` §5.4):** Trước khi apply `TopologyPatch`, so sánh `base_topology_fingerprint` với tài liệu hiện tại. Nếu có conflict → trả `PatchApplyOutcome::Conflict` (preview/diff để user chọn rebase/merge/hủy), không tự merge destructive.
3. **Không auto-commit:** `GenerateTopology` và `PatchTopology` ở chế độ mặc định trả `ProposalPreview` (gồm diff + `ValidationReport` + layout preview). Chỉ commit/ghi đĩa khi user xác nhận tường minh (trên CLI qua prompt xác nhận hoặc cờ `--yes` tường minh cho automation, kèm audit log).
4. **Self-healing có trần cứng:** Tối đa `max_heal_rounds` (mặc định `3`, chặn cứng `<= 5`). Chỉ gửi `ValidationIssue` ngắn gọn cho vòng sửa lỗi tiếp theo; hết vòng vẫn còn error → trả preview lỗi cho người dùng, **không commit**.
5. **BYOK & Zero-secret leakage:** API key chỉ đọc từ `SecretStore` (OS keyring hoặc env var do user cấu hình); **tuyệt đối không ghi vào prompt, audit log, error message, `.p2a.yaml` hay fixture**. Mọi context gửi ra provider đều đi qua `p2a-security::Redactor`.

---

## 2. Kiến trúc 4 Crate mới & Chiều phụ thuộc

```text
apps/prompt2aws-cli (inbound: parse args, choose provider/config DTO)
        │
        └──→ crates/p2a-application (GenerateTopology, PatchTopology, ApprovalPolicy)
                    ├──→ crates/p2a-ports (pure contracts)
                    ├──→ crates/p2a-ai (pure prompt/parser/healing)
                    ├──→ crates/p2a-validator
                    ├──→ crates/p2a-layout
                    └──→ crates/p2a-schema

composition root / infrastructure
        ├── wires p2a-adapters (OpenAI, Gemini, Bedrock, Ollama, Mock)
        └── wires p2a-security (OS keyring, env store, redactor, network policy)
```

CLI không import trực tiếp implementation outbound để chạy nghiệp vụ; dependency cụ thể được lắp ở composition root và truyền qua ports.

### 2.1. `crates/p2a-ports` (Pure traits, WASM-compatible)
Mỗi trait chỉ có **một mục đích rõ ràng** (không tạo `EverythingProvider` theo `AGENTS.md` §4):
- `AiProviderPort`: dùng một cancellation abstraction/trait thuần do `p2a-ports` định nghĩa; không import `tokio::CancellationToken` vào pure ports. Adapter async có thể chuyển abstraction đó sang Tokio ở composition root.
- `AiProviderPort`: `async fn complete_structured(&self, req: AiCompletionRequest, cancel: &dyn CancellationCheck) -> Result<AiCompletionResponse, PortError>`, `fn capabilities(&self) -> AiProviderCapabilities`.
- `SecretStore`: `fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, SecurityError>`, `fn set_secret(...)`, `fn delete_secret(...)`.
- `PolicyPort`: `fn evaluate_approval(&self, action: &ProposedAction) -> ApprovalDecision` (`Allowed | RequiresApproval { reason, summary } | Denied`).
- *(Các port cho Bước 5/7/8 sẽ bổ sung thêm ở các bước tương ứng: `DocumentRepository`, `VersionRepository`, `CloudDiscoveryPort`, `CloudPricingPort`, `CloudLogsPort`.)*

### 2.2. `crates/p2a-security`
```text
crates/p2a-security/src/
├── lib.rs
├── secret.rs       # SecretString (zeroize on drop, Debug luôn in "[REDACTED]", không Serialize)
├── redactor.rs     # Quét & che AWS Access Key (AKIA...), JWT, Bearer, private key PEM, password/token keys trước khi log hoặc gửi AI
├── store_env.rs    # Đọc biến môi trường (P2A_OPENAI_API_KEY, P2A_GEMINI_API_KEY, ...)
├── store_keyring.rs# #[cfg(feature = "os-keyring")] OS Keyring (Windows Credential Manager / macOS Keychain / Linux Secret Service)
└── net_policy.rs   # Dùng chung SSRF guard (HTTPS allowlist cho cloud providers; cho phép http://127.0.0.1 chỉ riêng cho Ollama local khi bật tường minh)
```

### 2.3. `crates/p2a-ai` (Pure core, không phụ thuộc HTTP client hay SDK ngoài, WASM-compatible)
```text
crates/p2a-ai/src/
├── lib.rs
├── context.rs      # Chọn CatalogHint tối thiểu liên quan prompt + topology + AiSelection (AGENTS §7.1)
├── prompt.rs       # System prompt chuẩn hóa ép JSON TopologyPatch / ArchitectureDocument không chứa tọa độ/XML
├── parser.rs       # Trích JSON từ response (strip markdown code fence nếu model bọc JSON), gọi p2a_schema::parse_ai_wire_response
├── healer.rs       # Vòng self-healing tối đa N vòng: Parse -> Validate (Schema + AWS) -> nếu lỗi, tạo prompt sửa lỗi cấu trúc ngắn gọn
└── diff.rs         # Sinh TopologyDiffSummary dễ đọc cho người dùng duyệt (added/updated/deleted containers, nodes, edges, destructive flag)
```

### 2.4. `crates/p2a-adapters` (External AI Provider Adapters)
- `OpenAiAdapter` (Responses / Chat Completions API với `response_format: json_object` hoặc JSON Schema strict).
- `GeminiAdapter` (Gemini `generateContent` với `responseMimeType: "application/json"`).
- `OllamaAdapter` (Local-first LLM tại `http://127.0.0.1:11434`, mặc định không rời máy người dùng).
- `BedrockAdapter` (feature-gated `bedrock`, ký SigV4 hoặc dùng AWS SDK khi bật).
- `MockAiAdapter` (dùng cho contract test và offline CI, hỗ trợ giả lập kịch bản lỗi vòng 1 → tự chữa ở vòng 2 → thành công).
- Mọi external call **bắt buộc có timeout** (mặc định connect `15s`, total `90s`), **cancellation**, **giới hạn response bytes** (`2 MiB`), và **phân loại lỗi retryable (`429/5xx/timeout`) vs non-retryable (`401/403/400`)** với tối đa 2 retry backoff có jitter.

---

## 3. Luồng nghiệp vụ trong `p2a-application`

### 3.1. `GenerateTopology` (tạo mới từ prompt)
```text
User Prompt + CatalogHints (từ p2a-catalog)
    → Redactor kiểm tra & che secret trong prompt
    → AiProviderPort trả JSON TopologyPatch (trên document trống)
    → p2a-schema::parse_ai_wire_response (chặn tọa độ/XML)
    → p2a-validator (kiểm tra Schema + Catalog + AWS Scope)
    → Nếu có Error && round < max_heal_rounds: gửi danh sách ValidationIssue ngắn gọn cho AI sửa
    → Nếu hết vòng vẫn lỗi: trả ProposalStatus::ValidationFailed { issues, raw_patch_redacted } (KHÔNG commit)
    → Nếu hợp lệ: chạy p2a-layout preview → trả ProposalPreview { proposed_doc, diff, validation, layout_preview, requires_approval }
```

### 3.2. `PatchTopology` (sửa kiến trúc đang có bằng prompt)
- Đọc `base_topology_fingerprint` của tài liệu hiện tại.
- Gửi `AiWireRequest` (đã loại bỏ `layout_overrides` và `projections.drawio`!).
- Nhận `TopologyPatch` → chạy self-healing tối đa `N` vòng → kiểm tra Edit Gate (`apply_topology_patch`):
  - Nếu document đã bị sửa đồng thời → trả `Conflict`.
  - Nếu có thao tác xóa container/node có con hoặc edge liên quan → `PolicyPort` bắt buộc đánh dấu `requires_approval = true` (`AGENTS.md` §8).
  - Xác minh mọi `layout_overrides` hiện có của phần tử không bị xóa đều giữ nguyên 100%.

---

## 4. Lệnh CLI mở rộng (`apps/prompt2aws-cli`)

```text
prompt2aws generate "<prompt>" --provider <openai|gemini|ollama|bedrock|mock> [--model <id>]
                               --out <file.p2a.yaml> [--max-heal <1..5>] [--yes] [--dry-run]
prompt2aws edit <file.p2a.yaml> "<prompt>" --provider <...> [--page <id>] [--select <id1,id2>]
                                           [--max-heal <1..5>] [--yes] [--dry-run]
```
- Mặc định in bản tóm tắt diff + cảnh báo AWS + hỏi xác nhận `[y/N]` trước khi ghi file (trừ `--dry-run` chỉ xem preview hoặc `--yes` duyệt trước).
- Không bao giờ in API key hay raw secret ra `stdout`/`stderr`.

---

## 5. Chặng triển khai (4A → 4D) & Kế hoạch Test

### Gate xuyên suốt của Bước 4

Proposal phải lưu provenance tối thiểu: `proposal_id`, document/page, base fingerprints, provider/model, request ID, created/expiry, redacted diff và validation report. Không lưu raw secret/raw provider response nếu chưa redacted; nếu cần forensic thì lưu hash/secure local diagnostic theo policy.

| Chặng | Nội dung | Điều kiện hoàn tất (DoD) |
| :--- | :--- | :--- |
| **4A** | Tạo `p2a-ports` và `p2a-security` (`SecretString`, `Redactor`, env/keyring store, SSRF policy) | Unit test che AKIA/Bearer/PEM/password 100%; `SecretString` không bao giờ lộ qua `Debug`/`Display`; `p2a-ports` compile WASM |
| **4B** | Tạo `p2a-ai` (context/catalog hint selector, prompt builder, wire parser, self-healing loop, diff summary) | `p2a-ai` compile WASM; test self-healing 2 vòng với `MockAiAdapter`; test chặn cứng output có tọa độ `x/y` hoặc `<mxCell>` |
| **4C** | Tạo `p2a-adapters` (OpenAI, Gemini, Ollama, Mock; Bedrock opt-in feature) với timeout, cancellation, size limit, retryable error classification | Contract tests với HTTP payload mẫu cho từng provider; test timeout & HTTP 401/429/500 |
| **4D** | Nối `GenerateTopology` & `PatchTopology` vào `p2a-application` + lệnh CLI `generate` / `edit`, ADR-003, Quality Gates | Test preview không commit, Edit Gate conflict, approval policy chặn xóa có con, bảo toàn 100% `layout_overrides`; toàn bộ gate workspace + `audit` + `deny` PASS |

---

## 6. Tiêu chí nghiệm thu (AGENTS §7 & §13.4–13.5)
- [x] Output AI chứa `x/y/waypoints/<mxCell>` bị từ chối ở `parse_ai_wire_response` và không bao giờ commit.
- [x] Output AI sai luật AWS (vd: `private_subnet` ngoài VPC) kích hoạt self-healing tối đa `max_heal_rounds`; hết giới hạn thì dừng sạch, không retry vô hạn, không commit.
- [x] `PatchTopology` trên Golden Fixture #1 có node đã ghim không làm dịch chuyển bất kỳ tọa độ ghim nào.
- [x] Quét log và error message xác nhận 0 rò rỉ secret.
