# ADR-001: Pure-Rust Integer Compound Layout Engine (`p2a-layout`) & Application Seam

- **Trạng thái:** Accepted (implemented in Phase 2A–2E)
- **Ngày:** 2026-12-02
- **Liên quan:** [phase-2-layout-engine.md](file:///d:/Project/prompt2aws/documents/plans/phase-2-layout-engine.md), [schema-dsl-spec.md](file:///d:/Project/prompt2aws/documents/schema/schema-dsl-spec.md) (revision 1.2), `.agents/AGENTS.md`

---

## Bối cảnh

`prompt2aws` cần sinh bố cục kiến trúc AWS nhiều tầng lồng nhau (4+ cấp: `AWS Cloud → VPC → Subnet → Component Group`) kèm định tuyến cạnh vuông góc tránh vật cản (icon + nhãn + tiêu đề container), tôn trọng tuyệt đối tọa độ người dùng kéo tay (`layout_overrides`), và cho kết quả hoàn toàn xác định giữa bản native và bản `wasm32-unknown-unknown`.

Các thư viện Rust có sẵn được khảo sát ngày 2026-12-02 (`elk-layout` license `EPL-2.0 OR GPL-3.0-or-later` vi phạm `deny.toml`; `rust-sugiyama` / `layout-rs` chỉ hỗ trợ đồ thị phẳng, không có compound pinning và obstacle routing) đều không đáp ứng đủ bất biến kiến trúc.

---

## Các quyết định đã chốt (D1–D11)

| ID | Quyết định | Lý do và hệ quả |
| :--- | :--- | :--- |
| **D1** | **Hình học số nguyên `i32` (`GRID = 8`); `f64` chỉ ở `overrides.rs`** | Bảo đảm kết quả giống nhau từng bit giữa x86_64, ARM64 và WASM; làm tròn từ `layout_overrides` dùng chuẩn IEEE 754 `f64::round_ties_even()` với chặn biên `±coord_bound`. |
| **D2** | **Hệ tọa độ override là tọa độ tuyệt đối của page; không dịch gốc tự động** | Ghim của người dùng giữ nguyên vị trí nhìn thấy ngay cả khi container cha co giãn. Node neo ở góc trên-trái `body_rect`, container neo ở góc trên-trái `outer_rect`. |
| **D3** | **Container `w/h` là kích thước tối thiểu; `locked` là UI-only; `collapsed` được thực thi** | Tránh cắt/đè nội dung khi topology thêm node mới (nới khung kèm cảnh báo `LAYOUT_PINNED_SIZE_GROWN`). Container `collapsed` ẩn hậu duệ vào `hidden_ids` và nâng cạnh lên viền container. |
| **D4** | **Layout chỉ phụ thuộc `canonicalize_document(doc)` và `options_hash`** | Hoán vị thứ tự khai báo trong YAML/JSON không làm đổi hình học; hỗ trợ cache an toàn theo `full_fingerprint + options_hash + layout_version`. |
| **D5** | **Tạo seam `crates/p2a-application` tối thiểu ngay ở Chặng 2A** | `LayoutService::render_architecture` điều phối `p2a-validator → p2a-layout` không phụ thuộc I/O/CLI, giúp CLI luôn là inbound adapter mỏng và Bước 3 (`p2a-export`) mở rộng ngay cùng seam này. |
| **D6** | **A\* vuông góc trên lưới đều bước `8` có thô hóa thích ứng (`8 → 16 → 32`) + nudging** | Kết hợp bảng chi phí rõ ràng, vật cản 2 hình chữ nhật (thân + nhãn), chặn nội thất container cho cạnh `node → container`, và đoạn stub nối cổng vuông góc khi lưới thô hóa. |
| **D7** | **Bật feature `debug-svg` opt-in in-memory trong `p2a-layout`** | Cho phản hồi trực quan ngay ở Bước 2 để hiệu chuẩn; không thực hiện file I/O, không dùng `<foreignObject>`, không phải production export. |
| **D8** | **Đo chữ bằng `ApproxTextMeasurer` số nguyên bảo thủ** | Thuần Rust, không kéo font/license ngoài, hỗ trợ ASCII và CJK (1.0 em); nhãn dài tự động nới hộp và phát `LAYOUT_LABEL_TOO_LONG`, không bao giờ cắt chữ. |
| **D9** | **Tự xây `p2a-layout` không thêm dependency bên ngoài mới** | Không phát sinh rủi ro license hay sự cố build WASM; test thuộc tính dùng bộ sinh `xorshift64` tự viết có seed cố định. |
| **D10** | **Thêm trường tùy chọn `ContainerLayoutOverride.direction` ở Schema revision 1.2 ngay ở 2A** | Giữ `schema_version: 1`, tương thích ngược 100% với file 1.1, không làm đổi `fingerprint_topology`. Layout 2B dùng `page.direction`; Chặng 2F sẽ dùng `direction` theo container nếu baseline chứng minh cần. |
| **D11** | **Hiển thị của layer (`layers[*].visible`) không ảnh hưởng hình học** | Bật/tắt layer trên canvas không gây nhảy bố cục. |

---

## Hệ quả kiến trúc

- Dependency direction tuân thủ tuyệt đối `.agents/AGENTS.md` §3:
  `prompt2aws-cli → p2a-application → {p2a-validator, p2a-layout, p2a-catalog} → p2a-schema` (`p2a-layout` chỉ phụ thuộc `p2a-schema`).
- Tất cả 5 pure crates (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-application`) đều biên dịch được sang `wasm32-unknown-unknown`.
- Mọi thay đổi thuật toán sau này (Chặng 2F) phải chứng minh không làm tệ đi bất kỳ số đo nào trong `fixtures/layout/baseline.metrics.json`.
