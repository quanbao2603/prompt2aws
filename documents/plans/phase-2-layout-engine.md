# Kế hoạch triển khai Giai đoạn 2: `p2a-layout` (Compound Auto-Layout & Orthogonal Edge Router)

- **Trạng thái:** Đã triển khai hoàn tất Chặng 2A–2E và đã xác minh toàn bộ quality gates (`fmt`, `clippy -D warnings`, `test --workspace --all-features` 46/46, WASM check 5 pure crates + feature matrix, `cargo audit`, `cargo deny check`, real AWS `icons sync`, Golden #1–#3 baseline ratchet).
- **Ngày soạn:** 2026-12-02; **revision kế hoạch:** 2A-review. Bước 1 đã có code trong repository; phần kế hoạch cũ ghi “đã xanh” cần được hiểu là mục tiêu, không phải kết quả đã xác minh trong phiên rà soát này.
- **Phạm vi:** Triển khai `crates/p2a-layout`: từ topology đã qua validation cộng `layout_overrides` ra **hình học hoàn chỉnh** (khung lồng nhau, vị trí node, đường nối vuông góc, vị trí nhãn). Thêm use case `RenderArchitecture` tối thiểu trong `p2a-application`, lệnh `prompt2aws layout` và công cụ gỡ lỗi nhìn được kết quả.
- **Nền tảng phụ thuộc thực tế:** Bước 0 (`p2a-schema`), Bước 1 (`p2a-catalog`, `p2a-validator`, `prompt2aws-cli`) đã có source/fixture. Tuy nhiên cần chạy lại quality gate trong môi trường build được: lần rà soát này `cargo test --workspace` bị chặn bởi linker GNU thiếu `libgcc_eh/libgcc`; `cargo check --workspace --target wasm32-unknown-unknown` bị chặn bởi `getrandom` từ dependency network chưa bật cấu hình WASM. Không được ghi “đã xanh” cho tới khi các gap này được đóng hoặc tách gate đúng crate/feature.
- **Tài liệu chuẩn bắt buộc tuân thủ:** `.agents/AGENTS.md` (đặc biệt §4 `p2a-layout`, §5 topology/layout, §12 resource limits, §13.1 test domain), `documents/schema/schema-dsl-spec.md` (revision 1.2; `p2a-schema` đã nhận field optional `ContainerLayoutOverride.direction`, còn layout algorithm 2B chưa dùng field này), `documents/kiến trúc tổng thể.md` và quyết định D5/D7/D10 trong mục 13 của kế hoạch này.
- **Vị trí trong lộ trình:** Đây là “trái tim kỹ thuật” của dự án. Theo AGENTS §19, thứ tự ưu tiên là *Schema → Validate → Compound layout + orthogonal routing → SVG/Draw.io export*. Bước 3 (`p2a-export`) sẽ đọc trực tiếp kết quả của Bước 2.

---

## 0. Kết quả rà soát trước khi lên kế hoạch

### 0.1. Hiện trạng đã xác minh trong repo

| Hạng mục | Bằng chứng | Hệ quả cho Bước 2 |
|---|---|---|
| Schema đã đủ dữ liệu đầu vào | `crates/p2a-schema/src/layout.rs`: `LayoutOverrides` có `containers` (`x,y,w,h,pinned,locked,collapsed,layer_id`), `nodes` (`x,y,w,h,pinned,label_position,layer_id`), `edges` (`source_port,target_port,waypoints,label_offset,color`), `annotations`, `theme`; `ArchitecturePage.direction` | Không cần đổi cấu trúc dữ liệu để bắt đầu. Cần làm rõ *ngữ nghĩa* các trường (mục 0.3, 5) |
| Golden Fixture #1 là bài test khó thật | `fixtures/schema/aws-workload-discovery.p2a.yaml`: 9 container lồng 4 cấp, 27 node, 27 edge, có edge **node → container** (`e09`) và edge hai chiều | Là thước đo chính của Bước 2 |
| Fixture logical (#2) và shorthand | `logical-architecture.p2a.yaml`, `shorthand-single-page.p2a.yaml` | Layout phải provider-neutral: không phụ thuộc AWS |
| Validator tách khỏi layout | `p2a-validator` kiểm AWS scope; `p2a_schema::validate_document` kiểm cấu trúc đồ thị | Layout chỉ cần precondition cấu trúc (không cycle, parent tồn tại). Luật AWS không thuộc layout |
| Pure crates WASM gate | Kế hoạch Bước 1 yêu cầu `cargo check -p p2a-schema -p p2a-catalog -p p2a-validator --target wasm32-unknown-unknown`; chưa được xác minh lại trong phiên này, và full workspace check hiện bị chặn bởi dependency/feature môi trường | `p2a-layout` phải giữ đúng bar này; chỉ ghi PASS sau crate-level check thành công |

### 0.2. Phát hiện từ ảnh mẫu và icon thật (đã đối chiếu)

| # | Quan sát | Hệ quả thiết kế |
|---|---|---|
| O1 | Luồng chính của trang chảy trái → phải, nhưng **Image deployment component chảy từ trên xuống**, còn Cost component có luồng ngược chiều (CUR → S3 CURBucket đi sang trái) | Hướng chảy có thể khác nhau theo từng container. v1 dùng hướng của page; hướng theo container là hạng mục cải tiến, cần quyết định schema (D10) |
| O2 | Có edge kết thúc ở **viền container** (S3 WebUIBucket → Storage management component) | Cổng (port) phải tồn tại cả trên container, không chỉ node |
| O3 | Edge **xuyên viền container** (Users → CloudFront đi vào AWS Cloud; AppSync → Lambda trong VPC) và có edge đi **vòng dài** quay ngược (Fargate → AppSync) | Router cần xử lý back-edge, chi phí khi cắt viền container, và tránh chạy dọc viền |
| O4 | Có mũi tên hai chiều (Lambda ↔ Neptune) | Hình học chỉ cần một polyline; hướng mũi tên là việc của exporter |
| O5 | Nhãn 2 dòng nằm **dưới** icon. Đường nối xuống Storage management xuất phát từ **dưới nhãn** | Vật cản của node gồm hai hình chữ nhật: icon và nhãn. Cổng trái/phải/trên nằm ở icon, cổng dưới nằm ở đáy nhãn |
| O6 | Một số khung có icon góc trên-trái (VPC, Private subnet), khung `component_group` nét đứt xám chỉ có tiêu đề, không icon | Header container có hai kiểu chiều cao; layout phải biết container nào có icon |
| O7 | Icon thật: service `viewBox 80`, resource `48`, group `40`, category `80`; tên file ghi nhãn 64/48/32 | Icon là SVG co giãn. Kích thước layout là **hằng số danh định** (64/48/32), tuyệt đối không đọc từ SVG. Catalog thật có 13 group (`aws-cloud`, `region`, `virtual-private-cloud-vpc`, `private-subnet`, `public-subnet`, `auto-scaling-group`, `aws-account`, `corporate-data-center`, ...). Availability Zone và Security group không có icon group |

### 0.3. Khoảng trống còn lại của Bước 1 ảnh hưởng Bước 2

Các mục này được xử lý ở **Chặng 2A (housekeeping)** trước khi thêm code mới:

| ID | Khoảng trống | Hành động |
|---|---|---|
| H1 | `cargo audit` và `cargo deny check` chưa được xác minh trong phiên rà soát | Cài/chạy hai công cụ, ghi kết quả; đây là quality gate bắt buộc của AGENTS §13.6 |
| H2 | Parser ZIP đã có nhưng cần xác nhận catalog/asset fixture thật trước khi layout dùng metric/icon assumptions | Chạy `icons sync` với gói AWS thật khi có mạng; nếu không, giữ synthetic fixture và đánh dấu gap. Layout không được đọc SVG trực tiếp |
| H3 | `p2a-application` chưa có trong workspace, nhưng AGENTS đã quy định use case `RenderArchitecture` | Chọn D5: thêm application seam tối thiểu ngay ở 2A, chưa chuyển toàn bộ orchestration/adapter vào đó |
| H4 | Schema hiện có `LayoutOverrides`/`ArchitecturePage.direction` nhưng chưa có `ContainerLayoutOverride.direction`, và spec revision vẫn 1.1 | Chọn D10: bổ sung field optional theo migration tương thích ngược, nâng spec revision lên 1.2 trước khi layout code đọc field |
| H5 | Build native trên Windows GNU có thể thiếu linker/runtime; WASM workspace có dependency `getrandom` cần feature/config phù hợp | Thêm/hoàn thiện reproducible build script; tách `cargo check -p p2a-layout --target wasm32-unknown-unknown` khỏi workspace check và xử lý feature của dependency trước khi ghi PASS |
| H6 | `p2a-layout` không được phụ thuộc `p2a-catalog`, nhưng header icon decision đang nói về catalog group icon | Dùng bảng semantic `ContainerKind -> has_header_icon` trong layout metrics; catalog chỉ là evidence để xây bảng, không phải runtime dependency |
| H7 | `p2a-schema::canonicalize_document` hiện chuẩn hóa entity order nhưng layout result/options hash contract chưa có implementation | Chốt canonical serialization cho options, stable `options_hash`, `layout_engine_version`; snapshot phải chứa fingerprints để phát hiện stale result |
| H8 | `debug-svg` có thể bị hiểu là export production | Bắt buộc feature opt-in, output in-memory qua API riêng; CLI chịu trách nhiệm ghi file và phải gắn generated header, không để layout crate I/O |
| H9 | Baseline JSON mẫu đang đặt các số đo soft bằng `0` | Không commit baseline giả. Chỉ sinh sau khi thuật toán chạy; hard metrics phải bằng 0, soft metrics lấy số thật và có schema/version.

### 0.4. Tự viết hay dùng thư viện có sẵn (khảo sát crates.io ngày 2026-12-02)

| Ứng viên | License | Quan sát | Quyết định |
|---|---|---|---|
| `elk-layout` (repo `openedges/elk-rs`) | **EPL-2.0 OR GPL-3.0-or-later** | Có compound và định tuyến. Dự án mới (709 lượt tải). License **không nằm trong allow-list của `deny.toml`**; kết quả tìm kiếm web ban đầu mô tả sai là "permissive" | **Không dùng làm dependency.** Chỉ dùng ELK làm tài liệu tham chiếu thuật toán |
| `rust-sugiyama` | MIT | Layered phẳng, không compound, không ràng buộc ghim, kéo theo `petgraph` | Không dùng |
| `layout-rs` | MIT | Kiểu Graphviz, không compound vuông góc có vật cản | Không dùng |
| `petgraph` | MIT OR Apache-2.0 | Tiện ích đồ thị tổng quát | Không cần; cấu trúc dữ liệu của layout đủ nhỏ để tự viết |

**Lý do tự viết:** (1) cần hình học **số nguyên** để cùng một kết quả trên native và WASM; (2) cần ngữ nghĩa ghim/ghi đè riêng (mục 5); (3) cần định tuyến có vật cản là icon + nhãn + header container; (4) cần `ID`-canonical để kết quả là hàm thuần của `fingerprint_full`. Không thư viện nào ở trên đáp ứng đủ bốn điều này. Không có dependency mới, nên không có license mới phải duyệt.

**Tham chiếu thiết kế** (không sao chép mã):
- `next-ai-draw-io/.../grid-route.ts`: ý tưởng *gap/track* (đường chung kênh được chia track, gap nở theo số track) và đặt nhãn ở "chỗ trống đầu tiên".
- `next-ai-draw-io/.../line-repair.ts`: A\* trên lưới với bảng chi phí (`STEP=10, BEND=20, CROSS=12, THROUGH=400, ALONG=80`, ...). Bài học: chi phí chạm vật cản phải gần như cấm, chi phí uốn cong và chạy dọc đường khác phải đủ lớn.
- `OpenArchFlow/src/lib/store.ts` (ELK phẳng, **lọc bỏ node con**) và `StyledEdge.tsx` (chọn cạnh theo `dx/dy`, không tránh vật cản): đây là các điểm yếu cần vượt qua.

---

## 1. Mục tiêu và phi mục tiêu

### 1.1. Mục tiêu
1. Với Golden Fixture #1, `layout` cho ra bố cục **đọc được ngay, không chồng chéo**: 0 node đè nhau, mọi con nằm trong cha, 0 đường nối xuyên qua node không liên quan, mọi đoạn thẳng đều ngang hoặc dọc.
2. Dàn trang **phân cấp từ trong ra ngoài** cho độ sâu bất kỳ, kể cả edge nối tới container.
3. **Kết quả là hàm thuần và xác định**: cùng tài liệu chuẩn hóa và cùng options cho cùng kết quả, trên native lẫn WASM, không phụ thuộc thứ tự khai báo.
4. **Tôn trọng tuyệt đối thao tác kéo tay**: phần tử đã ghim không bao giờ bị dời hay bị xóa; mọi xung đột phải báo bằng diagnostic có mã ổn định.
5. Có **thước đo chất lượng bằng số** và cơ chế ratchet để cải tiến sau này không làm tệ đi.
6. Chạy trong giới hạn rõ ràng, hỗ trợ hủy, không treo trên đầu vào xấu hoặc quá lớn.

### 1.2. Phi mục tiêu của Bước 2
- Xuất SVG/PNG/Draw.io: thuộc Bước 3 (`p2a-export`). Chỉ có `debug-svg` để nhìn bằng mắt (D7).
- Canvas kéo thả, gửi `LayoutPatch`: thuộc giai đoạn Local Web Canvas.
- Gọi AI hoặc đưa tọa độ vào prompt: cấm tuyệt đối (AGENTS §18).
- Chế độ layout *ổn định tăng dần* (giữ vị trí cũ của phần tử chưa ghim khi thêm node): chỉ chừa điểm gắn (`LayoutOptions`), chưa làm.
- Hướng chảy riêng cho từng container, network simplex, Brandes–Köpf: nằm ở Chặng 2F và chỉ làm nếu baseline cho thấy cần.
- Đa luồng: loại bỏ để giữ tính xác định.

---

## 2. Kiến trúc phụ thuộc và các bất biến

```text
apps/prompt2aws-cli  (inbound adapter: đọc file, chọn catalog, gọi application service)
        │
        └──→ crates/p2a-application (seam tối thiểu của D5)
                    ├──→ crates/p2a-validator   (Bước 1)
                    └──→ crates/p2a-layout      (Bước 2, hàm thuần)
                                │
                                └──→ crates/p2a-schema (canonicalize, overrides, diagnostics)
```

`p2a-layout` **chỉ phụ thuộc `p2a-schema`**. Không phụ thuộc `p2a-catalog`, `p2a-validator`, framework, I/O, mạng, hệ điều hành hoặc đồng hồ. `p2a-layout` không đọc `CatalogRef`, SVG hoặc AWS rule để quyết định hình học; metrics nhận semantic kind/flags đã chuẩn hóa. `p2a-application` ở Chặng 2A chỉ là orchestration seam: nhận dependency/registry đã được CLI lắp ráp, gọi validator rồi layout, không chuyển business logic hoặc filesystem vào crate layout.

### 2.1. Ranh giới D5 sau khi chốt

- `p2a-application` được tạo **ngay ở Chặng 2A nhưng tối thiểu**, chỉ để định nghĩa `RenderArchitecture`/`LayoutService` và tránh để CLI sở hữu nghiệp vụ lâu dài.
- CLI vẫn là inbound adapter: đọc document, load catalog, tạo validator/layout dependencies, gọi application service, map result thành text/JSON/exit code và tự ghi `--debug-svg`.
- Không đưa persistence, HTTP, filesystem hoặc CLI DTO vào `p2a-application` ở Chặng 2A.
- Bước 3 chỉ mở rộng cùng seam này cho export/SVG/Draw.io; không cần di chuyển orchestration lần hai.

### Các bất biến không được vi phạm

| ID | Bất biến | Cách ép bằng máy |
|---|---|---|
| L1 | **Thuần:** không I/O, không đồng hồ, không số ngẫu nhiên, không luồng, không lặp qua `HashMap` | Chỉ dùng `Vec`/`BTreeMap`; test tính xác định và metamorphic |
| L2 | **Chỉ nhận tài liệu hợp lệ về cấu trúc.** Precondition sai trả `LayoutError`, không panic, không tự sửa | Test với tài liệu có cycle, parent thiếu, ID trùng |
| L3 | **Không ghi vào tài liệu.** `LayoutResult` là hình chiếu dẫn xuất, không phải nguồn sự thật; nếu cache thì khóa theo `fingerprint_full` + hash options + phiên bản layout | Hàm nhận `&ArchitectureDocument`; test tài liệu không đổi |
| L4 | **Hình học số nguyên `i32`.** `f64` chỉ xuất hiện ở ranh giới đọc override, có quy tắc làm tròn và kiểm tra khoảng giá trị | `clippy` cấm `f32/f64` ngoài module `overrides` (kiểm bằng test tìm kiếm mã) |
| L5 | **Tính xác định:** kết quả chỉ phụ thuộc `canonicalize_document(doc)` và options; thứ tự khai báo không ảnh hưởng | Test hoán vị thứ tự thực thể cho kết quả y hệt |
| L6 | **Ghim của người dùng là bất khả xâm phạm:** không dời, không xóa; xung đột báo `LAYOUT_*` | Test metamorphic mục 9.3 |
| L7 | **Chỉ Rust quyết định hình học.** Không có đường nào để LLM đưa tọa độ vào layout ngoài `layout_overrides` do canvas ghi | Đã chặn ở `wire.rs` (Bước 0) |
| L8 | **Có giới hạn và hủy được:** mọi pha lặp có trần số vòng; có `LayoutLimits` và hàm kiểm tra hủy | Test giới hạn và hủy |
| L9 | Không `unwrap()`/`expect()`/`panic!()`; chỉ số truy cập an toàn; số học bão hòa hoặc kiểm tra | `clippy` cấm sẵn ở workspace |
| L10 | **WASM-verified:** `cargo check -p p2a-layout --target wasm32-unknown-unknown` | Gate bắt buộc |

---

## 3. Hợp đồng công khai (API và kiểu dữ liệu)

### 3.1. Hàm chính

```rust
pub fn layout_page(
    doc: &ArchitectureDocument,
    page_id: &str,
    options: &LayoutOptions,
    measurer: &dyn TextMeasurer,
    should_cancel: &dyn Fn() -> bool,
) -> Result<LayoutResult, LayoutError>;

pub fn layout_document(/* tương tự, trả về kết quả cho từng page */) -> Result<Vec<LayoutResult>, LayoutError>;
```

- `TextMeasurer` là trait nhỏ (đo chiều rộng một dòng chữ theo cỡ chữ). Mặc định `ApproxTextMeasurer` dùng **bảng độ rộng ký tự theo số nguyên** (đơn vị trăm em) nên xác định tuyệt đối; ký tự CJK rộng 1.0 em. Exporter ở Bước 3 **phải dùng đúng các dòng đã ngắt** do layout trả về để chữ khớp khung.
- `should_cancel` là hàm gọi lại, được thăm dò ở mọi vòng lặp lớn; trả `true` thì kết thúc bằng `LayoutError::Cancelled`.

### 3.2. `LayoutResult` (dữ liệu dẫn xuất)

| Trường | Nội dung |
|---|---|
| `page_id`, `layout_version`, `options_hash` | Nhận diện kết quả để cache và kiểm tra tương thích |
| `bounds` | Hình chữ nhật bao toàn bộ; **không dịch gốc tọa độ** (xem D2) |
| `containers: BTreeMap<id, ContainerGeometry>` | `outer_rect`, `header_rect`, `icon_rect` (có thể rỗng), `title_rect`, `collapsed`, cấp lồng |
| `nodes: BTreeMap<id, NodeGeometry>` | `body_rect` (icon), `label_rect`, `label_lines` (đã ngắt dòng), `ports` đã gán |
| `edges: BTreeMap<id, EdgeRoute>` | `points` (polyline vuông góc, đầu cuối nằm trên cổng), `source_side`, `target_side`, `origin` (`auto` hoặc `pinned`), `label_rect` |
| `annotations` | Hình chữ nhật đã đặt |
| `hidden_ids` | ID bị ẩn do ancestor bị `collapsed` (exporter và canvas bỏ qua) |
| `diagnostics: Vec<ValidationIssue>` | Dùng lại kiểu của `p2a-schema`, mã `LAYOUT_*` ổn định |
| `stats` | Số vòng, số ô lưới đã mở, số lần fallback |

Lỗi biên (`LayoutError`): `InvalidTopology`, `LimitExceeded`, `Cancelled`, `PageNotFound`, `Internal` (đều có mã ổn định; không có `String` trần).

### 3.3. `LayoutMetrics` (giá trị khởi điểm, hiệu chuẩn ở 2E)

| Tham số | Giá trị khởi điểm | Ghi chú |
|---|---|---|
| Lưới `GRID` | 8 | Mọi vị trí tự động đều bám lưới |
| Thân service / resource, actor / traffic_source / custom | 64×64 / 48×48 | Kích thước danh định, không đọc từ SVG (O7). Chế độ `card` dùng thân lớn hơn |
| Nhãn: cỡ chữ, cao mỗi dòng, rộng tối đa, khoảng cách tới thân | 12, 16, 144, 8 | Nhãn **không bị cắt chữ**; vượt 8 dòng thì nới rộng và báo `LAYOUT_LABEL_TOO_LONG` |
| Header container có icon / không icon | 32 / 24 | Quyết định theo bảng `ContainerKind → có icon` (O6) hoặc `icon_ref` |
| Đệm trong container (trái/phải/dưới), khoảng cách giữa con | 16, 24 | |
| Khoảng cách node trong một layer, khoảng cách giữa layer (nền) | 24, 64 | Khoảng cách layer nở thêm theo số track kênh (mục 4.5) |
| Khoảng cách giữa các thành phần liên thông | 48 | |
| Lề ngoài cùng của page | 24 | |
| `clearance` của đường nối với vật cản, khoảng cách giữa hai track | 8, 8 | |

---

## 4. Pipeline thuật toán

```mermaid
flowchart TD
    P0["P0 Precondition + canonicalize"] --> P1["P1 Scene: ẩn do collapse, kích thước override"]
    P1 --> P2["P2 Đo footprint node và tiêu đề container"]
    P2 --> P3["P3 Nâng cạnh lên mức LCA"]
    P3 --> P4["P4 Layered layout theo từng cấp, từ trong ra ngoài"]
    P4 --> P5["P5 Tính kích thước container, đặt vị trí từ ngoài vào trong"]
    P5 --> P6["P6 Áp dụng ghim + giải xung đột"]
    P6 --> P7["P7 Gán cổng, dàn đều cổng"]
    P7 --> P8["P8 Định tuyến vuông góc"]
    P8 --> P9["P9 Nhãn, annotation, số đo, diagnostics"]
```

### 4.1. P0 Precondition và chuẩn hóa
Gọi kiểm tra cấu trúc của `p2a-schema` (ID duy nhất, parent tồn tại, không cycle, endpoint cạnh tồn tại, số hữu hạn). Lỗi → `LayoutError::InvalidTopology` kèm `ValidationReport`. Sau đó lấy bản `canonicalize_document` để mọi bước sau chạy trên thứ tự ID (L5).

### 4.2. P1 Scene
- Dựng cây phân cấp từ `parent` của container, node, annotation.
- Container có `collapsed = true` được coi là một khối nhỏ; mọi hậu duệ vào `hidden_ids`. Cạnh có đầu mút bị ẩn được **nâng lên ancestor nhìn thấy gần nhất** (O2).
- Kích thước override (`w,h`) của node được dùng làm kích thước thân.
- Độ hiển thị của layer (`visible/locked`) **không ảnh hưởng hình học**, để kết quả ổn định (D11).

### 4.3. P2 Đo
Mỗi node có footprint là hợp của **hai hình chữ nhật**: thân (icon) và nhãn, vị trí nhãn theo `label_position` (mặc định dưới). Nhãn được ngắt dòng bằng thuật toán tham lam theo chiều rộng tối đa. Tiêu đề container đo để suy ra **chiều rộng tối thiểu** của container.

### 4.4. P3 Nâng cạnh (edge lifting)
Với mỗi cạnh `(u, v)`, tìm tổ tiên chung thấp nhất (LCA). Ở cấp của LCA, cạnh trở thành cạnh giữa hai **con trực tiếp của LCA** chứa `u` và `v`. Các cạnh nâng lên được gộp, trọng số bằng số cạnh gốc. Trường hợp đặc biệt:
- Cạnh nối container với hậu duệ của chính nó: không tham gia ràng buộc layer, chỉ tham gia định tuyến.
- Cạnh tự khuyên (`from == to`): không tham gia layer; định tuyến thành vòng nhỏ ở góc trên-phải.
- Cạnh song song: gộp trọng số ở P4, tách cổng ở P7.

### 4.5. P4 Layered layout theo từng cấp
Chạy cho mỗi container (hậu thứ tự), và cho cấp gốc. Các con của một cấp được xử lý như một đồ thị phẳng đã biết kích thước.

1. **Tách thành phần liên thông** (vô hướng trên cạnh đã nâng). Thành phần cô lập (kể cả node đơn lẻ) được xếp sau, theo ID.
2. **Phá chu trình:** Eades–Lin–Smyth tất định (đảo cạnh quay lui), hòa theo ID.
3. **Chia layer:** đường dài nhất từ nguồn, sau đó kéo các đỉnh chỉ có cạnh ra về sát layer đích để rút ngắn cạnh. Nâng cấp lên network simplex chỉ khi baseline cho thấy cần (2F).
4. **Node giả** cho cạnh dài hơn một layer, chỉ dùng để giảm giao cắt.
5. **Sắp thứ tự:** quét lên/xuống tối đa 24 lượt theo median có trọng số, hòa bằng barycenter rồi ID, kèm bước hoán vị lân cận; giữ phương án ít giao cắt nhất.
6. **Tọa độ chéo trục:** v1 dùng đặt theo median kèm giãn cách tối thiểu rồi nén; chỉ chuyển sang Brandes–Köpf nếu số đo cho thấy lợi ích (2F).
7. **Khoảng cách layer theo mật độ kênh:** gap = nền + (số cạnh đi qua gap) × `track`, có trần, để dành chỗ cho đường nối (ý tưởng từ `grid-route.ts`).
8. **Hướng:** tính trong hệ "trục layer × trục chéo" rồi ánh xạ ra `LR`, `TB`, `RL`, `BT` (hoán đổi kích thước khi `TB/BT`, lật gương khi `RL/BT`).
9. **Đóng gói thành phần liên thông** theo kiểu kệ (shelf) trong khung có tỉ lệ khung hình mục tiêu, sắp theo ID nhỏ nhất của thành phần để ổn định khi thêm node.

### 4.6. P5 Kích thước và vị trí container
- **Từ trong ra ngoài:** kích thước container = bao của các con + đệm + header; chiều rộng không nhỏ hơn tiêu đề; không nhỏ hơn `w,h` override (D3).
- **Từ ngoài vào trong:** vị trí tuyệt đối = gốc nội dung của cha + vị trí cục bộ. Cấp gốc đặt tại `(0,0)`.

### 4.7. P6 Áp dụng ghim và giải xung đột
Quy tắc ưu tiên: **ghim của node > ghim của container > tự động**.
1. Đặt phần tử đã ghim tại tọa độ tuyệt đối. Container chưa ghim chứa nó tự co giãn để bao (`rect = hợp(ghim, bao của con + đệm)`).
2. Con *chưa ghim* của container đã ghim di chuyển theo container (tịnh tiến cả cây con); con *đã ghim* giữ nguyên.
3. Anh em chưa ghim đè lên vùng đã ghim được **đẩy** dọc trục chảy rồi trục chéo theo thứ tự ID, cả cây con cùng dịch; lặp có trần `8 × số phần tử`. Phép đẩy đơn điệu nên hội tụ.
4. Hai phần tử đã ghim đè nhau: là lựa chọn của người dùng, chỉ báo `LAYOUT_PINNED_OVERLAP`.

### 4.8. P7 Cổng
- **Chọn cạnh (side)** theo vị trí tương đối và hướng chảy: cạnh "đi tới" ưu tiên; cạnh quay ngược và cạnh cùng layer ưu tiên trên/dưới. Cổng trái/phải/trên đặt ở **thân icon**, cổng dưới đặt ở **đáy nhãn** (O5).
- **Dàn đều cổng:** với `k` cạnh cùng một mặt, vị trí là các phân điểm `(i+1)/(k+1)`, sắp theo vị trí trục chéo của đầu mút kia (rồi theo ID), bám lưới. Nếu mặt quá chật thì chia sẻ cổng và báo `LAYOUT_PORT_OVERFLOW`.
- Container có cổng trên viền, né vùng tiêu đề.
- **Định tuyến hai lượt:** lượt 1 chọn cạnh bằng cổng ở giữa mặt; lượt 2 dàn đều cổng rồi định tuyến lại chính thức.

### 4.9. P8 Định tuyến vuông góc

**Thuật toán (D6):** A\* trên lưới số nguyên bước `GRID`, trạng thái `(ô, hướng)` để tính phí uốn cong; hàng đợi ưu tiên theo `(f, g, y, x, hướng)` nên hòa phân giải tất định.

| Thành phần chi phí | Giá trị khởi điểm | Ghi chú |
|---|---|---|
| Một bước đi | 1 | |
| Uốn cong | 12 | Ít đoạn gãy dễ đọc hơn |
| Cắt đường đã định tuyến | 10 | |
| Chạy trùng một đoạn của đường khác | 40 | Sau đó còn bước nudging |
| Sát vật cản (trong `clearance`) | 3 mỗi bước | |
| Đi qua vùng tiêu đề container khác | 50 | Vật cản mềm |
| Chạy dọc viền container | 20 | Tránh nhìn như viền |
| Cắt viền container | 4 | Hợp lệ nhưng có phí nhỏ |
| Rời container chứa cả hai đầu mút | 6 | Ưu tiên ở trong |
| Xuyên node / nhãn không liên quan | **cấm** | Chỉ nới khi không còn đường nào |

- **Vật cản:** mọi node là hai hình chữ nhật (thân và nhãn), mọi tiêu đề container, và nội thất của container mà cạnh kết thúc trên viền của nó (cạnh tới container đi vào từ ngoài).
- **Thứ tự định tuyến:** nhịp cạnh ngắn trước, hòa theo ID, để cạnh ngắn được thẳng và cạnh dài vòng quanh.
- **Nudging:** sau khi định tuyến, các đoạn trùng phương của các cạnh khác nhau được tách thành track song song trong bề rộng kênh còn trống. Nếu không tách được, giữ nguyên và báo `LAYOUT_EDGE_OVERLAP_UNRESOLVED`.
- **Fallback có kiểm soát:** không có đường → nới vật cản mềm → vẫn không có → đường chữ L/Z và báo `LAYOUT_ROUTE_FALLBACK`; không bao giờ im lặng.
- **Giới hạn:** nếu số ô lưới vượt `max_router_cells`, tăng bước lưới 8 → 16 → 32 và ghi vào `stats`.
- **Kiểu định tuyến theo theme:** `orthogonal` và `smooth_step` dùng cùng hình học (bo góc là việc của exporter); `straight` là đoạn thẳng giữa hai cổng; `bezier` dùng hình học vuông góc kèm `LAYOUT_ROUTING_STYLE_FALLBACK`.
- **Đường đã ghim:** nếu có `waypoints`, polyline = cổng nguồn → waypoints → cổng đích, **chỉ chuẩn hóa thành vuông góc** (chèn khuỷu), không định tuyến lại. Nếu giao node không liên quan thì chỉ cảnh báo `LAYOUT_PINNED_ROUTE_CROSSES_NODE`.

### 4.10. P9 Nhãn, annotation, số đo
- Nhãn cạnh đặt tại **ứng viên đầu tiên không chồng** (giữa đoạn dài nhất, rồi các vị trí lân cận), cộng `label_offset` của override.
- Annotation: gắn theo `attach_to` vào ô trống gần nhất; không gắn thì xếp ở cấp của `parent`.
- Tính số đo chất lượng (mục 6) và tập hợp diagnostics.

---

## 5. Ma trận xử lý `layout_overrides`

| Trường override | Ngữ nghĩa trong layout | Diagnostic liên quan |
|---|---|---|
| `nodes[id].x,y` với `pinned: true` | Tọa độ **tuyệt đối** của *thân icon*; thiếu `x` hoặc `y` thì bỏ ghim | `LAYOUT_PIN_INCOMPLETE` |
| `nodes[id].x,y` với `pinned: false` | Bỏ qua (tọa độ cũ không tác dụng) | không |
| `nodes[id].w,h` | Kích thước thân, luôn được tôn trọng khi có | không |
| `nodes[id].label_position` | Đổi vị trí nhãn, ảnh hưởng footprint và cổng | không |
| `containers[id].x,y` với `pinned: true` | Góc trên-trái tuyệt đối của container; **có thể bị nới** nếu node đã ghim nằm ngoài (node ưu tiên hơn) | `LAYOUT_CONTAINER_PIN_EXPANDED` |
| `containers[id].w,h` | **Kích thước tối thiểu**; container tăng nếu nội dung cần (D3) | `LAYOUT_PINNED_SIZE_GROWN` (thông tin) |
| `containers[id].locked` | Chỉ là trạng thái khóa kéo của canvas, **layout bỏ qua** | không |
| `containers[id].collapsed` | Container thu gọn thành khối nhỏ, hậu duệ ẩn, cạnh nâng lên container | `hidden_ids` |
| `*.layer_id`, `layers[*]` | Chỉ là hiển thị; không đổi hình học (D11) | không |
| `edges[id].source_port/target_port` | Cổng cố định (cạnh và `offset ∈ [0,1]`); phần còn lại vẫn tự định tuyến | không |
| `edges[id].waypoints` | Đường cố định (mục 4.9) | `LAYOUT_PINNED_ROUTE_CROSSES_NODE` |
| `edges[id].label_offset`, `color` | Dịch nhãn; `color` chỉ chuyển nguyên cho exporter | không |
| `annotations[id].*` | Ghim vị trí và kích thước | như node |
| `theme.node_display` | Chọn bộ `LayoutMetrics` (`icon` hoặc `card`) | không |
| `theme.edge_routing` | Chọn kiểu định tuyến (mục 4.9) | `LAYOUT_ROUTING_STYLE_FALLBACK` |
| Override trỏ ID không tồn tại | Bỏ qua, **không xóa khỏi tài liệu** | `LAYOUT_ORPHAN_OVERRIDE_IGNORED` |

---

## 6. Số đo chất lượng và ngưỡng

### 6.1. Bất biến cứng (phải bằng 0 với 3 Golden Fixtures)

| Số đo | Định nghĩa |
|---|---|
| `node_overlaps` | Số cặp thân/nhãn node giao nhau |
| `containment_violations` | Số con (node, container, annotation) không nằm trọn trong cha |
| `sibling_container_overlaps` | Số cặp container anh em giao nhau (không do ghim) |
| `edge_node_intersections` | Số đoạn của cạnh xuyên thân hoặc nhãn của node không phải đầu mút |
| `non_orthogonal_segments` | Số đoạn không ngang cũng không dọc (trừ kiểu `straight`) |
| `collinear_edge_overlaps` | Số cặp đoạn của hai cạnh khác nhau trùng phương và chồng lên nhau (trừ đầu mút chung) |
| `non_finite_or_overflow` | Giá trị ngoài miền `i32` an toàn |

### 6.2. Số đo mềm (ratchet theo baseline)

`edge_crossings`, `total_bends`, `total_edge_length`, `bounds_area`, `aspect_ratio`, `label_overlaps`, `fallback_routes`, `unresolved_overlaps`.

**Quy trình baseline:** lần chạy đầu ghi số đo vào `fixtures/layout/baseline.metrics.json`. Test **thất bại nếu số đo tệ hơn baseline**; khi cải tiến thật, chạy `P2A_BLESS=1 cargo test -p p2a-layout --test golden_layout` để cập nhật có chủ đích. Không bịa ngưỡng trước khi có số đo thật.

### 6.3. Kỳ vọng định tính cho Golden Fixture #1 (đối chiếu ảnh mẫu)
- `Users` nằm ngoài `AWS Cloud` và ở phía trước dòng chảy (trái nhất với `LR`).
- Chuỗi `CloudFront → S3 → WAF → AppSync` đọc được theo một hướng.
- Hai component trong Private subnet nằm trong VPC, VPC nằm trong AWS Cloud, và cả bốn cấp lồng nhau hiện đúng thứ bậc.
- Cạnh tới `Storage management component` kết thúc trên viền container.
- Không có cạnh nào chạy dọc theo viền khung trong suốt chiều dài.

*(Giống ảnh pixel-by-pixel không phải mục tiêu; mục tiêu là các bất biến cứng và số đo mềm không tệ đi.)*

---

## 7. Tích hợp CLI và công cụ gỡ lỗi

```text
prompt2aws layout <file> [--page <id>] [--strict-aws] [--catalog <dir>]
                         [--json] [--metrics] [--debug-svg <path>]
```

- Lệnh **bắt buộc chạy `p2a-validator` trước**; nếu có lỗi chặn thì dừng, không layout (AGENTS §3.3).
- `--json` in `LayoutResult`; `--metrics` in các số đo của mục 6; mã thoát `1` khi có vi phạm bất biến cứng.
- `--debug-svg` (cần feature `debug-svg`, D7) vẽ hình chữ nhật, nhãn dạng text và polyline có mũi tên theo màu từng loại container. **Đây là công cụ nhìn bằng mắt, không phải định dạng xuất**; không dùng `<foreignObject>` và không dùng trong luồng sản xuất.
- Orchestration `validate → layout` gọi qua seam tối thiểu của `p2a-application` ngay từ 2A (D5). CLI vẫn đọc/ghi và map output; Bước 3 chỉ mở rộng cùng use case cho export, không di chuyển orchestration lần hai.
- Tùy chọn ở Chặng 2E: thêm `export-json-schema layout-result` để sinh JSON Schema và (nếu frontend cần) kiểu TypeScript từ hợp đồng Rust.

---

## 8. Dependency và kiểm tra license/WASM

| Crate | Mục đích | Trạng thái |
|---|---|---|
| `p2a-schema` | Kiểu canonical, `canonicalize_document`, `ValidationIssue` | Đã có |
| `serde`, `serde_json` | Tuần tự hóa `LayoutResult` | Đã có trong workspace |
| `thiserror` | `LayoutError` | Đã có |
| `sha2`, `hex` | Hash của kết quả và options | Đã có |
| `schemars` | JSON Schema cho `LayoutResult` (tùy chọn, 2E) | Đã có |

**Không thêm dependency ngoài mới** (nên không có license mới cần duyệt, `deny.toml` giữ nguyên). Không dùng `rand`, `rayon`, `petgraph`, `elk-layout`. Test thuộc tính dùng **bộ sinh giả ngẫu nhiên xorshift tự viết có seed cố định**, không thêm `proptest`.

---

## 9. Kế hoạch test (ánh xạ AGENTS §13.1)

### 9.1. Unit
Hình học số nguyên (giao, chứa, hợp, khoảng cách); ngắt dòng nhãn và bảng độ rộng; dựng cây và LCA; nâng cạnh (nút tới nút, nút tới container, container tới hậu duệ, tự khuyên); phá chu trình tất định; chia layer; giảm giao cắt trên đồ thị có đáp án biết trước; đóng gói; A\* (đường tối ưu, phí uốn cong, hòa tất định).

### 9.2. Tính xác định
- Cùng đầu vào chạy hai lần cho kết quả byte-by-byte.
- **Hoán vị thứ tự khai báo** container/node/edge cho kết quả y hệt (L5).
- Chuyển YAML → JSON → YAML không đổi kết quả.

### 9.3. Metamorphic (bảo toàn ghim)
- Thêm một `TopologyPatch` (như thêm ElastiCache) **không làm đổi** hình học của mọi phần tử đã ghim, từng bit.
- `LayoutPatch` không đổi `fingerprint_topology` và không đổi hình học của phần tử khác đã ghim.
- Override trỏ ID không tồn tại bị bỏ qua và **không bị xóa**.
- Ghim node nằm ngoài container cha chưa ghim: container nới theo, có `LAYOUT_CONTAINER_PIN_EXPANDED`.
- Collapse container: hậu duệ vào `hidden_ids`, cạnh nâng lên container.

### 9.4. Thuộc tính (seeded, không thêm dependency)
Sinh đồ thị phân cấp ngẫu nhiên có seed (độ sâu ≤ 5, ≤ 80 node, có cạnh cross-container, có chu trình, có cạnh tới container). Mọi trường hợp phải thỏa các **bất biến cứng** ở mục 6.1 và tính xác định.

### 9.5. Golden
- Ba fixture hiện có cộng thêm các fixture nhỏ: chuỗi tuyến tính, hai cụm lồng nhau, cạnh quay ngược, tự khuyên, node cô lập, container rỗng, nhãn rất dài.
- Snapshot `fixtures/layout/*.layout.json` là **file sinh tự động**: mang trường `generated_by` chỉ rõ nguồn và lệnh sinh (AGENTS §14), sinh deterministic để diff được trong Git, không sửa tay.

### 9.6. Giới hạn, hủy, hiệu năng
- `LimitExceeded` với đồ thị vượt giới hạn; `Cancelled` khi hàm hủy trả `true`.
- Ngân sách hiệu năng tham khảo: Golden #1 tính trong khoảng vài chục mili-giây ở bản release; 300 node synthetic trong ngưỡng nới (chỉ để bắt độ phức tạp tăng bất thường, không khẳng định tuyệt đối).
- `cargo check --target wasm32-unknown-unknown` cho `p2a-layout`.

---

## 10. Quality gate và tiêu chí không được tuyên bố hoàn thành

```powershell
# (Windows GNU) nạp biến môi trường như Bước 1, hoặc scripts/windows-gnu-env.ps1 sau khi thêm
cargo fmt --check
cargo clippy --workspace --all-targets --all-features -j 2 -- -D warnings
cargo test --workspace -j 2
cargo check -p p2a-schema -p p2a-catalog -p p2a-validator -p p2a-layout --target wasm32-unknown-unknown -j 2
cargo audit
cargo deny check
cargo run -p prompt2aws-cli -j 2 -- layout fixtures/schema/aws-workload-discovery.p2a.yaml --metrics --debug-svg target/layout-golden1.svg
```

### 10.1. Gate môi trường phải tách khỏi gate code

- Nếu native test bị lỗi linker/toolchain, ghi là **environment gap**, không coi code/test đã PASS; chạy lại bằng toolchain đã được `scripts/windows-gnu-env.ps1` chuẩn hóa.
- Nếu workspace WASM bị dependency ngoài (`getrandom`/HTTP/TLS) chặn, phải kiểm tra riêng `p2a-layout` và pure dependency graph; không hạ chuẩn bằng cách tuyên bố cả workspace WASM xanh.
- `p2a-layout` phải compile với `default-features = []`; `debug-svg` và `json-schema` là feature riêng, phải có gate tương ứng.
- Không đưa `ureq`, `rustls`, `getrandom` hoặc CLI cache dependency vào `p2a-layout`.
- Chỉ sau khi crate-level gate pass mới cập nhật trạng thái kế hoạch thành “đã xác minh”.

Không được gọi Bước 2 là hoàn thành nếu thiếu một trong các điều sau:
- Gate trên chưa chạy hoặc còn gap mà chưa ghi rõ.
- Golden Fixture #1 chưa đạt toàn bộ bất biến cứng ở mục 6.1.
- Chưa có test hoán vị thứ tự khai báo cho kết quả y hệt.
- Chưa có test bảo toàn ghim sau `TopologyPatch`.
- Chưa có baseline số đo mềm được ghi vào `fixtures/layout/`.
- `p2a-layout` chưa qua WASM check.
- `cargo audit` / `cargo deny` chưa chạy (đóng H1).
- Có `unwrap/expect/panic` hoặc `f64` ngoài module override trong đường chạy sản xuất.

### Đối chiếu checklist code review (AGENTS §17)
Crate owner xác định (`p2a-layout`); domain thuần, không framework; adapter (CLI) chỉ chuyển đổi và gọi; canonical topology vẫn là nguồn sự thật; `layout_overrides` không bị ghi đè ngoài ý muốn; mọi thay đổi hình học đi qua `LayoutPatch`; có giới hạn và hủy; có test cho từng invariant; không thêm microservice.

---

## 11. Chặng triển khai

| Chặng | Nội dung | Kích cỡ ước lượng | Điều kiện hoàn tất (DoD) |
|---|---|---|---|
| **2A** Nền móng và dọn nợ | Xử lý H1–H9; thêm `p2a-application` seam tối thiểu + `RenderArchitecture`; phụ lục spec revision 1.2 (D2, D3, D10); khung crate `p2a-layout` vào workspace; `geometry`, `metrics`, `TextMeasurer`, mô hình `LayoutResult`, `LayoutError`, mã diagnostic; `hierarchy` (cây, LCA, nâng cạnh, collapse); giới hạn/hủy; feature `debug-svg` in-memory | M | Pure crates compile gate đúng feature; unit test hình học/ngắt dòng/LCA/nâng cạnh xanh; schema 1.2 round-trip/fingerprint tests; `audit` và `deny` đã chạy hoặc gap ghi rõ |
| **2B** Bố cục phân cấp | Layered theo từng cấp (phá chu trình, chia layer, thứ tự, tọa độ, gap theo kênh), đóng gói thành phần, kích thước container từ trong ra ngoài và đặt vị trí từ ngoài vào trong, bốn hướng; `debug-svg` | L | Golden #1 đạt `node_overlaps`, `containment_violations`, `sibling_container_overlaps` bằng 0; tính xác định và hoán vị thứ tự xanh |
| **2C** Ghi đè và ghim | Áp dụng ghim, kích thước tối thiểu, collapse, nới container, đẩy anh em, bỏ override mồ côi, diagnostics | M | Bộ metamorphic mục 9.3 xanh |
| **2D** Cổng và định tuyến | Chọn cạnh, dàn đều cổng, A\* hai lượt, vật cản hai hình chữ nhật, cổng trên container, tự khuyên, nudging, đường đã ghim, nhãn cạnh, annotation | L | Golden #1 đạt `edge_node_intersections`, `non_orthogonal_segments`, `collinear_edge_overlaps` bằng 0; `fallback_routes` được báo cáo trung thực |
| **2E** Chất lượng và tích hợp | Module số đo; golden snapshot và baseline; CLI `layout`; kiểm thử thuộc tính seeded; kiểm tra hiệu năng; JSON Schema (tùy chọn); WASM check; tài liệu hóa ADR cho các quyết định D1–D11 | M | Toàn bộ mục 10 xanh |
| **2F** (tùy chọn, sau baseline) | Hướng riêng cho container, network simplex, Brandes–Köpf, chế độ ổn định tăng dần | L | Mỗi cải tiến là một patch riêng và **chứng minh bằng số đo** cải thiện so với baseline |

Thứ tự ràng buộc: 2A → 2B → 2C → 2D → 2E. Ở 2B, đường nối chỉ là đoạn thẳng gỡ lỗi nối tâm; định tuyến thật bắt đầu ở 2D.

---

## 12. Rủi ro và giảm thiểu

| Rủi ro | Mức | Giảm thiểu |
|---|---|---|
| Layered theo từng cấp với cạnh nâng lên cho ra bố cục rộng hoặc nhiều giao cắt hơn bản vẽ tay (chuỗi dài trong một container thành một hàng rất dài) | Cao | Số đo mềm và baseline; Chặng 2F (hướng riêng cho container, gập layer, network simplex) chỉ làm khi số đo chứng minh cần |
| Định tuyến có vật cản tốn thời gian khi đồ thị lớn | Trung | Bước lưới thích ứng, `max_router_cells`, hủy được, ngân sách hiệu năng |
| Ghim kết hợp container lồng nhau sinh xung đột khó đoán | Cao | Quy tắc ưu tiên rõ (node > container > tự động), phép đẩy đơn điệu có trần, mọi xung đột có diagnostic, bộ metamorphic đầy đủ |
| Độ rộng chữ ước lượng sai làm nhãn tràn khung khi export | Trung | Bảng độ rộng bảo thủ; exporter dùng đúng các dòng đã ngắt; về sau cân nhắc số liệu font thật |
| Hình học số nguyên làm tròn gây lệch với override `f64` | Thấp | Quy tắc làm tròn nêu rõ trong spec 1.2, kiểm tra khoảng giá trị, test biên |
| Kết quả không ổn định giữa các lần thêm node (mọi thứ chưa ghim nhảy vị trí) | Trung | Tie-break theo ID, đóng gói theo ID nhỏ nhất; chế độ ổn định tăng dần được chừa điểm gắn và để lại cho 2F |
| Thiết kế phụ thuộc vào giả định của ảnh mẫu | Thấp | Đánh giá bằng bất biến cứng và số đo, không so điểm ảnh |
| Parser ZIP chưa kiểm với gói thật có thể làm Bước 3 chậm | Trung | H2: chạy `icons sync` thật sớm ở 2A |

---

## 13. Quyết định cần duyệt trước khi viết mã

### 13.0. Quyết định đã chốt trong bản rà soát này

| ID | Quyết định chốt | Lý do |
|---|---|---|
| **D5** | **Tạo `p2a-application` seam tối thiểu ngay ở Chặng 2A**, với `RenderArchitecture`/layout orchestration; CLI chỉ là adapter. Chưa chuyển persistence/export vào application. | AGENTS §4.1 đã định nghĩa `p2a-application` và `RenderArchitecture`; nếu để CLI sở hữu orchestration đến Bước 3 sẽ tạo coupling phải di chuyển lại. Seam nhỏ giữ phạm vi 2A mà vẫn đúng Clean Architecture. |
| **D7** | **Bật `debug-svg` ngay từ 2A**, nhưng chỉ là feature thuần in-memory trong `p2a-layout`; CLI mới được ghi file `--debug-svg`. | Layout là hình học khó kiểm tra bằng số liệu ban đầu; debug wireframe giúp phát hiện lỗi sớm. Feature không kéo I/O/dependency và không phải production export. |
| **D10** | **Bổ sung `ContainerLayoutOverride.direction: Option<FlowDirection>` ngay ở 2A, nâng `schema-dsl-spec.md` lên revision 1.2; nhưng chưa dùng để đổi thuật toán trong 2B.** 2B mặc định vẫn page direction; 2F mới bật semantics hướng riêng theo container sau baseline. | Golden Fixture #1 đã cho thấy nhu cầu thực; thêm field là thay đổi additive, không phá file 1.1. Nếu trì hoãn sẽ phải sửa schema/patch/fingerprint contract sau khi layout đã có. |

### 13.1. Ma trận quyết định/gate

- D5 không cho phép `p2a-layout` phụ thuộc `p2a-application`; dependency vẫn hướng vào trong.
- D7 không cho phép `debug-svg` ghi file, đọc catalog hoặc trở thành exporter.
- D10 yêu cầu test round-trip schema 1.1 → 1.2 và test rằng `fingerprint_topology` không đổi khi chỉ đổi hướng/layout override.

| ID | Quyết định | Phương án khuyến nghị (mặc định) | Phương án khác | Nếu đổi |
|---|---|---|---|---|
| D1 | Kiểu hình học | `i32` đơn vị = 1 px, lưới 8; `f64` chỉ ở ranh giới đọc override | `f64` toàn bộ | Mất tính xác định chéo nền tảng, snapshot khó ổn định |
| D2 | Hệ tọa độ override | **Tọa độ tuyệt đối** của page; node = thân icon, container = khung ngoài; không dịch gốc | Tương đối so với cha | Ghim giữ nguyên *những gì người dùng nhìn thấy* khi cha co giãn; cái giá: canvas kéo cả container phải phát ghim cho hậu duệ (về sau có thể thêm thao tác `translate_subtree` vào `LayoutPatch`) |
| D3 | Ý nghĩa `w,h` của container và `locked` | `w,h` là **kích thước tối thiểu** (nới khi cần, báo thông tin); `locked` do canvas dùng, layout bỏ qua; `collapsed` được tôn trọng | `w,h` cố định tuyệt đối | Phải xử lý tràn nội dung bằng cách cắt hoặc chồng, trái nguyên tắc không phá dữ liệu |
| D4 | Phụ thuộc thứ tự khai báo | Layout chỉ phụ thuộc bản **canonical (xếp theo ID)** | Dùng thứ tự khai báo làm gợi ý thẩm mỹ | Hai tài liệu cùng fingerprint có thể ra hai bố cục khác nhau, hỏng việc cache theo fingerprint |
| D5 | Vị trí orchestration `validate → layout` | **Seam `p2a-application` tối thiểu ngay ở 2A**; CLI là adapter; mở rộng use case ở Bước 3 | Tạm toàn bộ ở CLI tới Bước 3 | Tăng nhẹ phạm vi 2A nhưng tránh di chuyển coupling sau này |
| D6 | Thuật toán định tuyến | A\* lưới đều bước 8 có thô hóa thích ứng | Đồ thị khả kiến (visibility graph) | Đường khả kiến chính xác hơn trên đồ thị lớn nhưng phức tạp hơn; có lộ trình nâng cấp |
| D7 | Công cụ gỡ lỗi nhìn bằng mắt | **Bật feature `debug-svg` ngay ở 2A**, in-memory; CLI ghi file | Đợi Bước 3 mới có hình | Không có phản hồi thị giác để hiệu chuẩn ở Bước 2 |
| D8 | Đo chữ | Bảng độ rộng ước lượng số nguyên, bảo thủ | Nhúng số liệu font thật (cần xem license font) | Chính xác hơn nhưng thêm dependency và license |
| D9 | Thư viện layout bên ngoài | **Tự viết**, không dùng `elk-layout`/`rust-sugiyama`/`layout-rs` (mục 0.4) | Dùng `elk-layout` | Cần quyết định pháp lý về EPL-2.0/GPL-3.0, thêm vào allow-list, và mất tính xác định số nguyên |
| D10 | Hướng chảy theo container | **Thêm field optional ở schema 1.2 ngay 2A; 2B vẫn dùng page direction; 2F mới dùng container direction** | Chỉ thêm ở 2F | Nếu trì hoãn phải sửa contract/schema sau khi layout đã ổn định |
| D11 | Ảnh hưởng của layer ẩn lên hình học | Không ảnh hưởng (hiển thị là việc của render) | Ẩn thì không chiếm chỗ | Hình học nhảy mỗi lần bật/tắt layer |

---

## 14. Bằng chứng tham khảo và giới hạn kết luận

### Trạng thái evidence của kế hoạch

- Phần mô tả thuật toán, walkthrough P0–P9 và ngưỡng số liệu là **target design/assumption**, chưa phải runtime evidence.
- Bằng chứng source hiện có xác nhận schema/layout override, validator/catalog boundary và các fixture; chưa có `p2a-layout` implementation để xác nhận chất lượng geometry.
- Kết quả kiểm tra phiên rà soát: native workspace test bị linker GNU thiếu `libgcc_eh/libgcc`; workspace WASM check bị `getrandom` target configuration. Hai kết quả này là gap môi trường/dependency, không phải bằng chứng code đạt hoặc không đạt thuật toán.

**Trong repo hiện tại:** `crates/p2a-schema/src/layout.rs`, `model.rs`, `canonical.rs`, `patch.rs`, `validation.rs`; `fixtures/schema/*.p2a.yaml`; `crates/p2a-validator/src/*`; `documents/schema/schema-dsl-spec.md`; `.agents/AGENTS.md`.

**Tham khảo ngoài:**
- `next-ai-draw-io`: `packages/mcp-server/src/diagram-types/grid-route.ts` (gap và track, đặt nhãn), `line-repair.ts` (A\* trên lưới và bảng chi phí).
- `OpenArchFlow`: `src/lib/store.ts` (ELK phẳng, bỏ node con), `src/components/diagram/StyledEdge.tsx`, `src/lib/layout-utils.ts`.
- `aws-icons`: `public/catalog.json` và các SVG thật (`viewBox` 80/48/40, danh sách 13 group).
- Metadata crates.io ngày 2026-12-02: `elk-layout` 0.12.4 (`EPL-2.0 OR GPL-3.0-or-later`), `rust-sugiyama` 0.4.0 (MIT), `layout-rs` 0.1.3 (MIT), `petgraph` 0.8.3 (`MIT OR Apache-2.0`).
- Tài liệu thuật toán kinh điển dùng làm tham chiếu thiết kế: Sugiyama và cộng sự (1981), Eades–Lin–Smyth (phá chu trình), Gansner và cộng sự (1993, network simplex), Brandes–Köpf (2001), và các kỹ thuật định tuyến kết nối vuông góc có nudging.

**Giới hạn kết luận:** các repo tham khảo chứng minh *khả năng và bài học*, không chứng minh rằng `prompt2aws` đã đạt chất lượng tương ứng. Mọi mục trong tài liệu này là thiết kế đích cho Rust và chỉ được coi là đạt sau khi qua các test, số đo và gate ở mục 9 và 10.


---

# Phần II: Đặc tả kỹ thuật chi tiết sẵn sàng triển khai

*(Phần này tiếp nối trực tiếp Mục 0–14 ở trên, giữ nguyên toàn bộ các quyết định và bất biến đã đặt ra, đồng thời chốt cấu trúc module, kiểu Rust cụ thể, danh mục mã diagnostic, hợp đồng CLI/snapshot và kịch bản chạy thử trên Golden Fixture #1 để có thể triển khai Chặng 2A–2E sau khi các gate môi trường và schema 1.2 được xử lý.)*

---

## 15. Cấu trúc crate và sơ đồ module `crates/p2a-layout`

### 15.1. Cây thư mục mục tiêu

```text
crates/p2a-layout/
├── Cargo.toml
├── src/
│   ├── lib.rs          # Public API: layout_page(), layout_document(), re-exports
│   ├── error.rs        # LayoutError (mã ổn định, is_retryable, không chứa String trần)
│   ├── codes.rs        # Danh mục hằng số LAYOUT_* (tách bạch phần kế thừa p2a-schema và phần của p2a-layout)
│   ├── geometry.rs     # IntPoint, IntSize, IntRect, Segment, phép toán số học checked/saturating trên i32
│   ├── limits.rs       # LayoutLimits, CancelGuard (thăm dò should_cancel), trần vòng lặp
│   ├── metrics.rs      # LayoutMetrics (preset Icon & Card), bảng ContainerKind -> has_header_icon
│   ├── text.rs         # Trait TextMeasurer, ApproxTextMeasurer (bảng độ rộng số nguyên), thuật toán ngắt dòng
│   ├── result.rs       # LayoutResult, ContainerGeometry, NodeGeometry, EdgeRoute, LayoutStats, LayoutQualityMetrics
│   ├── overrides.rs    # [DUY NHẤT ĐƯỢC DÙNG f64] Đọc LayoutOverrides, lượng tử hóa f64 -> i32, kiểm tra biên & orphan
│   ├── scene.rs        # P1–P2: dựng Scene nội bộ, xử lý collapsed/hidden_ids, đo footprint 2 hình chữ nhật
│   ├── hierarchy.rs    # P3: cây cha-con, LCA, nâng cạnh (edge lifting), phân loại self-loop / ancestor-descendant
│   ├── layered.rs      # P4: phá chu trình Eades-Lin-Smyth, chia layer, node giả, quét median/barycenter, gap theo kênh
│   ├── pack.rs         # P4.9 & P5: đóng gói thành phần liên thông theo kệ (shelf), tính kích thước trong->ngoài, đặt vị trí ngoài->trong
│   ├── pins.rs         # P6: áp dụng ghim node/container, nới container cha, đẩy anh em đơn điệu có trần
│   ├── ports.rs        # P7: chọn cạnh (side), dàn đều cổng trên node (body/label) và viền container, phát hiện port overflow
│   ├── router.rs       # P8: lưới bước thích ứng 8->16->32, A* trên (ô, hướng), vật cản 2 hình chữ nhật, stub nối cổng, fallback L/Z
│   ├── nudging.rs      # P8.2: gom đoạn trùng phương, tách track song song trong kênh trống, báo LAYOUT_EDGE_OVERLAP_UNRESOLVED
│   ├── labels.rs       # P9.1: chọn ứng viên nhãn cạnh không chồng + label_offset, đặt annotation theo attach_to/parent
│   ├── quality.rs      # P9.2: bộ kiểm toán bất biến cứng (7 số đo = 0) & số đo mềm phục vụ baseline ratchet
│   └── debug_svg.rs    # #[cfg(feature = "debug-svg")] Vẽ wireframe kiểm tra bằng mắt (không phải production export)
└── tests/
    ├── unit_geometry.rs        # Hình học số nguyên, ngắt dòng, lượng tử hóa f64 -> i32
    ├── determinism.rs          # Byte-for-byte, hoán vị thứ tự khai báo (L5), round-trip YAML/JSON
    ├── metamorphic_pins.rs     # Bảo toàn ghim sau TopologyPatch/LayoutPatch, orphan override, collapse
    ├── property_seeded.rs      # Đồ thị phân cấp ngẫu nhiên xorshift có seed cố định
    └── golden_layout.rs        # 3 Golden Fixtures + micro-fixtures + baseline ratchet (P2A_BLESS=1)
```

### 15.2. Khai báo workspace & feature flags

- Thêm `"crates/p2a-layout"` vào `[workspace.members]` của root `Cargo.toml`.
- Feature flags của `crates/p2a-layout/Cargo.toml`:
  - `default = []` — bản lõi siêu nhẹ, biên dịch sạch cho `wasm32-unknown-unknown`.
  - `debug-svg = []` — bật module `debug_svg.rs` (chỉ sinh chuỗi XML thuần trong bộ nhớ, không I/O, không dependency ngoài).
  - `json-schema = ["dep:schemars"]` — tùy chọn ở Chặng 2E để sinh JSON Schema cho `LayoutResult` và `LayoutQualityMetrics`.
- **Ranh giới ép bất biến L4 (cấm `f64` ngoài `overrides.rs`):**
  - Chỉ `src/overrides.rs` được phép đọc các trường `f64` từ `p2a_schema::LayoutOverrides` (`x, y, w, h, offset, waypoints, label_offset`) và chuyển thành `i32` (hoặc tỷ lệ phần nghìn `u16` `0..=1000` cho `PortAnchor.offset`).
  - Toàn bộ các module còn lại trong `crates/p2a-layout/src/` chỉ làm việc trên `i32` / `u32` / `usize`. Một integration test sẽ quét các file `src/*.rs` (trừ `overrides.rs` và `quality.rs` khi tính `aspect_ratio` hiển thị) để đảm bảo không vô tình xuất hiện `f32`/`f64`.

---

## 16. Hợp đồng kiểu dữ liệu Rust chuẩn và danh mục mã `LAYOUT_*`

### 16.1. Hình học số nguyên (`geometry.rs`)

```rust
/// Tọa độ điểm nguyên (đơn vị: 1 px logic, mặc định bám lưới GRID = 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct IntPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IntSize {
    pub w: i32,
    pub h: i32,
}

/// Hình chữ nhật góc trên-trái (x, y) với kích thước không âm (w >= 0, h >= 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IntRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
```

- Mọi phép cộng/trừ biên (`right()`, `bottom()`, `inflate()`, `union()`) dùng `checked_add` / `checked_sub` và trả `LayoutError::LimitExceeded` nếu vượt ngưỡng an toàn `coord_bound`, tuyệt đối không tràn số ngầm.

### 16.2. `LayoutLimits`, `LayoutOptions` và `LayoutMetrics`

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutLimits {
    pub max_containers: usize,             // mặc định: 256
    pub max_nodes: usize,                  // mặc định: 1_000
    pub max_edges: usize,                  // mặc định: 3_000
    pub max_nesting_depth: usize,          // mặc định: 16
    pub max_crossing_sweeps: usize,        // mặc định: 24
    pub max_pin_push_multiplier: usize,    // mặc định: 8 (trần vòng đẩy = 8 * số phần tử cùng cấp)
    pub max_router_cells: usize,           // mặc định: 120_000 (vượt -> thô hóa lưới 8 -> 16 -> 32)
    pub max_astar_expansions_per_edge: usize, // mặc định: 40_000
    pub max_label_lines: usize,            // mặc định: 8
    pub coord_bound: i32,                  // mặc định: 1_000_000 (chống tràn i32 khi cộng/nhân diện tích)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutOptions {
    pub grid: i32,                         // mặc định: 8 (phải > 0)
    pub metrics_override: Option<LayoutMetrics>,
    pub limits: LayoutLimits,
    /// Chừa sẵn cho Chặng 2F (incremental stability); Bước 2 luôn dùng FullDeterministic.
    pub stability_mode: StabilityMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StabilityMode {
    #[default]
    FullDeterministic,
}
```

- **Quy tắc xác định header container có icon (O6, O7):**
  - `has_header_icon(container: &Container) -> bool`: trả `true` nếu `container.icon_ref.is_some()` **hoặc** `container.kind` thuộc tập có group icon chính thức trong `aws-icons`:
    - Có icon (`header_height = 32`): `AwsCloud`, `AwsAccount`, `Region`, `Vpc`, `PublicSubnet`, `PrivateSubnet`, `AutoScalingGroup`, `OnPremises`.
    - Không có icon mặc định (`header_height = 24`): `AvailabilityZone`, `SecurityGroup`, `ComponentGroup`, `ExternalZone`, `Custom(_)` (trừ khi có `icon_ref`).
- **Bộ kích thước `LayoutMetrics` theo `NodeDisplayMode`:**
  - `NodeDisplayMode::Icon` (mặc định): `service_body = 64×64`, `actor_resource_body = 48×48`, nhãn ngoài thân (mặc định `Bottom`).
  - `NodeDisplayMode::Card`: `card_min_size = 168×72`, icon 32×32 nằm bên trái trong card, nhãn nằm bên phải bên trong `body_rect` (lúc này `label_rect` nằm gọn trong `body_rect`, không phát sinh vật cản rời bên dưới).

### 16.3. `LayoutResult`, `EdgeRoute` và `LayoutError`

```rust
pub const LAYOUT_ENGINE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutResult {
    pub page_id: String,
    pub layout_version: u32,
    pub options_hash: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub bounds: IntRect,
    pub containers: BTreeMap<String, ContainerGeometry>,
    pub nodes: BTreeMap<String, NodeGeometry>,
    pub edges: BTreeMap<String, EdgeRoute>,
    pub annotations: BTreeMap<String, AnnotationGeometry>,
    pub hidden_ids: BTreeSet<String>,
    pub diagnostics: Vec<ValidationIssue>,
    pub stats: LayoutStats,
    pub quality: LayoutQualityMetrics,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerGeometry {
    pub id: String,
    pub parent: Option<String>,
    pub depth: u16,
    pub outer_rect: IntRect,
    pub header_rect: IntRect,
    pub icon_rect: Option<IntRect>,
    pub title_rect: IntRect,
    pub content_rect: IntRect,
    pub collapsed: bool,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeGeometry {
    pub id: String,
    pub parent: Option<String>,
    pub body_rect: IntRect,
    pub label_rect: IntRect,
    pub label_lines: Vec<String>,
    pub subtitle_lines: Vec<String>,
    pub label_position: LabelPosition,
    pub pinned: bool,
    pub ports: Vec<AssignedPort>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignedPort {
    pub edge_id: String,
    pub is_source: bool,
    pub side: PortSide,
    /// Tỷ lệ dọc cạnh theo phần nghìn `0..=1000` (tránh f64).
    pub offset_permille: u16,
    pub point: IntPoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteOrigin {
    AutoOrthogonal,
    AutoStraight,
    PinnedWaypoints,
    FallbackOrthogonal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeRoute {
    pub id: String,
    pub from: String,
    pub to: String,
    /// Điểm nối thực tế sau khi nâng lên container nếu đầu mút bị ẩn do collapse.
    pub effective_from: String,
    pub effective_to: String,
    pub points: Vec<IntPoint>,
    pub source_side: PortSide,
    pub target_side: PortSide,
    pub origin: RouteOrigin,
    pub label_rect: Option<IntRect>,
    pub label_lines: Vec<String>,
    pub color: Option<String>,
}
```

- **`LayoutError` (tuân thủ `AGENTS.md` §11):**

| Variant | `error_code()` | `is_retryable()` | Khi nào xảy ra |
| :--- | :--- | :---: | :--- |
| `InvalidTopology { report: ValidationReport }` | `LAYOUT_INVALID_TOPOLOGY` | `false` | Precondition P0 thất bại (cycle, parent thiếu, ID trùng, số non-finite) |
| `PageNotFound { page_id: String }` | `LAYOUT_PAGE_NOT_FOUND` | `false` | Không tìm thấy `page_id` trong tài liệu |
| `InvalidOptions { reason: &'static str }` | `LAYOUT_INVALID_OPTIONS` | `false` | `grid <= 0` hoặc `coord_bound <= 0` |
| `LimitExceeded { limit: &'static str, actual: usize, max: usize }` | `LAYOUT_LIMIT_EXCEEDED` | `false` | Vượt trần node/container/edge/độ sâu hoặc tràn `coord_bound` |
| `Cancelled` | `LAYOUT_CANCELLED` | `true` | `should_cancel()` trả `true` trong khi đang tính |
| `InternalInvariant { detail: &'static str }` | `LAYOUT_INTERNAL_INVARIANT` | `false` | Bất biến nội bộ bất khả thi bị vỡ (thay cho `panic!`/`unwrap`) |

### 16.4. Danh mục mã diagnostic `LAYOUT_*` đầy đủ (`codes.rs`)

> **Lưu ý đồng bộ với `p2a-schema`:** Hiện `p2a_schema::Severity` có hai mức `Error` và `Warning` (chưa có `Info`), và `p2a_schema::error_codes` đã định nghĩa sẵn 4 mã `LAYOUT_NON_FINITE_NUMBER`, `LAYOUT_INVALID_DIMENSIONS`, `LAYOUT_PORT_OFFSET_OUT_OF_RANGE`, `LAYOUT_ORPHAN_OVERRIDE`. Để không phá vỡ schema hiện tại, `p2a-layout` **tái sử dụng `ValidationIssue::warning(...)`** cho mọi diagnostic không chặn, và không nhân bản 4 mã đã thuộc `p2a-schema`.

| Mã ổn định | Nguồn phát | Severity | Điều kiện kích hoạt |
| :--- | :---: | :---: | :--- |
| `LAYOUT_NON_FINITE_NUMBER` | `p2a-schema` (P0) | `Error` | Tọa độ/kích thước override là `NaN` hoặc `±Infinity` (chặn ở P0) |
| `LAYOUT_INVALID_DIMENSIONS` | `p2a-schema` (P0) | `Error` | `w <= 0` hoặc `h <= 0` trong override (chặn ở P0) |
| `LAYOUT_PORT_OFFSET_OUT_OF_RANGE` | `p2a-schema` (P0) | `Error` | `PortAnchor.offset` ngoài `[0.0, 1.0]` (chặn ở P0) |
| `LAYOUT_ORPHAN_OVERRIDE` | `p2a-schema` & `p2a-layout` | `Warning` | Override trỏ ID không tồn tại trong topology; bị bỏ qua, không xóa khỏi tài liệu |
| `LAYOUT_PIN_INCOMPLETE` | `p2a-layout` (P6) | `Warning` | `pinned: true` nhưng thiếu `x` hoặc `y`; bỏ qua ghim vị trí cho phần tử đó |
| `LAYOUT_PIN_OUT_OF_RANGE` | `p2a-layout` (P1) | `Warning` | Tọa độ/kích thước hữu hạn nhưng vượt `±coord_bound`; bỏ qua ghim để chống tràn `i32` |
| `LAYOUT_PINNED_OVERLAP` | `p2a-layout` (P6) | `Warning` | Hai phần tử đều được người dùng ghim chồng lên nhau; giữ nguyên cả hai |
| `LAYOUT_CONTAINER_PIN_EXPANDED` | `p2a-layout` (P6) | `Warning` | Container đã ghim bị nới biên vì chứa node đã ghim nằm ngoài (ưu tiên node > container) |
| `LAYOUT_PINNED_SIZE_GROWN` | `p2a-layout` (P5/P6) | `Warning` | Container có `w/h` override nhỏ hơn nội dung thực tế nên được nới lên kích thước tối thiểu đủ chứa |
| `LAYOUT_PIN_PUSH_LIMIT_REACHED` | `p2a-layout` (P6) | `Warning` | Vòng lặp đẩy anh em chưa ghim chạm trần `max_pin_push_multiplier × N` |
| `LAYOUT_PORT_OVERFLOW` | `p2a-layout` (P7) | `Warning` | Số cạnh gắn vào một mặt vượt quá sức chứa theo bước lưới; các cạnh phải chia sẻ cổng |
| `LAYOUT_EDGE_OVERLAP_UNRESOLVED` | `p2a-layout` (P8) | `Warning` | Bước nudging không đủ bề rộng kênh để tách hết các đoạn trùng phương |
| `LAYOUT_ROUTE_FALLBACK` | `p2a-layout` (P8) | `Warning` | A\* không tìm được đường hợp lệ trong ngân sách mở nút; dùng đường L/Z có kiểm soát |
| `LAYOUT_PINNED_ROUTE_CROSSES_NODE` | `p2a-layout` (P8) | `Warning` | Đường cạnh có `waypoints` do người dùng ghim cắt qua thân/nhãn của một node không liên quan |
| `LAYOUT_ROUTING_STYLE_FALLBACK` | `p2a-layout` (P8) | `Warning` | `theme.edge_routing = bezier` tạm hạ về hình học vuông góc ở Bước 2 |
| `LAYOUT_LABEL_TOO_LONG` | `p2a-layout` (P2) | `Warning` | Nhãn vượt `max_label_lines` (8 dòng); tự động nới bề rộng hộp nhãn, không cắt mất chữ |
| `LAYOUT_LABEL_OVERLAP_UNRESOLVED` | `p2a-layout` (P9) | `Warning` | Không tìm thấy ứng viên đặt nhãn cạnh hoàn toàn trống; chọn ứng viên ít chồng nhất |

---

## 17. Quy chuẩn chuyển đổi `f64 → i32` và Phụ lục đề xuất cho `schema-dsl-spec.md` (Revision 1.2)

> **Trạng thái:** Đây là thay đổi schema bắt buộc đã được chốt ở D10, nhưng chưa được áp dụng vào source ở lượt rà soát này. Phải triển khai đồng bộ `p2a-schema` + fixtures + generated JSON Schema trước khi `p2a-layout` đọc field này.

Xử lý dứt điểm khoảng trống **H4** trong Chặng 2A bằng một phụ lục ngắn cho `documents/schema/schema-dsl-spec.md` (tương thích ngược 100% với Revision 1.1 và mọi fixture hiện có):

1. **Hàm lượng tử hóa tất định `quantize_f64_to_i32(v, bound)`:**
   - Từ chối `!v.is_finite()` (đã được P0 chặn bằng `LAYOUT_NON_FINITE_NUMBER`).
   - Kiểm tra `v.abs() <= bound as f64`; vượt ngưỡng phát `LAYOUT_PIN_OUT_OF_RANGE`.
   - Làm tròn bằng chuẩn IEEE 754 `v.round_ties_even()` rồi ép sang `i32` — bảo đảm cùng một kết quả trên mọi CPU x86_64, ARM64 và `wasm32-unknown-unknown`.
   - Đối với `PortAnchor.offset ∈ [0.0, 1.0]`: quy đổi sang `offset_permille = (offset * 1000.0).round_ties_even().clamp(0.0, 1000.0) as u16`.
2. **Hệ tọa độ tuyệt đối của `layout_overrides` (D2):**
   - Mọi `x, y` trong `layout_overrides` là **tọa độ tuyệt đối trong không gian page** (đơn vị px logic), gốc `(0, 0)` không tự động dịch lại khi người dùng kéo một node sang tọa độ âm.
   - Với **node**: `(x, y)` là góc trên-trái của **thân icon (`body_rect`)** (hoặc khung card ở chế độ `card`); `label_rect` tính tương đối theo `body_rect` và `label_position`.
   - Với **container**: `(x, y)` là góc trên-trái của **viền ngoài (`outer_rect`)**.
   - Với **edge `waypoints`**: danh sách điểm tuyệt đối trong không gian page.
   - Với **edge `label_offset`**: vector dịch `(dx, dy)` cộng thêm vào vị trí nhãn cạnh tự động chọn.
3. **Ngữ nghĩa đầy đủ của trường container override (D3, D11):**
   - `w, h`: kích thước **tối thiểu** của `outer_rect`; container tự nới nếu nội dung cần lớn hơn và phát `LAYOUT_PINNED_SIZE_GROWN`.
   - `locked`: cờ UI chặn kéo thả trên canvas; `p2a-layout` bỏ qua hoàn toàn.
   - `collapsed`: khi `true`, container co về khối thu gọn (`w = max(header_min_w, override_w, 160)`, `h = header_height + 16`), mọi hậu duệ đưa vào `hidden_ids`, các cạnh nối vào/ra hậu duệ được nâng lên container này (`effective_from`/`effective_to`), cạnh có cả hai đầu nằm trong cùng container đang thu gọn không vẽ (ẩn).
   - `layers[*].visible` / `*.layer_id`: chỉ phục vụ render/canvas, không làm thay đổi hình học.
4. **Mở rộng D10 (đã chốt và đã cập nhật schema ở 2A):**
   - `ContainerLayoutOverride` đã bổ sung đúng một trường tương thích ngược:
     ```rust
     #[serde(default, skip_serializing_if = "Option::is_none")]
     pub direction: Option<FlowDirection>,
     ```
   - `CURRENT_SPEC_REVISION` và tài liệu đã nâng lên `1.2`; `schema_version` vẫn là `1` vì đây là field layout optional/additive.
   - `fingerprint_topology` không đổi vì field nằm trong `layout_overrides`; `fingerprint_layout/full` có đổi khi field được dùng.
   - `p2a-layout` 2A phải parse/round-trip field này nhưng 2B mặc định vẫn lấy page direction. 2F mới dùng hướng container trong layered/packing algorithm.
   - Test runtime mới thêm chưa thể chạy hoàn tất trong môi trường hiện tại vì linker GNU thiếu `libgcc_eh/libgcc`; `cargo check -p p2a-schema` và formatter đã pass.

---

## 17.1. Rà soát bắt buộc trước khi sửa Schema revision 1.2

Trước khi thêm `ContainerLayoutOverride.direction`, phải cập nhật đồng bộ:

1. `crates/p2a-schema/src/layout.rs`.
2. `crates/p2a-schema/src/lib.rs` nếu cần re-export type.
3. `crates/p2a-schema/src/migration.rs` để giữ compatibility cho `spec_revision: "1.1"` và default `None`.
4. `crates/p2a-schema/src/canonical.rs` tests chứng minh `fingerprint_topology` không đổi nhưng `fingerprint_layout/full` đổi khi direction đổi.
5. Generated JSON Schema và fixture round-trip.
6. `documents/schema/schema-dsl-spec.md` từ revision 1.1 lên 1.2.

Không được thêm field vào schema document nhưng bỏ qua JSON Schema/migration/fixture contract.

---

## 18. Chạy thử bằng tay (Worked Walkthrough) trên Golden Fixture #1 (`aws-workload-discovery.p2a.yaml`)

> **Cảnh báo evidence:** Walkthrough này là target expectation, không phải kết quả runtime đã xác minh. Các entry catalog trong fixture phải được kiểm tra bằng catalog fixture/runtime trước khi gọi đây là “0 error”.

Để xác nhận pipeline P0–P9 không sót tình huống thực tế nào, dưới đây là vết chạy cụ thể trên [aws-workload-discovery.p2a.yaml](file:///d:/Project/prompt2aws/fixtures/schema/aws-workload-discovery.p2a.yaml) (9 container, 27 node, 27 edge, `direction: LR`):

1. **P0 (Precondition & Canonicalize):**
   - Pass kiểm tra cấu trúc (`0` error). Canonicalize sắp xếp toàn bộ container, node, edge theo `id` tăng dần.
2. **P1–P2 (Scene & Footprint):**
   - Không có container nào `collapsed` → `hidden_ids` rỗng.
   - Header: `aws_cloud`, `vpc_main`, `priv_subnet` có icon (`h = 32`); 6 `component_group` (`web_ui`, `storage_mgmt`, `cost_comp`, `data_comp`, `discovery_comp`, `image_deploy`) không icon (`h = 24`).
   - Node `users` (`actor`) và `container_image` (`resource`) có `body_rect = 48×48`; 25 node `service` còn lại có `body_rect = 64×64`. Các node có `subtitle` (vd: `s3_web_ui`: `"Amazon S3 bucket"` + `"WebUIBucket"`) có `label_rect` gồm cả `label_lines` và `subtitle_lines`, nên cổng `Bottom` của `s3_web_ui` nằm ở đáy `label_rect` (O5).
3. **P3 (Edge Lifting theo LCA):**
   - **Cấp Root:** `e01 (users -> cloudfront)` nâng lên `users -> aws_cloud` (đảm bảo `users` nằm ở layer 0 bên trái `aws_cloud` ở layer 1).
   - **Cấp `aws_cloud`:** 7 con trực tiếp (`web_ui`, `storage_mgmt`, `cost_comp`, `vpc_main`, `image_deploy`, `aws_sdk`, `aws_config`) nhận các cạnh nâng lên:
     - `web_ui -> storage_mgmt` (từ `e09`, cạnh node → container trực tiếp!)
     - `web_ui -> cost_comp` (từ `e11`)
     - `web_ui -> vpc_main` (trọng số 2, từ `e16`, `e18`)
     - `vpc_main -> web_ui` (trọng số 1, từ `e22`: `fargate -> appsync`) → **tạo chu trình 2 chiều giữa `web_ui` và `vpc_main`!** Bộ phá chu trình Eades–Lin–Smyth đảo cạnh có trọng số nhỏ hơn (`vpc_main -> web_ui`) thành back-edge, giữ `web_ui` ở trước `vpc_main` đúng luồng đọc tự nhiên.
     - `vpc_main -> aws_sdk` (`e23`), `vpc_main -> aws_config` (`e24`), `image_deploy -> vpc_main` (`e27`).
   - **Cấp `priv_subnet`:** 2 con (`data_comp`, `discovery_comp`) không có cạnh nối trực tiếp với nhau → thành 2 thành phần liên thông độc lập, đóng gói theo thứ tự ID (`data_comp`, `discovery_comp`).
   - **Bên trong các cụm lá:**
     - `web_ui`: chuỗi DAG 4 layer: `cloudfront` → `s3_web_ui` → `{waf, cognito}` → `appsync` → `lambda_settings` → `ddb_settings`.
     - `storage_mgmt`: `amplify <-> s3_amplify` (`e10`, bidirectional, vẫn 1 cạnh hình học).
     - `cost_comp`: `{cur, athena} -> s3_cur`, `s3_athena_results -> lambda_cost -> athena` (DAG không chu trình).
     - `data_comp`: 2 thành phần nhỏ song song (`lambda_gremlin <-> neptune`, `lambda_search <-> opensearch`).
     - `discovery_comp`: chuỗi tuyến tính `fargate -> ecs -> ecr`.
     - `image_deploy`: chuỗi tuyến tính `s3_discovery -> codebuild -> container_image`.
4. **P4–P5 (Bottom-up sizing → Top-down placement):**
   - Tính xong 6 cụm lá → tính `priv_subnet` → tính `vpc_main` → tính `aws_cloud` → tính cấp Root (`users` bên trái `aws_cloud`).
   - Bảo đảm toán học 100%: mọi con nằm trọn trong `content_rect` của cha (`containment_violations == 0`).
5. **P7–P8 (Ports, A\* Routing & Nudging):**
   - `e09 (s3_web_ui -> storage_mgmt)`: cổng nguồn ở `s3_web_ui` (mặt `Bottom`, đáy nhãn); cổng đích nằm trên **viền ngoài `storage_mgmt`** (né `header_rect`), và **toàn bộ bên trong `storage_mgmt` được đánh dấu là vật cản cho riêng `e09`** để đường nối đi vào từ bên ngoài khung thay vì chui xuyên qua `amplify`.
   - `e16, e18 (appsync -> lambda_gremlin / lambda_search)`: cùng đi ra từ `appsync` vào `vpc_main -> priv_subnet -> data_comp`, được tách thành 2 cổng riêng trên mặt xuất của `appsync`, định tuyến qua khe hở giữa các khung và tách thành 2 track song song ở bước nudging (`collinear_edge_overlaps == 0`).
   - `e22 (fargate -> appsync)`: back-edge dài từ `discovery_comp` trong `priv_subnet` quay về `web_ui`; định tuyến sau các cạnh ngắn để đi vòng qua hành lang trống mà không cắt xuyên các node trung gian.
6. **P9 (Quality Audit):**
   - Chạy kiểm toán tự động: xác minh cả 7 bất biến cứng bằng `0` và ghi nhận số đo mềm làm điểm neo baseline đầu tiên của dự án.

---

## 19. Hợp đồng CLI (`prompt2aws layout`), Snapshot và Baseline JSON

### 19.1. Quy ước mã thoát CLI

| Mã thoát | Ý nghĩa |
| :---: | :--- |
| `0` | Validator không có blocking error, layout thành công, và (nếu truyền `--metrics`) mọi bất biến cứng đều bằng `0` |
| `1` | Có blocking error từ `p2a-validator` (dừng trước khi gọi layout), **hoặc** kiểm toán `--metrics` phát hiện bất biến cứng > 0 |
| `2` | Lỗi tham số CLI, lỗi đọc/ghi file, đường dẫn không an toàn, hoặc `LayoutError` (`LimitExceeded`, `PageNotFound`, ...) |

### 19.2. Cấu trúc file sinh tự động trong `fixtures/layout/` (tuân thủ `AGENTS.md` §14)

- **Snapshot layout (`fixtures/layout/<fixture>.layout.json`):**

```json
{
  "generated_by": "P2A_BLESS=1 cargo test -p p2a-layout --test golden_layout",
  "source_fixture": "fixtures/schema/aws-workload-discovery.p2a.yaml",
  "schema_version": 1,
  "spec_revision": "1.2",
  "layout_version": 1,
  "topology_fingerprint": "sha256:...",
  "full_fingerprint": "sha256:...",
  "options_hash": "sha256:...",
  "result": { "...LayoutResult..." }
}
```

- **Baseline số đo mềm (`fixtures/layout/baseline.metrics.json`):**

```json
{
  "generated_by": "P2A_BLESS=1 cargo test -p p2a-layout --test golden_layout",
  "schema_version": 1,
  "spec_revision": "1.2",
  "layout_version": 1,
  "engine_version": 1,
  "fixtures": {
    "aws-workload-discovery": {
      "hard": {
        "node_overlaps": 0,
        "containment_violations": 0,
        "sibling_container_overlaps": 0,
        "edge_node_intersections": 0,
        "non_orthogonal_segments": 0,
        "collinear_edge_overlaps": 0,
        "non_finite_or_overflow": 0
      },
      "soft": {
        "edge_crossings": 0,
        "total_bends": 0,
        "total_edge_length": 0,
        "bounds_area": 0,
        "aspect_ratio_permille": 0,
        "label_overlaps": 0,
        "fallback_routes": 0,
        "unresolved_overlaps": 0
      }
    }
  }
}
```

*(Không được commit baseline với các giá trị `0` giả cho `soft`. Snapshot đầu tiên phải được sinh từ runtime thật ở Chặng 2E. Ratchet test kiểm tra `hard.* == 0` và mọi trường `soft.*` không vượt quá baseline — trừ `aspect_ratio_permille` kiểm theo độ lệch so với tỷ lệ mục tiêu 16:10.)*

### 19.3. Quy tắc an toàn cho `--debug-svg <path>`

- Output phải mang header comment rõ ràng: `<!-- GENERATED DEBUG WIREFRAME BY p2a-layout (NOT PRODUCTION EXPORT) -->`.
- Tuyệt đối không sinh `<foreignObject>`; mọi văn bản đều escape XML (`&`, `<`, `>`, `"`, `'`).
- CLI kiểm tra đường dẫn đích không chứa ký tự điều khiển/null và chỉ ghi khi thư mục cha tồn tại hoặc tạo trong phạm vi đường dẫn người dùng chỉ định tường minh.

---

## 20. Chi tiết xử lý các trường hợp biên kỹ thuật nhạy cảm

1. **Thô hóa lưới thích ứng (`GRID: 8 → 16 → 32`) và đoạn stub nối cổng:**
   - Khi có node được ghim rất xa làm diện tích bao vượt `max_router_cells`, router nâng bước lưới `step` từ `8 → 16 → 32`.
   - Vì tọa độ cổng thực nằm trên viền node/container (có thể không chia hết cho `step` lớn), router tìm điểm lưới gần nhất **bên ngoài** vật cản theo hướng pháp tuyến của `PortSide` (tạo đoạn stub thẳng vuông góc ra ngoài tối thiểu `clearance = 8`), chạy A\* giữa hai điểm lưới, rồi nối ngược về cổng bằng tối đa 1 khuỷu vuông góc ngắn. Nhờ đó mọi đoạn vẫn 100% vuông góc (`non_orthogonal_segments == 0`) dù lưới đã thô hóa.
2. **Định tuyến cạnh `node → container` và `container → node`:**
   - Với cạnh kết thúc trên container `C`, cổng nằm trên `C.outer_rect` (loại trừ khoảng `x` của `C.header_rect` ở mặt `Top` để đường không đè chữ tiêu đề).
   - Toàn bộ phần trong `C.outer_rect` được đánh dấu là vật cản cho riêng cạnh này để đường tiến vào `C` từ bên ngoài thay vì cắt ngang qua các node con của `C`.
3. **Cạnh tự khuyên (`from == to`) và cạnh nối container với hậu duệ trực tiếp:**
   - **Tự khuyên:** không đưa vào P4 (layered) và không cần A\*; dựng trực tiếp vòng vuông góc 5 điểm từ mặt `Top` (offset 750‰) đi lên `24px`, sang phải vượt biên `24px`, đi xuống mặt `Right` (offset 250‰). Nếu góc trên-phải bị vướng vật cản, thử lần lượt 3 góc còn lại trước khi giao cho A\*.
   - **Container ↔ hậu duệ:** bỏ qua khi chia layer P4, mở rào cản nội thất của container cha cho riêng cạnh đó ở P8 để đường nối sạch từ viền trong tới cổng hậu duệ.
4. **Cạnh song song và cạnh hai chiều:**
   - Ở P4: gộp thành một siêu cạnh có trọng số `w` khi tính thứ tự để hai nút kéo sát nhau.
   - Ở P7: mỗi cạnh gốc nhận một `AssignedPort` riêng trên cùng mặt, xếp theo thứ tự ID nên hai cạnh song song xuất phát từ hai điểm tách biệt ngay từ đầu.
   - Ở P8 (`nudging.rs`): các đoạn song song chồng lên nhau của hai cạnh khác nhau được gán vào các track cách nhau `track_spacing = 8` nằm đối xứng trong khe hở giữa hai vật cản lân cận.
5. **Số học và tính khả thi của route:**
   - `IntRect::right/bottom/inflate/union`, diện tích bounds, ô lưới và A* index phải dùng checked arithmetic với `coord_bound`; không dùng `i32` multiplication trực tiếp có nguy cơ overflow.
   - Khi không thể thỏa đồng thời hard invariant (ví dụ pinned route xuyên node hoặc pinned overlap), layout không được giả vờ thành công: giữ geometry người dùng, phát diagnostic, và `quality.hard` phải phản ánh violation.
   - `fallback_route` chỉ được dùng cho trường hợp A* budget/soft obstacle thất bại; không được dùng để che lỗi topology hoặc route pinned bất hợp lệ.
6. **Thứ tự giải xung đột ghim trong container lồng nhiều cấp (P6):**
   - Duyệt **từ trong ra ngoài** khi nới container chứa node đã ghim (`C_inner` nới trước rồi mới tới `C_outer`), đảm bảo bao đóng đệ quy luôn thỏa `containment_violations == 0`.
   - Sau khi kích thước toàn bộ container ổn định, chạy vòng đẩy anh em chưa ghim ở từng cấp theo hướng ưu tiên trục chảy (`+x` với `LR`, `+y` với `TB`) trước, sau đó trục chéo (`+y` với `LR`, `+x` với `TB`), duyệt theo thứ tự ID tăng dần, mỗi lần dịch tịnh tiến toàn bộ cây con của phần tử chưa ghim bị đẩy.
