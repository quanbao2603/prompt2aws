# Kế hoạch triển khai Giai đoạn 3: `p2a-export` (Pure SVG + AWS Icons, PNG, Draw.io XML & Round-trip Import)

- **Trạng thái:** **HOÀN TẤT & ĐÃ XÁC MINH** (Phase 3A–3D đã triển khai đầy đủ; 56/56 tests workspace, `fmt`, `clippy -D warnings`, WASM 6 pure crates, `cargo audit`, `cargo deny check`, và CLI E2E với bộ icon AWS thật `2026-07-31` đều PASS ngày 2026-12-03).
- **Revision:** `phase-3-review.1` (implemented; ADR-002 accepted).
- **Ngày soạn:** 2026-12-02.
- **Phạm vi:** Triển khai `crates/p2a-export` chuyển `ArchitectureDocument` + `LayoutResult` (+ `CatalogRegistry` & SVG assets) sang **SVG chuẩn sản xuất** (nhúng icon AWS thật, không `<foreignObject>`), **PNG** (rasterize có kiểm soát), **Draw.io `mxfile` XML** (kèm importer có báo cáo fidelity và bảo toàn `OpaqueCell`/`OpaquePage`), và **Mermaid** read-only projection. Mở rộng `p2a-application` (`ExportArchitecture`, `ImportArchitecture`) và `apps/prompt2aws-cli` (`prompt2aws render`, `prompt2aws import drawio`).

### 0.1. Các chốt bổ sung sau rà soát

1. `p2a-export` không được tự layout, tự validate thay thế application service hoặc tự ghi file; mọi export nhận `LayoutResult` đã gắn `topology_fingerprint`, `full_fingerprint`, `options_hash`, `layout_engine_version`.
2. **E1 là gate chặn:** `resvg`/MPL-2.0 chưa được thêm vào `deny.toml` hay lockfile nếu chủ dự án chưa duyệt. 3A–3B phải chạy được không có PNG; 3C chỉ mở sau khi license/size/security được chốt.
3. Draw.io exporter phải chuyển tọa độ absolute trong `LayoutResult` thành tọa độ relative theo parent cell; importer phải chuyển ngược về absolute `layout_overrides`. Không được dùng thẳng absolute coordinates trong child `mxGeometry`.
4. Plain XML/deflate payload, opaque pages/cells và fidelity report phải có giới hạn byte, không parse entity/DOCTYPE, không tạo XML entity expansion; import luôn là preview, không ghi đè document.
5. Asset provenance bắt buộc đi cùng output: catalog ID/content hash, asset mode, source document/full fingerprint và exporter version.
6. Fallback icon không phải lỗi, nhưng phải là warning có mã và không được gọi output là “official AWS icon complete”.
7. `Mermaid` là projection best-effort; phải báo unsupported/opaque elements và không được coi Mermaid là lossless round-trip.
- **Phụ thuộc đầu vào:** Bước 0–2 phải có artifact gate đã xác minh (schema/catalog/validator/layout/application). Không dùng tuyên bố PASS trong tài liệu thay cho command/log/fixture evidence.
- **Tài liệu tuân thủ:** `.agents/AGENTS.md` (§4 `p2a-export`, §6, §9, §13.3, §14, §15), `documents/schema/schema-dsl-spec.md` (§4.1 `projections`, §9 catalog).

---

## 1. Mục tiêu và Phi mục tiêu

### 1.1. Mục tiêu
1. Xuất **SVG thuần chuẩn AWS** (`PureSvgExporter`) từ Golden Fixture #1 đẹp, sắc nét, nhúng icon thật từ gói AWS `2026-07-31` (hoặc fallback badge sạch nếu `asset_mode == metadata-only` / icon chưa có asset), dùng đúng `label_lines` đã ngắt của `p2a-layout`, giữ `data-p2a-id` truy vết về node/container/edge gốc.
2. Tuyệt đối **không sinh `<foreignObject>`** trong SVG xuất chuẩn (`AGENTS.md` §4 & §13.3).
3. Xuất **PNG** (`PngExporter`, sau feature `png`) từ SVG thuần bằng pipeline thuần Rust (`resvg` + `usvg` + `tiny-skia`) với cấu hình DPI/scale giới hạn (chống OOM).
4. Xuất **Draw.io `mxfile` XML** (`DrawioExporter`) bám `CuratedServiceRule.drawio_shape` + tọa độ `LayoutResult` + chèn lại nguyên vẹn `projections.drawio.opaque_cells` và `opaque_pages`.
5. Nhập **Draw.io `.drawio` / `.xml`** (`DrawioImporter`) hỗ trợ cả `plain_xml` và `deflate_base64` (dùng `flate2` + `base64` thuần Rust), trả về `ImportReport` nêu rõ: phần đã map được, phần chưa map được (bảo toàn vào `opaque_cells`), cảnh báo mất dữ liệu, và `ExportFidelity` (`lossless | lossy | opaque-preserved`).
6. Xuất **Mermaid** (`MermaidExporter`) cho tài liệu Markdown / PR review.
7. Chặn cứng export khi `p2a-validator` còn `Severity::Error` (đi qua `p2a-application`, CLI không được bypass).

### 1.2. Phi mục tiêu của Bước 3
- Không gọi AI hay sửa topology tự động.
- Không nhúng trình duyệt headless (Playwright/Chromium) để chụp PNG.
- Không sửa `LayoutResult` hoặc tự tính lại tọa độ trong `p2a-export` (mọi hình học phải đọc nguyên từ `p2a-layout`).

---

## 2. Kiến trúc phụ thuộc & Cấu trúc Crate

```text
apps/prompt2aws-cli (prompt2aws render / import drawio)
        │
        └──→ crates/p2a-application (ExportArchitecture, ImportArchitecture)
                    ├──→ crates/p2a-validator
                    ├──→ crates/p2a-layout
                    ├──→ crates/p2a-catalog
                    └──→ crates/p2a-export
                                ├──→ crates/p2a-schema
                                ├──→ crates/p2a-layout (chỉ đọc LayoutResult)
                                └──→ crates/p2a-catalog (đọc metadata + AssetProvider trait thuần bytes)
```

### 2.1. Cấu trúc module `crates/p2a-export`

```text
crates/p2a-export/
├── Cargo.toml                  # default = [], features = ["png"]
├── src/
│   ├── lib.rs                  # Public API, AssetSource trait (thuần bytes, không I/O OS)
│   ├── error.rs                # ExportError (mã ổn định EXPORT_*, is_retryable)
│   ├── theme.rs                # Bảng màu AWS Official, Minimal B&W, Dark; kiểu viền container theo ContainerKind
│   ├── svg_sanitize.rs         # Làm sạch & rewrite ID/namespace SVG icon AWS trước khi nhúng <symbol> (chống XSS/ID collision)
│   ├── svg.rs                  # PureSvgExporter: container (icon + header + dashed/solid), node (icon/card + label_lines), orthogonal/smooth-step path, mũi tên 1/2 chiều, annotations
│   ├── png.rs                  # #[cfg(feature = "png")] PngExporter (resvg + usvg + tiny-skia, giới hạn max_pixels)
│   ├── drawio_export.rs        # DrawioExporter: sinh mxfile XML deterministic, giữ data-p2a-id, tái chèn opaque_cells/opaque_pages
│   ├── drawio_import.rs        # DrawioImporter: giải mã plain_xml & deflate_base64 (giới hạn kích thước chống zip-bomb/XXE), map ngược canonical topology + layout_overrides + opaque preservation
│   ├── mermaid.rs              # MermaidExporter (flowchart LR/TB/RL/BT với subgraph lồng nhau)
│   └── report.rs               # ExportOutput, ExportFidelityReport, ImportOutput
└── tests/
    ├── svg_golden.rs           # Golden Fixture #1/#2/#3 -> SVG; kiểm tra không có <foreignObject>, có data-p2a-id, deterministic
    ├── drawio_roundtrip.rs     # Export -> Import không mất node/edge hỗ trợ; opaque_cells & compressed fixtures bảo toàn + cảnh báo
    ├── png_export.rs           # #[cfg(feature = "png")] kiểm tra PNG magic bytes, kích thước, và chặn quá max_pixels
    └── security_export.rs      # Chặn XSS trong label/SVG icon, chặn XML entity expansion (XXE) & deflate bomb khi import Draw.io
```

### 2.2. Trait nạp Asset thuần bytes (giữ `p2a-export` WASM-ready)

```rust
pub trait IconAssetProvider {
    /// Trả về raw SVG bytes cho đường dẫn tương đối trong catalog (vd: `icons/services/...svg`).
    /// Trả `None` nếu đang chạy chế độ metadata-only hoặc asset không tồn tại (sẽ dùng fallback badge).
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>>;
}
```
- `p2a-export` với `--no-default-features` (tắt `png`) **phải biên dịch sạch cho `wasm32-unknown-unknown`** (zero filesystem, zero OS).
- Native/WASM parity của export so sánh canonical bytes sau loại bỏ metadata build/timestamp; không yêu cầu byte-identical toolchain bundle.
- `apps/prompt2aws-cli` triển khai `FilesystemIconAssetProvider` đọc an toàn trong thư mục catalog allowlist (chặn path traversal).

---

## 3. Đặc tả kỹ thuật từng định dạng xuất / nhập

### 3.1. Pure SVG (`svg.rs` & `svg_sanitize.rs`)
- **Chủ đề (`ThemePreset`):**
  - `AwsOfficial`: màu chuẩn AWS 2026 (`aws_cloud`: `#232F3E` viền nét liền; `region`: `#00A4A6` nét đứt; `vpc`: `#8C4FFF` nét liền; `public_subnet`: `#7AA116`; `private_subnet`: `#00A4A6`; `availability_zone`: `#147EBA` nét đứt; `security_group`: `#DD344C` nét đứt; `component_group`: `#879196` nét đứt nền trắng).
  - `MinimalBw` và `Dark`: bảng màu tương phản cao, deterministic.
- **Nhúng icon AWS an toàn (E2):**
  - Mỗi SVG icon được parse nhẹ, loại bỏ mọi `<script>`, `on*=` event handler, `javascript:` URI, `<foreignObject>`, và thêm prefix `p2a-sym-<hash>-` vào mọi `id="..."` / `url(#...)` nội bộ (như `linearGradient`) để tránh xung đột ID khi nhúng nhiều icon AWS vào cùng một tài liệu SVG!
  - Đặt định nghĩa vào `<defs><symbol id="sym-..." viewBox="...">...</symbol></defs>` sắp xếp theo ID tăng dần (deterministic diff).
  - Nếu `IconAssetProvider` trả `None` → render ô biểu tượng fallback có chữ viết tắt (`aka` hoặc 2–3 ký tự đầu) kèm cảnh báo `EXPORT_ICON_FALLBACK_USED` trong `ExportReport` (không lỗi).
- **Đường nối & Nhãn:**
  - `EdgeRoutingStyle::Orthogonal` → `<polyline>` hoặc `<path>` vuông góc; `SmoothStep` → `<path>` bo góc bán kính `r = 6` trên cùng chuỗi `EdgeRoute.points`.
  - `EdgeDirection`: `OneWay` (`marker-end`), `Bidirectional` (`marker-start` + `marker-end`), `None` (không mũi tên).
  - `EdgeSemanticStyle`: `dashed` (`stroke-dasharray="6 4"`), `emphasis` (`Primary` nét dày 2.2, `Muted` nét 1.2 màu nhạt).
  - Văn bản node & edge dùng **đúng `label_lines` và `subtitle_lines`** từ `LayoutResult` (không tự ngắt dòng lại), `<text>` + `<tspan>` chuẩn SVG 1.1, tuyệt đối không `<foreignObject>`.
- **Traceability (`AGENTS.md` §4):**
  - Mọi nhóm `<g>` gắn thuộc tính `data-p2a-id="<id>"`, `data-p2a-kind="container|node|edge|annotation"`, `data-p2a-entry-id="<catalog_entry_id>"` (nếu có).

### 3.2. PNG (`png.rs`, feature `png`)
- Chuyển trực tiếp chuỗi Pure SVG sang `usvg::Tree` (nhúng sẵn font sans-serif permissive như `DejaVu Sans` / `Inter` OFL hoặc `fontdb` có kiểm soát — xem Quyết định E1) rồi render ra `tiny_skia::Pixmap` và mã hóa PNG.
- Giới hạn an toàn: `scale ∈ [1.0, 4.0]`, `max_output_pixels = 32_000_000` (vượt ngưỡng trả `ExportError::LimitExceeded`, không OOM).

### 3.3. Draw.io `mxfile` XML (`drawio_export.rs` & `drawio_import.rs`)
- **Export (`DrawioExporter`):**
  - Sinh `<mxfile host="prompt2aws" version="1"><diagram id="..." name="..."><mxGraphModel>...` ở dạng `plain_xml` deterministic (E3).
  - Container → `<mxCell vertex="1" connectable="0" style="...group/aws4...">` với `<mxGeometry>` đúng `outer_rect` (tọa độ tương đối theo cha theo chuẩn Draw.io!).
  - Node → tra `CuratedServiceRule.drawio_shape` (nếu có, vd: `mxgraph.aws4.lambda_function`), nếu không có dùng shape chuẩn kèm `p2a_entry_id` attribute.
  - Edge → `<mxCell edge="1" source="..." target="...">` kèm `<Array as="points">` đúng `EdgeRoute.points` (bỏ điểm đầu/cuối trên cổng).
  - Tái chèn toàn bộ `page.projections.drawio.opaque_cells` và `opaque_pages` nguyên bản, báo `ExportFidelity::OpaquePreserved` nếu có opaque data.
- **Import (`DrawioImporter`):**
  - Giới hạn đầu vào: file tối đa `20 MiB`, giải nén `deflate_base64` tối đa `32 MiB` (chặn zip-bomb), cấm `<!DOCTYPE>` / `<!ENTITY>` (chặn XXE).
  - Hỗ trợ đọc cả `plain_xml` và `deflate_base64` (URL-decode + raw inflate `flate2`).
  - Map `mxCell` đã nhận diện về `Container` / `Node` / `Edge` + lưu tọa độ vào `layout_overrides` (có `pinned: true` để giữ nguyên bố cục gốc); mọi cell lạ/shape vẽ tay giữ nguyên trong `projections.drawio.opaque_cells` kèm `ProjectionWarning` (`OPAQUE_SHAPE_PRESERVED`).
  - **Không tự động ghi đè document đang mở:** Khi dùng ở ứng dụng, import trả preview và yêu cầu approval theo `AGENTS.md` §8.

---

## 4. Mở rộng `p2a-application` và `apps/prompt2aws-cli`

### 4.1. Use case trong `p2a-application`
- `ExportArchitectureRequest { page_id, format: ExportFormat (Svg | Png | Drawio | Mermaid | Json | Yaml), validator_options, layout_options, export_options }`
- `ExportArchitectureService::export(...)`: chạy `p2a-validator` → chặn nếu có error → chạy `p2a-layout` → gọi `p2a-export` → trả `ExportArchitectureResult { bytes, mime_type, fidelity, warnings, layout_quality }`.
- `ImportArchitectureService::import_drawio(bytes, options)`: parse Draw.io → chuẩn hóa + chạy `p2a-validator` → trả `ImportArchitectureResult { document, validation, fidelity, warnings, requires_approval: true }`.

### 4.2. Lệnh CLI mới
```text
prompt2aws render <file> --format <svg|png|drawio|mermaid> [--page <id>] [--out <path>]
                         [--scale <1..4>] [--strict-aws] [--catalog <dir>] [--json-report]
prompt2aws import drawio <file.drawio> --out <doc.p2a.yaml> [--json-report]
```
- CLI kiểm tra path an toàn (chặn path traversal/control char) trước khi ghi file; không chứa logic render/XML trong `apps/prompt2aws-cli`.

---

## 5. Dependency dự kiến & Kiểm tra License

| Crate | Mục đích | Crate sử dụng | License cần xác minh bằng `cargo deny` |
| :--- | :--- | :--- | :--- |
| `quick-xml` | Parse/sinh XML an toàn cho SVG sanitizer & Draw.io `mxfile` | `p2a-export` | MIT |
| `base64` | Giải mã/mã hóa payload Draw.io `deflate_base64` | `p2a-export` (đã có trong lockfile qua `ureq`) | MIT OR Apache-2.0 |
| `resvg` (kéo `usvg`, `tiny-skia`) | Rasterize SVG → PNG thuần Rust | `p2a-export` (chỉ dưới feature `png`, **chưa được bật mặc định**) | MPL-2.0 *(E1 gate: chưa được thêm vào `deny.toml` nếu chủ dự án chưa duyệt)* |

> **[!IMPORTANT] Cảnh báo License cho Quyết định E1:** `resvg` dùng license **MPL-2.0** (weak file-level copyleft, tương thích Apache-2.0 cho sản phẩm thương mại/mã nguồn mở nhưng hiện chưa nằm trong allow-list của `deny.toml`). Đội triển khai **không được tự ý thêm `"MPL-2.0"` vào `deny.toml`** nếu chủ dự án chưa duyệt E1. Phương án thay thế nếu không muốn MPL-2.0: giữ `p2a-export` xuất SVG/Draw.io/Mermaid thuần và tách PNG rasterizer thành optional CLI tool/plugin hoặc xác minh license trước khi thêm.

---

## 6. Chặng triển khai (3A → 3D) & Kế hoạch Test

### Gate xuyên suốt của Bước 3

Mỗi `ExportOutput`/`ImportOutput` phải chứa `document_revision`, `topology_fingerprint`, `full_fingerprint`, `catalog_content_hash` nếu dùng icon, `exporter_version` và `fidelity`. Golden snapshot không chứa timestamp động. Import/export path phải có rollback/preview contract; CLI là nơi duy nhất ghi file.

| Chặng | Nội dung | Điều kiện hoàn tất (DoD) |
| :--- | :--- | :--- |
| **3A** | Khung `crates/p2a-export`, `theme.rs`, `svg_sanitize.rs`, `PureSvgExporter` + `MermaidExporter`, nối `p2a-application` | Golden #1/#2/#3 xuất SVG hợp lệ (có nhúng icon thật từ catalog synced & fallback sạch khi metadata-only), 0 `<foreignObject>`, deterministic, WASM check PASS |
| **3B** | `DrawioExporter` + `DrawioImporter` (`plain_xml` & `deflate_base64`, bảo toàn `opaque_cells`/`opaque_pages`, chống XXE & deflate bomb) | Round-trip Golden #1 không mất node/edge; `drawio-plain-opaque.p2a.yaml` & `drawio-compressed-unsupported.p2a.yaml` bảo toàn opaque data kèm cảnh báo đúng |
| **3C** | `PngExporter` (feature `png`, kiểm soát font + `max_pixels`) — sau khi chốt license E1 | PNG magic bytes hợp lệ, kích thước đúng `bounds * scale`, từ chối vượt `max_pixels` |
| **3D** | Lệnh CLI `prompt2aws render` & `prompt2aws import drawio`, Golden export snapshots, ADR-002, toàn bộ Quality Gates | `fmt`, `clippy -D warnings`, `test --workspace --all-features`, WASM check (gồm `p2a-export --no-default-features`), `audit`, `deny` đều PASS |

---

## 7. Tiêu chí nghiệm thu (AGENTS §13.3)
- [x] Golden Fixture #1 → SVG có icon AWS thật (`27/27` service node nhúng SVG thật từ gói `2026-07-31`, `89,827` bytes), không có `<foreignObject>`, mở xem & rasterize ra PNG (`433,218` bytes) thành công.
- [x] Golden Fixture #1 → Draw.io XML (`25,785` bytes) với tọa độ tương đối theo parent cell + cạnh gắn `parent="1"`, import ngược lại giữ nguyên `9/9` containers, `27/27` nodes (kèm `catalog_ref`), `27/27` edges, `validation_errors: 0`.
- [x] Fixture Draw.io có `opaque_cells` và compressed payload (`plain_xml` & `deflate_base64` kể cả URL-encoded) được bảo toàn và phát `ProjectionWarning`.
- [x] XSS payload trong label / SVG icon bị vô hiệu hóa; XXE (`<!DOCTYPE>`/`<!ENTITY>`) và deflate bomb (`36 MiB`) trong `.drawio` bị chặn bằng `ExportError`.
- [x] `p2a-export --no-default-features` và cả 6 pure crates pass `cargo check --target wasm32-unknown-unknown`.
