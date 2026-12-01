## **Phần 1: Nguyên luồng nghiệp vụ thực tế của `next-ai-draw-io`**

Về bản chất, màn hình ứng dụng chỉ có **2 khu vực**: bên trái/toàn màn hình là **Draw.io Canvas thật** (chạy trong `<iframe>` offline cùng origin), bên phải là **Khung Chat AI nổi** (có thể đóng/mở).

### **Luồng 1: Tạo mới sơ đồ từ Prompt / Ảnh / PDF / URL**

1. **Bước 1 — Nhập đầu vào:** Người dùng gõ mô tả (hoặc chọn Prompt Template có sẵn), có thể đính kèm **ảnh chụp/bản vẽ tay**, **file PDF / Markdown / code**, hoặc **dán đường link URL** (server sẽ gọi `/api/parse-url` cào nội dung bài viết chuyển sang Markdown).
2. **Bước 2 — Đóng gói ngữ cảnh gửi lên `/api/chat`:**
    - Trình duyệt gửi tin nhắn + trạng thái canvas hiện tại (nếu canvas rỗng thì chỉ ghi `[Canvas: empty]`).
    - Đính kèm cấu hình model (1 trong 25 provider hoặc API key cá nhân người dùng lưu trong trình duyệt).
3. **Bước 3 — AI chuẩn bị "đồ nghề" (Tool Calling trên server):**
    - Nếu là sơ đồ Cloud (AWS, GCP, Azure, K8s...), AI **phải gọi `get_shape_library("aws4")`** để đọc danh sách 1.031 tên icon chuẩn trước (tránh đoán bừa).
    - Nếu là sơ đồ đặc thù (`sequence`, `swimlane`, `usecase`), AI gọi **`get_diagram_guide`** để đọc luật dàn trang riêng.
4. **Bước 4 — AI stream vẽ trực tiếp lên Canvas (`use-diagram-streaming.ts`):**
    - AI gọi tool **`display_diagram`** và stream từng đoạn Compact XML (`<mxStyle>`, `<mxCell .../>`).
    - Ngay khi stream đang chạy, trình duyệt liên tục lọc ra các thẻ `<mxCell>` đã hoàn chỉnh và **vẽ preview trực tiếp lên Draw.io theo thời gian thực** (nhưng chưa ghi vào lịch sử `Ctrl+Z` để tránh làm rác lịch sử undo).
5. **Bước 5 — Hậu kiểm & tự sửa lỗi hình học (`new-diagram.ts` + `line-repair.ts`):**
    - Khi stream kết thúc, code bung Compact XML ra chuẩn `mxfile`, sửa lỗi cú pháp XML nhỏ (`xml-validation.ts`).
    - Chạy **`line-repair.ts`**: kiểm tra xem có dây nào đâm xuyên icon, chữ đè lên hình hay 2 hình chồng lên nhau không → nếu có thì tự đi dây vòng qua lưới 10px và đẩy các hình tách nhau ra.
6. **Bước 6 — Chốt lên Canvas & Ghi lịch sử (`editor-bridge.ts`):**
    - Nạp sơ đồ hoàn chỉnh vào đúng trang (page) người dùng đang xem.
    - **Viền màu cam-vàng trong ~3 giây** quanh các khối vừa tạo để người dùng dễ nhìn.
    - Đóng gói toàn bộ lượt AI vẽ thành **1 bước Undo duy nhất (`Ctrl+Z`)** và tạo **1 thẻ Version Card** kèm thumbnail trong lịch sử.
7. **Bước 7 — Tự kiểm tra bằng thị giác (VLM Validation — tùy chọn):**
    - Nếu bật chế độ kiểm duyệt bằng ảnh (`use-validate-diagram.ts`), trình duyệt tự chụp ảnh PNG của canvas vừa vẽ gửi lên `/api/validate-diagram` cho một Vision Model soi xem hình có bị xấu/chồng chữ không.
    - Nếu phát hiện lỗi → tự gửi feedback ngược lại cho AI **tự sửa lại tối đa 3 lần** (`MAX_VALIDATION_RETRIES = 3`).

---

### **Luồng 2: Kéo thả chỉnh tay kết hợp Chat sửa tiếp (Nghiệp vụ ăn tiền nhất!)**

1. **Người dùng tự chỉnh trên Draw.io:** Kéo dịch icon, đổi tên, thêm/xóa khối, đổi màu, hoặc chuyển sang trang khác.
2. **Bôi chọn vùng muốn sửa (tùy chọn — `selection-ask.tsx`):** Người dùng click chọn 2–3 khối trên Draw.io → hiện nút hỏi nhanh cho vùng đang chọn → gõ *"Đổi 2 khối này thành màu đỏ và thêm SQS ở giữa"*.
3. **Kiểm tra thay đổi thông minh (`diagram-context.ts`):**
    - Trước khi gửi tin nhắn, app so sánh **fingerprint** của canvas hiện tại với trạng thái lần cuối AI thấy.
    - **Nếu user không sửa tay:** chỉ gửi 1 dòng `[Canvas: unchanged]` (tiết kiệm cực nhiều token!).
    - **Nếu user có sửa tay:** mới gửi lại XML mới nhất kèm danh sách `cell_id` đang được bôi chọn.
4. **AI sửa từng phần (`edit_diagram`):**
    - Thay vì vẽ lại cả sơ đồ, AI chỉ trả về mảng thao tác gọn nhẹ: `add` (thêm cell mới), `update` (thay thế cell theo `cell_id`), `delete` (xóa cell — tự động xóa kèm con bên trong và dây nối tới nó).
    - Canvas cập nhật ngay đúng phần thay đổi, viền cam phần vừa sửa, tạo thêm 1 Version Card mới.

---

### **Luồng 3: Xử lý khi sơ đồ quá lớn bị cắt ngang hoặc lỗi**

- **Trường hợp bị cắt ngang output token:** Khi `display_diagram` kết thúc mà XML bị cụt giữa chừng (`isMxCellXmlComplete == false`), app giữ nguyên phần đã vẽ dở và tự động yêu cầu AI gọi tool **`append_diagram`** để viết tiếp từ đúng ký tự bị ngắt (tối đa 2 lần nối tiếp).
- **Trường hợp XML bị lỗi không sửa tự động được:** App trả thông báo lỗi chi tiết ngược về cho AI tự sửa lại (tối đa 3 lần retry trong cùng 1 lượt chat).

---

### **Luồng 4: Vận hành qua MCP Server (Khi dùng trong Claude Code / Cursor / VS Code)**

1. Người dùng chat trong IDE/Terminal: *"Đọc thư mục Terraform này rồi vẽ sơ đồ AWS cho tôi"*.
2. AI Coding Agent gọi tool **`start_session`** của MCP Server (`npx @next-ai-drawio/mcp-server`).
3. Tiến trình MCP Server vừa giữ kênh **`stdio`** nói chuyện với Agent, vừa bật **HTTP server local `127.0.0.1:6002`** (kèm token bảo mật) và tự mở tab trình duyệt chứa Draw.io offline.
4. Agent tự dùng tool của IDE đọc code Terraform → gọi `get_shape_library("aws4")` → gọi **`create_new_diagram`** → người dùng nhìn thấy sơ đồ hiện ra ngay trên trình duyệt.
5. Nếu người dùng tự tay kéo chỉnh trên trình duyệt rồi bảo Agent sửa tiếp:
    - Cơ chế **Edit Gate (`edit-gate.ts`)** phát hiện fingerprint trên trình duyệt đã khác `lastSeenXml` → chặn không cho Agent ghi đè mù, buộc Agent gọi `get_diagram` (và `get_selection` nếu user đang chọn hình) rồi mới gọi `edit_diagram`.
6. Agent có thể gọi **`screenshot_diagram`** để tự nhìn ảnh PNG đã render và tự tinh chỉnh lại; mọi phiên làm việc tự động lưu vào `~/.next-ai-drawio/`.

---

## **Phần 2: Tổng hợp toàn bộ chức năng của `next-ai-draw-io`**

Tính tổng thể trong mã nguồn, `next-ai-draw-io` có **7 nhóm nghiệp vụ** (tương đương **~28 chức năng sản phẩm** ở Web/Desktop + **16 tool MCP**):

### **Nhóm 1: Tạo & Nhập dữ liệu đầu vào (5 chức năng)**

1. **Vẽ từ mô tả văn bản** (hỗ trợ đa loại sơ đồ: AWS, Azure, GCP, K8s, Flowchart, Sequence, ER, BPMN, Swimlane, Use case...).
2. **Đính kèm ảnh chụp / bản vẽ tay** để AI vẽ lại thành sơ đồ chỉnh sửa được.
3. **Đính kèm tài liệu** (PDF, Markdown, file code, text) để AI đọc và vẽ kiến trúc.
4. **Nhập URL bài viết / tài liệu** (`/api/parse-url`, có chống SSRF) để trích xuất nội dung và vẽ sơ đồ.
5. **Thư viện Prompt Templates** (`TemplatePanel`): tạo, tìm kiếm, nhân bản, sửa, import/export các mẫu prompt hay dùng.

### **Nhóm 2: Cộng tác Chỉnh sửa Người ↔ AI trên Canvas (7 chức năng)**

1. **Chỉnh sửa thủ công đầy đủ như Draw.io gốc** (kéo thả, đổi chữ, đổi style, thêm hình).
2. **Live Streaming Preview:** xem sơ đồ hiện dần lên canvas khi AI đang sinh.
3. **Chỉnh sửa theo vùng chọn (`Ask about selection`):** bôi chọn hình trên canvas rồi yêu cầu AI sửa đúng hình đó.
4. **Chỉnh sửa tăng tiến theo diff (`edit_diagram`):** thêm/sửa/xóa theo `cell_id`.
5. **Đánh dấu thay đổi (Change Outline):** viền cam-vàng ~3 giây các phần AI vừa sửa (có nút *Show changes* để xem lại).
6. **Hỗ trợ đa trang (Multi-page):** quản lý nhiều tab/page trong cùng 1 sơ đồ.
7. **Connector có hiệu ứng dòng chảy (`flowAnimation=1`)** và chế độ **Minimal Style** (đen trắng tối giản tập trung bố cục).

### **Nhóm 3: Kiểm duyệt & Quản lý phiên bản (5 chức năng)**

1. **Hậu kiểm & tự sửa đường nối (`line-repair`):** tự nắn dây cắt hình và tách hình chồng nhau.
2. **VLM Visual Validation:** tự chụp ảnh canvas gửi model thị giác soi lỗi và tự retry tối đa 3 lần.
3. **Lịch sử phiên bản (Version Strip & Version Cards):** mỗi lượt AI sửa sinh 1 card kèm ảnh thumbnail.
4. **So sánh phiên bản (`CompareDialog`):** đối chiếu bản cũ với bản hiện tại và bấm **Restore** khôi phục bất kỳ bản nào.
5. **Undo 1 bước (`Ctrl+Z`):** hoàn tác toàn bộ một lượt AI sửa bằng đúng 1 lần nhấn phím.

### **Nhóm 4: Quản lý Phiên làm việc & Xuất file (3 chức năng)**

1. **Quản lý nhiều phiên chat/sơ đồ (`Session Menu`):** lưu cục bộ bằng IndexedDB, chuyển đổi/tạo mới/xóa phiên.
2. **Mở file sẵn có:** nạp file `.drawio` hoặc `.drawio.svg` để AI tiếp tục chỉnh sửa.
3. **Xuất file đa định dạng (`SaveDialog`):** `.drawio`, `.png` (2x), `.svg`, `.drawio.svg` (tùy chọn nền trong suốt, lề 20px), và xuất PDF trên bản Desktop.

### **Nhóm 5: Cấu hình AI & Cá nhân hóa UI (4 chức năng)**

1. **Hỗ trợ 25 nhà cung cấp AI + OpenAI-compatible + Ollama:** tự nhập API key (BYOK) lưu cục bộ trên trình duyệt.
2. **Hiển thị quá trình suy luận (`Reasoning`):** mở rộng/thu gọn phần thinking của các model reasoning.
3. **Thống kê Token & Ước tính chi phí (`Reply Usage`):** hiển thị token đã dùng sau mỗi câu trả lời.
4. **Dark Mode & Đa ngôn ngữ:** 4 ngôn ngữ (Anh, Trung Giản thể, Trung Phồn thể, Nhật) + đổi theme draw.io.

### **Nhóm 6: Hệ sinh thái AI Agent — MCP Server (16 tools) & Desktop/Plugin (2 chức năng lớn)**

1. **MCP Server (`@next-ai-drawio/mcp-server`)** gồm **16 tool**:
    - *Phiên & xem trước:* `start_session`, `list_saved_diagrams`, `screenshot_diagram`
    - *Đọc & sửa sơ đồ:* `create_new_diagram`, `edit_diagram`, `get_diagram`, `get_selection`, `restore_version`
    - *Tài liệu & icon:* `get_drawing_guide`, `get_shape_library`
    - *File:* `load_diagram`, `export_diagram`
    - *Đa trang:* `list_pages`, `add_page`, `rename_page`, `delete_page`
    - *Kèm:* file luật cá nhân (`~/.next-ai-drawio/instructions.md`), tự lưu 50 sơ đồ gần nhất × 20 phiên bản, plugin cho Claude Code / DeepSeek Harness.
2. **Desktop App (Electron)** cho Windows, macOS, Linux (chạy offline).

### **Nhóm 7: Vận hành Self-Host / SaaS Demo *(Chỉ để chạy web công cộng, KHÔNG phải lõi sản phẩm)* (2 chức năng)**

1. **Trang quản trị `/admin`:** quản lý model phía server, mã truy cập (`ACCESS_CODE`), bật/tắt tính năng.
2. **Giới hạn lượt dùng & Giám sát:** DynamoDB Quota Manager, Rate limit, Langfuse / OpenTelemetry tracing.