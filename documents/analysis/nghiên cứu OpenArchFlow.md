## **Phần 1: Nguyên luồng nghiệp vụ thực tế của `OpenArchFlow`**

Khác với `next-ai-draw-io` (tập trung quanh **Chat ↔ Draw.io**), màn hình của `OpenArchFlow` vận hành như một **studio thiết kế + vận hành thử nghiệm Cloud** xoay quanh một **Zustand Store** (chứa mảng `nodes` và `edges` dạng JSON) và một **React Flow Canvas** ở giữa, bao quanh bởi thanh công cụ `UnifiedToolbar` và các panel trượt (Properties, Terraform, MiniStack, Chat, Layers, Glue, Databricks...).

### **Luồng 1: Sinh & sửa sơ đồ bằng AI (`FloatingInput` → `/api/generate` → `FlowCanvas`)**

1. **Chọn nguồn AI (`AIProviderDialog`):** Người dùng chọn 1 trong 3 chế độ: **Google Gemini** (nhập API Key), **AWS Bedrock** (đăng nhập SSO hoặc Access Keys), hoặc **Local AI — WebLLM** (tải model `Phi-3` chạy thẳng bằng WebGPU trên trình duyệt, không cần server).
2. **Nhập yêu cầu (`FloatingInput.tsx`):** Gõ mô tả ở thanh prompt nổi dưới đáy màn hình (hoặc chọn sẵn từ kho câu hỏi mẫu ôn thi chứng chỉ **AWS SAA / DEA**).
3. **Gửi toàn bộ ngữ cảnh lên `/api/generate`:**
    - Nếu canvas đang có sẵn sơ đồ, trình duyệt gửi kèm **toàn bộ `currentNodes` + `currentEdges`** hiện có.
4. **Server kéo tài liệu AWS & gọi LLM (`src/app/api/generate/route.ts`):**
    - Server khởi chạy **MCP Client** (`uvx awslabs.aws-documentation-mcp-server`) tìm 1 trang tài liệu AWS khớp prompt (~20.000 ký tự) nhồi vào System Prompt.
    - Gọi LLM yêu cầu trả về **JSON phẳng** (`{ nodes, edges, recommendations }`) — **không có `parentNode` / khung lồng nhau**, không có tọa độ.
    - Kiểm tra bằng `Zod`, lọc bỏ cạnh nối tới ID không tồn tại rồi trả JSON về trình duyệt.
5. **Client tự dàn trang & vẽ lên Canvas (`src/app/page.tsx`):**
    - Trình duyệt nhận JSON → chạy **`dagre`** (`getLayoutedElements`) để tính tọa độ phẳng từ đầu → **ghi đè toàn bộ vị trí các node** vào Zustand store (nếu user có kéo tay trước đó thì bị xếp lại hết).
    - Store tự lưu vào `localStorage`/`IndexedDB`, đồng thời đẩy sang các máy khác (nếu bật P2P Yjs) hoặc sao lưu Google Drive (sau 3 giây debounce).

---

### **Luồng 2: Thiết kế thủ công trên Canvas (`FlowCanvas` + `ComponentPalette` + `PropertiesPanel`)**

1. **Kéo thả thành phần:** Kéo icon từ `ComponentPalette` (AWS, Azure, Cloud Native, Databricks, Observability, Integrations, Generic) hoặc thêm nhanh qua `QuickAddPanel`, tạo ghi chú (`NoteNode`, `AnnotationNode`), bảng dữ liệu (`TableNode`), làn bơi (`SwimlaneNode`), actor tuần tự (`SequenceActorNode`), và khung AWS (`FrameNode`: Region, VPC, Public/Private Subnet, AZ, Security Zone, Account).
2. **Nối dây & Căn chỉnh:** Kéo dây giữa các node (`StyledEdge` tự chọn cạnh Top/Bottom/Left/Right theo `dx/dy`), dùng `AlignmentGuides` (đường gióng thông minh), `AlignmentToolbar` (căn đều khi chọn 2+ node), chia lớp ẩn/khóa (`LayersPanel`), Undo/Redo (`zundo`).
3. **Chỉnh thuộc tính chuyên sâu (`PropertiesPanel.tsx` — 113 KB):** Click vào 1 node hoặc edge để sửa nhãn, màu, kiểu dây, thông số giá (instance type, GB), override resource Terraform, cấu hình mock latency/tỷ lệ lỗi cho simulation.
4. **Dàn trang lại bằng nút Auto-Layout:** Bấm nút Auto-Layout trên canvas gọi `elkjs` (`store.ts`), nhưng code chỉ xếp node cấp 1 và **bỏ qua toàn bộ node con nằm trong khung**.

---

### **Luồng 3: Tư vấn kiến trúc & Sinh tài liệu (`DiagramChat` & `SpecificationDialog`)**

- **Chat tư vấn (`DiagramChat.tsx` → `/api/chat`):** Khác hoàn toàn `next-ai-draw-io` — khung chat này **chỉ để hỏi đáp đọc-hiểu** (4 nút nhanh: *Explain Architecture, Estimate Pricing, Security Review, Well-Architected*), **không trực tiếp vẽ hay sửa sơ đồ trên canvas**.
- **Sinh tài liệu đặc tả (`/api/generate-spec`):** Gửi JSON sơ đồ cho AI viết tài liệu Markdown (tổng quan, mô tả thành phần, khuyến nghị bảo mật/chi phí) rồi xem trước hoặc copy.

---

### **Luồng 4: Quy đổi Sơ đồ ↔ Chi phí (BOM) ↔ Terraform (IaC) ↔ Hạ tầng AWS thật**

1. **Tính chi phí thực (`PricingSection` + `BillOfMaterials` → `/api/pricing`):** Lấy giá thực tế qua AWS Pricing API / Pricing MCP theo từng cấu hình node, tổng hợp bảng BOM toàn hệ thống và xuất **CSV**.
2. **Sinh mã Terraform (`TerraformPanel` → `/api/generate-terraform`):**
    - Luôn chạy bộ sinh tĩnh (`TerraformGenerator`, hỗ trợ 60+ AWS + Databricks resources) ra 3 file `main.tf`, `variables.tf`, `outputs.tf` và tự suy luận `depends_on` từ các cạnh.
    - Nếu bật chế độ AI: gọi thêm **HashiCorp Terraform MCP Server** (timeout 8s) + LLM để bổ sung IAM roles, Security Groups và best practices → hiển thị trực tiếp trong **Monaco HCL Editor**.
3. **Quét tài khoản AWS thật thành sơ đồ (`InfraDiscoveryDialog` + `aws/discovery.ts`):**
    - Người dùng nhập AWS Access Keys / đăng nhập SSO → trình duyệt dùng **AWS SDK v3** quét trực tiếp **24 dịch vụ AWS** đang chạy.
    - Tự suy luận đường nối từ tham chiếu ARN (vd: `ELB → EC2`, `ECS → ALB`, `CloudFront → S3`, `Step Functions → Lambda`) → cho tick chọn tài nguyên muốn lấy rồi nhập lên canvas.

---

### **Luồng 5: Deploy cục bộ & Mô phỏng lưu lượng (`MiniStack`, `Databricks`, `Simulation`)**

1. **Deploy lên trình giả lập AWS cục bộ (`MiniStackPanel`):**
    - Kết nối tới Docker MiniStack (`localhost:4566` hoặc qua Nginx CORS proxy `4567`).
    - Bấm **Deploy All**: trình duyệt gọi thẳng AWS SDK v3 tạo tài nguyên thật trên MiniStack (13 dịch vụ: S3, Lambda, DynamoDB, SQS, SNS, EventBridge, Kinesis, API Gateway, IAM, KMS, Secrets Manager, SSM, CloudWatch).
    - Bấm vào node đã deploy để mở **8 Mini Console tương tác** (upload file S3, chạy thử Lambda & xem log, gửi/đọc tin SQS/SNS, scan DynamoDB, test API Gateway...) cùng **Glue Studio** (chạy PySpark & truy vấn Athena SQL).
2. **Databricks Studio (`DatabricksStudioPanel`):** Viết và chạy job PySpark lên trình giả lập `minilake` cục bộ.
3. **Chạy Mô phỏng (`SimulationControls` + `SimulationEngine` + `TrafficSourceNode`):**
    - Thả node `Traffic Source` để bắn request/giây qua hệ thống; nếu node đã deploy MiniStack thì bắn traffic thật (hybrid mode), chưa deploy thì mô phỏng theo latency/failureRate đã cấu hình.
    - Các đường dây phát sáng đổi màu trực tiếp (**Xanh** = thành công, **Cam** = throttled, **Đỏ** = lỗi), theo dõi qua `SimulationLogs`, `SimulationMetrics` và `TraceViewer`.

---

## **Phần 2: Tổng hợp toàn bộ chức năng của `OpenArchFlow`**

Tổng cộng trong mã nguồn, `OpenArchFlow` có **9 nhóm nghiệp vụ** với khoảng **38 chức năng sản phẩm** (đặc biệt: **0 tool MCP Server**, nhưng tích hợp **3 MCP Client** ở backend):

### **Nhóm 1: Sinh & Tư vấn kiến trúc bằng AI (6 chức năng)**

1. Sinh sơ đồ kiến trúc từ ngôn ngữ tự nhiên (`FloatingInput` → JSON phẳng).
2. Sửa/bổ sung sơ đồ bằng cách gửi lại toàn bộ JSON cũ.
3. Chọn 3 nhóm AI Provider: Gemini (2.0/2.5 Flash, 2.5 Pro), AWS Bedrock (SSO / Keys + tự dò model), WebLLM (Phi-3 chạy offline trên WebGPU).
4. Kho prompt mẫu (4 mẫu phổ biến + bộ đề luyện thi AWS SAA & DEA).
5. **Diagram Chat:** Hỏi đáp giải thích, review bảo mật, đối chiếu Well-Architected.
6. **Generate Specification:** Tự sinh tài liệu kỹ thuật dạng Markdown.

### **Nhóm 2: Trình vẽ trực quan React Flow & Bố cục (10 chức năng)**

1. Kéo thả từ thư viện đa nhà cung cấp (`ComponentPalette`: AWS, Azure, Cloud Native, Databricks, Observability, Integrations, Generic) & `QuickAddPanel`.
2. Khung nhóm kiến trúc (`FrameNode`: Region, VPC, Public/Private Subnet, AZ, Security Zone, Account, On-Premises) có khóa nhóm và resize.
3. Node mở rộng: `Note`, `Annotation`, `Table` (ER), `Swimlane`, `SequenceActor`, `CustomShape`.
4. Tùy biến đường nối (`StyledEdge`: smoothstep/step/bezier/straight, nét đứt, màu, mũi tên, animation).
5. Công cụ căn chỉnh: Snap-to-grid, `AlignmentGuides`, `AlignmentToolbar` (khi chọn nhiều node).
6. Quản lý lớp (`LayersPanel`: tạo/ẩn/khóa layer).
7. Trình chỉnh sửa JSON trực tiếp (`JsonEditor`) & `PropertiesPanel` (sửa chi tiết từng node/edge).
8. Auto-layout 1 click (dùng `elkjs` cho node cấp 1, `dagre` sau khi AI sinh).
9. Undo/Redo (`zundo`), MiniMap, phím tắt (`KeyboardShortcutsDialog`).
10. Công cụ thuyết trình: **Laser Pointer** & chế độ Pan/Select.

### **Nhóm 3: Nhập / Xuất & Quản lý Sơ đồ (7 chức năng)**

1. Quản lý nhiều sơ đồ trong `Sidebar` + `TemplatesDialog` (mẫu kiến trúc dựng sẵn).
2. Import từ **tài khoản AWS thật** (quét 24 dịch vụ + tự nối cạnh theo ARN).
3. Import từ **Mermaid** (`import/mermaid.ts`) và **SQL DDL** (`import/sql-ddl.ts`).
4. Export ảnh **PNG** (`html2canvas`), **SVG** (`<foreignObject>`), **PDF** (`jspdf`).
5. Export **SQL DDL** (`export/sql-ddl.ts`) cho các node dạng bảng.
6. Export/Import JSON từng sơ đồ hoặc Backup toàn bộ workspace (có đánh version chống xung đột).
7. **Không có Export `.drawio`**.

### **Nhóm 4: Ước tính chi phí AWS (2 chức năng)**

1. Tính giá từng dịch vụ theo region/instance/lượng dùng (AWS Price List API + Pricing MCP).
2. Bảng tổng hợp chi phí **Bill of Materials (BOM)** & xuất file **CSV**.

### **Nhóm 5: Sinh mã hạ tầng IaC — Terraform (3 chức năng)**

1. Sinh mã HCL tĩnh (`main.tf`, `variables.tf`, `outputs.tf`) cho 60+ tài nguyên AWS & Databricks kèm `depends_on`.
2. Nâng cấp mã HCL bằng AI kết hợp **HashiCorp Terraform MCP Server**.
3. Trình sửa mã **Monaco HCL Editor** + tùy chỉnh override resource từng node.

### **Nhóm 6: Deploy cục bộ & Thao tác dịch vụ giả lập (4 chức năng)**

1. Kết nối & Deploy 1-click lên **MiniStack** (13 dịch vụ AWS cục bộ + Teardown).
2. **8 Interactive Mini Consoles** tích hợp ngay trên từng node (S3, Lambda, DynamoDB, SQS, SNS, EventBridge, API Gateway, CloudWatch).
3. **AWS Glue Studio** (chạy PySpark job, xem log trực tiếp, duyệt Glue Catalog/Tables, chạy truy vấn **Athena SQL**).
4. **Databricks Studio** (viết & chạy PySpark job qua `minilake`).

### **Nhóm 7: Mô phỏng kiến trúc — Simulation (2 chức năng)**

1. Chạy mô phỏng luồng lưu lượng (`TrafficSourceNode` + `SimulationEngine`), hỗ trợ chế độ lai gửi request thật sang MiniStack.
2. Bảng theo dõi trực tiếp: `SimulationLogs`, `SimulationMetrics` và `TraceViewer`.

### **Nhóm 8: Cộng tác & Lưu trữ đám mây (2 chức năng)**

1. **Cộng tác thời gian thực P2P** (`Yjs + WebRTC`), hiển thị con trỏ đồng đội (`CollaborationCursors`), mã hóa E2EE qua `#hash` URL.
2. **Đăng nhập Google & Tự động đồng bộ Google Drive** (có hộp thoại xử lý xung đột *Use Cloud / Keep Local*).

### **Nhóm 9: Tích hợp MCP Client (nội bộ backend) & PWA/UI (2 chức năng)**

1. **3 MCP Client** phía server (chỉ gọi đi, không cung cấp MCP Server): AWS Documentation MCP, AWS Pricing MCP, HashiCorp Terraform MCP.
2. Chạy dạng **PWA Local-First**, Dark/Light mode, Onboarding Tour hướng dẫn người mới.