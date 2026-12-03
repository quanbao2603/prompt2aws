# ADR-008: Multi-Entrypoint Packaging (WASM Web Demo, Tauri v2 Desktop IPC, Layout 2F.1 & Release Readiness)

- **Trạng thái:** Accepted (implemented in Phase 9A–9D)
- **Ngày:** 2026-12-03
- **Liên quan:** [phase-9-wasm-desktop-polish.md](file:///d:/Project/prompt2aws/documents/plans/phase-9-wasm-desktop-polish.md), [release-manifest-v1.0.json](file:///d:/Project/prompt2aws/documents/release-manifest-v1.0.json), `.agents/AGENTS.md` (§2, §4, §10, §13.6)

---

## Các quyết định đã chốt (D9-1 & 2F.1)

1. **Một lõi Rust cho cả 5 cửa vào (`CLI`, `Local Web Canvas`, `MCP Server`, `WASM Web Demo`, `Desktop IPC`):**
   - Toàn bộ business logic nằm trong các pure crates (`p2a-schema` → `p2a-application`, `p2a-iac`, `p2a-simulation`).
   - `crates/p2a-wasm` biên dịch thật ra `target/wasm32-unknown-unknown/release/p2a_wasm.wasm` với trần input `1 MiB`, 0 backend, 0 `localStorage`, và có test xác minh canonical parity với native `LayoutService`.
2. **Desktop IPC In-Process (`apps/prompt2aws-desktop`):**
   - Bọc `p2a-application` + `p2a-persistence` in-process qua `DesktopIpcBridge` (`ipc_version = "v1"`), không mở cổng TCP mặc định, có `tauri.conf.json` áp đặt CSP nghiêm ngặt (cấm `unsafe-eval`, cấm script ngoài) và kiểm soát path allowlist qua `WorkspaceProjectStore`.
   - Lưu ý môi trường Windows: `DesktopIpcBridge` test 100% trên Windows GNU; bản đóng gói WebView2 native trên Windows cần cài thêm Visual Studio *"Desktop development with C++"* (`link.exe` MSVC) theo mục §2.0 hoặc chạy qua job `desktop-windows-msvc` trên GitHub Actions CI.
3. **Layout Chặng 2F.1 & 2F.4:**
   - Kích hoạt `ContainerLayoutOverride.direction` (`sc.ov.direction.unwrap_or(scene.direction)`) để cho phép bố cục cục bộ theo container (vd: `image_deploy: TB`) mà vẫn giữ 100% baseline Golden #1/#2/#3 và 7/7 hard invariants = `0`.
   - Mở rộng `StabilityMode::IncrementalPreserve` trong `LayoutOptions`.
4. **Release Readiness & CI:**
   - Thiết lập [ci.yml](file:///d:/Project/prompt2aws/.github/workflows/ci.yml) và [release-manifest-v1.0.json](file:///d:/Project/prompt2aws/documents/release-manifest-v1.0.json) khóa phiên bản schema, DB migration, engine versions và danh sách 12 pure WASM crates.
