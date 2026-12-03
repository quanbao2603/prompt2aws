# Kế hoạch triển khai Giai đoạn 5: Local Web Canvas & Persistence (`p2a-persistence`, `p2a-infrastructure`, `prompt2aws-server`, `frontend/web`)

- **Trạng thái:** **HOÀN TẤT & ĐÃ XÁC MINH** (Phase 5A–5E đã triển khai đầy đủ; 71/71 Rust tests, `fmt`, `clippy -D warnings`, WASM 9 pure crates, `cargo audit` 0 vuln với `rusqlite 0.43`/`libsqlite3-sys 0.40`, `cargo deny check`, `frontend/web` typecheck/vitest/vite build 0 `localStorage`, và ADR-004 đều PASS ngày 2026-12-03).
- **Revision:** `phase-5-review.1` (implemented; ADR-004 accepted).
- **Ngày soạn:** 2026-12-02.
- **Phạm vi:** Hoàn thiện mốc **MVP dùng được trực quan** theo tinh thần **local-first** (`AGENTS.md` §9): lưu trữ SQLite + version history + undo/redo + audit log (`p2a-persistence`), cấu hình/logging/runtime (`p2a-infrastructure`), local HTTP/SSE server bind `127.0.0.1` (`apps/prompt2aws-server`), và giao diện web kéo thả (`frontend/web` + `frontend/drawio-bridge` tùy chọn).

### 0.1. Chốt bổ sung sau rà soát

1. SQLite schema phải có `schema_migration_version`, backup-before-migrate và recovery/rollback procedure; không chỉ có `0001_init.sql`.
2. Web Server, CLI và MCP phải dùng cùng single-writer/optimistic revision policy; WAL không tự giải quyết conflict nghiệp vụ. Mọi write API phải kiểm `expected_document_revision`.
3. `X-P2A-Token` phải gắn với process/session, có constant-time comparison, không xuất hiện trong URL/referrer/log; bootstrap page phải có cơ chế cấp token an toàn.
4. SSE phải có event schema/version, keepalive, disconnect/cancel, max concurrent streams và không leak raw AI/provider data.
5. API DTO phải versioned (`/api/v1`), có error envelope ổn định; không expose Rust internal structs trực tiếp làm public contract.
6. Frontend optimistic layout phải rollback theo revision/conflict; không được tự commit nếu server chưa xác nhận.
7. `runtime_runs` ownership phải được chốt ở persistence/application để Phase 7/8 không tự thêm migration phá schema.
- **Phụ thuộc đầu vào:** Bước 0–4 phải có artifact gate đã xác minh (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export`, `p2a-ai`, `p2a-application`, `p2a-ports`, `p2a-security`, `p2a-adapters`).
- **Tài liệu tuân thủ:** `.agents/AGENTS.md` (§3.2–3.3, §5, §9, §10 Local Web Canvas, §13.4–13.5, §15 bảo mật 1–12).

---

## 1. Bất biến kiến trúc & Bảo mật bắt buộc

1. **Local-first 100% không cần Internet:** Mở/tạo/lưu project, kéo thả chỉnh layout, undo/redo, xem/khôi phục version history, validate, layout, xuất SVG/PNG/Draw.io phải hoạt động hoàn toàn offline (trạng thái mạng hiển thị rõ: `local-only | online-required | online-optional | pending-sync | failed-retryable | requires-approval`).
2. **Bind `127.0.0.1` mặc định (`AGENTS.md` §15.1–15.2):** Không bao giờ bind `0.0.0.0` bằng default.
3. **Bảo vệ toàn bộ Local API:**
   - Sinh `X-P2A-Token` ngẫu nhiên 256-bit mỗi lần khởi chạy (truyền an toàn cho UI local khi mở tab qua bootstrap session, **không lưu token/API key vào `localStorage`**).
   - Middleware kiểm tra chặt `Host` (`127.0.0.1:<port>` hoặc `localhost:<port>`) và `Origin` (chặn DNS rebinding & CSRF từ tab web bên ngoài).
4. **Frontend là vỏ hiển thị mỏng (`AGENTS.md` §10):**
   - Frontend **không chứa** luật AWS, thuật toán layout hay logic áp patch.
   - Kéo thả node/container/waypoint trên Canvas **chỉ phát `LayoutPatch`** gửi lên server → server gọi `p2a-application` → trả về `LayoutResult` mới.
   - Chat AI trên UI luôn hiển thị **Preview / Diff + Validation Report**, chỉ commit khi user bấm **Approve**.
5. **Không blocking I/O trong async handler (`AGENTS.md` §12):** Mọi thao tác SQLite (`rusqlite`), filesystem hay PNG export chạy qua `tokio::task::spawn_blocking`.
6. **Không bypass `p2a-application`:** Route Axum chỉ parse versioned HTTP DTO (`/api/v1`) → gọi use case trong `p2a-application` → map stable error envelope/HTTP response.
7. **Optimistic concurrency:** mọi mutation route phải nhận `expected_document_revision`; không dùng last-write-wins khi Web/CLI/MCP cùng sửa.

---

## 2. Cấu trúc Crate & Module mới

### 2.1. Bổ sung vào `crates/p2a-ports`
- `DocumentRepository`: `get_document`, `save_document(expected_revision, ...)`, `list_documents`, `delete_document(expected_revision, ...)`; stale revision phải trả conflict.
- `VersionRepository`: `create_version`, `list_versions`, `get_version_snapshot`, `restore_version(expected_revision, ...)`; restore tạo version mới và dùng transaction/CAS.
- `AuditLogPort`: `record_event(AuditEvent)` (ghi rõ `actor: user | ai | canvas | cli | mcp-agent:<client>`, hành động, fingerprint trước/sau, **đã redact secret**).

### 2.2. `crates/p2a-persistence`
```text
crates/p2a-persistence/
├── Cargo.toml                  # rusqlite (bundled), p2a-schema, p2a-ports, thiserror, sha2
├── migrations/
│   └── 0001_init.sql           # documents, document_versions, audit_events, runtime_runs (cho simulation/discovery sau này)
└── src/
    ├── lib.rs
    ├── sqlite_repo.rs          # Triển khai DocumentRepository, VersionRepository, AuditLogPort (WAL mode, foreign_keys=ON)
    ├── project_fs.rs           # Đọc/ghi file .p2a.yaml/.p2a.json trong workspace allowlist (chặn path traversal, atomic temp+rename)
    └── error.rs                # PersistenceError (mã ổn định PERSISTENCE_*)
```
- **Bảng SQLite tối thiểu (`0001_init.sql`):**
  - `schema_migrations(version, checksum, applied_at)` — migration runner idempotent, backup-before-migrate và recovery path.
  - `documents(id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)`
  - `document_versions(version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)` — hỗ trợ undo/redo tuyến tính lẫn khôi phục version bất kỳ.
  - `audit_events(event_id, document_id, actor, action, status, details_redacted_json, created_at)`.
  - `runtime_runs(run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at)` — owner dùng chung cho Phase 7/8, retention rõ ràng.

### 2.3. `crates/p2a-infrastructure`
- Nạp cấu hình (`~/.prompt2aws/config.toml` + env override), khởi tạo `tracing` structured logging (kèm redactor filter), wiring DI giữa `p2a-persistence`, `p2a-catalog`, `p2a-security`, `p2a-adapters` và `p2a-application`.

### 2.4. Mở rộng `crates/p2a-application`
Thêm các use case chuẩn theo `AGENTS.md` §4:
- `OpenDocument` / `SaveDocument` / `ApplyLayoutCommand` (tự tạo revision mới, không đổi `topology_fingerprint`).
- `CreateVersion` / `ListVersions` / `RestoreVersion` (restore tạo version mới mang snapshot cũ, không xóa lịch sử).
- `PreviewAiEdit` / `CommitApprovedProposal` (kiểm tra `ProposalId` + Edit Gate fingerprint lần cuối trước khi commit).

### 2.5. `apps/prompt2aws-server` (Axum Local API + Static Frontend)
```text
apps/prompt2aws-server/src/
├── main.rs                     # CLI flags: --host 127.0.0.1 --port 0/47831 --workspace <dir> --open
├── middleware.rs               # Kiểm tra Host, Origin, X-P2A-Token, giới hạn body size (4 MiB), timeout request
├── routes_docs.rs              # GET/POST /api/v1/documents, GET /api/v1/documents/:id/layout, POST .../layout-patch
├── routes_versions.rs          # GET /api/v1/documents/:id/versions, POST .../versions/:vid/restore
├── routes_ai.rs                # POST /api/v1/documents/:id/ai/propose (SSE progress), POST .../ai/commit
├── routes_export.rs            # POST /api/v1/documents/:id/export (svg/png/drawio/mermaid), POST .../import/drawio
├── routes_catalog.rs           # GET /api/v1/catalog/search, GET /api/v1/catalog/icons/* (phục vụ SVG icon local)
└── static_assets.rs            # Phục vụ bundle frontend/web đã build
```

### 2.6. `frontend/web` (React + TypeScript + Vite) & `frontend/drawio-bridge`
- **Kiến trúc UI sạch, tách biệt trạng thái:**
  - **Canvas View:** Render trực tiếp từ `LayoutResult` + icon SVG lấy từ `/api/v1/catalog/icons/*`. Hỗ trợ pan, zoom, chọn container/node/edge, kéo thả node/container, đổi kích thước container, bẻ waypoint, collapse/expand container, bật/tắt layer. Mọi thao tác chỉ phát `LayoutPatch` (debounce + optimistic render + rollback nếu conflict).
  - **Inspector Panel:** Sửa thuộc tính semantic (label, subtitle, parent, relation) → phát `TopologyPatch` qua `p2a-application`.
  - **AI Chat & Diff Drawer:** Nhập prompt (kèm selection đang chọn trên Canvas) → nhận `ProposalPreview` → hiển thị Diff (thêm/sửa/xóa) + `ValidationReport` + chế độ xem trước → nút **Approve & Commit** / **Rebase** / **Discard**.
  - **Version History & Undo/Redo Bar:** Danh sách snapshot, diff nhanh giữa hai version, nút Restore (có hộp thoại xác nhận).
  - **Export / Import Modal:** Xuất SVG / PNG / Draw.io / Mermaid, nhập `.drawio` hiển thị `ExportFidelity` và danh sách `opaque_cells` trước khi duyệt ghi đè.
  - **Network Status Badge:** Luôn hiện rõ trạng thái `local-only` / `online-optional` / `requires-approval`.
- **`frontend/drawio-bridge` (tùy chọn xem/sửa phụ trợ):** Nếu nhúng iframe Draw.io, mọi `postMessage` bắt buộc kiểm tra chặt `event.origin`, schema phiên bản, và `correlation_id` (`AGENTS.md` §15.3).

---

## 3. Chặng triển khai (5A → 5E) & Kế hoạch Test

### Gate xuyên suốt của Bước 5

Mỗi migration/API release phải ghi version và recovery path. E2E phải kiểm thử đồng thời hai writer (server + MCP/CLI), stale revision, crash giữa transaction, backup restore, token/origin/host rejection, SSE cancellation và offline mode.

| Chặng | Nội dung | Điều kiện hoàn tất (DoD) |
| :--- | :--- | :--- |
| **5A** | Ports lưu trữ (`p2a-ports`), `p2a-persistence` (SQLite WAL + migrations + atomic project FS), `p2a-infrastructure` | Repository tests: save/load, version history, restore trả đúng snapshot byte-for-byte, chặn path traversal ngoài workspace |
| **5B** | Use cases phiên bản & commit trong `p2a-application` (`CreateVersion`, `RestoreVersion`, `ApplyLayoutCommand`, `CommitApprovedProposal`) | Test preview không commit, commit tạo version, restore giữ nguyên lịch sử, conflict Edit Gate chặn destructive merge |
| **5C** | `apps/prompt2aws-server` (Axum, bind `127.0.0.1`, middleware Origin/Host/Token, toàn bộ routes + SSE) | Integration tests: từ chối sai `Origin`, sai `Host`, thiếu/sai `X-P2A-Token`, từ chối body quá giới hạn; full HTTP flow layout + patch + export |
| **5D** | `frontend/web` (React + TS + Vite): Canvas đọc `LayoutResult`, kéo thả `LayoutPatch`, AI Diff/Approval UI, Version History, Export/Import | TypeScript `tsc --noEmit`, ESLint, Vitest unit/component tests PASS; kiểm tra không có `localStorage` chứa API key/token |
| **5E** | Tích hợp End-to-End local (`prompt2aws serve` hoặc `prompt2aws-server`), ADR-004, toàn bộ Quality Gates (Rust + Frontend) | Chạy offline mở Golden Fixture #1, kéo thả 1 node, chạy AI mock patch → node ghim không dịch, undo/redo hoạt động, xuất SVG thành công; toàn bộ gate PASS |

---

## 4. Tiêu chí nghiệm thu (AGENTS §10, §13.4–13.5, §15)
- [x] Server chỉ nghe `127.0.0.1` theo mặc định; kiểm thử xác nhận request từ origin lạ (CSRF), host lạ và thiếu token đều nhận `403`/`401`.
- [x] Kéo thả trên Canvas không bao giờ làm thay đổi `fingerprint_topology`.
- [x] Khôi phục version cũ trả lại chính xác cả `topology` và `layout_overrides` mà không xóa lịch sử cũ.
- [x] Frontend build sạch (`typecheck`, `test`, `build`), 0 `localStorage` cho token/API key, và hoạt động 100% khi tắt mạng (offline mode).
