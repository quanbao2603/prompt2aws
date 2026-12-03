# Kế hoạch triển khai Giai đoạn 6: MCP Server (`apps/prompt2aws-mcp`)

- **Trạng thái:** **HOÀN TẤT & ĐÃ XÁC MINH** (Phase 6A–6C đã triển khai đầy đủ; JSON-RPC 2.0 `stdio`, 9 versioned tools + `schemars`, one-time approval token + replay guard, `mcp-agent:<client>` audit, ADR-005; toàn bộ `fmt`, `clippy -D warnings`, tests, WASM 9 pure crates, `audit`, `deny` đều PASS ngày 2026-12-03).
- **Revision:** `phase-6-review.1` (implemented; ADR-005 accepted).
- **Ngày soạn:** 2026-12-02.
- **Phạm vi:** Triển khai `apps/prompt2aws-mcp` chạy giao thức **Model Context Protocol (MCP) qua `stdio`** để mọi IDE/AI Agent (Claude Code, Cursor, Antigravity, Codex...) tương tác có kiểm soát với lõi `prompt2aws` thông qua `p2a-application`, kèm cơ chế `requires_approval` cho hành động nguy hiểm và audit trail phân biệt `mcp-agent:<client>`.

### 0.1. Chốt bổ sung sau rà soát

1. Phải chốt MCP protocol version/capabilities, request ID, notification, cancellation, malformed JSON, unknown method/tool và shutdown behavior; không chỉ test happy path.
2. Approval token phải bind proposal fingerprint + document revision + action + actor + expiry + nonce; một token không được dùng lại hoặc dùng cho document khác.
3. Chế độ MCP attach vào server và chế độ MCP in-process phải dùng cùng application service nhưng có lock/session policy rõ; không cho hai writer âm thầm ghi đè SQLite.
4. Tool/resource response phải bounded: max bytes, pagination, redacted error; `p2a_get_topology` không trả raw XML khổng lồ mặc định.
5. Tool schema cần version (`x-p2a-schema-version` hoặc metadata tương đương) và backward-compatibility policy cho client cũ.
- **Phụ thuộc đầu vào:** Bước 0–5 phải có artifact gate đã xác minh (`p2a-application`, `p2a-persistence`, `p2a-export`, `p2a-ai`, `p2a-security`).
- **Tài liệu tuân thủ:** `.agents/AGENTS.md` (§3.3, §8, §10 MCP, §13.5 MCP tool schema, §15.8).

---

## 1. Bất biến bảo mật & Ranh giới MCP

1. **Giao thức `stdio` thuần túy:** Mọi JSON-RPC 2.0 frame đọc từ `stdin` và ghi ra `stdout`; **toàn bộ log kỹ thuật bắt buộc ghi ra `stderr`** (không bao giờ làm bẩn luồng JSON-RPC trên `stdout`).
2. **Không bypass `p2a-application` (`AGENTS.md` §3.3 & §10):**
   - MCP handler **tuyệt đối không** đọc/ghi file `.p2a.yaml`, mở SQLite trực tiếp hay gọi AWS SDK trực tiếp.
   - Mọi tool MCP chỉ parse JSON args → dựng Request DTO → gọi use case trong `p2a-application` (hoặc gọi local `prompt2aws-server` API có xác thực khi chạy chế độ attach) → trả JSON result.
3. **Danh tính Audit rõ ràng (`AGENTS.md` §10):** Mọi patch/version/audit event phát sinh từ MCP bắt buộc gắn `PatchActor::McpAgent(client_name)` (format log `mcp-agent:<client>` lấy từ `initialize.clientInfo.name`).
4. **Cổng phê duyệt (`requires_approval`) cho hành động nguy hiểm (`AGENTS.md` §8 & §10):**
   - `approval_token` phải bind proposal/action, document revision/fingerprint, actor, expiry và nonce; token dùng một lần và replay bị từ chối.
   - Các tool nguy hiểm (xóa container/node có con/edge, ghi đè topology bằng import, restore version ghi đè bản đang sửa, hoặc các hành động cloud/IaC ở Bước 7–8) **mặc định chỉ trả `status: "requires_approval"` kèm `approval_token` + `diff_summary`**, không tự thực thi phá hủy.
   - Chỉ khi người dùng duyệt (qua UI Canvas hoặc cờ/token phê duyệt tường minh từ host) thì mới commit.
5. **Giới hạn ngữ cảnh & chống path traversal:** Mọi tham chiếu file/workspace phải nằm trong `--workspace <dir>` allowlist được cấu hình khi khởi chạy MCP server; không trả raw secret hay raw XML khổng lồ vào response.

---

## 2. Danh mục MCP Tools & Resources

### 2.1. MCP Tools (tất cả có JSON Schema sinh từ Rust `schemars`)

| Tool Name | Mục đích | Mức rủi ro / Approval |
| :--- | :--- | :---: |
| `p2a_list_documents` | Liệt kê các tài liệu kiến trúc trong workspace/SQLite | Read-only |
| `p2a_get_topology` | Đọc `topology` + `topology_fingerprint` (đã lược bỏ `layout_overrides` & raw XML để tiết kiệm token) | Read-only |
| `p2a_search_catalog` | Tìm AWS service/resource `entry_id`, `slug`, `aka`, phạm vi `AwsScope` để agent chọn đúng dịch vụ | Read-only |
| `p2a_validate_architecture` | Chạy `p2a-validator` trả danh sách `ValidationIssue` (Error/Warning) | Read-only |
| `p2a_propose_topology_patch` | Kiểm tra Edit Gate + validate + preview layout cho một `TopologyPatch` từ agent (**không commit**) | Preview-only |
| `p2a_commit_proposal` | Commit một proposal đã tạo; tự động trả `requires_approval` nếu patch mang tính destructive hoặc chưa được duyệt | **Policy-gated** |
| `p2a_export_architecture` | Xuất SVG / Draw.io / Mermaid (và PNG nếu bật) vào đường dẫn trong workspace allowlist | Path-allowlisted |
| `p2a_list_versions` | Liệt kê lịch sử phiên bản của tài liệu | Read-only |
| `p2a_request_restore_version` | Tạo yêu cầu khôi phục phiên bản cũ (trả diff + `requires_approval`) | **Requires Approval** |
| *(Mở rộng ở Bước 7–8)* | `p2a_discover_aws_preview`, `p2a_generate_terraform_plan`, `p2a_simulate_architecture` | Preview / Approval |

### 2.2. MCP Resources
- `p2a://documents/<doc_id>/topology` — Canonical semantic topology JSON.
- `p2a://documents/<doc_id>/validation` — Báo cáo kiểm duyệt AWS mới nhất.
- `p2a://catalog/summary` — Thống kê catalog + phiên bản + coverage.

---

## 3. Cấu trúc `apps/prompt2aws-mcp`

```text
apps/prompt2aws-mcp/
├── Cargo.toml                  # p2a-application, p2a-infrastructure, p2a-schema, serde, serde_json, schemars, tokio
├── src/
│   ├── main.rs                 # Parse --workspace <dir> --db <path>, khởi chạy stdio loop
│   ├── protocol.rs             # JSON-RPC 2.0 & MCP lifecycle (initialize, tools/list, tools/call, resources/list, resources/read, ping, cancellation)
│   ├── tools.rs                # Đăng ký danh sách tool + sinh inputSchema tự động từ Rust types (`schemars`)
│   ├── handlers.rs             # Handler mỏng chuyển đổi JSON args -> p2a-application use cases, gắn PatchActor::McpAgent(client)
│   └── approval.rs             # Map PolicyPort::RequiresApproval sang MCP structured response
└── tests/
    ├── mcp_contract.rs         # Test JSON-RPC lifecycle, schema validation mọi tool, stdout sạch (0 log rác)
    ├── mcp_security.rs         # Test Edit Gate conflict, từ chối tọa độ/XML trong patch, trả requires_approval cho delete cascade, chặn path traversal ngoài workspace
    └── mcp_audit.rs            # Xác nhận audit_events ghi đúng `mcp-agent:<client>` và không chứa secret
```

---

## 4. Chặng triển khai (6A → 6C) & Tiêu chí nghiệm thu

### Gate xuyên suốt của Bước 6

Lưu transcript test JSON-RPC đã redact, tool schema version, protocol version, approval decision và audit event. Test cả pipe backpressure, cancellation, client disconnect, concurrent writer/lock, replayed approval token và malformed input.

| Chặng | Nội dung | Điều kiện hoàn tất (DoD) |
| :--- | :--- | :--- |
| **6A** | Khung `apps/prompt2aws-mcp`, JSON-RPC 2.0 stdio transport, `initialize` / `tools/list` / `resources/list` + sinh `inputSchema` từ `schemars` | Contract test xác nhận toàn bộ tool schema hợp lệ, không ghi log ra `stdout` |
| **6B** | Triển khai toàn bộ tool handlers gọi `p2a-application`, gắn `PatchActor::McpAgent`, tích hợp `PolicyPort` (`requires_approval`) | Test E2E qua pipe `stdin/stdout`: agent gọi `search_catalog` → `propose_topology_patch` → `validate` → `commit` → `export` |
| **6C** | Security & concurrency tests (SQLite WAL đồng thời giữa Web Server và MCP, chặn path traversal, chặn destructive không approval), ADR-005, Quality Gates | Toàn bộ `fmt`, `clippy -D warnings`, `test --workspace --all-features`, WASM pure crates, `audit`, `deny` PASS |

### Checklist nghiệm thu (AGENTS §10 & §13.5)
- [x] `prompt2aws-mcp` không chứa bất kỳ SQL query, file write trực tiếp hay AWS SDK call nào.
- [x] Agent gửi patch chứa `x`/`y`/`<mxCell>` bị từ chối ở `parse_ai_wire_response`.
- [x] Agent yêu cầu xóa container có node con hoặc restore version luôn nhận `requires_approval` (token dùng một lần, chặn replay).
- [x] Audit log phân biệt chính xác `mcp-agent:<client>` với `user` / `canvas` / `cli`.
