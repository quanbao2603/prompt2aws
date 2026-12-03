# ADR-002: Pure Export & Draw.io Round-Trip Engine (`p2a-export`)

- **Trạng thái:** Accepted (implemented in Phase 3A–3D)
- **Ngày:** 2026-12-03
- **Liên quan:** [phase-3-export-engine.md](file:///d:/Project/prompt2aws/documents/plans/phase-3-export-engine.md), [ADR-001](file:///d:/Project/prompt2aws/documents/adr/ADR-001-p2a-layout-engine.md), `.agents/AGENTS.md`

---

## Bối cảnh

Sau khi `p2a-layout` hoàn thiện hình học số nguyên tất định (`LayoutResult`), hệ thống cần xuất bản kiến trúc ra các định dạng dùng được ngay trong thực tế: **SVG chuẩn AWS**, **PNG**, **Draw.io `mxfile` XML** (2 chiều export + import có bảo toàn opaque cells/pages), và **Mermaid** — mà không phá vỡ bất biến Hexagonal, không đưa I/O/OS vào crate lõi WASM, và không để lọt lỗ hổng bảo mật XSS/XXE/zip-bomb.

---

## Các quyết định đã chốt (E1–E3 & Ranh giới kiến trúc)

| Mã | Quyết định | Lý do & Hệ quả |
| :--- | :--- | :--- |
| **E1** | **Rasterize PNG thuần Rust bằng `resvg` + `usvg` + `tiny-skia` sau opt-in feature `png`** | `resvg 0.45.x` / `usvg 0.45.x` dùng `MIT OR Apache-2.0`, `tiny-skia 0.11.x` dùng `BSD-3-Clause` và transitive `arrayref` dùng `BSD-2-Clause` (đã thêm vào `deny.toml`; chủ dự án cũng đã duyệt `MPL-2.0` nếu cần ở bản nâng cấp sau). Feature `png` tắt mặc định (`default = []`) nên `p2a-export --no-default-features` vẫn biên dịch sạch `wasm32-unknown-unknown`. Mọi rasterize có trần `scale ∈ [1.0, 4.0]` và `max_output_pixels = 32_000_000`. |
| **E2** | **Nhúng icon AWS vào SVG bằng `<defs><symbol>` + `<use>`, tuyệt đối không `<foreignObject>`** | Tài liệu SVG tự chứa 100%, mở offline trên mọi trình duyệt và `resvg`. Mọi SVG icon đầu vào đi qua `svg_sanitize` (chặn `<script>`, mọi `on*=` event handler, `javascript:`, `data:text/html`, `<foreignObject>`, `<!DOCTYPE>`, external `href="http..."`, kiểm tra `viewBox`, prefix hóa `id`/`url(#...)` bằng SHA-256 namespace). Thiếu asset → fallback badge kèm `EXPORT_ICON_FALLBACK_USED`. |
| **E3** | **Draw.io xuất `plain_xml` deterministic; nhập hỗ trợ cả `plain_xml` và `deflate_base64` (kèm URL-decode)** | `plain_xml` giúp diff đẹp trong Git và tái chèn nguyên vẹn `opaque_cells`/`opaque_pages`. Khi xuất, tọa độ tuyệt đối trong `LayoutResult` được chuyển sang **tọa độ tương đối theo parent cell** (`mxGeometry`) và cạnh gắn `parent="1"`. Khi nhập, chuyển ngược đệ quy về tọa độ tuyệt đối trong `layout_overrides` (`pinned: true`), bảo toàn shape lạ (`shape=image`/`shape=stencil`) duy nhất trong `opaque_cells` (không nhân bản thành `Node`), chặn `<!DOCTYPE>`/`<!ENTITY>` (XXE) và giới hạn `20 MiB` input / `32 MiB` inflated (deflate bomb). |
| **Pure Asset Seam** | **Trait `IconAssetProvider` thuần bytes trong `p2a-export`; `FilesystemIconAssetProvider` nằm ở CLI** | `p2a-export` không phụ thuộc filesystem/network; CLI xác thực mọi đường dẫn icon qua `p2a_catalog::validate_archive_entry_path` + `canonicalize` nằm trong thư mục catalog allowlist. |
| **Provenance & Validation Gate** | **Mọi export đi qua `ExportArchitectureService` (validator → layout → export); kiểm tra `LayoutMismatch`** | Không thể xuất khi `p2a-validator` còn blocking error hoặc khi `LayoutResult.topology_fingerprint` lệch tài liệu. Mọi `ExportOutput` mang `AssetProvenance` không chứa timestamp động. `ImportArchitectureService` luôn validate bản nhập và đặt `requires_approval = true`. |

---

## Hệ quả kiến trúc

- Cả **6 pure crates** (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export --no-default-features`, `p2a-application --no-default-features`) biên dịch sạch cho `wasm32-unknown-unknown`.
- `apps/prompt2aws-cli` bổ sung `prompt2aws render` (SVG/PNG/Draw.io/Mermaid với real AWS icon pack + atomic write) và `prompt2aws import drawio` (yêu cầu `--yes` trước khi ghi đè file đã tồn tại).
