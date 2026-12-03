# ADR-005: Model Context Protocol (`stdio`) Server & Approval Gates (`apps/prompt2aws-mcp`)

- **Trạng thái:** Accepted (implemented in Phase 6A–6C)
- **Ngày:** 2026-12-03
- **Liên quan:** [phase-6-mcp-server.md](file:///d:/Project/prompt2aws/documents/plans/phase-6-mcp-server.md), `.agents/AGENTS.md` (§3.3, §8, §10, §13.5, §15.8)

---

## Các quyết định đã chốt (M1 & Bảo mật MCP)

1. **Giao thức `stdio` thuần JSON-RPC 2.0 (`protocolVersion = 2025-03-26`):** Luồng `stdout` chỉ phát đúng các frame JSON-RPC 2.0 (có trần `512 KiB`), toàn bộ log kỹ thuật đi qua `p2a_infrastructure::log_redacted_stderr` ra `stderr`.
2. **Không bypass `p2a-application`:** Cả 9 MCP tools (`p2a_list_documents`, `p2a_get_topology`, `p2a_search_catalog`, `p2a_validate_architecture`, `p2a_propose_topology_patch`, `p2a_commit_proposal`, `p2a_export_architecture`, `p2a_list_versions`, `p2a_request_restore_version`) cùng 3 MCP resources (`p2a://documents/<id>/topology`, `/validation`, `p2a://catalog/summary`) đều gọi qua `WorkspaceDocumentService` / `ExportArchitectureService` / `ArchitectureValidator` và dùng chung SQLite WAL + CAS với CLI & Web Server.
3. **JSON Schema tự động & phiên bản hóa:** Toàn bộ `inputSchema` được sinh từ Rust types qua `schemars` kèm `x-p2a-schema-version: 1`.
4. **One-time Approval Token & Danh tính `mcp-agent:<client>`:** Mọi `p2a_propose_topology_patch`, `p2a_commit_proposal`, và `p2a_request_restore_version` trả `status: "requires_approval"` kèm `ApprovalToken` bind `proposal_id`, `action`, `actor`, `document_id`, `expected_revision`, `topology_fingerprint`, `expires_at` và `nonce`. Token bị tiêu thụ một lần (chặn replay). Mọi bản ghi `audit_events` gắn rõ `mcp-agent:<clientInfo.name>`.
5. **Chống path traversal & tọa độ lậu:** `p2a_propose_topology_patch` lọc qua `extract_and_parse_wire_patch` (từ chối `x/y/waypoints/<mxCell>`); `p2a_export_architecture` chỉ cho phép ghi vào đường dẫn tương đối nằm trong `--workspace` allowlist qua `WorkspaceProjectStore`.
