# ADR-004: Local-First Persistence, SQLite WAL & Thin Web Canvas (`p2a-persistence`, `p2a-infrastructure`, `prompt2aws-server`, `frontend/web`)

- **Trạng thái:** Accepted (implemented in Phase 5A–5E)
- **Ngày:** 2026-12-03
- **Liên quan:** [phase-5-local-web-canvas.md](file:///d:/Project/prompt2aws/documents/plans/phase-5-local-web-canvas.md), `.agents/AGENTS.md` (§5, §9, §10, §15, §16.0)

---

## Bối cảnh

Để đạt mốc MVP trực quan local-first 100% không phụ thuộc Internet, dự án cần lưu trữ phiên bản + audit local có đồng bộ đa writer an toàn (Web Server + CLI + MCP), máy chủ HTTP nội bộ bảo vệ chặt chống CSRF/DNS rebinding, và giao diện web mỏng không chứa luật AWS hay thuật toán layout.

---

## Các quyết định đã chốt (W1–W2 & Bảo mật Local)

| Mã | Quyết định | Lý do & Hệ quả |
| :--- | :--- | :--- |
| **W1** | **SQLite local qua `rusqlite` (`bundled`), WAL + `foreign_keys=ON` + `BEGIN IMMEDIATE` CAS** | Hoạt động không cần DB server ngoài. Migration có `schema_migrations`, backup-before-migrate (`*.sqlite.bak-pre-v1`), và từ chối DB từ phiên bản tương lai. Mọi ghi/restore đều kiểm `expected_document_revision` để tránh last-write-wins giữa Web/CLI/MCP. Bảng `runtime_runs` thuộc sở hữu chung cho Phase 7–8. |
| **W2** | **Thin React + TypeScript + Vite Canvas chỉ đọc `LayoutResult` và phát `LayoutPatch`** | Không nhân bản luật AWS hay thuật toán layout sang JS/TS. Kéo thả node phát `LayoutPatch` với `expected_document_revision` và rollback khi nhận HTTP `409 Conflict`. Tuyệt đối không dùng `localStorage`/`sessionStorage` cho token hay API key. |
| **Local API Security** | **Bind `127.0.0.1` mặc định + `Host`/`Origin` middleware + `X-P2A-Token` 256-bit constant-time + `4 MiB` body limit** | Chặn DNS rebinding (`403`), chặn CSRF từ tab ngoài (`403`), chặn thiếu/sai token (`401`). Token mỗi phiên được bơm vào RAM qua HTML bootstrap, không bao giờ nằm trong URL hay `localStorage`. Mọi tác vụ SQLite/layout/export chạy qua `tokio::task::spawn_blocking`. |

---

## Hệ quả kiến trúc

- Cả 9 pure crates (`p2a-ports` đã bao gồm persistence traits) tiếp tục biên dịch sạch `wasm32-unknown-unknown`.
- Toàn bộ thao tác xem, kéo thả, undo/redo, restore version, AI mock preview/approve và export SVG/PNG/Draw.io/Mermaid chạy 100% offline.
