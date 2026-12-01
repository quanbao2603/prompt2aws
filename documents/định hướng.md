Định hướng phát triển dự án

Lớp Core (Rust thuần):
+ Định nghĩa schema/DSL của kiến trúc AWS.
+ Bộ luật kiểm tra tính đúng đắn AWS(Validator).
+ Bộ dàn trang (Auto-layout) + bộ xuất SVG / PNG / .drawio.
Lớp Giao tiếp (chọn 1–2 cái làm trước):
+ Bước 1 (MVP): CLI + Local Web Canvas (nhúng UI vào binary Rust) + Web Demo (WASM) để khoe và lấy feedback cộng đồng.
+ Bước 2: Bọc thêm MCP Server + Skill để các AI Coding Agent có thể gọi thẳng tool của bạn.
+ Bước 3 (khi đã ổn định): Đóng gói Tauri Desktop App hoặc VS Code  