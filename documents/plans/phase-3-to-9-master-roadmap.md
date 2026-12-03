# Lộ trình tổng thể & Giao thức bàn giao cho đội ngũ AI: Giai đoạn 3 → 9 (`prompt2aws`)

- **Ngày soạn:** 2026-12-02
- **Trạng thái:** Đã hoàn thành đợt refactor nền tảng **R0 → R10** ([refactor.md](file:///d:/Project/prompt2aws/documents/plans/refactor.md), [ADR-009](file:///d:/Project/prompt2aws/documents/adr/ADR-009-foundation-refactor-r0-r10.md)) và xác minh toàn bộ cổng chất lượng bằng log/artifact lưu trực tiếp tại [documents/evidence](file:///d:/Project/prompt2aws/documents/evidence) (**93/93 Rust tests PASS**, **6/6 Architecture Gates PASS**, **12/12 Pure WASM crates PASS**, `p2a_wasm.wasm` release `2,361,304` bytes, `cargo audit` 0 vulnerabilities, `cargo deny` ok, `frontend/web` typecheck/2/2 Vitest/build PASS). Mục chưa chạy cục bộ duy nhất: đóng gói `.exe` WebView2 native trên Windows (chờ cài MSVC C++ Build Tools hoặc chạy job `desktop-windows-msvc` trên CI) và kiểm tra tài khoản AWS thật tùy chọn ở Phase 7 §4.2.
- **Revision:** `3-9-review.1`.
- **Tài liệu bất biến bắt buộc tuân thủ:** `.agents/AGENTS.md`, `documents/schema/schema-dsl-spec.md` (revision 1.2), `documents/kiến trúc tổng thể.md` (và `documents/architecture/đề xuất kiến trúc rust.md`), `documents/adr/ADR-001-p2a-layout-engine.md`.
- **Quy tắc trạng thái:** Các kết quả PASS trong tài liệu này là baseline được báo cáo từ Chặng 2, không phải kết quả runtime được xác minh lại trong phiên rà soát hiện tại. Chỉ chuyển trạng thái sang PASS khi có command, môi trường và log/artifact tương ứng trong repository.

---

## 0. Nền tảng và trạng thái xác minh tại thời điểm kết thúc Giai đoạn 2

Mọi đội ngũ AI tiếp nhận phải hiểu rõ điểm xuất phát thật sự trong repository (không giả định, không viết lại những gì đã xanh). Bảng dưới đây phân biệt **được báo cáo từ Chặng 2** với **đã tái xác minh trong phiên rà soát**:

| Hạng mục | Hiện trạng đã xác minh |
| :--- | :--- |
| **Workspace crates hiện có** | `crates/p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-application`, cùng scaffold Phase 3–9 (`p2a-export`, `p2a-iac`, `p2a-simulation`, ports/security/AI/adapters/persistence/infrastructure/WASM và apps server/MCP/desktop) — **đã thấy trong source tree; implementation/gate từng phase chưa mặc định coi là hoàn tất** |
| **Chất lượng test & lint** | Tài liệu Chặng 2 báo cáo 46/46 tests, fmt và clippy PASS; **chưa tái xác minh trong phiên này**. Lệnh test hiện bị chặn bởi linker GNU thiếu `libgcc_eh/libgcc`; phải chạy lại sau khi dot-source script môi trường. |
| **WASM pure-core bar** | Tài liệu Chặng 2 báo cáo 5 crate lõi WASM PASS; **chưa tái xác minh trong phiên này**. Full workspace WASM hiện gặp dependency/feature `getrandom`; phải dùng crate-level gate đúng feature. |
| **Bảo mật & license** | Tài liệu Chặng 2 báo cáo `cargo audit`/`cargo deny` PASS kèm cảnh báo `RUSTSEC-2024-0449`; cần chạy lại và ghi artifact trước khi đóng gate Chặng 3. `deny.toml` hiện chưa allow MPL-2.0 cho lựa chọn `resvg`. |
| **Icon AWS thật** | Tài liệu Chặng 1 báo cáo sync gói chính thức `2026-07-31`; cần giữ provenance/content hash và tái xác minh khi export cần asset thật. |
| **Golden Fixtures & Ratchet** | Có 3 fixture layout và baseline trong source tree; kế hoạch yêu cầu baseline hard metrics = 0 nhưng phải xác nhận artifact không chứa soft metrics giả toàn số 0 trước khi dùng ratchet. |
| **Môi trường Windows GNU** | Có `scripts/windows-gnu-env.ps1`; phải dot-source đúng script trước quality gate. Không ghi PASS nếu linker/target gate chưa chạy thực tế. |

---

## 1. Bản đồ 7 Giai đoạn còn lại (Phase 3 → Phase 9)

```mermaid
flowchart LR
    P3["Bước 3: p2a-export\nSVG + PNG + Draw.io XML\nCLI render/import"] --> P4["Bước 4: AI Semantic Engine\np2a-ports, p2a-security,\np2a-ai, p2a-adapters\nCLI generate/edit"]
    P4 --> P5["Bước 5: Local Web Canvas\np2a-persistence, p2a-infrastructure,\nprompt2aws-server, frontend/web"]
    P5 --> P6["Bước 6: MCP Server\nprompt2aws-mcp (stdio)\nApproval Gate & Audit"]
    P5 --> P7["Bước 7: AWS Discovery\n& MiniStack + Logs\nCapability Matrix"]
    P5 --> P8A["Bước 8A: Terraform offline\nPricing offline\nPure Simulation"]
    P7 --> P8B["Bước 8B: Online pricing\nMiniStack hybrid\nDiscovery-aware IaC"]
    P6 --> P9["Bước 9: Đóng gói mở rộng\nWASM Web Demo, Tauri Desktop\n& Layout 2F Polish"]
    P8A --> P9
    P8B --> P9
```

### Danh mục 7 bản kế hoạch chi tiết

| Giai đoạn | File đặc tả chi tiết | Nhóm mốc | Crate / App mới bổ sung |
| :---: | :--- | :---: | :--- |
| **Bước 3** | [phase-3-export-engine.md](file:///d:/Project/prompt2aws/documents/plans/phase-3-export-engine.md) | **MVP (1/3)** | `crates/p2a-export` (+ mở rộng `p2a-application`, `prompt2aws-cli`) |
| **Bước 4** | [phase-4-ai-semantic-engine.md](file:///d:/Project/prompt2aws/documents/plans/phase-4-ai-semantic-engine.md) | **MVP (2/3)** | `crates/p2a-ports`, `crates/p2a-security`, `crates/p2a-ai`, `crates/p2a-adapters` |
| **Bước 5** | [phase-5-local-web-canvas.md](file:///d:/Project/prompt2aws/documents/plans/phase-5-local-web-canvas.md) | **MVP (3/3)** | `crates/p2a-persistence`, `crates/p2a-infrastructure`, `apps/prompt2aws-server`, `frontend/web` |
| **Bước 6** | [phase-6-mcp-server.md](file:///d:/Project/prompt2aws/documents/plans/phase-6-mcp-server.md) | **Workbench (1/4)** | `apps/prompt2aws-mcp` |
| **Bước 7** | [phase-7-aws-discovery-ministack.md](file:///d:/Project/prompt2aws/documents/plans/phase-7-aws-discovery-ministack.md) | **Workbench (2/4)** | Mở rộng `p2a-ports`, `p2a-adapters` (AWS SDK / MiniStack), `p2a-application`, CLI/Server/MCP |
| **Bước 8** | [phase-8-terraform-pricing-simulation.md](file:///d:/Project/prompt2aws/documents/plans/phase-8-terraform-pricing-simulation.md) | **Workbench (3/4)** | `p2a-iac` + `p2a-simulation` (khuyến nghị crate owner riêng); pricing pure/application + cloud adapter; không làm `p2a-export` thành crate chứa mọi projection/runtime |
| **Bước 9** | [phase-9-wasm-desktop-polish.md](file:///d:/Project/prompt2aws/documents/plans/phase-9-wasm-desktop-polish.md) | **Workbench (4/4)** | `frontend/wasm-demo` (hoặc `crates/p2a-wasm`), `apps/prompt2aws-desktop` (Tauri), Chặng 2F của `p2a-layout` |

---

## 2. Giao thức bàn giao bắt buộc cho đội ngũ AI triển khai liên tục

Đội ngũ AI triển khai tuần tự từ Bước 3 → Bước 9 **bắt buộc** tuân thủ 8 luật bàn giao sau; vi phạm bất kỳ luật nào phải dừng và sửa trước khi chuyển bước:

1. **Không bỏ qua thứ tự chặng:** Mỗi bước chia thành các chặng nhỏ (vd: `3A → 3B → 3C → 3D`). Không nhảy sang Bước `N+1` khi toàn bộ Quality Gate của Bước `N` chưa PASS.
2. **Giữ đúng chiều phụ thuộc Hexagonal (`AGENTS.md` §3):**
   - Domain/Pure crates (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, phần pure của `p2a-export`, `p2a-ports`) **không bao giờ** phụ thuộc `tokio`, `axum`, `sqlx`/`rusqlite`, `aws-sdk-*`, `ureq`/`reqwest`, filesystem OS hay đồng hồ.
   - Mọi cửa vào (`prompt2aws-cli`, `prompt2aws-server`, `prompt2aws-mcp`, WASM, Tauri) **chỉ gọi `p2a-application`**, không bao giờ bypass validator, Edit Gate hay approval policy.
3. **Bất biến dữ liệu bất khả xâm phạm:**
   - `topology` tách biệt `layout_overrides`. LLM tuyệt đối không sinh tọa độ, waypoint hoặc Draw.io XML đồ họa (`p2a-schema::wire::parse_ai_wire_response` là tường lửa bắt buộc).
   - Không bao giờ tự động commit output AI chưa qua validation và preview/approval.
   - Không bao giờ tự gọi `terraform apply` / `terraform destroy` / thao tác cloud destructive không qua plan + approval tường minh.
4. **Không làm tụt baseline đã khóa:** Mọi thay đổi ở Bước 3–9 phải giữ các test/baseline đã được xác minh gần nhất; không dùng con số 46/46 như evidence nếu chưa có log tái chạy. Layout ratchet và pure-crate WASM gate phải chạy theo crate/feature phù hợp, không ép full workspace chứa adapter OS/network vào WASM.
5. **Kiểm soát dependency & license:** Trước khi thêm bất kỳ crate ngoài nào, kiểm tra license phải nằm trong allow-list của `deny.toml` (cấm GPL/AGPL/EPL), ưu tiên thuần Rust để biên dịch mượt trên Windows GNU (`-j 2`), và chạy `cargo audit` + `cargo deny check`.
6. **Không lưu secret dưới mọi hình thức:** Không lưu API key trong `localStorage`, `.p2a.yaml`, audit log, prompt context hay fixture test. Mọi adapter phải chạy qua `p2a-security` redactor trước khi log hoặc gửi ra ngoài.
7. **Quy chuẩn Quality Gate kết thúc mỗi bước:**
   ```powershell
   . .\scripts\windows-gnu-env.ps1
   cargo fmt --check
   cargo clippy --workspace --all-targets --all-features -j 2 -- -D warnings
   cargo test --workspace --all-features -j 2
   cargo check -p p2a-schema -p p2a-catalog -p p2a-validator -p p2a-layout -p p2a-application --target wasm32-unknown-unknown -j 2
   # + pure crates mới tương ứng từng bước (vd: p2a-export --no-default-features, p2a-ports)
   cargo audit
   cargo deny check
   # + frontend typecheck / lint / test kể từ Bước 5
   ```
8. **Nhật ký bàn giao & ADR:** Kết thúc mỗi bước, đội triển khai phải:
   - Cập nhật trạng thái trong file `documents/plans/phase-<N>-*.md` kèm bằng chứng command/test thật.
   - Tạo ADR (`documents/adr/ADR-00<N>-*.md`) cho các quyết định kiến trúc mới của bước đó.
   - Ghi rõ mọi gap (nếu có) một cách trung thực; tuyệt đối không tuyên bố PASS cho gate chưa chạy.

---

## 3. Bảng tổng hợp các Quyết định cần chủ dự án rà soát trước khi chạy 7 bước

### 3.0. Các điểm thiếu sót đã phát hiện trong lần rà soát này

1. **Không được dùng “Bước 0–N đã PASS” làm dependency evidence nếu chưa có artifact:** mỗi kế hoạch phải trỏ tới command/log/fixture/ADR chứng minh gate.
2. **Thiếu contract versioning cho API/MCP/frontend:** trước Chặng 5 cần chốt version `/api/v1`, DTO error envelope, SSE event schema và MCP tool schema version; không để frontend/MCP gọi trực tiếp Rust internal types không version.
3. **Thiếu policy cho migration SQLite và backup/restore:** Chặng 5 phải có migration version, backup trước migration, rollback/recovery và single-writer/lock policy khi Web Server, CLI và MCP cùng mở database.
4. **Thiếu ranh giới feature/dependency cho WASM:** các crate pure phải có `default-features = []`; AWS SDK, Tokio server, rusqlite, keyring, reqwest và Tauri không được đi vào WASM graph.
5. **Thiếu quyết định license E1:** `resvg` trong kế hoạch Chặng 3 ghi MPL-2.0 nhưng `deny.toml` hiện chưa allow; không tự sửa `deny.toml`, phải phê duyệt hoặc tách rasterizer thành tool optional.
6. **Thiếu identity/capability của approval:** approval token phải bind với proposal fingerprint, document revision, actor, action, expiry và nonce; không chấp nhận token dùng lại hoặc token chỉ là chuỗi boolean.
7. **Thiếu conflict/locking contract giữa Web/MCP/CLI:** trước Chặng 6 phải có single-writer/lease hoặc optimistic revision policy, đặc biệt khi SQLite WAL được dùng đồng thời.
8. **Thiếu provenance cho runtime artifacts:** Terraform bundle, pricing snapshot, discovery preview, simulation run và export phải chứa document revision, topology/full fingerprint, engine version và catalog content hash.
9. **WASM byte-identical cần định nghĩa:** so sánh canonical `LayoutResult`/export bytes với cùng schema, options, engine version và asset pack; không so sánh bundle chứa timestamp/JS toolchain metadata.
10. **Chặng 9 không được trộn “polish” vào release gate:** mỗi thay đổi 2F phải là patch độc lập, có baseline trước/sau và rollback rõ.

### 3.1. Các cổng xuyên suốt bắt buộc cho mọi Phase 3–9

Mỗi chặng phải ghi trong DoD:

```text
contract/schema version
migration/backward compatibility
security/threat test
artifact provenance
offline/online state
approval/actor/audit behavior
rollback/recovery
quality command + saved evidence
```

### 3.2. Dependency matrix đã chốt

| Nhánh | Có thể bắt đầu sau | Không được coi là bắt buộc phụ thuộc |
|---|---|---|
| Phase 3 export/import | Phase 2 | Phase 4 AI, Phase 5 UI |
| Phase 4 AI core | Phase 2; integration CLI/UI sau Phase 3/5 | Mọi provider cloud để chạy Mock/offline |
| Phase 5 offline persistence/server/canvas | Phase 3; AI UI integration sau Phase 4 | MCP, AWS Discovery |
| Phase 6 MCP | Phase 5 application/persistence/approval | Phase 7 cloud adapter |
| Phase 7 AWS/MiniStack | Phase 5 application/ports/security | Phase 6 MCP |
| Phase 8A Terraform offline / 8B offline pricing / 8C pure simulation | Phase 5 + core contracts | Phase 7 AWS |
| Phase 8 online pricing / MiniStack hybrid / discovery-aware IaC | Phase 7 | — |
| Phase 9 WASM | Pure schema/catalog/validator/layout/export/simulation/IaC đã có feature phù hợp | MCP, Tauri, AWS SDK |
| Phase 9 Tauri | Phase 5 application/persistence/frontend | MCP, WASM |
| Phase 9 layout 2F | Phase 2 baseline/ADR-001 | Phase 6–8 |

Mỗi nhánh vẫn phải hợp nhất vào release gate chung trước khi gọi là `v1.0`.

Chủ dự án có thể chỉnh sửa trực tiếp các mặc định dưới đây trước khi giao đội AI chạy liên tục:

| Mã | Bước | Quyết định | Phương án khuyến nghị mặc định |
| :--- | :---: | :--- | :--- |
| **E1** | 3 | Thư viện rasterize SVG → PNG | `resvg` + `usvg` + `tiny-skia` chỉ sau khi chủ dự án duyệt MPL-2.0 và cập nhật gate; nếu chưa duyệt, Phase 3 chỉ SVG/Draw.io/Mermaid và PNG tách tool optional |
| **E2** | 3 | Nhúng icon SVG vào file SVG xuất ra | Inline `<symbol>` + `<use>` (tự chứa 100%, mở offline mọi nơi, không link ảnh ngoài, tuyệt đối không dùng `<foreignObject>`) |
| **E3** | 3 | Nén Draw.io XML khi xuất | Mặc định `plain_xml` deterministic để diff đẹp trên Git; hỗ trợ giải nén `deflate_base64` khi import |
| **A1** | 4 | HTTP client cho AI adapters (`p2a-adapters`) | Dùng `reqwest` (`rustls-tls`, async `tokio`) ở `p2a-adapters` (chỉ ở lớp adapter async), giữ `p2a-ai` thuần logic không phụ thuộc runtime/HTTP |
| **A2** | 4 | Số vòng self-healing mặc định | Tối đa `3` vòng (cấu hình được trong `1..=5`), gửi duy nhất `ValidationIssue` có cấu trúc, quá giới hạn trả preview lỗi để user xử lý |
| **W1** | 5 | Cơ sở dữ liệu local (`p2a-persistence`) | SQLite qua `rusqlite` (`bundled`) hoặc `sqlx` (sqlite); ưu tiên `rusqlite` với `spawn_blocking` trên Windows GNU để giảm độ phức tạp compile & kiểm soát giao dịch chặt |
| **W2** | 5 | Stack `frontend/web` | React + TypeScript + Vite + React Flow (hoặc SVG canvas trực tiếp kết hợp pan/zoom/drag) — ưu tiên React + TS + Vite + custom interactive SVG/ReactFlow **chỉ đọc `LayoutResult` và phát `LayoutPatch`**, không chứa business rule |
| **M1** | 6 | Giao thức MCP (`prompt2aws-mcp`) | JSON-RPC 2.0 qua `stdio` (chuẩn MCP spec), gọi trực tiếp `p2a-application` (cùng SQLite repo/lock file an toàn) hoặc proxy qua local server API khi server đang chạy |
| **C1** | 7 | AWS SDK & MiniStack | Tích hợp `aws-sdk-*` theo từng dịch vụ cốt lõi (EC2/VPC, S3, RDS, Lambda, ECS, DynamoDB, ELB, CloudFront, CloudWatch Logs) sau feature flag; MiniStack dùng chung port `CloudDiscoveryPort` với endpoint cấu hình riêng và capability matrix chặt. **Automated DoD hoàn thành 100% offline bằng Mock/wire contract tests (không cần credential AWS)**; kiểm chứng tài khoản AWS thật là Manual Live Verification tùy chọn của người dùng, không chặn chốt Bước 7 |
| **I1** | 8 | Sinh mã IaC & chính sách thực thi | Sinh Terraform HCL thuần Rust trong `p2a-iac` (deterministic, không gọi binary `terraform` để sinh code); mọi `plan` / `apply` / `destroy` là opt-in, approval token bind fingerprint/revision, và **cấm tự `apply`** ở default |
| **D9-1** | 9 | Desktop & WASM | Tauri v2 bọc `p2a-application`/persistence in-process qua IPC (không cần mở TCP mặc định); **build 9B trên Windows dùng MSVC toolchain** (sau khi cài Visual Studio *"Desktop development with C++"* + `rustup toolchain install stable-x86_64-pc-windows-msvc`, không dùng `scripts/windows-gnu-env.ps1`). WASM demo đóng gói các pure crates (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export` SVG/Draw.io) qua `wasm-bindgen`; simulation/IaC chỉ thêm khi feature/bundle budget đã được kiểm chứng |
