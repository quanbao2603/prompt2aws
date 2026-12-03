# Kế hoạch triển khai Giai đoạn 9: WASM Web Demo, Tauri Desktop App & Layout 2F Polish

- **Trạng thái:** **HOÀN TẤT & ĐÃ XÁC MINH** (Phase 9A–9D đã triển khai đầy đủ; `p2a-wasm` build release `.wasm` thật `2,335,959` bytes + canonical parity PASS, `prompt2aws-desktop` in-process IPC + CSP chặt + tests PASS, `p2a-layout` Chặng 2F.1 `ContainerLayoutOverride.direction` + `StabilityMode::IncrementalPreserve` giữ 7/7 hard invariants = `0`, CI workflow `.github/workflows/ci.yml`, `release-manifest-v1.0.json`, ADR-008; toàn bộ 19 crates + 12 pure WASM crates + `frontend/web` + `audit` + `deny` đều PASS ngày 2026-12-03. *Environment gap đã ghi nhận trung thực:* đóng gói native WebView2 `.exe` trên máy Windows hiện tại cần cài thêm Visual Studio *"Desktop development with C++"* (`link.exe` MSVC) theo §2.0 hoặc chạy qua CI job `desktop-windows-msvc`).
- **Revision:** `phase-9-review.1` (implemented; ADR-008 accepted).
- **Ngày soạn:** 2026-12-02.
- **Phạm vi:** Đóng gói hoàn chỉnh lõi Rust đa cửa vào theo tầm nhìn cuối cùng của `AGENTS.md` §2 & §19: (1) **WASM Web Demo** chạy 100% trên trình duyệt không cần server/cài đặt, (2) **Tauri v2 Desktop App** đa nền tảng (Windows/macOS/Linux) dùng chung lõi `p2a-application` in-process, và (3) **Chặng 2F tinh chỉnh thuật toán `p2a-layout`** có chứng minh bằng số đo trên baseline ratchet.

### 0.1. Chốt bổ sung sau rà soát

1. WASM, Tauri và layout 2F là ba nhánh độc lập; chỉ release readiness cuối cùng phụ thuộc cả ba.
2. Native/WASM parity so sánh canonical normalized `LayoutResult`/export bytes với cùng schema/options/engine/catalog hash; không so sánh bundle bytes có timestamp/toolchain metadata.
3. WASM phải có input-size, node/edge/depth/time budgets và no-network default; icon pack phải có content hash/provenance.
4. Tauri IPC phải versioned, capability-allowlisted và kiểm path ở Rust; desktop mặc định không mở TCP server.
5. Release phải có signing/notarization/SBOM, update signature verification, rollback/recovery và compatibility matrix app/schema/DB/catalog.
6. Mỗi patch 2F phải có metric trước/sau, threshold hoặc trade-off policy, runtime/memory budget và rollback; không merge chỉ vì một metric giảm nếu hard invariants/readability xấu hơn.
7. Release manifest phải bind app version với schema/spec revision, SQLite migration, catalog hash và layout/export engine; migration/update lỗi phải khôi phục bản/backup trước.
- **Phụ thuộc đầu vào:** Bước 0–8 phải có artifact gate đã xác minh. Pure crates cần giữ bar `wasm32-unknown-unknown` bằng crate/feature-level checks; không kéo adapter OS/network vào WASM graph.
- **Tài liệu tuân thủ:** `.agents/AGENTS.md` (§2, §4, §9, §10 WASM, §13.6, §15 bảo mật, §19), `documents/plans/phase-2-layout-engine.md` (Chặng 2F).

---

## 1. Phân hệ 9A — WASM Web Demo (`crates/p2a-wasm` + `frontend/wasm-demo`)

### 1.1. Mục tiêu
Cho phép người dùng mở trình duyệt (GitHub Pages / Cloudflare Pages / static host) và trải nghiệm ngay lập tức **không cần backend, không cần cài binary**:
- Soạn / dán `.p2a.yaml` hoặc chọn mẫu Golden Fixture #1/#2.
- Validate AWS scope real-time (`p2a-validator`).
- Chạy auto-layout phân cấp + định tuyến vuông góc (`p2a-layout`).
- Kéo thả chỉnh tay sinh `LayoutPatch`, hoàn tác/làm lại.
- Chạy Pure Simulation local (`p2a-simulation`) & sinh Terraform baseline preview (`p2a-iac`).
- Xuất SVG thuần / Draw.io XML / Mermaid trực tiếp trên trình duyệt (`p2a-export --no-default-features`).

### 1.2. Kiến trúc `crates/p2a-wasm`
```text
crates/p2a-wasm/
├── Cargo.toml                  # crate-type = ["cdylib", "rlib"], wasm-bindgen, serde-wasm-bindgen
│                               # Phụ thuộc: p2a-schema, p2a-catalog, p2a-validator, p2a-layout,
│                               # p2a-export (default-features = false), p2a-simulation/iac
└── src/
    └── lib.rs                  # Export mỏng các hàm #[wasm_bindgen]:
                                #   validate_yaml(yaml, strict_aws) -> JsValue
                                #   layout_yaml(yaml, page_id) -> JsValue
                                #   apply_layout_patch_json(doc_json, patch_json) -> JsValue
                                #   export_svg(yaml, page_id, icon_pack_map) -> JsValue
                                #   export_drawio(yaml, page_id) -> JsValue
                                #   simulate_yaml(yaml, seed, max_events) -> JsValue
```
- **Lưu ý bảo mật cho Web Demo:** Nếu bật BYOK AI trực tiếp trên trình duyệt, cảnh báo rõ rủi ro CORS/browser và **tuyệt đối không lưu API key vào `localStorage`** (chỉ giữ trong RAM của tab hiện tại, tự xóa khi đóng tab).
- **Bundle icon cho Web Demo:** Đóng gói static asset JSON/SVG từ `prompt2aws icons sync` kèm `content_hash` để trình duyệt nạp 1 lần qua Cache Storage (hoạt động offline sau lần mở đầu tiên).
- **Ngân sách kích thước WASM:** Dùng `opt-level = "z"`, `lto = true`, `wasm-opt -Oz` (nếu có); mục tiêu bundle `.wasm` gzipped < `1.5 MiB`.

---

## 2. Phân hệ 9B — Tauri v2 Desktop App (`apps/prompt2aws-desktop`)

### 2.0. Điều kiện môi trường Windows bắt buộc cho 9B (MSVC Toolchain)
Khác với Bước 3–8, 9A (WASM) và 9C (Layout 2F) chạy tốt trên `x86_64-pc-windows-gnu`, **Tauri v2 trên Windows** (`webview2-com`, `windows` crate) yêu cầu **MSVC toolchain**:
1. Mở **Visual Studio Installer** → chọn Modify → tích workload **"Desktop development with C++"** (bao gồm MSVC v143+ C++ build tools và Windows 10/11 SDK).
2. Cài toolchain Rust MSVC song song (không cần gỡ GNU):
   ```powershell
   rustup toolchain install stable-x86_64-pc-windows-msvc
   ```
3. Kiểm tra preflight trước khi chạy Chặng 9B:
   ```powershell
   rustup run stable-x86_64-pc-windows-msvc rustc --version
   ```
   *(Lưu ý: khi build 9B bằng MSVC, **không** dot-source `scripts/windows-gnu-env.ps1` vì script đó dành riêng cho target GNU. Nếu preflight phát hiện máy chưa cài MSVC/Build Tools, đội AI phải ghi rõ là **environment gap**, hoàn tất 9A + 9C + CI workflow trước thay vì cố ép link Tauri trên GNU.)*

### 2.1. Kiến trúc & Bảo mật Desktop
- Dùng chung 100% frontend `frontend/web` (từ Bước 5) và lõi Rust `p2a-application` + `p2a-persistence` + `p2a-security` (OS keyring thật!) **chạy in-process qua Tauri IPC commands** — không cần mở cổng HTTP TCP nếu không bật chế độ server!
- **Ranh giới bảo mật Tauri:**
  - Tắt toàn bộ shell/filesystem plugin rộng; chỉ mở dialog chọn file/thư mục tường minh (`tauri-plugin-dialog`) và kiểm tra mọi path trong workspace allowlist của Rust backend.
  - CSP (Content-Security-Policy) chặt trong `tauri.conf.json`: cấm `unsafe-eval`, cấm script ngoại lai.
  - API key AI & AWS profile quản lý qua OS Keyring (`p2a-security::store_keyring`), không lưu plaintext trong app config dir.
  - Deep-link / auto-update (nếu bật về sau) phải xác minh chữ ký số.

### 2.2. Tính năng cộng thêm cho Desktop
- Mở trực tiếp file `.p2a.yaml` / `.drawio` từ File Explorer / Finder.
- Local-first hoàn toàn: tự quản lý thư mục dự án & SQLite local trong `AppData` / `Application Support`.
- Tích hợp nút cập nhật icon AWS 1-click (`prompt2aws icons update` in-process qua `p2a-catalog` + staged atomic swap).

---

## 3. Phân hệ 9C — Chặng 2F Tinh chỉnh `p2a-layout` (Có chứng minh bằng Baseline Ratchet)

**Acceptance rule:** Mỗi patch 2F phải khai báo metric ưu tiên, ngưỡng cải thiện tối thiểu hoặc trade-off được duyệt, runtime/memory budget, hard invariants và rollback snapshot. Không chấp nhận giảm một metric nếu edge crossing, label readability, fallback route hoặc hard invariant xấu đi.

Theo cam kết ở [phase-2-layout-engine.md](file:///d:/Project/prompt2aws/documents/plans/phase-2-layout-engine.md) (Mục 11 Chặng 2F) và [ADR-001](file:///d:/Project/prompt2aws/documents/adr/ADR-001-p2a-layout-engine.md), mỗi nâng cấp dưới đây phải là **một PR/patch độc lập** và chỉ được giữ lại nếu **chứng minh bằng số đo thực tế** cải thiện [baseline.metrics.json](file:///d:/Project/prompt2aws/fixtures/layout/baseline.metrics.json) mà giữ nguyên 7/7 bất biến cứng = `0`:

1. **2F.1 — Hướng chảy cục bộ theo container (`ContainerLayoutOverride.direction`, D10):**
   - Đọc trường `direction` đã có sẵn từ Schema 1.2 (ví dụ đặt `image_deploy: TB` trong Golden Fixture #1 như ảnh mẫu O1).
   - Kiểm chứng giảm `bounds_area` và đưa `aspect_ratio_permille` tiến sát `1600` (16:10).
2. **2F.2 — Phân tầng Network Simplex (Gansner et al., 1993):**
   - Thay bước chia layer longest-path nhằm giảm tổng độ dài cạnh (`total_edge_length`) và số node giả trên đồ thị dày.
3. **2F.3 — Căn tọa độ Brandes–Köpf (2001):**
   - Thay căn median đơn giản để đường đi thẳng hàng mượt hơn, giảm `total_bends` và `edge_crossings`.
4. **2F.4 — Chế độ `StabilityMode::IncrementalPreserve`:**
   - Kích hoạt trường `LayoutOptions.stability_mode` đã chừa sẵn từ Bước 2: khi thêm 1 node mới, giữ vị trí gần nhất có thể của các phần tử chưa ghim để tránh "nhảy toàn bộ sơ đồ".

---

## 4. Chặng triển khai (9A → 9D) & Quality Gates cuối cùng

> **WASM parity contract:** “tương đương” nghĩa là cùng canonical normalized result sau loại bỏ metadata build/timestamp, cùng schema/options/engine/catalog hash; không yêu cầu byte-identical `.wasm`, JS bundle hoặc serializer output nếu khác toolchain.

### Gate xuyên suốt của Bước 9

Mỗi target/release phải lưu manifest gồm app version, schema/spec revision, DB migration, catalog hash, layout/export engine version và artifact hashes. Release readiness phải có smoke, recovery/rollback, signing/provenance, cross-platform permission/security và documented gaps.

| Chặng | Nội dung | Điều kiện hoàn tất (DoD) |
| :--- | :--- | :--- |
| **9A** | `crates/p2a-wasm` + `frontend/wasm-demo` (build bằng `wasm-pack` / `wasm-bindgen`) | Chạy test `wasm-bindgen-test` (hoặc headless browser smoke test); Golden Fixture #1 layout trong WASM cho kết quả **canonical-output-equivalent** với bản native (cùng normalized `LayoutResult`, fingerprints, options và asset pack; không so sánh bundle/toolchain bytes)! |
| **9B** | `apps/prompt2aws-desktop` (Tauri v2, IPC gọi `p2a-application`, OS keyring, CSP chặt) | Build chạy thử trên máy Windows hiện tại; mở Golden Fixture #1, kéo thả, xuất SVG/PNG/Draw.io offline 100% |
| **9C** | Thực thi từng patch 2F.1 → 2F.4 độc lập, đối chiếu trước/sau với `baseline.metrics.json` | Chỉ merge các hạng mục chứng minh giảm `edge_crossings` / `total_bends` / `total_edge_length` / `bounds_area` và giữ 7/7 hard invariants = `0` |
| **9D** | Release readiness: CI workflow đầy đủ (Linux/Windows/macOS + WASM + Frontend + `audit` + `deny`), tài liệu người dùng cuối, ADR-008 | Toàn bộ quality gate của `AGENTS.md` §13.6 PASS 100%, không còn gap chưa ghi nhận |

---

## 5. Tiêu chí hoàn thành toàn bộ dự án (`prompt2aws` v1.0)
- [x] Một lõi Rust duy nhất phục vụ đồng thời cả 5 cửa vào: **CLI**, **Local Web Canvas**, **MCP Server**, **WASM Web Demo**, **Desktop IPC** — 0 nhân bản business logic.
- [x] Kết quả `p2a-layout` trên Golden Fixture #1 **tương đương ở canonical normalized output** giữa bản Native và bản `p2a-wasm`, với cùng schema/options/engine/catalog hash.
- [x] Toàn bộ luồng cốt lõi (mở/lưu, kéo thả, undo/redo, version history, validate, layout, export SVG/PNG/Draw.io, simulation, Terraform baseline, pricing offline) chạy **100% offline**.
- [x] Toàn bộ gate `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-features`, 12-crate WASM check + release `.wasm`, `cargo audit`, `cargo deny check`, và `frontend/web` `typecheck`/`test`/`build` đều PASS.
