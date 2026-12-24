# `prompt2aws` — Cẩm Nang Toàn Diện Cho Người Dùng & AI Agent (`GUIDE.md`)

> **Phiên bản tài liệu:** Ground-truth đối chiếu trực tiếp mã nguồn hiện tại (`p2a-schema` v1 / spec `1.2`, SQLite WAL `v9`, `LAYOUT_ENGINE_VERSION = 2`, `38` AWS Well-Architected rules, `40` visible + `1` hidden CLI subcommands, `48` MCP tools, `5` MCP prompts, `50` built-in AWS templates).  
> **Mục đích:** Bạn có thể đưa nguyên file `GUIDE.md` này cho bất kỳ AI Agent nào (ChatGPT, Claude, Cursor, Gemini, Antigravity, Codex, Windsurf, Cline...) để AI **(a) vận hành `prompt2aws` chính xác 100% không ảo giác flag/tool/route**, và **(b) hướng dẫn lại từng màn hình, nút bấm, tab và quy trình cho bạn một cách rõ ràng.**

---

## Mục Lục

1. [AI Agent Quick Primer & Non-Negotiable Invariants](#1-ai-agent-quick-primer--non-negotiable-invariants)
2. [Cài Đặt, Build & Khởi Chạy Cả 3 Entrypoints](#2-cài-đặt-build--khởi-chạy-cả-3-entrypoints)
3. [Local Web Canvas — Bản Đồ UI Chính Xác (Current State)](#3-local-web-canvas--bản-đồ-ui-chính-xác-current-state)
4. [Workbench Tabs Deep Dive (6 Công Cụ Phân Tích & Cloud)](#4-workbench-tabs-deep-dive-6-công-cụ-phân-tích--cloud)
5. [Ma Trận Import, Export & 50 Built-in AWS Templates](#5-ma-trận-import-export--50-built-in-aws-templates)
6. [CLI Complete Reference (39 Visible + 1 Hidden Subcommand)](#6-cli-complete-reference-39-visible--1-hidden-subcommand)
7. [MCP Server Complete Reference (48 Tools, Resources & 5 Prompts)](#7-mcp-server-complete-reference-48-tools-resources--5-prompts)
8. [HTTP Server REST & SSE API Summary](#8-http-server-rest--sse-api-summary)
9. [End-to-End Playbooks Cho AI Agents (4 Decision Trees)](#9-end-to-end-playbooks-cho-ai-agents-4-decision-trees)
10. [Environment Variables, Scripts, Security Model & Troubleshooting](#10-environment-variables-scripts-security-model--troubleshooting)

---

## 1. AI Agent Quick Primer & Non-Negotiable Invariants

### 1.1 System Prompt / Instruction Block Cho AI Agent Bên Ngoài

Sao chép khung dưới đây khi nạp `GUIDE.md` vào ngữ cảnh của AI Agent (ChatGPT, Claude, Cursor, Gemini, Antigravity...):

```text
You are operating or explaining `prompt2aws` (a local-first, AWS-first semantic architecture workbench written in Rust).
Treat GUIDE.md as the single source of truth for all CLI commands, flags, MCP tool names, resource URIs, prompt names, HTTP routes, and Web Canvas UI labels.

STRICT OPERATING RULES:
1. NEVER hallucinate flags, MCP tools, URIs, or UI controls not listed in GUIDE.md.
   - Example: `prompt2aws price` has `--online`, `--workload`, `--profile`, `--force-refresh` — it has NO `--mode` or `--sync` flag (bulk sync is a separate subcommand: `prompt2aws pricing sync`).
   - Example: Local Web Canvas header has NO Undo/Redo buttons and NO `r68` revision menu; the left dock bottom `"Setting"` menu has NO `"Properties"` item; Canvas viewport has NO bottom-left zoom%/Trackpad HUD; AI Architect drawer (`460px`) has NO Architecture Title input (only `SpecEditorModal` has one).
2. RESPECT Topology != Layout: NEVER emit coordinates (`x`, `y`, `width`, `height`, `waypoints`, `layout_overrides`) inside a `TopologyPatch`. Rust (`p2a-layout`, `LAYOUT_ENGINE_VERSION = 2`) computes all geometry deterministically.
3. RESPECT Approval-Gated Safety: Every mutation (AI patch/generate, restore, delete, discovery import, drift sync, IaC write) MUST go through Preview -> Diff -> Explicit Human Approval. NEVER auto-commit unapproved AI output and NEVER claim `prompt2aws` runs `terraform apply` (it NEVER does).
4. RESPECT CAS Revision & Edit Gate: Always fetch current `document_revision` and `topology_fingerprint` before proposing edits. On HTTP 409 or CLI exit code 3 (`EDIT_GATE_CONFLICT`), reload the latest revision before retrying.
5. NEVER print, log, store in YAML/JSON, or embed raw API keys, AWS secrets, or `mcp_http_token` in configs. Use OS Keyring, volatile RAM BYOK, or env-var references (`${env:P2A_MCP_HTTP_TOKEN}`).
6. When explaining UI steps to a human user, quote exact English UI labels verbatim (e.g., `Setting` -> `MCP HTTP Endpoint & Token`, `Tools` -> `Findings`, `Approve & Commit`) and explain clearly in the user's language.
```

### 1.2 Ba Entrypoints Chính Thức Trên Một Lõi Rust Duy Nhất

`prompt2aws` là một **Rust modular monolith theo kiến trúc Hexagonal / Clean Architecture** (`13` pure core crates không phụ thuộc OS/network/Tokio/SQLite/keyring/`getrandom`). Toàn bộ nghiệp vụ đi qua duy nhất `p2a-application` (`11` narrow facades) phục vụ **đúng 3 cửa vào**:

| Entrypoint | Binary / Lệnh | Vai trò chính | Giao thức |
| :--- | :--- | :--- | :--- |
| **Local Web Canvas** | `prompt2aws-server` hoặc `prompt2aws serve` | Giao diện trực quan React Flow + 6 Workbench tabs + AI Drawer + MCP Approval Inbox | HTTP/SSE loopback (`127.0.0.1:47831`) + `X-P2A-Token` |
| **CLI** | `prompt2aws` (`prompt2aws-cli`) | Tự động hóa local, CI/CD guardrails, SARIF/PR comment, Git ↔ SQLite sync, multicall `mcp`/`serve` | Exit codes chuẩn (`0/1/2/3/4/130`), `--error-format text\|json` |
| **MCP Server** | `prompt2aws-mcp`, `prompt2aws mcp`, hoặc `POST /mcp` trên server | Cho AI Agent ngoài đọc topology, thẩm định WA/chi phí, tạo proposal & handoff về Canvas | `stdio` JSON-RPC 2.0 NDJSON & Streamable HTTP `/mcp` (`2026-07-28`, legacy `2025-06-18`/`2025-03-26`) |

```mermaid
flowchart TB
    subgraph Entrypoints["3 Supported Entrypoints (Thin Adapters)"]
        WEB["Local Web Canvas<br/>(prompt2aws-server · React Flow)"]
        CLI["CLI<br/>(prompt2aws · 40 visible + 1 hidden)"]
        MCP["MCP Server<br/>(prompt2aws-mcp / POST /mcp · 48 Tools)"]
    end

    APP["p2a-application<br/>(11 Narrow Facades · CAS · Approval Gate · Policy)"]
    PORTS["p2a-ports<br/>(Pure Segregated Traits)"]

    subgraph Core["13 Pure Core Crates (Zero OS / Network / Tokio / SQLite / getrandom)"]
        C1["p2a-schema · p2a-catalog · p2a-validator · p2a-layout"]
        C2["p2a-export · p2a-iac · p2a-well-architected · p2a-drift"]
        C3["p2a-simulation · p2a-security-core · p2a-ai"]
    end

    subgraph Outer["Outer Infrastructure & Adapters"]
        DB["p2a-persistence<br/>(SQLite WAL v9 + History Cursor + File Lease)"]
        SEC["p2a-security<br/>(OS Keyring + RAM BYOK + OsEntropy + DNS-Pinned SSRF)"]
        ADAPT["p2a-adapters<br/>(AI Providers + AWS Live + MiniStack + Pricing/Icon Sync)"]
    end

    WEB & CLI & MCP --> APP
    APP --> Core
    APP --> PORTS
    DB & SEC & ADAPT -.implement.-> PORTS
```

### 1.3 Các Bất Biến Bắt Buộc (Non-Negotiable Invariants)

1. **`Topology != Layout`:**
   - `topology` lưu ngữ nghĩa kiến trúc (`containers`, `nodes`, `edges`, `annotations`, `metadata`). AI và người dùng sửa topology qua `TopologyPatch`.
   - `layout_overrides` lưu vị trí/kích thước/waypoint người dùng kéo thả thủ công trên Canvas. Kéo thả trên Canvas **không đổi `topology_fingerprint`** và **không kích hoạt IaC drift**.
   - Auto-layout do `p2a-layout` (`LAYOUT_ENGINE_VERSION = 2`, toán học `i32` thuần, deterministic) tính toán. LLM không bao giờ được sinh tọa độ hay Draw.io XML.
2. **Approval-Gated Safety:**
   - Mọi thay đổi có rủi ro (AI Generate/Patch, Version Restore, Delete Document, Discovery Import, Drift Sync, ghi IaC) đều tạo bản xem trước (`Preview` / `Proposal`) và yêu cầu **xác nhận tường minh từ con người** (`Approve & Commit`, `--yes`, hoặc one-time HMAC approval token).
   - `prompt2aws` **không bao giờ** tự commit output AI chưa duyệt và **không bao giờ** chạy `terraform apply` hay deploy/destroy tài nguyên cloud.
3. **Persistence — SQLite WAL `v9`:**
   - Dữ liệu chuẩn nằm tại `<workspace>/.prompt2aws/prompt2aws.sqlite` ở chế độ `WAL` + `foreign_keys = ON`.
   - Schema hiện tại là **`v9`** (tự tạo backup `.sqlite.bak-pre-v9` trước khi migrate): bao gồm `0006` unified proposals & delete receipts, `0007` `document_history_cursor` (logical Undo/Redo xuyên trang), `0008` `model_profile_reasoning_controls` (`reasoning_effort` & `max_output_tokens`), và **`0009_pricing_quote_cache`** (cache giá AWS Price List API TTL 24 giờ).
4. **Zero Browser Storage & Secret Isolation:**
   - Web Frontend **cấm tuyệt đối** `localStorage` và `sessionStorage` (kiểm tra tự động bằng AST lint `lint.mjs`).
   - Session BYOK key chỉ giữ trong **RAM khả biến** của server (`RAM-Only`), biến mất khi tắt server. Profile bền vững lưu khóa trong **OS Keyring** (`Windows Credential Manager` / `macOS Keychain` / `Linux Keyutils`), tuyệt đối không ghi ra `.p2a.yaml`, log hay prompt.
5. **Loopback-Only & DNS-Pinned SSRF Defense:**
   - Server mặc định chỉ bind `127.0.0.1:47831`, kiểm tra nghiêm ngặt `Host`, `Origin`, `Sec-Fetch-Site` và tách biệt hoàn toàn token Web (`X-P2A-Token`) với token MCP HTTP (`Authorization: Bearer` / `X-P2A-Mcp-Token`).
   - Mọi request outbound (AI providers, AWS API, Catalog/Pricing sync, MiniStack) đều đi qua `OutboundNetPolicy` ghim IP sau khi phân giải DNS để chặn DNS rebinding / SSRF.

---

## 2. Cài Đặt, Build & Khởi Chạy Cả 3 Entrypoints

### 2.1 Cài Đặt Nhanh Từ Release Binary (Có Kiểm Tra SHA-256)

Cả hai bộ cài đặt chính thức đều tự động tải `SHA256SUMS.txt`, xác thực hàm băm SHA-256 trước khi giải nén và cài đặt đủ 3 binary (`prompt2aws`, `prompt2aws-server`, `prompt2aws-mcp`):

**Windows (PowerShell):**
```powershell
# Cài mặc định vào %LOCALAPPDATA%\Programs\prompt2aws\bin
.\scripts\install.ps1

# Tùy chọn phiên bản, thư mục đích và xác thực GitHub attestation (yêu cầu gh CLI)
.\scripts\install.ps1 -Version v0.2.0 -InstallDir "$env:LOCALAPPDATA\Programs\prompt2aws\bin" -VerifyAttestation
```

**Linux / macOS (POSIX sh):**
```sh
# Cài mặc định vào ~/.local/bin
sh ./scripts/install.sh

# Tùy chọn qua biến môi trường
PROMPT2AWS_VERSION=v0.2.0 PROMPT2AWS_INSTALL_DIR="$HOME/.local/bin" PROMPT2AWS_VERIFY_COSIGN=1 sh ./scripts/install.sh
```

### 2.2 Build Từ Mã Nguồn (Rust `1.89+` & Node.js `20+`)

#### Lưu ý quan trọng trên Windows GNU (`x86_64-pc-windows-gnu` + `llvm-mingw`)
Nếu bạn build bằng toolchain `x86_64-pc-windows-gnu`, hãy dot-source script môi trường **một lần mỗi phiên PowerShell** trước khi chạy `cargo`:

```powershell
. .\scripts\windows-gnu-env.ps1
```

Script này tự động: (1) loại `llvm-mingw` khỏi `PATH` để `rustc` dùng self-contained GNU linker (có sẵn `libgcc`/`libgcc_eh`), (2) xóa `RUSTFLAGS` toàn cục, và (3) thiết lập `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C dlltool=<llvmDir>\dlltool.exe"`, `CC`, `AR`.  
> **Lưu ý về `LIBRARY_PATH`:** Mã nguồn `prompt2aws` và `scripts/windows-gnu-env.ps1` **không sử dụng hay tham chiếu `LIBRARY_PATH`**. Bạn chỉ cần đặt `LIBRARY_PATH` thủ công nếu máy cục bộ của riêng bạn cấu hình GNU linker self-contained đặc thù cần chỉ đường dẫn thư viện ngoài.

#### Bảng Cargo Feature Flags Chính Xác

| Feature Flag | Khai báo tại crate | Mặc định ở 3 Apps? | Ý nghĩa & Tác dụng |
| :--- | :--- | :--- | :--- |
| `aws-live` | `prompt2aws-cli`, `prompt2aws-server`, `prompt2aws-mcp`, `p2a-infrastructure`, `p2a-adapters` | Tắt (`opt-in`) | Bật AWS Live Discovery (`--target aws-live`), Live AWS Governance (Security Hub / Config / WA Tool) và Live AWS Pricing (`--online` / `GetProducts` + SQLite v9 cache). |
| `mcp-http` | `prompt2aws-server` | Bật trên `prompt2aws-cli` (cho lệnh `prompt2aws serve`); tắt trên standalone `prompt2aws-server` | Bật endpoint loopback Streamable HTTP `POST /mcp` (và `GET`/`DELETE /mcp` nếu có `--enable-mcp-http-legacy`) khi chạy kèm `--enable-mcp-http`. |
| `embed-web` | `prompt2aws-server` | Tắt (`opt-in`) | Nhúng trực tiếp static bundle `frontend/web/dist` vào binary `prompt2aws-server` (chạy single-binary không cần `--web-dir`). |
| `bedrock` | `p2a-adapters` | **Đã bật mặc định** qua `p2a-infrastructure` cho cả 3 apps | Kích hoạt AWS Bedrock AI provider (SigV4). Không cần truyền thêm `--features bedrock` khi build `prompt2aws-*`. |
| `png` | `p2a-export`, `p2a-application` | **Đã bật mặc định** trên cả 3 apps (`prompt2aws-cli`, `prompt2aws-server`, `prompt2aws-mcp`) | Bật raster hóa PNG qua `resvg` + font nhúng tất định `Roboto-Regular.ttf`. Lõi thuần `p2a-export --no-default-features` giữ 0 phụ thuộc `resvg`. |

#### Lệnh Build & Đóng Gói Khuyến Nghị

```bash
# 1. Build frontend production bundle (cần 1 lần trước khi chạy Local Web Canvas)
cd frontend/web && npm ci && npm run build && cd ../..

# 2. Build đầy đủ tính năng cho cả 3 binary (AWS Live + Streamable HTTP MCP + Web Canvas)
cargo build --release -p prompt2aws-cli --features aws-live
cargo build --release -p prompt2aws-server --features "aws-live,mcp-http,embed-web"
cargo build --release -p prompt2aws-mcp --features aws-live

# 3. Hoặc chạy dev nhanh phục vụ frontend từ đĩa (không cần embed-web)
cargo build -p prompt2aws-server --features "aws-live,mcp-http"
```

### 2.3 Khởi Tạo Workspace & Kiểm Tra Sức Khỏe (`setup`, `init`, `doctor`)

```bash
# Wizard cấu hình lần đầu (yêu cầu TTY; dùng --check nếu chạy trong CI không có TTY)
prompt2aws setup --client cursor
prompt2aws setup --check

# Khởi tạo file kiến trúc mẫu chuẩn .p2a.yaml (KHÔNG tự tạo SQLite DB)
prompt2aws init --list-samples
prompt2aws init --sample aws_workload_discovery --out architecture.p2a.yaml

# Chẩn đoán toàn bộ workspace, DB v9, catalog, BYOK, AWS profiles & PATH (read-only)
prompt2aws doctor
prompt2aws doctor --json
# Dọn descriptor server-runtime.json bị cũ/treo hoặc thư mục thiếu (có hỏi xác nhận)
prompt2aws doctor --fix --yes
```

### 2.4 Khởi Chạy Cả 3 Entrypoints

**1) Khởi chạy Local Web Canvas (`prompt2aws-server` hoặc `prompt2aws serve`):**
```bash
# Mặc định bind 127.0.0.1:47831; tự nhận ./frontend/web/dist nếu không bật embed-web
prompt2aws-server --web-dir frontend/web/dist --print-url

# Chạy song song nhiều workspace (tự chọn port trống) + mở sẵn 1 tài liệu cụ thể
prompt2aws-server --workspace /path/to/repo --auto-port --doc doc_orders --print-url

# Bật Streamable HTTP /mcp cho AI Agent kết nối trực tiếp vào cùng workspace
prompt2aws-server --web-dir frontend/web/dist --enable-mcp-http --mcp-profile architect --print-url

# Dùng token từ biến môi trường (64 ký tự hex viết thường) hoặc đọc từ file 0600
prompt2aws-server --enable-mcp-http --mcp-http-token-env P2A_MCP_HTTP_TOKEN --print-url
prompt2aws-server --enable-mcp-http --mcp-http-token-file ~/.prompt2aws/mcp.token --print-url

# Multicall tương đương từ binary CLI (đã tích hợp sẵn feature mcp-http)
prompt2aws serve --web-dir frontend/web/dist --auto-port --enable-mcp-http --print-url
```
> Nếu cổng `47831` đã được chiếm bởi phiên bản khác, server sẽ tra `.prompt2aws/server-runtime.json` để báo rõ PID/URL hiện có và gợi ý dùng `--auto-port` hoặc `--port 0`.

**2) Chạy CLI:**
```bash
prompt2aws --help
prompt2aws validate architecture.p2a.yaml
```

**3) Chạy MCP Server (`stdio`):**
```bash
# Binary độc lập (khuyến nghị cho MCP client)
prompt2aws-mcp --workspace /path/to/repo --profile architect

# Multicall qua CLI
prompt2aws mcp --workspace /path/to/repo --profile reviewer --read-only
```

---

## 3. Local Web Canvas — Bản Đồ UI Chính Xác (Current State)

> **Cảnh báo chống ảo giác UI cho AI Agent:** Bố cục dưới đây phản ánh **chính xác mã nguồn hiện tại** (`TopToolbar.tsx`, `CanvasToolDock.tsx`, `CanvasViewport.tsx`, `LeftPanelDrawer.tsx`, `PropertiesPanel.tsx`, `PageTabsBar.tsx`). Các thành phần cũ đã bị gỡ bỏ được liệt kê tường minh trong từng mục.

```text
+---------------------------------------------------------------------------------------------------+
| [prompt2aws] [<Title> v] [Templates] [Save Copy*]   [Canvas | Tools v]   [Import][Export v][API Keys]
+---------------------------------------------------------------------------------------------------+
|      |                     |                                                |                     |
| Dock |  Left Panel Drawer  |                Canvas Viewport                 |  Right Inspector    |
| (L)  |  - AI: 460px        |  - Dot Grid (20px)                             |  (w-80 / 320px)     |
|      |  - Catalog/Outline: |  - Top-center: "Drop into <Container>" pill    |  Auto-opens when    |
| [AI] |    288px (w-72)     |  - Preview Banner / Align Bar (>=2 selected)   |  element selected;  |
| [Pn] |                     |  - QuickConnectPicker                          |  includes           |
| [An] |                     |  - Bottom-left: ONLY conditional               |  "AWS Posture"      |
| ---- |                     |    "Clear Highlighted Nodes (N)" pill          |  (12 services /     |
| [Un] |                     |  - Bottom-right: React Flow <Controls />       |   27 typed fields)  |
| [Re] |                     |    + optional <CanvasMiniMap />                |                     |
| [Dl] |                     |                                                |                     |
| ---- |                     |                                                |                     |
| [Gr] |                     |                                                |                     |
| [Mm] |                     |                                                |                     |
| [St] |                     |                                                |                     |
+------+---------------------+------------------------------------------------+---------------------+
| Page Tabs Bar: [Page 1 (x)] [Page 2 (x)] [+ Page]   (Double-click tab to rename)                  |
+---------------------------------------------------------------------------------------------------+
* "Save Copy" chỉ hiện khi đang mở tài liệu mẫu (Example doc).
```

### 3.0 URL Endpoints & Điều Hướng (Reload-Safe)

Local Web Canvas sử dụng định tuyến SPA sạch, giữ nguyên đúng tài liệu, trang và tab khi tải lại (`F5` / `Ctrl+R`) hoặc bấm Back/Forward của trình duyệt. Server chỉ cho phép danh sách route tường minh (mọi đường dẫn lạ vẫn trả `404` và vẫn qua `host_guard` + CSP nonce + `no-store`):

| URL Endpoint | Ý nghĩa |
| :--- | :--- |
| `/` | Cổng vào workspace (tự mở tài liệu người dùng đầu tiên tới `/docs/<id>`, hoặc hiện Welcome nếu chưa có canvas nào). |
| `/home` | Màn hình Home / Welcome (reload `/home` giữ nguyên ở Home, không tự mở tài liệu). |
| `/docs/<docId>` | Chế độ vẽ `Canvas` của tài liệu `<docId>` (có thể kèm `?page=<pageId>` khi ở trang phụ và `#proposal=<proposalId>` khi có đề xuất MCP). |
| `/docs/<docId>/<tab>` | Mở trực tiếp Workbench tab `<tab>` của tài liệu `<docId>`. Giá trị `<tab>` hợp lệ: `findings`, `drift`, `terraform`, `pricing`, `simulation`, `discovery` (`canvas` được chuẩn hóa về `/docs/<docId>`). |
| `/<tab>` | Mở Workbench tab độc lập khi chưa chọn tài liệu (`/findings`, `/drift`, `/terraform`, `/pricing`, `/simulation`, `/discovery`). |
| `/#doc=<id>&page=<pageId>&proposal=<pid>` | Deep-link legacy từ CLI/MCP (`prompt2aws open`, `--doc --print-url`) — vẫn tương thích 100%, frontend tự đọc và chuẩn hóa về `/docs/<id>?page=<pageId>#proposal=<pid>`. |

### 3.1 Header Bar (`TopToolbar.tsx`)

| Khu vực | Thành phần (Nhãn verbatim) | Chức năng |
| :--- | :--- | :--- |
| **Trái** | `prompt2aws` (logo + brand) | Quay về màn hình Home bất cứ lúc nào (không làm mất các canvas đã lưu). |
| **Trái** | `DocumentMenu`: `<Title> (rN)` hoặc `Example: <Title>` | Mở dropdown `My Canvases`: chọn canvas, đổi tên inline, nhân bản (`Duplicate`), xóa (`Delete`), `Save to My Canvases`, `Create New Canvas`. |
| **Trái** | `Templates` (`SampleMenu`) | Mở Thư viện `Templates` với `+ New Blank Canvas` và `50` mẫu kiến trúc AWS (`10` mẫu/nhóm trên 5 nhóm: `Web & App`, `Serverless`, `Containers`, `Data & AI`, `Enterprise`) phân theo 3 cấp độ (`★☆☆ Beginner`, `★★☆ Intermediate`, `★★★ Advanced`), hiển thị icon dịch vụ AWS chính (`<= 4`). |
| **Trái** | `Save Copy` *(có điều kiện)* | Chỉ xuất hiện khi đang mở tài liệu mẫu (`isExampleDoc`), lưu thành bản sao bền vững trong `My Canvases`. |
| **Giữa** | `Canvas` + `Tools` dropdown (`Workbench views`) | Chuyển đổi giữa chế độ vẽ `Canvas` và 6 tab công cụ (`Findings`, `Drift`, `Terraform`, `Pricing`, `Simulation`, `Discovery`). Nút `Tools` tự đổi nhãn thành tên tab đang mở. |
| **Phải** | `Update` *(cạnh trái `Import`)* | Mở `AppUpdateModal` (`Check for Updates`). Khi GitHub Release mới hơn phiên bản hiện tại được phát hành, nút tự nổi bật màu xanh kèm chấm nhấp nháy và hiển thị `Update vX.Y.Z` (đồng thời xuất hiện banner thông báo phía trên Canvas có nút `×` để tắt). Hỗ trợ `Update & Restart` (tự checkpoint SQLite WAL) và `Rollback Previous Version` (`*.prev`); tắt kiểm tra tự động bằng `P2A_DISABLE_UPDATE_CHECK=1`. |
| **Phải** | `Import` | Mở luồng nhập file `.p2a.yaml`, `.p2a.json`, `.drawio`/`.xml`, Mermaid `.mmd`/`.md` (có modal preview & validate), hoặc IaC (`.tf`/TF JSON/CloudFormation). |
| **Phải** | `Export` | Dropdown xuất hiện 4 theme pills (`Canvas`, `AWS Light`, `Dark`, `Print B&W`), `Current Page` (gồm SVG, PNG 1x/2x, **PDF**, Draw.io, Mermaid, và **Architecture Spec `.md`/`.json`**), `Copy to Clipboard`, và `Project & All Pages` (gồm `PDF (All Pages)`, `Draw.io (All Pages)`, `SVG Bundle (ZIP)` & `PNG Bundle (ZIP)` khi `pageCount > 1`). |
| **Phải** | `API Keys` | Mở modal quản lý khóa AI BYOK (OS Keyring / RAM-Only session), đăng nhập **AWS SSO** (`aws sso`) và cấu hình **MiniStack Local Sandbox**. |

> **Xác nhận KHÔNG CÓ trên Header Bar:**
> - **KHÔNG có** nút Undo / Redo (Undo/Redo nằm trên Left Vertical Dock).
> - **KHÔNG có** nút menu phiên bản `r68` hay revision pill menu (Version History mở từ Command Palette `Ctrl+K` → `> Version History`).
> - **KHÔNG có** nút `SettingsMenu` / icon bánh răng (menu `Setting` nằm ở đáy Left Vertical Dock).

### 3.2 Left Vertical Dock (`CanvasToolDock.tsx`)

Thanh công cụ dọc nổi bên trái Canvas (từ trên xuống dưới — `CanvasToolDock.tsx`):

1. **`Panels`** (`dock-panel`) — menu bung ngang (`panel-menu`):
   - `AWS Catalog`: Bảng kéo-thả dịch vụ AWS (`288px`).
   - `Outline`: Cây cấu trúc phân cấp container/node/edge (`288px`).
   - `AI Architect`: Ngăn kéo `AiAssistantDrawer` (`460px`).
   - `Ask AI`: Ngăn kéo hỏi đáp kiến trúc chỉ đọc.
   - `Mermaid Import`: Modal dán/nạp Mermaid flowchart hoặc `sequenceDiagram` để preview trước khi import vào Canvas.
   - `MiniStack Sandbox`: Ngăn kéo `MiniStackSandboxDrawer` lập kế hoạch/deploy/teardown local sandbox + 8 Mini-Console tương tác + Hybrid Simulation.
2. **`Auto Layout`** (`dock-auto-layout`): Chạy lại Rust layout tất định (giữ các điểm ghim hợp lệ).
3. **`Add Node`** (`dock-add-node`) & **`Add Annotation`** (`dock-add-annotation`) — menu thêm nhanh node/phần tử hoặc `Sticky Note` / `Callout` / `Legend Box`.
4. *Đường kẻ ngăn cách — Nhóm Edit (`dock-edit-group`):*
   - `Undo (Ctrl+Z)`, `Redo (Ctrl+Y)`, `Delete (Del)` (`dock-delete`).
5. *Đường kẻ ngăn cách — Nhóm View (`dock-view-group`):*
   - `Toggle MiniMap` (`dock-minimap`)
   - `Traffic Playback & Chaos Kill` (`dock-playback`): Bật thanh phát lại lưu lượng động trên Canvas, chạy/đổi tốc độ/`Pause`, bật `Chaos Kill` trên từng node (các cạnh đi ra & nhánh hạ nguồn không còn tới được sẽ lập tức chuyển nét đứt mờ, 0 gói tin, kèm badge `NO TRAFFIC` và dòng `X killed · Y downstream off`).
6. **`Collab`** (`dock-collab`): Mở ngăn **Realtime Collaboration (P2P)** — chia sẻ phiên vẽ qua WebRTC DataChannel mã hóa đầu cuối E2EE (không cần server trung tâm).
7. **`Tour Guide`** (`dock-tour-guide`): Mở hướng dẫn tương tác **14 bước** (`ArrowLeft`/`ArrowRight`/`Esc`).
8. **Nút đáy `"Setting"`** (`dock-tools`) — menu bung ngang (`tools-menu`, tiêu đề `Setting`):
   - `Auto Layout`, `Clear Pins`, `Fit View` (`Ctrl+0`)
   - `Appearance` (`Light` / `Dark` / `System`)
   - `Node View`: chuyển đổi hiển thị node giữa `Icon` (mặc định) và `Card` (thẻ gọn 88×70px không đè cạnh/label)
   - `Animated Connectors`: bật/tắt hiệu ứng dòng chảy động trên đường nối
   - `MCP HTTP Endpoint & Token` — mở `McpTokenModal` (xem URL `/mcp`, sao chép/xoay vòng token, grace `300s`)
   - `AWS Icons` — đồng bộ/cập nhật bộ AWS Architecture Icons chính thức
   - `About` — thông tin phiên bản & giấy phép

> **Xác nhận KHÔNG CÓ trong menu `"Setting"`:** **KHÔNG có** mục `"Properties"` (Right Properties Inspector tự mở khi chọn phần tử) và **KHÔNG còn** tùy chọn `Snap-to-Grid` (đã được thay thế bằng hệ thống căn chỉnh thông minh **Alignment Guides** + `Auto Layout`).

### 3.3 Canvas Viewport & Tương Tác Trực Tiếp

- **Xác nhận KHÔNG CÓ trên Canvas Viewport:** **KHÔNG có** thanh HUD góc dưới-trái hiển thị `% zoom` hay chế độ `Trackpad`.
- **Các thành phần đang hiện diện:**
  - Nền chấm React Flow `<Background>` (khoảng cách `20px`), khung zoom `[0.2 .. 2.5]` *(không còn Snap-to-Grid)*.
  - **Alignment Guides (`AlignmentGuidesOverlay`):** Hiển thị đường căn chỉnh thông minh khi kéo node gần tâm/cạnh node khác.
  - **Thanh Traffic Playback (`CanvasPlaybackBar`):** Căn giữa phía trên Canvas khi bật Playback hoặc Chaos Kill — 1 hàng gọn không xuống dòng, nút `Kill` / `Revive` trên từng node, dòng tổng hợp `X killed · Y downstream off`, nút `Revive All (N)` và `✕` tắt nhanh. Khi `Chaos Kill` bật, các cạnh bị cắt có `data-traffic-severity="dead"` (nét đứt mờ, 0 gói tin) và node hạ nguồn không còn đường tới bị làm mờ kèm `NO TRAFFIC`.
  - **Dismissible Toasts (`ToastStack`):** Mọi thông báo trên toàn web đều có nút `×` để tắt ngay lập tức mà không cần reload trang.
  - Góc dưới-phải: `<Controls position="bottom-right" />` (+ / - / fit / lock) và `<CanvasMiniMap />` khi bật.
  - Góc dưới-trái: **chỉ hiện** nút pill `Clear Highlighted Nodes (N)` (`clear-highlighted-nodes-pill`) khi có node đang được tô sáng từ Findings hoặc Simulation (`bottleneckCount > 0`).
  - Giữa-trên: pill `Drop into <Container>` khi kéo node vào container, `CanvasPreviewBanner` khi đang xem trước proposal/AI/drift/version diff, `SelectionAlignBar` khi chọn ≥ 2 phần tử, và `QuickConnectPicker` để nối cạnh nhanh.
  - Di chuyển bằng phím mũi tên: `Arrow` dịch `2px`, `Shift + Arrow` dịch `20px` (tự động lưu pin sau debounce `320ms`). Kéo vùng nhìn: `Space + Drag` hoặc `Ctrl + Drag`.

### 3.4 Right Properties Inspector & AWS Posture (`PropertiesPanel.tsx`, `NodePostureSection.tsx`)

- **Cơ chế mở/đóng:** Ngăn kéo bên phải rộng `320px` (`w-80`), **tự động mở** khi chọn bất kỳ container, node, edge hoặc annotation nào trên Canvas; đóng bằng nút `Close inspector` (`X`).
- **Nội dung chính:** Chỉnh nhãn, subtitle, loại quan hệ cạnh, `Edge.description` (tối đa `16 KiB`/cạnh), metadata cấu hình.
- **Mục `AWS Posture` (G1 Compliance Editor):** Khối có thể đóng/mở điều khiển bởi `POSTURE_SERVICE_REGISTRY` gồm **12 nhóm dịch vụ AWS / 27 trường cấu hình có kiểu dữ liệu rõ ràng**:
  `s3`, `rds-cache`, `dynamodb`, `lambda`, `cloudwatch-logs`, `kms`, `cloudfront`, `api-gateway`, `bedrock`, `ssm`, `load-balancer`, `containers`.
  Cập nhật cấu hình tại đây sẽ chuyển các quy tắc Well-Architected từ trạng thái `Unknown` (*Verification Checklist*) sang `Pass` hoặc `Open`.

### 3.5 Multi-Page Tabs Bar (`PageTabsBar.tsx`)

Thanh dưới cùng màn hình Canvas (tối đa `32` trang/tài liệu):
- **Click** vào tab để chuyển trang.
- **Double-click** vào tên tab để đổi tên inline (`Enter` để lưu, `Esc` để hủy).
- Nút **`+ Page`** để thêm trang mới (`Page 2`, `Page 3`, ...).
- Nút **`×`** trên từng tab để xóa trang (nếu trang có phần tử sẽ bật hộp thoại xác nhận inline `Delete "<name>"? [Confirm] [Cancel]`; không thể xóa trang cuối cùng).

### 3.6 Command Palette (`Ctrl+K`), Keyboard Shortcuts (`?`) & Khôi Phục Xung Đột 409 CAS

#### Command Palette (`Ctrl / Cmd + K`, `QuickSearchModal.tsx`)
- Gõ tên phần tử để tìm kiếm **xuyên tất cả các trang** và nhảy thẳng tới node/container đó.
- Gõ tiền tố `>` để chạy nhanh các lệnh:
  - `> Fit View`, `> Open MCP Inbox`, `> Start Tour Guide`, `> Auto-Layout`
  - **`> Version History`** — mở `VersionHistoryModal` với các thao tác `Inspect Diff`, `Preview on Canvas`, và `Restore` (có xác nhận).
  - `> Export SVG`, `> Export PNG`, `> Export DRAWIO`
  - `> Switch Tab: Canvas | Findings | Drift | Terraform | Pricing | Simulation | Discovery`
  - `> Theme: System | Light | Dark`

#### Bảng Phím Tắt Chính Xác (`?`, `ShortcutsModal.tsx` — 14 tổ hợp + AI submit)

| Nhóm | Phím tắt | Tác dụng |
| :--- | :--- | :--- |
| **Canvas & Editing** | `Double-click label` | Đổi tên trực tiếp (Inline rename) trên node/container/tab |
| **Canvas & Editing** | `Ctrl / Cmd + Z` | Undo (theo `document_history_cursor` trong SQLite) |
| **Canvas & Editing** | `Ctrl / Cmd + Y` | Redo |
| **Canvas & Editing** | `Ctrl / Cmd + A` | Select all |
| **Canvas & Editing** | `Arrow` / `Shift + Arrow` | Nudge `2px` / `20px` (auto-pin sau `320ms`) |
| **Canvas & Editing** | `Ctrl / Cmd + C` / `V` | Copy / Paste |
| **Canvas & Editing** | `Ctrl / Cmd + D` | Duplicate nguyên vẹn mọi trường canonical (atomic) |
| **Canvas & Editing** | `Del` / `Backspace` | Delete phần tử đang chọn |
| **Navigation & Help** | `Ctrl / Cmd + K` | Quick search & Command Palette (bao gồm `Version History`) |
| **Navigation & Help** | `Ctrl / Cmd + 0` | Fit to view |
| **Navigation & Help** | `Ctrl / Cmd + +` / `-` | Zoom in / Zoom out |
| **Navigation & Help** | `Space + Drag` / `Ctrl + Drag` | Pan canvas |
| **Navigation & Help** | `?` | Mở bảng Keyboard Shortcuts |
| **Navigation & Help** | `Esc` | Cancel / Close modal hoặc menu |
| **AI Composer** | `Ctrl / Cmd + Enter` | Gửi prompt ngay trong `PromptComposer` |

#### Khôi Phục Xung Đột Phiên Bản HTTP `409` (`ConflictResolutionModal.tsx`)
Khi tài liệu đã bị sửa bởi tab khác, CLI hoặc MCP agent giữa lúc thao tác (`ai_commit`, `canvas_mutation`, `mcp_commit`, `version_restore`, `page_mutation`), modal `409` CAS sẽ xuất hiện với các lựa chọn an toàn (không bao giờ ghi đè âm thầm):
- `Dismiss & Keep Inspecting` — giữ nguyên màn hình hiện tại để đối chiếu.
- `Reload Latest Canvas` — tải phiên bản mới nhất từ SQLite.
- `Reload & Re-run AI Prompt` *(chỉ hiện với ngữ cảnh `ai_commit`)* — nạp revision mới nhất rồi tự chạy lại đề xuất AI trên nền mới.

### 3.7 AI Architect Drawer (`460px`), Vision 2-Pass, Long-Spec & Model Profiles

- **Kích thước:** `460px` (`w-[460px] max-w-[calc(100vw-80px)]`). *(Ngăn `AWS Catalog` và `Outline` rộng `288px` / `w-72`.)*
- **Xác nhận KHÔNG CÓ:** **KHÔNG có** ô nhập `Architecture Title` trong `AiAssistantDrawer` / `PromptComposer` (ô nhập Title chỉ nằm trong `SpecEditorModal`).
- **Hành vi gửi lệnh:** Ngay khi nhấn gửi, ô `prompt` và `attachedImage` được **xóa trắng ngay lập tức** trước khi chờ phản hồi từ server.
- **3 Chế độ làm việc:**
  - `Ask`: Hỏi đáp kiến trúc chỉ đọc (không tạo patch, không đính kèm ảnh). Có targeting pill khi đang chọn node/container.
  - `Patch`: Sửa cục bộ sơ đồ đang mở theo ID, giữ nguyên `layout_overrides` không liên quan (`Preview → Approve`). Có targeting pill cho phần tử đang chọn.
  - `Generate`: Sinh kiến trúc mới hoàn chỉnh từ prompt/ảnh/spec (`Preview → Approve`).
- **Architecture Spec Modal (`ArchitectureSpecModal`):** Mở từ menu `Export` → `Architecture Spec (.md)`. Đọc chỉ đọc, hiển thị 6 mục Markdown chuẩn với bộ nút `Offline (Rust)`, `Enhance with AI`, `Copy`, `.md` (tải xuống) và `X` đóng.
- **Vision 2-Pass (Nhập ảnh sơ đồ):**
  - Định dạng: `PNG`, `JPEG`, `WebP`. Giới hạn file: **`4 MiB`** (`4,194,304 bytes`; trần base64 ở Rust là `5,600,000` ký tự).
  - Hỗ trợ kéo-thả, chọn file hoặc dán clipboard (`Ctrl+V`) trong chế độ `Patch` & `Generate` (**tắt trong `Ask`**).
  - Cảnh báo độ phân giải thấp nếu ảnh `< 720×500` px; hiển thị banner gợi ý model khi chọn `ollama` hoặc `bedrock`.
  - Pass-2 tự động kiểm tra chất lượng & bù cạnh/container khi phát hiện vấn đề heuristic hoặc đồ thị phức tạp (`nodes >= 8 && edges >= 6`).
- **Long-Spec Editor (`SpecEditorModal.tsx`):**
  - Nhập tài liệu đặc tả `.md`/`.txt`, giới hạn **`<= 200,000` ký tự** và **`<= 1 MiB`** (`1,048,576 bytes`).
  - **4 Starter Templates:** `serverless-event-api`, `three-tier-vpc-web`, `genai-bedrock-rag`, `aws-self-healing-agent`.
  - **Spec Mode:** `Auto` / `Standard` / `Single Page` / `Multi-Page`, chọn `Max Pages` (`1p`–`4p`).
  - **`Distill to Brief`** (`POST /api/v1/ai/distill-spec`): Cô đọng tài liệu PRD dài thành Architecture Brief ngắn gọn trước khi sinh sơ đồ (có huy hiệu đã chưng cất + nút `Revert Original`). Nút `Generate Preview` và `Stop`.
- **Model Profiles (`AiModelsSidebar.tsx` + `AddModelForm.tsx`):**
  - 2 profile sẵn có: `Mock (Offline)` và `Ollama (Local — llama3.1:8b)` (có thể ẩn/khôi phục).
  - **10 Popular + 2 Custom Presets:** `OpenAI`, `Google`, `OpenRouter`, `DeepSeek`, `Kimi`, `MiniMax - International`, `MiniMax - China`, `Groq`, `Ollama (Local)`, `AWS Bedrock`, `OpenAI Compatible`, `Anthropic Compatible`.
  - Huy hiệu lưu khóa trung thực: `OS Keyring` hoặc `RAM-Only`. Hành động: `Edit`, `Replace Key`, `Delete Key`, `Delete`, `Test`.
  - Khối tùy chỉnh nâng cao **`Advanced: Reasoning & Token Budget`**:
    - `Reasoning Effort`: `auto`, `none` *(nhãn UI: `"Off (none)"`)*, `low`, `medium`, `high`.
    - `Max Output Tokens`: `512`–`65536` (để trống = dùng mặc định theo chế độ; Long-Spec mặc định `16,384`).
- **MCP Approval Inbox (`McpApprovalInboxModal.tsx`):**
  - Liệt kê các proposal từ MCP agent (`patch`, `delete`, `restore`, `drift`, `long-spec`) kèm `base_revision` vs `live_revision`, thời gian hết hạn, huy hiệu diff.
  - Hành động: `Preview on Canvas` / `Inspect Impact`, `Approve & Commit` / `Confirm Delete`, `Reject`, `Refresh`.

---

## 4. Workbench Tabs Deep Dive (6 Công Cụ Phân Tích & Cloud)

Mở từ dropdown **`Tools`** ở giữa Header Bar hoặc Command Palette `Ctrl+K` → `> Switch Tab: ...`:

### 4.1 Tab `Findings` — AWS Well-Architected Review, Guardrails & Live Governance

- **Động cơ cốt lõi (`p2a-well-architected/1`):** Bộ luật `aws-wa-guardrails/1.2` tất định (kèm `ruleset_hash`), gồm **đúng `38` quy tắc** chia đều trên **6 trụ cột AWS Well-Architected**:

| Trụ cột (Pillar) | Số quy tắc |
| :--- | :---: |
| **Security** | `15` |
| **Reliability** | `10` |
| **Cost Optimization** | `5` |
| **Operational Excellence** | `3` |
| **Sustainability** | `3` |
| **Performance Efficiency** | `2` |
| **Tổng cộng** | **`38`** |

- **Cơ chế G1 — Evaluation Scope & Posture (Không bao giờ "Pass giả"):**
  - `7` quy tắc thuộc nhóm `TopologyVerifiable` (xác minh trực tiếp được từ hình thái sơ đồ) và `31` quy tắc thuộc nhóm `ConfigMetadataRequired` (cần cấu hình cụ thể như bật mã hóa, Multi-AZ, backup retention...). Mọi quy tắc đều gắn 1-1 với tài liệu AWS chính thức (WA Best Practice ID, Security Hub FSBP Control ID, AWS Config Rule ID và link `https://docs.aws.amazon.com/`).
  - Nếu thiếu metadata cấu hình, quy tắc được phân loại **`Unknown`** và đưa vào tab phụ **`Verification Checklist — Needs Config`** — **tuyệt đối không chấm `Pass` âm thầm**.
  - Tab phụ **`Actionable Findings`** hiển thị các lỗi đã xác nhận (`Open`) và lỗi đang miễn trừ (`Waived`). Quy tắc đạt yêu cầu hiện ở trạng thái `Pass`.
  - Bộ lọc: dropdown `Severity` (`Severity` / `Critical` / `High` / `Medium` / `Low`), `Pillars`, `Status` (`Status` / `open` / `unknown` / `waived`), và checkbox `Autofix`.
- **1-Click Auto-Fix + Cost Delta:**
  - **`19` quy tắc** hỗ trợ sửa tự động tất định. Nhấn **`Preview Fix`** sẽ tính `TopologyPatch` + layout preview + **chênh lệch chi phí `cost_delta` (USD/tháng)** mà chưa ghi DB (`committed = false`) để bạn duyệt trước khi áp dụng.
  - Các nút khác trên thẻ finding: `Set Posture` (cho trạng thái `Unknown`, nhảy tới Right Inspector), `Highlight (N)` (tô sáng node trên Canvas), `Waive` / `Edit Waiver`, `Send to AI Patch`, `AWS Docs ↗`.
- **Thanh điều khiển & Xuất báo cáo:** Ô `Budget ($/mo)`, công tắc `Strict Gate`, `Re-evaluate`, tải về `Markdown` (`*.well-architected.md`) và `JSON` (`*.well-architected.json`).
  > **Lưu ý:** Web UI **không có nút tải SARIF** — định dạng SARIF 2.1.0 phục vụ CI/GitHub Code Scanning được xuất qua CLI (`prompt2aws review --format sarif` hoặc `prompt2aws ci-check --sarif-out ...`).
- **G2 — Live AWS Governance (`AwsLiveGovernancePanel`):**
  - Cần build với `--features aws-live`. Gọi API AWS SigV4 **chỉ đọc (Read-Only)** tới 3 nguồn:
    - `Security Hub` (`GetFindings`)
    - `AWS Config` (`DescribeConfigRules`, `DescribeComplianceByConfigRule`, `GetComplianceDetailsByConfigRule`)
    - `Well-Architected Tool` (`ListWorkloads`, `ListLensReviews`)
  - Điều khiển: `Region`, `Profile`, `WA workload`, `WA lens`, `Load WA workloads`, checkbox chọn nguồn, `Run live review` (`max_findings` giới hạn `1..=1000`, mặc định `500`).
  - Đối chiếu bằng `ExactArn` hoặc `ExactResourceId` (`ExactMetadata` đơn lẻ không tự ghi đè kết quả); các finding AWS chưa khớp node vẫn được hiển thị đầy đủ.
- **Workspace Waivers (`WaiverManagerPanel`):**
  - Miễn trừ có thời hạn được ghi nguyên tử (atomic) vào file cấu hình trong `.prompt2aws/mcp-policy.yaml -> governance.default_waivers_file`. Khi quá hạn, waiver tự động quay về trạng thái `Open` (có thể chặn CI bằng `--fail-on-expired-waivers`).

### 4.2 Tab `Pricing` — Ước Tính Chi Phí Offline (P1) & AWS Price List API Live (P2)

- **P1 — Offline Pricing, Auto-Sync & Bulk Price List:**
  - Động cơ `p2a-pricing/1`, bảng giá tích hợp `pricing_table.yaml` **Schema `v2`** (`publication_date: "2026-12-01"`, `OFFLINE_PRICE_TTL_DAYS = 30`):
    - **`62` dịch vụ AWS**, trong đó có **`11` dịch vụ `billing_model: "free"`** (`aws-well-architected-tool`, `amazon-cloudwatch-alarm`, `aws-identity-and-access-management`, `aws-systems-manager`, `amazon-virtual-private-cloud`, `internet-gateway`, `vpc-gateway-endpoint`, `security-group`, `aws-certificate-manager`, `aws-cloudformation`, `aws-organizations`) cùng các dịch vụ hiện đại (`bedrock`, `amazon-bedrock-guardrails`, `aws-security-hub`, `aws-ssm-parameter-store-advanced`).
    - **`92` SKUs**, `11` hệ số vùng (region multipliers, mặc định `1.05`; UI chọn `12` AWS regions từ `us-east-1` đến `ca-central-1`).
  - **Tự động đồng bộ giá AWS công khai:** Hệ thống tự động gọi `POST /api/v1/pricing/sync` nền (non-blocking) ngay sau khi mở/vẽ kiến trúc để nạp snapshot giá AWS Public Bulk Price List chính thức (không cần AWS credentials) và tự xóa cache review cũ của tab `Findings` để tổng tiền hai bên luôn khớp nhau. Nút **`Sync Prices`** vẫn cho phép đồng bộ lại thủ công và không kẹt spinner vô hạn; hiển thị rõ `warnings` / `failed_services`.
- **Workload Presets, Công Thức Metadata & What-If Mode:**
  - **4 Workload Presets:** `dev_mvp` (`0.25x`), `staging` (`0.60x`), `production` (`1.0x`, mặc định), `custom` (`1.0x`).
  - Tự động áp dụng hệ số Multi-AZ `2x` standby và công thức theo usage metadata (`storage_gb`, `requests_per_month`, Bedrock tokens, `data_transfer_gb`), số lượng `quantity` trong `0..=1_000_000`.
  - **What-If Mode:** Chỉnh SKU/số lượng và nhấn **`Run What-If`** để so sánh trực tiếp trong RAM mà **không sửa tài liệu**; chỉ ghi xuống tài liệu khi bạn nhấn **`Save All Pricing Edits`** hoặc nút `Save` từng dòng (có CAS). Nút `Reset`, tải `CSV` (`*.pricing.csv`) và `JSON` (`*.pricing.json`).
- **P2 — Live AWS Price List API (`Live AWS` / `--online`):**
  - Cần `--features aws-live` + AWS Profile hợp lệ. Gọi `GetProducts` cho **`14` dịch vụ AWS**:
    `AmazonEC2`, `AmazonRDS`, `AmazonElastiCache`, `AmazonS3`, `AWSLambda`, `AmazonDynamoDB`, `AmazonVPC`, `AWSELB`, `AmazonEKS`, `AmazonECS`, `AmazonCloudFront`, `AmazonApiGateway`, `AmazonBedrock`, `AmazonCloudWatch`.
  - Giới hạn an toàn: `MaxResults = 100`, tối đa `3` trang/dịch vụ, đồng thời `<= 4` request.
  - Kết quả được cache vào bảng **SQLite `v9`** (`pricing_quote_cache`) với **TTL 24 giờ (`86,400s`)** theo khóa `(service_code, region, filter_hash)`. Nhấn **`Refresh`** (hoặc `--force-refresh`) để bỏ qua cache và lấy báo giá mới nhất.

### 4.3 Tab `Drift` — IDE Editor, Live Cloud Compare & Đồng Bộ 2 Chiều Nguyên Tử 3-Way

- **Giao diện IDE hiện đại (`DriftView`, `IdeCodeView`):**
  - **Thanh điều hướng đỉnh (`DriftTopbar`)** + **Bộ hướng dẫn nhanh (`DriftQuickGuide`)**.
  - **Pane trái (`DriftSourcePanel`):** Tải file/upload IaC hoặc chọn trực tiếp file trong workspace (`.tf`, `.tfvars`, `.json`, `.yaml`, `.yml`, `<= 512 KiB`), hiển thị mã nguồn HCL/YAML/JSON với syntax highlight IDE-style (tô màu token, giữ nguyên dấu nháy, `Tab` thụt lề mượt).
  - **Live Cloud Compare (`DriftLiveCloudPanel`):** So sánh sơ đồ trực tiếp với tài nguyên cloud thực (`aws-live` / MiniStack) qua `POST /api/v1/documents/{id}/drift/compare-cloud`.
  - **Pane phải (`DriftReportPanel` & `DriftProposalPanel`):** Bộ lọc theo loại thay đổi, nút `Highlight on Canvas` trực tiếp cho từng mục drift, xem 2 tab phụ `IaC -> Diagram Proposal` và `Diagram -> IaC Proposal`, `Preview on Canvas` và `Approve & Apply Sync`.
- **Định dạng hỗ trợ:** `Terraform (.tf)`, `TF JSON` (`terraform show -json`), `CloudFormation`.
- **4 Chính sách xung đột (`SourceOfTruthPolicy`):** `Manual Approval` (`manual_approval_merge`, mặc định), `Diagram First` (`diagram_first`), `Terraform First` (`terraform_first`), `AWS First` (`cloud_account_first`).
- **Quy tắc an toàn bắt buộc:**
  - Tài nguyên biến mất ở nguồn ngoài chỉ bị gắn cờ **`stale_candidate`** — **không bao giờ tự động xóa**.
  - Thay đổi thuần layout (`layout_overrides`) không bao giờ bị coi là IaC drift.
  - Đồng bộ `Diagram -> IaC` sử dụng giao dịch 3 bước (`ADR-017`): ghi intent `pending_fs` → ghi file nguyên tử có kiểm tra SHA-256 `prior_manifest` → đánh dấu `fs_promoted`, toàn bộ dưới khóa độc quyền `WorkspaceLeasePort` (tránh ghi đè song song).

### 4.4 Tab `Terraform` — Sinh IaC Offline, IDE Code View, Diff & AI Enhance

- Động cơ `p2a-iac/1` với **`105` `AwsResourceDescriptor`** chuẩn hóa.
- **Giao diện Workbench v2 (`TerraformView`):**
  - **Thanh đầu (`TerraformHeaderBar`):** chọn định dạng đích (`Terraform HCL`, `CloudFormation`, `AWS CDK (TS)`), badge `requires_approval: true`, nút **`AI Enhance`**, `Copy`, `Download main.tf`, `Download All Files (ZIP)`.
  - **5 Tab nội bộ (`TerraformCodeTab`, `TerraformResourcesTab`, `TerraformSettingsTab`, `TerraformValidationPanel`, `TerraformAiEnhancePanel` + `TerraformDiffView`):** xem mã nguồn trong `IdeCodeView` (syntax highlight đầy đủ, số dòng, minimap), xem danh sách tài nguyên mapped/unmapped, chạy validate HCL offline/sandbox, và mở **AI Enhance** (`POST /api/v1/documents/{id}/iac/ai-enhance`) để đề xuất cải thiện IaC kèm `TerraformDiffView` trước khi áp dụng.
  - **3 định dạng đích:** `Terraform HCL` (`providers.tf`, `variables.tf`, `main.tf`, `outputs.tf`, `network.tf`, `security.tf`), `CloudFormation` (`template.yaml`), `AWS CDK (TS)` (5 file CDK v2).
  - **Sandbox validate:** Chỉ chạy `terraform validate` trong sandbox an toàn (`iac_sandbox.rs`), **tuyệt đối không chạy `apply`**.

### 4.5 Tab `Simulation` — Mô Phỏng Sự Kiện Rời Rạc v2 & What-If Fault Injection

- Động cơ `p2a-simulation/2` sử dụng bộ sinh số giả ngẫu nhiên **XorShift64** theo `seed` nên kết quả lặp lại 100%.
- **Điều khiển nâng cao (`SimulationControlsCard`, `NumericInput` — chỉ nhận số hợp lệ, chặn ký tự chữ):**
  - `Deterministic Seed` (`42`), `Initial Requests` (`250`, khoảng `1..50000`), `Max Events Cap` (`50,000`, trần cứng `500,000`).
  - **Tham số Simulation v2:** `Target RPS`, `Burst Multiplier` (`>= 1.0`), `Routing Mode` (`fan-out` | `single-path`), `Include Control Flow`.
- **Kết quả & What-If Fault Injection (`SimulationResultsGrid`, `SimulationWhatIfPanel`):**
  - Đo `p50 / p95 / p99` latency, `Completed / Errors`, danh sách **Bottleneck Nodes** + nút **`Highlight on Canvas`** / `Clear Highlights`.
  - **What-If & Fault Injection (Read-Only):** Chọn node đích (ví dụ `Amazon Bedrock`), thử `Latency (ms)`, `Concurrency Limit`, `Failure Rate (%)`, `Cache Hit (%)`, `Max RPS`, `Queue Max Depth`, `Cold Start` hoặc các nút nhanh (`Inject 20% Fault`, `Slow (+250 ms)`, `2× Concurrency`, `80% Cache Hit`, `Reset Node`) → **`Apply & Re-run Simulation`** mà không sửa diagram.
  - Tải về `Run JSON` (`*.simulation.json`).

### 4.6 Tab `Discovery` — Quét Tài Nguyên AWS Live, AWS SSO & MiniStack

- **4 Target:** `mock` (offline thử nghiệm), `ministack`, `ministack-live` (emulator local ví dụ `http://127.0.0.1:4566`), và `aws-live` (yêu cầu `--features aws-live` + credentials Read-Only).
- **Giao diện Discovery v2 (`DiscoveryControlsCard`, `DiscoveryInlineSsoPanel`, `DiscoveryResultsPanel`):**
  - Cấu hình `AWS Profile` hoặc đăng nhập **AWS SSO inline** (khởi tạo device flow, chọn account & role, nạp temporary credentials chỉ vào phiên RAM), `MiniStack Endpoint`, `AWS Region`, `Services Filter`, công tắc `Merge active`.
  - Luồng bắt buộc: **`Run Discovery Preview`** → xem bảng kết quả + tô sáng node mới/cập nhật → **`Preview on Canvas`** → **`Approve & Save`** (không bao giờ ghi tự động).

---

## 5. Ma Trận Import, Export & 50 Built-in AWS Templates

### 5.1 Tất Cả 50 Built-in AWS Templates (`sample_templates.rs` — 10 mẫu mỗi nhóm)

> **Lưu ý:** Bộ `50` mẫu trên gồm `5` nhóm × `10` mẫu (`Web & App`, `Serverless`, `Containers`, `Data & AI`, `Enterprise`) + `1` canvas trống `blank` (`+ New Blank Canvas`).

#### Nhóm `Web & App` (10 mẫu)
| Canonical Key | Cấp độ | Tiêu đề Web UI (`Templates`) | Dịch vụ chính |
| :--- | :---: | :--- | :--- |
| `aws_static_website` | `★☆☆` | `AWS Static Website` | S3 + CloudFront + Route 53 + ACM + WAF |
| `aws_ec2_web_rds` | `★☆☆` | `AWS EC2 Web & RDS` | VPC + ALB + EC2 Auto Scaling + Multi-AZ RDS |
| `aws_amplify_fullstack` | `★☆☆` | `AWS Amplify Fullstack Web` | Amplify + Cognito + AppSync + DynamoDB + S3 |
| `aws_app_runner_web` | `★★☆` | `AWS App Runner Web Service` | App Runner + ECR + RDS + Secrets Manager |
| `ha_three_tier` | `★★☆` | `3-Tier HA Web App (ALB + ECS + RDS)` | CloudFront + WAF + ALB + Fargate + RDS + ElastiCache |
| `aws_appsync_graphql_api` | `★★☆` | `AppSync Realtime GraphQL API` | CloudFront + AppSync + Cognito + Lambda + OpenSearch |
| `aws_ec2_efs_cms` | `★★☆` | `EC2 EFS Content Management` | CloudFront + ALB + EC2 + EFS + RDS + Redis |
| `aws_documentdb_web_app` | `★★☆` | `DocumentDB Content API` | CloudFront + ALB + ECS + DocumentDB + Redis |
| `aws_global_accelerator_app` | `★★★` | `Global Accelerator Multi-Zone App` | Global Accelerator + dual-region ALB/ECS/Aurora |
| `aws_gamelift_multiplayer` | `★★★` | `GameLift Multiplayer Backend` | GameLift + Cognito + API GW + Lambda + DynamoDB |

#### Nhóm `Serverless` (10 mẫu)
| Canonical Key | Cấp độ | Tiêu đề Web UI (`Templates`) | Dịch vụ chính |
| :--- | :---: | :--- | :--- |
| `aws_serverless_api` | `★☆☆` | `AWS Serverless API` | Cognito + API Gateway + Lambda + DynamoDB + CloudWatch |
| `shorthand_single_page` | `★☆☆` | `Minimal Single-Page Starter` | API Gateway + Lambda |
| `logical_architecture` | `★☆☆` | `Serverless Logical Architecture` | Logical order platform |
| `aws_s3_thumbnail_pipeline` | `★☆☆` | `S3 Event Thumbnail Pipeline` | S3 events + Lambda resize + SQS DLQ |
| `aws_ses_email_notifications` | `★★☆` | `SES Email Notification Service` | API GW + SQS + Lambda + SES + SNS + DynamoDB |
| `event_driven_eda` | `★★☆` | `AWS Event-Driven Architecture` | API GW + EventBridge + SQS + SNS + Lambda + DDB |
| `aws_webhook_ingestion` | `★★☆` | `Secure Webhook Ingestion Pipeline` | CloudFront + WAF + API GW + SQS + Lambda + EB |
| `aws_scheduled_cron_jobs` | `★★☆` | `EventBridge Scheduled Cron Jobs` | EventBridge + Step Functions + Lambda + S3 + SNS |
| `aws_step_functions_saga` | `★★★` | `Serverless Saga Orchestrator` | API GW + Step Functions + Lambda + DynamoDB + SQS |
| `aws_serverless_cqrs` | `★★★` | `Serverless CQRS Event Projection` | API GW + Lambda + DynamoDB + EventBridge + OpenSearch |

#### Nhóm `Containers` (10 mẫu)
| Canonical Key | Cấp độ | Tiêu đề Web UI (`Templates`) | Dịch vụ chính |
| :--- | :---: | :--- | :--- |
| `aws_ecs_scheduled_worker` | `★☆☆` | `ECS Fargate Scheduled Worker` | EventBridge + ECS Fargate + ECR + S3 |
| `aws_fargate_queue_worker` | `★☆☆` | `Fargate SQS Queue Worker` | SQS + ECS Fargate + ECR + DynamoDB |
| `aws_ecs_fargate_app` | `★★☆` | `AWS ECS Fargate App` | ALB + ECS Fargate + ECR + Aurora + Secrets |
| `aws_cicd_container_pipeline` | `★★☆` | `AWS CI/CD Container Pipeline` | CodeCommit + CodePipeline + CodeBuild + ECR + ECS |
| `aws_ecs_blue_green_deploy` | `★★☆` | `ECS Blue/Green CodeDeploy Pipeline` | CodePipeline + CodeBuild + CodeDeploy + ALB + ECS |
| `aws_ecs_efs_shared_storage` | `★★☆` | `ECS Fargate with Shared EFS` | ALB + ECS Fargate + EFS + RDS + AWS Backup |
| `aws_batch_hpc_containers` | `★★☆` | `AWS Batch HPC Container Cluster` | Step Functions + AWS Batch + ECR + S3 + EFS |
| `aws_eks_microservices` | `★★★` | `AWS EKS Microservices` | CloudFront + WAF + ALB + EKS + VPC Lattice + Aurora |
| `aws_eks_observability_mesh` | `★★★` | `EKS Service Mesh & Observability` | EKS + VPC Lattice + X-Ray + CloudWatch + Managed Grafana |
| `aws_eks_gitops_security` | `★★★` | `EKS GitOps & DevSecOps Security` | CodePipeline + ECR + Inspector + EKS + KMS + GuardDuty |

#### Nhóm `Data & AI` (10 mẫu)
| Canonical Key | Cấp độ | Tiêu đề Web UI (`Templates`) | Dịch vụ chính |
| :--- | :---: | :--- | :--- |
| `aws_redshift_bi_warehouse` | `★☆☆` | `Redshift Analytical Data Warehouse` | S3 + Glue + Redshift + Amazon Quick + KMS |
| `aws_data_lake` | `★★☆` | `AWS Data Lake` | S3 + Glue ETL + Lake Formation + Athena + Quick |
| `aws_realtime_streaming` | `★★☆` | `AWS Real-Time Streaming` | Kinesis + Firehose + Lambda + S3 + OpenSearch |
| `aws_iot_telemetry` | `★★☆` | `AWS IoT Telemetry Platform` | IoT Core + Lambda + Timestream + S3 + Grafana + SNS |
| `aws_msk_kafka_analytics` | `★★☆` | `Amazon MSK Kafka Stream Analytics` | MSK + Firehose + Lambda + OpenSearch + Redshift |
| `aws_emr_spark_lakehouse` | `★★☆` | `EMR Serverless Spark Lakehouse` | Step Functions + EMR + S3 + Glue + Athena |
| `aws_bedrock_rag_genai` | `★★★` | `Amazon Bedrock RAG Chat` | CloudFront + Cognito + Lambda + Bedrock + OpenSearch |
| `aws_ml_training_pipeline` | `★★★` | `AWS ML Training Pipeline` | Step Functions + Glue + ECR + SageMaker + KMS |
| `serverless_incident_remediation` | `★★★` | `AWS Serverless Incident Remediation` | CloudWatch + EventBridge + Lambda + SSM + Bedrock |
| `aws_digital_twin_iot` | `★★★` | `IoT Digital Twin & Generative Insights` | IoT SiteWise + TwinMaker + Timestream + Bedrock |

#### Nhóm `Enterprise` (10 mẫu)
| Canonical Key | Cấp độ | Tiêu đề Web UI (`Templates`) | Dịch vụ chính |
| :--- | :---: | :--- | :--- |
| `aws_sftp_file_transfer` | `★☆☆` | `Managed SFTP File Transfer` | Transfer Family + Route 53 + S3 + KMS + Lambda |
| `aws_centralized_backup` | `★☆☆` | `Centralized AWS Backup Vault` | AWS Backup + EC2 + RDS + EFS + S3 + KMS + SNS |
| `aws_database_migration_dms` | `★★☆` | `AWS DMS Database Migration` | AWS DMS + Aurora + S3 + Secrets Manager + KMS |
| `aws_hybrid_transit_network` | `★★☆` | `Hybrid Direct Connect & Transit Gateway` | Direct Connect + Transit Gateway + Network Firewall |
| `aws_privatelink_saas_provider` | `★★☆` | `PrivateLink SaaS Provider VPC` | PrivateLink + WAF + ALB + ECS + Aurora + KMS |
| `aws_saas_appflow_integration` | `★★☆` | `SaaS AppFlow & DataSync Integration` | AppFlow + DataSync + S3 + EventBridge + Redshift |
| `aws_secops_hub_compliance` | `★★★` | `SecOps Security Hub & Chatbot Compliance` | GuardDuty + Inspector + Macie + Config + Security Hub + Chatbot |
| `aws_multi_region_dr` | `★★★` | `AWS Multi-Region DR` | Route 53 Failover + dual-region ECS/Aurora/S3 CRR |
| `aws_security_landing_zone` | `★★★` | `AWS Security Landing Zone` | Organizations + IAM + CloudTrail + Config + GuardDuty |
| `aws_workload_discovery` | `★★★` | `AWS Workload (VPC + ALB + ECS + RDS)` | Discovery đa tầng 27 node / 27 cạnh |

#### Canvas trống mặc định (`blank`)
| Canonical Key | Aliases | Tiêu đề Web UI (`Templates`) | Ghi chú |
| :--- | :--- | :--- | :--- |
| `blank` | `new`, `empty` | `+ New Blank Canvas` | Tạo canvas trống lưu bền vững |

### 5.2 Ma Trận Import & Cổng Kiểm Soát Kích Thước

| Nguồn Import | Định dạng | Giới hạn kích thước / phần tử | Cơ chế an toàn |
| :--- | :--- | :--- | :--- |
| **Canonical Document** | `.p2a.yaml`, `.p2a.json` | Web import `<= 2 MiB`; Schema hard limit `4 MiB`, `32` pages, `500` containers / `2,000` nodes / `5,000` edges mỗi trang, độ sâu lồng `16` | Qua `DocumentLimits` + `ArchitectureValidator` + `replace-preview` → `replace-commit` (CAS + approval nếu xóa phần tử). |
| **Draw.io XML** | `.drawio`, `.xml` (`mxfile`) | Tối đa `50,000` cells (`DEFAULT_MAX_DRAWIO_CELLS`), opaque XML `<= 2 MiB` | Luôn trả bản xem trước (`requires_approval = true`), báo cáo rõ phần map được / phần giữ nguyên raw XML. |
| **Mermaid** | `.mmd`, `.md` (`flowchart` / `sequenceDiagram`) | Bounded `<= 2 MiB` | Parse sang sơ đồ canonical kèm `Preview Diagram` + validator errors, `Import to Canvas` (không auto-commit). |
| **IaC Sources** | `.tf`, Terraform JSON (`terraform show -json`), CloudFormation `.yaml`/`.json` | Web upload `<= 512 KiB`; Core HCL `<= 2 MiB` (`32` depth, `2,000` blocks); TF JSON `<= 8 MiB`; CFN `<= 500` resources | Luôn trả preview (`import/iac-preview` hoặc CLI `--dry-run`) trước khi ghi file hay lưu DB. |

### 5.3 Ma Trận Export, Theme & Cảnh Báo Trung Thực (Fidelity Warnings)

- **4 lựa chọn Theme (cho SVG / PNG / ZIP bundles):** `Canvas` *(theo theme đang xem)*, `AWS Light` (`aws_official`), `Dark` (`dark`), và **`Print B&W`** (`minimal_bw`, tối ưu in đen trắng).
- **Copy to Clipboard (trên Web UI):** `Copy SVG`, `Copy PNG (2x)`, `Copy Mermaid`.

| Format ID | Đuôi file | Nhóm Menu Web UI | Scale / Tham số | Ghi chú kỹ thuật & Fidelity |
| :--- | :--- | :--- | :--- | :--- |
| `svg` | `.svg` | `Current Page` (`Download SVG`) | Theme presets | SVG thuần chuẩn vector, **không dùng `<foreignObject>`**, bảo toàn `Edge.description` trong `<title>`/`<desc>`. |
| `png` | `.png` | `Current Page` (`Download PNG (1x)`, `Download PNG (2x HD)`) | CLI/API `1.0..=4.0` (preview `0.5..=2.0`) | Dùng `resvg` + font nhúng tất định `Roboto-Regular.ttf` (`allow_system_font_fallback = false`), trần `32,000,000 px` & `16 MiB` SVG. **Lossy**: phát cảnh báo `EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED`. |
| `pdf` | `.pdf` | `Current Page` (`Download PDF`) | Scale `1.0..=4.0` (mặc định `2.0`), Theme presets | PDF 1 trang chuẩn in ấn (hỗ trợ cả CLI, MCP và Web UI). |
| `pdf_multipage` | `.pdf` | `Project & All Pages` (`PDF (All Pages)`) | Scale `1.0..=4.0`, Theme presets, Orthogonal routing | Gộp toàn bộ các trang thành 1 file PDF nhiều trang đánh số trang chuẩn (`p2a-export::pdf`). |
| `drawio` | `.drawio` / `.drawio.xml` | `Current Page` (`Download Draw.io (.drawio)` / `Download Draw.io XML (.drawio.xml)`) | Trang hiện tại | XML `<mxfile>` UTF-8 thân thiện Git diff, giữ được cell opaque khi round-trip. |
| `drawio_multipage` | `.drawio` / `.drawio.xml` | `Project & All Pages` (`Draw.io (All Pages)` / `Draw.io XML (All Pages)`) | Toàn bộ trang | Gộp tất cả các trang thành nhiều tab `<diagram>` trong 1 file `<mxfile>`. |
| `mermaid` | `.mmd` | `Current Page` (`Download Mermaid (.mmd)`) | Trang hiện tại | **Lossy**: phát cảnh báo `EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED`. |
| `yaml` | `.p2a.yaml` | `Project & All Pages` (`Canonical YAML (.p2a.yaml)`) | Toàn bộ project | Nguồn sự thật đầy đủ (topology + `layout_overrides` + metadata), khuyến nghị commit vào Git. |
| `json` | `.p2a.json` | `Project & All Pages` (`Canonical JSON (.p2a.json)`) | Toàn bộ project | Biểu diễn JSON tương đương 1-1 với `.p2a.yaml`. |
| `svg_zip` | `*-svg-bundle.zip` | `Project & All Pages` *(hiện khi `pageCount > 1`)* | Theme presets, timeout `30s` | Đóng gói SVG của mọi trang vào 1 file ZIP. |
| `png_zip` | `*-png-bundle.zip` | `Project & All Pages` *(hiện khi `pageCount > 1`)* | Scale `1.0..=4.0` (Web mặc định `2.0`), timeout `30s` | Đóng gói PNG của mọi trang vào 1 file ZIP. |
| `sarif` *(CLI)* | `.sarif` | *(CLI only: `review --format sarif` / `ci-check --sarif-out`)* | SARIF 2.1.0 | Tích hợp trực tiếp GitHub Code Scanning / Security tab. |
| **Architecture Spec `.md`** *(Export menu & CLI `spec` & MCP `p2a_generate_spec`)* | `.md` | `Export` → `Architecture Spec (.md)` (Offline Rust hoặc Enhance with AI) | `mode: offline \| ai` | Sinh 6 mục Markdown chuẩn kỹ thuật: Executive Overview, Topology & Components, Data & Control Flows, Well-Architected Review, Monthly AWS Cost BOM, Deployment Checklist. |

> **Cảnh báo Icon Fallback:** Nếu icon AWS chính thức chưa được sync hoặc dịch vụ chưa có icon, exporter sẽ dùng icon dự phòng an toàn và phát cảnh báo minh bạch `EXPORT_ICON_FALLBACK_USED` / `EXPORT_ICON_FALLBACK_SUMMARY`.

---

## 6. CLI Complete Reference (`40` Visible + `1` Hidden Subcommand)

### 6.1 Global Flags (`GlobalCliArgs`)

Có thể truyền trước hoặc sau subcommand:

| Flag | Mô tả |
| :--- | :--- |
| `--workspace <DIR>` | Thư mục gốc workspace (ghi đè `P2A_WORKSPACE_DIR`, mặc định thư mục hiện tại) |
| `--db <PATH>` | Đường dẫn file SQLite WAL `v9` (ghi đè `P2A_DB_PATH`, mặc định `<workspace>/.prompt2aws/prompt2aws.sqlite`) |
| `--catalog <DIR>` | Đường dẫn thư mục icon/catalog đã sync (ghi đè `P2A_CATALOG_DIR`) |
| `-q`, `--quiet` | Tắt thông báo trạng thái text trên `stderr` |
| `--error-format <text\|json>` | Định dạng lỗi cấu trúc trên `stderr` (mặc định `text`; khuyên dùng `json` cho AI Agent/CI) |

### 6.2 Bảng Exit Codes Chuẩn (`CliFailure`)

| Exit Code | Error Category | Ý nghĩa & Hành động cho Agent/CI |
| :---: | :--- | :--- |
| `0` | Success | Thành công hoàn toàn |
| `1` | `VALIDATION_BLOCKED` | Lỗi validation/schema, guardrail chặn (`--fail-on`), drift (`--fail-on-drift`), format `--check`, layout metrics, waiver hết hạn hoặc sai SHA-256 icon |
| `2` | `CLI_USAGE` / `CLI_RUNTIME` | Sai cú pháp flag, lỗi cấu hình/IO/DB, lỗi runtime AI/cloud hoặc thiếu feature (`UnsupportedCapability`) |
| `3` | `EDIT_GATE_CONFLICT` | Xung đột CAS (`--expected-revision`), Edit Gate, `source_digest` hoặc file lock (`LOCK_BUSY`) — cần đọc lại bản mới nhất trước khi thử lại |
| `4` | `APPROVAL_REQUIRED` | Cần xác nhận người dùng ở môi trường non-TTY mà thiếu `--yes`, người dùng từ chối, hoặc bị `.prompt2aws/mcp-policy.yaml` chặn |
| `130` | `CANCELLED` / `DEADLINE_EXCEEDED` | Nhấn `Ctrl+C` hoặc vượt `--deadline-ms` trước khi commit |

> **Cảnh báo chính xác về `price` vs `pricing`:**
> - Lệnh `prompt2aws price` ước tính chi phí tài liệu với `--online`, `--workload <dev_mvp|staging|production|custom>`, `--profile <AWS_PROFILE>`, `--force-refresh`, `--what-if`, `--compare`, `--budget`, `--region`, `--page`, `--deadline-ms`, `--json`. **`price` KHÔNG CÓ flag `--mode` hay `--sync`!**
> - Đồng bộ bảng giá công khai AWS là một subcommand tách biệt: **`prompt2aws pricing sync`**.

### 6.3 Toàn Bộ `40` Visible Subcommands (6 Nhóm) + `1` Hidden Subcommand

#### Nhóm 1: Core Authoring (`8` lệnh)

| Subcommand | Mục đích | Key Flags & Tham số chính |
| :--- | :--- | :--- |
| `init` | Tạo file mẫu `.p2a.yaml` (không tạo SQLite DB) | `--list-samples`, `--sample <blank\|aws_workload_discovery\|ha_three_tier\|...\|aws_secops_hub_compliance>` (51 mẫu), `--id`, `--title`, `--out`, `--yes`, `--json` |
| `validate` | Kiểm tra 4 lớp (schema, catalog, AWS scope, best practice) | `<FILE\|-\|--doc ID\|--dir DIR>`, `--strict-aws`, `--json`, `--watch`, `--interval-ms`, `--debounce-ms` |
| `layout` | Tính toán layout hợp thành & định tuyến cạnh orthogonal | `<FILE\|-\|--doc ID>`, `--page`, `--strict-aws`, `--json`, `--metrics`, `--debug-svg <PATH>`, `--yes` |
| `render` | Validate, layout & xuất SVG / PNG / PDF / Draw.io / Mermaid / ZIP | `<FILE\|-\|--doc ID\|--proposal PID>`, `--format <svg,png,pdf,drawio,drawio-multipage,pdf-multipage,mermaid,yaml,json,svg-zip,png-zip>` (default `svg`), `--page`, `--all-pages`, `--out-dir`, `--out`, `--yes`, `--scale <1..=4>`, `--edge-routing <orthogonal\|smooth-step\|bezier\|straight>`, `--theme <aws-official\|minimal-bw\|dark>`, `--strict-aws`, `--json-report`/`--json`, `--watch`, `--interval-ms <200..=5000>`, `--debounce-ms <50..=2000>`, `--manifest <PATH>` |
| `fingerprint` | In SHA-256 fingerprint của topology, layout và toàn tài liệu | `<FILE\|-\|--doc ID>` |
| `format` | Chuẩn hóa định dạng canonical YAML/JSON tất định | `<FILE\|-\|--doc ID>`, `--format <yaml\|json>`, `--check`, `--in-place`, `--yes` |
| `patch` | Áp dụng `TopologyPatch` hoặc `LayoutPatch` JSON (có CAS/Edit Gate) | `<FILE\|-\|--doc ID>`, `--patch-file <PATH\|->`, `--expected-revision`, `--dry-run`, `--out`, `--yes`, `--json` |
| `auto-layout` | Xóa `layout_overrides` trang & chạy lại auto-layout (giữ nguyên topology) | `<FILE\|-\|--doc ID>`, `--page`, `--expected-revision`, `--dry-run`, `--out`, `--yes`, `--json` |

#### Nhóm 2: AI Architect (`4` lệnh)

*(Chung `CommonAiArgs`: `--profile`, `--provider <openai\|openai-compatible\|anthropic-compatible\|gemini\|ollama\|bedrock\|mock>`, `--model`, `--ollama-endpoint`, `--base-url`, `--region`, `--reasoning-effort <auto\|none\|low\|medium\|high>`, `--max-output-tokens <512..=65536>`, `--image <PATH>`, `--max-heal <1..=5, default 3>`, `--yes`, `--dry-run`, `--json-report`/`--json`)*

| Subcommand | Mục đích | Key Flags & Tham số chính |
| :--- | :--- | :--- |
| `generate` | Sinh tài liệu AWS mới từ prompt, ảnh sơ đồ hoặc Long-Spec | `[prompt]`, `--prompt-file <PATH\|->`, `--title`, `--spec-mode <auto\|standard\|single-page\|multi-page>`, `--max-pages <1..=4>`, `--deadline-ms`, `--out`, `--save-doc <ID>`, + `CommonAiArgs` |
| `edit` | Sửa cục bộ sơ đồ qua AI `TopologyPatch` (giữ `layout_overrides`) | `[FILE_OR_PROMPT] [PROMPT]`, `--doc <ID>`, `--prompt-file`, `--deadline-ms`, `--out`, `--page`, `--select <CSV>`, + `CommonAiArgs` |
| `ask` | Hỏi đáp kiến trúc chỉ đọc (không tạo patch/không sửa DB) | `[FILE_OR_QUESTION] [QUESTION]`, `--doc`, `--prompt-file`, `--page`, `--select`, `--profile`, `--provider`, `--model`, `--ollama-endpoint`, `--base-url`, `--region`, `--reasoning-effort`, `--image`, `--max-output-tokens <512..=16384>`, `--deadline-ms`, `--json` |
| `distill` | Chưng cất đặc tả dài thành Markdown Architecture Brief (0 ghi DB) | `[prompt]`, `--prompt-file`, `--profile`, `--provider`, `--model`, `--base-url`, `--ollama-endpoint`, `--region`, `--reasoning-effort`, `--max-output-tokens <512..=65536>`, `--out`, `--yes`, `--deadline-ms`, `--json` |

#### Nhóm 3: Governance & Review (`7` lệnh)

| Subcommand | Mục đích | Key Flags & Tham số chính |
| :--- | :--- | :--- |
| `review` | Đánh giá 6 trụ cột AWS Well-Architected (38 rules), Auto-Fix & Live AWS | `<FILE\|-\|--doc ID\|--dir DIR>`, `--format <markdown\|json\|sarif\|pr-comment>` (default `markdown`), `--budget`, `--include-na`, `--autofix <FINDING_ID>`, `--apply`, `--expected-revision`, `--out`, `--yes`, `--waivers <PATH>`, `--fail-on <none\|critical\|high\|medium\|low>`, `--fail-on-expired-waivers`, `--use-workspace-policy`; **Live AWS** (single-doc): `--live-aws`, `--region` (`us-east-1`), `--profile`, `--sources <securityhub,config,wa_tool>`, `--wa-workload`, `--wa-lens`, `--max-findings <1..=1000, default 500>` |
| `guardrails` | Đánh giá cổng bảo mật & ngân sách (thoát mã `1` nếu vi phạm) | `<FILE\|-\|--doc ID\|--dir DIR>`, `--strict` (alias `--fail-on high`), `--fail-on`, `--budget`, `--waivers`, `--fail-on-expired-waivers`, `--out`, `--yes`, `--json`, `--use-workspace-policy` |
| `price` | Ước tính chi phí AWS offline hoặc live API (không sửa tài liệu) | `<FILE\|-\|--doc ID>`, `--page`, `--what-if <NODE=SPEC>`, `--compare <FILE>`, `--budget <USD>`, `--online` *(cần `aws-live`)*, `--deadline-ms`, `--region`, `--profile <AWS_PROFILE>`, `--workload <dev_mvp\|staging\|production\|custom>` (default `production`), `--force-refresh`, `--json` |
| `pricing` | Quản lý snapshot giá công khai AWS Bulk Price List | `pricing sync [--regions us-east-1,ap-southeast-1,eu-west-1] [--services <CSV>] [--deadline-ms <MS>] [--json]` |
| `simulate` | Mô phỏng sự kiện rời rạc XorShift64 tất định v2 (không sửa tài liệu) | `<FILE\|-\|--doc ID>`, `--page`, `--seed <42>`, `--max-events <50000>`, `--requests <200>`, `--rps <F64>`, `--burst <F64>=1.0>`, `--routing-mode <fan-out\|single-path>`, `--include-control-flow`, `--deadline-ms`, `--json` |
| `spec` | Sinh tài liệu đặc tả kiến trúc Markdown offline (hoặc AI-enhanced với `--ai`) | `<FILE\|-\|--doc ID>`, `--page`, `--region`, `--no-pricing`, `--no-findings`, `--ai`, `--profile`, `--provider`, `--model`, `--ollama-endpoint`, `--base-url`, `--deadline-ms`, `--out`, `--yes`, `--json` |
| `ci-check` | Pipeline CI 1 lệnh cho monorepo (validate + review + guardrails + IaC + SARIF/PR comment) | `--dir <DIR>` *(bắt buộc)*, `--budget`, `--fail-on`, `--use-workspace-policy`, `--waivers`, `--fail-on-expired-waivers`, `--strict`, `--iac <PATH>`, `--iac-doc <ID>`, `--sarif-out <FILE>`, `--pr-comment-out <FILE>`, `--yes`, `--json` |

#### Nhóm 4: IaC & Drift (`5` lệnh)

| Subcommand | Mục đích | Key Flags & Tham số chính |
| :--- | :--- | :--- |
| `terraform` | Sinh baseline Terraform HCL / CloudFormation / CDK TS offline (cấm `apply`) | `<FILE\|-\|--doc ID>`, `--page`, `--strict-aws`, `--out <DIR>`, `--format <terraform\|cloudformation\|cdk>`, `--dry-run`, `--yes`, `--print`, `--json-report`/`--json` |
| `iac` | Liệt kê, sinh, kiểm tra & nhập nguồn IaC | `list [--json]`; `generate` *(giống `terraform`)*; `validate [<path>\|--doc ID] [--terraform-cli <PATH>] [--plugin-dir <DIR>] [--json]`; `import <path> [--kind terraform\|tfjson\|cloudformation] [--dry-run] [--out] [--yes] [--json]` |
| `sync` | So sánh drift & đồng bộ 2 chiều có phê duyệt 3-way | `diff (--diagram <FILE\|->\|--doc <ID>) --source <PATH> [--kind] [--policy manual_approval_merge\|diagram_first\|terraform_first\|cloud_account_first] [--fail-on-drift] [--json]`; `propose (--diagram\|--doc) --source [--kind] [--direction diagram-to-iac\|iac-to-diagram] [--target] [--policy] [--json]`; `apply <proposal_id> [--doc] [--direction] [--target] [--expected-revision] [--yes] [--json]` |
| `discover` | Quét chỉ đọc AWS Live / MiniStack / Mock & xem trước hòa trộn | `--target <aws\|aws-live\|mock\|ministack\|ministack-live>` (default `mock`), `--region` (`us-east-1`), `--profile`, `--ministack-endpoint`, `--services`, `--merge-into <FILE>`, `--merge-into-doc <ID>`, `--expected-revision`, `--list-profiles`, `--deadline-ms`, `--out`, `--save-doc <ID>`, `--dry-run`, `--yes`, `--json-report`/`--json` |
| `sandbox` | Local MiniStack sandbox (loopback-only): `plan`, `deploy`, `teardown`, `console`, `simulate-hybrid` | `plan <FILE\|--doc> [--page] [--json]`; `deploy\|teardown <FILE\|--doc> [--page] [--endpoint http://127.0.0.1:4566] [--region us-east-1] [--deadline-ms] [--json]`; `console --service <s3\|sqs\|dynamodb\|lambda\|sns\|eventbridge\|api-gateway\|cloudwatch-logs\|...> --resource <NAME> --action <ACT> [--payload <JSON>] [--endpoint] [--region] [--json]`; `simulate-hybrid <FILE\|--doc> [--page] [--endpoint] [--region] [--seed 42] [--requests 200] [--max-events 50000] [--nodes <CSV>] [--deadline-ms] [--json]` |

#### Nhóm 5: Workspace & Proposals (`5` lệnh)

| Subcommand | Mục đích | Key Flags & Tham số chính |
| :--- | :--- | :--- |
| `docs` *(alias `workspace`)* | Cầu nối Git ↔ SQLite: quản lý tài liệu, phiên bản, lịch sử Undo/Redo, trang & audit | `list [--limit] [--cursor 0] [--json]`; `show <id> [--page] [--section] [--offset 0] [--limit 50] [--json]`; `create --sample <key> [--id] [--title] [--json]`; `reset-sample <id> --sample <key> --expected-revision <N> [--yes] [--json]`; `pull <id> [--format yaml\|json] [--out] [--yes]`; `push <file\|-> [--id] [--expected-revision] [--summary] [--yes] [--json]`; `duplicate <id> [--title] [--json]`; `delete <id> --expected-revision <N> [--yes] [--json]`; `versions <id> [--json]`; `diff <id> <version_id> [--json]`; `restore <id> <version_id> --expected-revision <N> [--yes] [--json]`; `history <id> [--json]`; `undo <id> [--expected-revision] [--yes] [--json]`; `redo <id> [--expected-revision] [--yes] [--json]`; `audit [--doc] [--actor] [--action] [--limit 50] [--json]`; `pages <list\|add\|rename\|delete>` |
| `proposals` | Xem, phê duyệt hoặc từ chối proposal đang chờ (AI / MCP / restore / delete / drift) | `list [--doc] [--kind all\|patch\|generate\|restore\|delete\|drift] [--include-decided] [--limit 50] [--cursor] [--json]`; `show <proposal_id> [--doc] [--page 0] [--section summary\|containers\|nodes\|edges\|annotations] [--cursor] [--json]`; `approve <proposal_id> [--doc] [--expected-revision] [--mark-only] [--yes] [--json]`; `reject <proposal_id> [--doc] [--yes] [--json]` |
| `open` | Đọc `server-runtime.json` & phát URL deep-link mở Web Canvas (0 subprocess) | `[--doc <ID>] [--page <PAGE_ID>] [--proposal <PID>] [--print-url \| --browser] [--json]` |
| `import` | Nhập Draw.io XML, Mermaid hoặc IaC sang tài liệu canonical xem trước | `drawio <file> [--out] [--yes] [--document-id] [--page-name] [--strict-aws] [--json-report/--json]`; `mermaid <file> [--out] [--yes] [--document-id] [--page-name] [--strict-aws] [--json-report/--json]`; `terraform\|tfjson\|cfn <path> [--dry-run] [--out] [--yes] [--json-report/--json]` |
| `export-json-schema` | Xuất JSON Schema từ kiểu dữ liệu Rust chuẩn | `[document\|topology-patch\|layout-patch\|layout-result\|ai-wire-request\|generated-catalog\|curated-rules\|simulation-run]` (default `document`) |

#### Nhóm 6: Setup & Integrations (`10` lệnh)

| Subcommand | Mục đích | Key Flags & Tham số chính |
| :--- | :--- | :--- |
| `setup` | Wizard cài đặt lần đầu (chỉ chạy trong TTY; `--check` an toàn cho CI) | `--client <preset>` (default `cursor`), `--check` |
| `auth` | Lưu/kiểm tra/xóa API key BYOK trong OS Keyring (providers: `openai\|gemini\|bedrock\|openai_compatible\|anthropic_compatible`) | `set <provider> [--json]`; `status [--json]`; `delete <provider> [--json]`; `test <provider> [--model] [--base-url] [--region] [--deadline-ms] [--json]` |
| `models` | Quản lý custom AI model profiles bền vững (SQLite v8/v9 + Keyring) | `list [--json]`; `add --protocol <openai\|gemini\|bedrock\|ollama\|openai_compatible\|anthropic_compatible> --model <ID> [--id] [--preset] [--base-url] [--reasoning-effort auto\|none\|low\|medium\|high] [--max-output-tokens 512..=65536] [--with-api-key] [--global] [--json]`; `update <profile_id> [--protocol\|--model\|--preset\|--base-url\|--clear-base-url\|--reasoning-effort\|--clear-reasoning-effort\|--max-output-tokens\|--clear-max-output-tokens\|--with-api-key\|--clear-api-key\|--yes\|--json]`; `test <profile_id> [--deadline-ms] [--json]`; `delete <profile_id> [--global] [--yes] [--json]`; `set-default [<PROFILE_ID>\|--clear] [--json]` |
| `icons` | Đồng bộ, cập nhật, tìm kiếm & xác thực hash bộ AWS Architecture Icons | `sync [--archive\|--url] --out <DIR> [--json]`; `update [--archive\|--url] [--json]`; `import <archive> [--out] [--json]`; `search <query> [--limit 10] [--json]`; `info [--human\|--json]`; `status [--verify-hash] [--json]` |
| `policy` | Quản lý file chính sách workspace `.prompt2aws/mcp-policy.yaml` | `init [--preset strict-readonly\|ci-balanced] [--yes\|--force] [--json]`; `show [--json]`; `check [--require] [--json]` |
| `mcp-config` | In JSON cấu hình MCP sẵn để dán cho 10 host clients (chỉ đọc) | `--client <claude\|cursor\|windsurf\|antigravity\|vscode\|claude-code\|cline\|zed\|codex\|gemini-cli>`, `--transport <stdio\|http>` (`stdio`), `--read-only`, `--toolsets`, `--profile <full\|minimal\|reviewer\|architect\|iac>`, `--binary-path <auto\|PATH>`, `--enable-mcp-apps`, `--max-active <1..=16>`, `--deadline-secs <5..=600>`, `--verify` |
| `mcp` | Multicall chạy MCP stdio JSON-RPC server | `--read-only`, `--toolsets <all\|...>`, `--profile <full\|...>`, `--max-active <1..=16>` (`4`), `--deadline-secs <5..=600>` (`120`), `--enable-mcp-apps` |
| `serve` | Multicall chạy Local Web Canvas HTTP/SSE server | `--host` (`127.0.0.1`), `--port` (`47831`), `--auto-port`, `--web-dir <DIR>`, `--doc <ID>`, `--print-url`, `--enable-mcp-http`, `--enable-mcp-http-legacy`, `--enable-mcp-apps`, `--mcp-http-token-env <VAR>`, `--mcp-http-token-file <PATH>`, `--mcp-profile <full\|minimal\|reviewer\|architect\|iac>`, `--mcp-toolsets <all>`, `--mcp-read-only`, `--mcp-max-active <1..=16>`, `--mcp-deadline-secs <5..=600>` |
| `completions` | Sinh script shell completion (read-only) | `<bash\|zsh\|fish\|powershell\|elvish>` |
| `doctor` | Chẩn đoán tổng thể workspace/DB/catalog/BYOK/AWS/PATH | `--json`, `--fix` (dọn stale `server-runtime.json`/thư mục thiếu), `--yes` |
| `update` | Kiểm tra, tải & xác thực SHA-256 bản phát hành GitHub chính thức, thay binary nguyên tử hoặc rollback `*.prev` (`P2A_DISABLE_UPDATE_CHECK=1` để tắt mạng) | `--check`, `--yes`, `--version <TAG>`, `--force`, `--rollback` (cần `--yes`), `--repo <OWNER/REPO>` (cảnh báo bảo mật), `--json` |

#### Hidden Subcommand (`1` lệnh — `#[command(hide = true)]`)

| Subcommand | Mục đích | Key Flags |
| :--- | :--- | :--- |
| `vision-score` | Bộ chấm điểm nội bộ cho benchmark Vision 2-Pass (tổng hợp JSON/Markdown) | `--batch`, `--manifest`, `--out-json`, `--out-md`, `--baseline`, `--phase`, `--provider`, `--model`, `--endpoint` |

### 6.4 Copy-Paste CLI Recipes Thực Chiến

```bash
# 1. Sinh kiến trúc từ file PRD dài (chưng cất trước nếu muốn) và lưu vào workspace DB
prompt2aws distill --prompt-file docs/prd.md --profile my-deepseek --out brief.md --yes
prompt2aws generate --prompt-file brief.md --title "Order Platform" --spec-mode multi-page --max-pages 3 --save-doc doc_orders --yes

# 2. Đồng bộ bảng giá công khai AWS (P1) rồi ước tính chi phí theo workload staging & live AWS (P2)
prompt2aws pricing sync --regions us-east-1,ap-southeast-1,eu-west-1
prompt2aws price --doc doc_orders --workload staging --region ap-southeast-1 --budget 450 --json
prompt2aws price --doc doc_orders --online --profile p2a-readonly --region us-east-1 --force-refresh --json

# 3. Kiểm tra 38 luật Well-Architected + đối chiếu AWS Live + xuất SARIF cho GitHub Code Scanning
prompt2aws review --doc doc_orders --live-aws --profile p2a-readonly --region us-east-1 --sources securityhub,config,wa_tool --format markdown
prompt2aws ci-check --dir architectures/ --use-workspace-policy --fail-on high --fail-on-expired-waivers --sarif-out wa.sarif --pr-comment-out pr.md --yes

# 4. Sinh Terraform/CDK + kiểm tra drift + đề xuất đồng bộ có kiểm soát
prompt2aws terraform --doc doc_orders --format terraform --out ./infra/tf --dry-run
prompt2aws sync diff --doc doc_orders --source ./infra/tf --kind terraform --fail-on-drift --json
prompt2aws sync propose --doc doc_orders --source ./infra/tf --direction iac-to-diagram --json

# 5. Đẩy file YAML vào SQLite, lấy URL mở thẳng Canvas, duyệt proposal MCP & Undo/Redo
prompt2aws docs push architecture.p2a.yaml --id doc_orders --yes
prompt2aws open --doc doc_orders --print-url
prompt2aws proposals list --doc doc_orders --json
prompt2aws proposals approve <proposal_id> --doc doc_orders --expected-revision 4 --yes
prompt2aws docs undo doc_orders --expected-revision 5 --yes
```

---

## 7. MCP Server Complete Reference (`48` Tools, Resources & `5` Prompts)

### 7.1 Giao Thức, Transports (`stdio` vs Streamable HTTP `/mcp`) & Bảo Mật Token

| Đặc tính | `stdio` (`prompt2aws-mcp` / `prompt2aws mcp`) | Streamable HTTP (`/mcp` trên `prompt2aws-server --enable-mcp-http`) |
| :--- | :--- | :--- |
| **Phiên bản MCP** | Modern `2026-07-28` (`server/discover`), Legacy `2025-06-18` & `2025-03-26` (`initialize`) | Mặc định stateless **`2026-07-28` chỉ bật `POST /mcp`** (từ chối batch, max body `1 MiB`, `64` headers / `8192 B`). Thêm `--enable-mcp-http-legacy` để mở `GET /mcp` SSE + `DELETE /mcp` (`Mcp-Session-Id`, tối đa `16` phiên, TTL `1800s`) |
| **Framing & Giới hạn** | JSON-RPC 2.0 NDJSON trên `stdout` (mọi log chỉ in `stderr`); max line `4 MiB`, max response `512 KiB`, preview target `256 KiB`, max batch `16`, `max-active` `1..=16` (mặc định `4`), `deadline-secs` `5..=600` (mặc định `120`), max subscriptions `64` (`16`/owner) | Modern `2026-07-28` trả JSON `200`, notification `202`, hoặc request-scoped SSE `200`; từ chối `Mcp-Session-Id` (`400`, JSON-RPC `-32020`). Required headers: `Content-Type: application/json`, `Accept`, `MCP-Protocol-Version: 2026-07-28`, `Mcp-Method: <method>`, `Mcp-Name: <name\|uri>` *(bắt buộc cho `tools/call`, `prompts/get`, `resources/read`, cấm ở method khác)* |
| **Xác thực & Cách ly** | Process cục bộ cùng quyền workspace | Loopback `Host`/`Origin` guard (`403`), chặn duplicate `Origin` & `Sec-Fetch-Site: cross-site`. Bắt buộc **`mcp_http_token`** 64 ký tự hex (256-bit, TTL `12h` = `43200s`, RAM rotation grace **`300s`**) qua `Authorization: Bearer <token>` hoặc `X-P2A-Mcp-Token`. Từ chối Web `X-P2A-Token` và query token (`401`). Lấy/xoay token trên Web Canvas qua `Setting` → `MCP HTTP Endpoint & Token` (`GET /api/v1/mcp/token`, `POST /api/v1/mcp/token/rotate`). |
| **Metadata chuẩn** | `x-p2a-result-version: 2`, `io.github.quanbao2603.prompt2aws/schemaVersion: 1`, `capabilities.experimental.edge_description: true` | Giống `stdio`; hỗ trợ opt-in `--enable-mcp-apps` (`io.modelcontextprotocol/ui` & `com.google.antigravity/ui` `aux_pane`) khi host negotiate. |

### 7.2 Luồng Human-in-the-Loop qua MCP Approval Inbox

```mermaid
sequenceDiagram
    actor Human as Người dùng (Web Canvas / CLI)
    participant Agent as External AI Agent (MCP Client)
    participant MCP as prompt2aws-mcp / POST /mcp
    participant DB as SQLite WAL v9
    participant Web as Local Web Canvas (SSE /api/v1/events)

    Agent->>MCP: 1. p2a_get_topology (lấy document_revision & topology_fingerprint)
    Agent->>MCP: 2. p2a_propose_topology_patch (không tọa độ, không auto-commit)
    MCP->>DB: 3. Lưu Proposal (kèm diff, expires_at, actor=mcp-agent:<client>)
    DB-->>Web: 4. SSE cập nhật badge MCP Inbox
    MCP-->>Agent: Trả proposal_id + handoff URL + preview summary
    Human->>Web: 5. Mở nút MCP trên Header -> Preview on Canvas
    Human->>Web: 6. Nhấn Approve & Commit (hoặc CLI: prompt2aws proposals approve <id> --yes)
    Web->>DB: 7. Xác thực CAS revision + 1-time HMAC token -> Commit version mới
```

### 7.3 Tổng Quan `5` MCP Profiles & `5` Toolsets

| Profile (`--profile`) | Số Tools | Mô tả mục đích |
| :--- | :---: | :--- |
| `full` | **48** | Đầy đủ toàn bộ 48 tools (bao gồm xóa tài liệu, restore version, audit log, model profiles, autofix, spec, MiniStack sandbox) |
| `architect` | **25** | Thiết kế & chỉnh sửa kiến trúc tương tác (AI generate/patch/ask/distill, import Draw.io/Mermaid, review, spec, pricing, simulation, MiniStack sandbox, export) — mặc định của `mcp-config` |
| `reviewer` | **16** | **0 mutating tools** — chỉ đọc, kiểm định Well-Architected/Live AWS, guardrails, spec, pricing, drift report, version diff |
| `iac` | **17** | Chuyên cho IaC/Drift/Discovery/MiniStack (Terraform/CFN/Mermaid import & validate, sandbox, workspace drift, sync proposals, commit) |
| `minimal` | **10** | Bộ lõi gọn nhẹ nhất cho agent tiết kiệm context (list/get/search/validate/create/propose/commit/export/preview/get_proposal) |

> **Tổng số lượng xác minh từ `MCP_TOOL_REGISTRY`:** **`48` tools** = **`39` Sync + `9` Async** | UI Apps: `21` tools (`20` `[PD]` + `1` `[DV]`).  
> *Ký hiệu trong bảng:* `RO` = `ReadOnlyCompute`, `NRO` = `NetworkReadOnly`, `MUT` = `MutatesWorkspaceOrDb`; Scopes: `WR` = `WorkspaceRead`, `WW` = `WorkspaceWrite`, `WE` = `WorkspaceExport`, `NR` = `NetworkRead`, `APP` = `ApprovalRequired`; Profiles *(mọi tool đều nằm trong `full`)*: `M` = `minimal`, `R` = `reviewer`, `A` = `architect`, `I` = `iac`; UI Apps: `[DV]` = `ui://prompt2aws/diagram-viewer`, `[PD]` = `ui://prompt2aws/proposal-diff`.

### 7.4 Danh Sách Đầy Đủ Toàn Bộ `48` MCP Tools (Phân Nhóm Theo Toolset)

#### Toolset `core` (`16` tools: `14` Sync, `2` Async — *`p2a_generate_architecture_preview` cũng thuộc toolset `ai`*)

| # | Tool Name | Exec | Policy | Scopes | Profiles (+`full`) | Ghi chú / UI |
| :---: | :--- | :---: | :---: | :--- | :--- | :--- |
| 1 | `p2a_list_documents` | Sync | `RO` | `WR` | `M`, `R`, `A`, `I` | Liệt kê tài liệu trong SQLite workspace |
| 2 | `p2a_get_topology` | Sync | `RO` | `WR` | `M`, `R`, `A`, `I` | Đọc topology thuần không tọa độ (có phân trang section/cursor) `[DV]` |
| 3 | `p2a_search_catalog` | Sync | `RO` | `WR` | `M`, `A` | Tra cứu AWS service slug / catalog_ref hợp lệ |
| 4 | `p2a_validate_architecture` | Sync | `RO` | `WR` | `M`, `R`, `A` | Kiểm tra 4 lớp schema/catalog/AWS scope/best practices |
| 5 | `p2a_propose_topology_patch` | Sync | `MUT` | `WW`, `APP` | `M`, `A` | Tạo proposal sửa topology theo ID (cấm tọa độ) `[PD]` |
| 6 | `p2a_generate_architecture_preview` | **Async** | `MUT` | `WW`, `NR`, `APP` | `A` | Thuộc `[core, ai]`; sinh bản xem trước kiến trúc mới từ prompt/spec `[PD]` |
| 7 | `p2a_commit_proposal` | Sync | `MUT` | `WW`, `APP` | `M`, `A`, `I` | Commit proposal đã được duyệt (destructive; chỉ commit sau khi người dùng duyệt ở Web Canvas hoặc CLI `proposals approve --mark-only`; `approval_token_id` tùy chọn) |
| 8 | `p2a_export_architecture` | Sync | `MUT` | `WR`, `WE` | `M`, `A` | Xuất SVG/PNG/PDF/Draw.io/Mermaid/YAML/JSON/PDF Multipage theo allowlist export globs |
| 9 | `p2a_list_versions` | Sync | `RO` | `WR` | `R` | Liệt kê các snapshot phiên bản bất biến |
| 10 | `p2a_request_restore_version` | Sync | `MUT` | `WW`, `APP` | `full` only | Tạo proposal khôi phục version cũ (destructive) `[PD]` |
| 11 | `p2a_list_pages` | Sync | `RO` | `WR` | `R`, `A` | Liệt kê danh sách trang trong tài liệu |
| 12 | `p2a_diff_version` | Sync | `RO` | `WR` | `R` | So sánh sự khác biệt với 1 version trước đó |
| 13 | `p2a_duplicate_document` | Sync | `MUT` | `WW` | `full` only | Nhân bản toàn bộ tài liệu trong workspace |
| 14 | `p2a_get_history_status` | Sync | `RO` | `WR` | `R` | Đọc trạng thái con trỏ Undo/Redo (`document_history_cursor`) |
| 15 | `p2a_propose_page_change` | Sync | `MUT` | `WW`, `APP` | `A` | Tạo proposal thêm/đổi tên/xóa trang (destructive) `[PD]` |
| 16 | `p2a_render_preview_image` | **Async** | `RO` | `WR` | `M`, `R`, `A` | Render ảnh PNG preview (auto-scale fit `<= 512 KiB`) `[DV]` |

#### Toolset `lifecycle` (`4` tools: `4` Sync, `0` Async)

| # | Tool Name | Exec | Policy | Scopes | Profiles (+`full`) | Ghi chú / UI |
| :---: | :--- | :---: | :---: | :--- | :--- | :--- |
| 17 | `p2a_list_proposals` | Sync | `RO` | `WR` | `R` | Liệt kê danh sách proposal (đang chờ hoặc đã xử lý) |
| 18 | `p2a_get_proposal` | Sync | `RO` | `WR` | `M`, `R`, `A`, `I` | Xem chi tiết diff proposal (không bao giờ lộ approval token) `[PD]` |
| 19 | `p2a_request_delete_document` | Sync | `MUT` | `WW`, `APP` | `full` only | Tạo proposal xóa tài liệu có xác nhận (destructive) `[PD]` |
| 20 | `p2a_list_audit_events` | Sync | `RO` | `WR` | `full` only | Đọc nhật ký audit đã redact (gắn nhãn `mcp-agent:<client>`) |

#### Toolset `ai` (`4` tools riêng: `1` Sync, `3` Async — *`--toolsets ai` gồm `5` tools tính cả #6 `p2a_generate_architecture_preview`*)

| # | Tool Name | Exec | Policy | Scopes | Profiles (+`full`) | Ghi chú / UI |
| :---: | :--- | :---: | :---: | :--- | :--- | :--- |
| 21 | `p2a_ask_architecture` | **Async** | `NRO` | `WR`, `NR` | `A` | Hỏi đáp chỉ đọc trên kiến trúc hiện tại |
| 22 | `p2a_propose_ai_edit` | **Async** | `MUT` | `WW`, `NR`, `APP` | `A` | Nhờ AI sinh proposal sửa cục bộ theo yêu cầu tự nhiên `[PD]` |
| 23 | `p2a_list_model_profiles` | Sync | `RO` | `WR` | `full` only | Xem danh sách model profiles & trạng thái sẵn sàng BYOK (0 secret) |
| 24 | `p2a_distill_spec` | **Async** | `NRO` | `WR`, `NR` | `A` | Chưng cất PRD/spec dài thành Architecture Brief Markdown |

#### Toolset `workbench` (`11` tools: `8` Sync, `3` Async)

| # | Tool Name | Exec | Policy | Scopes | Profiles (+`full`) | Ghi chú / UI |
| :---: | :--- | :---: | :---: | :--- | :--- | :--- |
| 25 | `p2a_create_document` | Sync | `MUT` | `WW` | `M`, `A` | Tạo tài liệu mới từ 1 trong 50 sample keys hoặc `blank` |
| 26 | `p2a_generate_terraform` | Sync | `RO` | `WR` | `I` | Sinh preview Terraform HCL / CloudFormation / CDK TS offline |
| 27 | `p2a_estimate_pricing` | **Async** | `RO` | `WR` | `R`, `A` | Ước tính chi phí offline (P1) hoặc live AWS Price List (P2) + What-If |
| 28 | `p2a_run_simulation` | Sync | `RO` | `WR` | `A` | Chạy mô phỏng v2 (RPS, burst, routing mode, control-flow, `node_overrides`) tìm điểm nghẽn |
| 29 | `p2a_discover_preview` | **Async** | `MUT` | `WW`, `NR`, `APP` | `I` | Quét chỉ đọc AWS Live / MiniStack / Mock tạo proposal xem trước `[PD]` |
| 30 | `p2a_render_layout_summary` | Sync | `RO` | `WR` | `full` only | Trả tóm tắt bố cục & chỉ số layout tất định `[DV]` |
| 31 | `p2a_import_drawio_preview` | Sync | `MUT` | `WW`, `APP` | `A` | Nhập Draw.io XML thành proposal xem trước `[PD]` |
| 32 | `p2a_import_document_preview` | Sync | `MUT` | `WW`, `APP` | `A` | Nhập `.p2a.yaml`/`.p2a.json` thành proposal xem trước `[PD]` |
| 33 | `p2a_import_mermaid_preview` | Sync | `MUT` | `WW`, `APP` | `A`, `I` | Nhập Mermaid flowchart/sequenceDiagram thành proposal xem trước `[PD]` |
| 34 | `p2a_generate_spec` | Sync | `RO` | `WR` | `R`, `A` | Sinh Markdown Architecture Specification offline từ tài liệu (chỉ đọc) |
| 35 | `p2a_ministack_sandbox` | **Async** | `MUT` | `WW`, `NR` | `A`, `I` | `plan\|deploy\|teardown\|console\|simulate_hybrid` trên local MiniStack (loopback-only) |

#### Toolset `eca` (`13` tools: `12` Sync, `1` Async)

| # | Tool Name | Exec | Policy | Scopes | Profiles (+`full`) | Ghi chú / UI |
| :---: | :--- | :---: | :---: | :--- | :--- | :--- |
| 36 | `p2a_review_architecture` | Sync | `RO` | `WR` | `R`, `A` | Chạy bộ 38 luật Well-Architected 6 trụ cột + guardrail offline |
| 37 | `p2a_review_aws_live` | **Async** | `NRO` | `NR` | `R`, `A` | Đối chiếu Read-Only với Security Hub, AWS Config & WA Tool |
| 38 | `p2a_evaluate_guardrails` | Sync | `RO` | `WR` | `R` | Đánh giá cổng bảo mật & ngân sách theo policy workspace |
| 39 | `p2a_validate_iac` | Sync | `RO` | `WR` | `I` | Kiểm tra tĩnh HCL / IaC sandbox validator |
| 40 | `p2a_import_iac_preview` | Sync | `MUT` | `WW`, `APP` | `I` | Nhập Terraform HCL / TF JSON tạo proposal xem trước `[PD]` |
| 41 | `p2a_import_cloudformation_preview` | Sync | `MUT` | `WW`, `APP` | `I` | Nhập CloudFormation template tạo proposal xem trước `[PD]` |
| 42 | `p2a_compare_sources` | Sync | `MUT` | `WW`, `APP` | `I` | So sánh nguồn Diagram vs IaC cung cấp trực tiếp `[PD]` |
| 43 | `p2a_propose_diagram_to_iac` | Sync | `MUT` | `WW`, `APP` | `I` | Tạo proposal đồng bộ từ Diagram sang file IaC (3-way atomic) `[PD]` |
| 44 | `p2a_propose_iac_to_diagram` | Sync | `MUT` | `WW`, `APP` | `I` | Tạo proposal đồng bộ từ IaC cập nhật lại Diagram `[PD]` |
| 45 | `p2a_get_drift_report` | Sync | `RO` | `WR` | `R`, `I` | Đọc báo cáo drift hiện tại (chỉ đọc) |
| 46 | `p2a_preview_finding_autofix` | Sync | `MUT` | `WW`, `APP` | `full` only | Tạo proposal Auto-Fix cho finding kèm `cost_delta` `[PD]` |
| 47 | `p2a_list_workspace_iac_files` | Sync | `RO` | `WR` | `I` | Liệt kê file IaC nằm trong allowlist của workspace |
| 48 | `p2a_compare_workspace_drift` | Sync | `MUT` | `WW`, `APP` | `I` | So sánh drift trực tiếp với file IaC trong workspace `[PD]` |

### 7.5 Toàn Bộ MCP Resources (`resources/templates/list` & `resources/list` — Zero-Mutation)

> **Minh bạch số lượng từ `resources_policy.rs` & `mcp_apps.rs`:** Hệ thống định nghĩa chính xác **`9` `p2a://` URI templates** (`RESOURCE_TEMPLATES`), **`5` static `p2a://` resources** (cộng tối đa `5` active document `topology` summaries trong `resources/list`), và **`2` opt-in MCP Apps `ui://` resources/templates** (chỉ bật khi chạy `--enable-mcp-apps` và client negotiate `io.modelcontextprotocol/ui`).

#### A. `9` URI Templates (`p2a://`)

| # | URI Template | MIME Type | Toolset | Mô tả & Query hỗ trợ |
| :---: | :--- | :--- | :---: | :--- |
| 1 | `p2a://documents/{id}/topology` | `application/json` | `core` | Topology không tọa độ (`?page_id=...&section=summary\|containers\|nodes\|edges\|annotations&cursor=...&limit=...`) |
| 2 | `p2a://documents/{id}/validation` | `application/json` | `core` | Báo cáo validation 4 lớp (`?strict_aws=true`) |
| 3 | `p2a://documents/{id}/pages` | `application/json` | `core` | Metadata các trang (ID, tên, direction, số phần tử) |
| 4 | `p2a://documents/{id}/review` | `application/json` | `eca` | Đánh giá 6 trụ cột Well-Architected & guardrails (0 ghi DB/audit) |
| 5 | `p2a://documents/{id}/pricing` | `application/json` | `workbench` | Ước tính chi phí offline (`?region=...&page_id=...&workload_preset=...`) |
| 6 | `p2a://documents/{id}/versions` | `application/json` | `core` | Danh sách version snapshot (`?limit=...&cursor=...`) |
| 7 | `p2a://documents/{id}/history` | `application/json` | `core` | Trạng thái con trỏ Undo/Redo (`document_history_cursor`) |
| 8 | `p2a://documents/{id}/preview.png` | `image/png` | `core` | Ảnh PNG preview (`?page_id=...&theme=aws_official\|minimal_bw\|dark&edge_routing=...&scale=0.5..=2.0`, auto-fit `<= 512 KiB`) |
| 9 | `p2a://proposals/{id}` | `application/json` | `lifecycle` | Trạng thái & diff proposal (`?document_id=...&page_id=...&section=...&cursor=...&limit=...`; không lộ approval token) |

#### B. `5` Static Resources (`p2a://`) + `2` Opt-in MCP Apps UI Resources (`ui://`)

| URI | Loại | Toolset / Điều kiện | Nội dung |
| :--- | :--- | :--- | :--- |
| `p2a://policy` | Static JSON | Luôn đọc được (kể cả fail-closed) | Chẩn đoán `.prompt2aws/mcp-policy.yaml` hiệu lực (0 đường dẫn OS/secret) |
| `p2a://catalog/summary` | Static JSON | Luôn đọc được | `asset_mode`, `content_hash`, số lượng & dịch vụ curated trong AWS catalog |
| `p2a://schemas/topology-patch` | Static JSON | `core` | JSON Schema đầy đủ của `TopologyPatch`, 13 `valid_operations`, danh sách trường tọa độ bị cấm & 3 ví dụ chuẩn |
| `p2a://samples` | Static JSON | `core` hoặc `workbench` | Danh sách 50 built-in AWS sample keys |
| `p2a://models` | Static JSON | `ai` | Danh sách model profiles & trạng thái BYOK (0 secret) |
| `ui://prompt2aws/diagram-viewer` | Opt-in MCP App HTML | `--enable-mcp-apps` + `io.modelcontextprotocol/ui` | Trình xem sơ đồ chỉ đọc (`text/html;profile=mcp-app`, `< 16 KiB`, zero-CDN, strict CSP) |
| `ui://prompt2aws/proposal-diff` | Opt-in MCP App HTML | `--enable-mcp-apps` + `io.modelcontextprotocol/ui` | Trình xem diff proposal & handoff URL/CLI chỉ đọc (không có nút auto-approve) |

### 7.6 Toàn Bộ `5` MCP Prompts (`prompts/list`, `prompts/get`)

| # | Prompt Name | Toolset / Primary Tool | Arguments (`*` = bắt buộc) |
| :---: | :--- | :--- | :--- |
| 1 | `design_from_prd` | `ai` / `p2a_generate_architecture_preview` | `prd_summary`*, `document_id` |
| 2 | `well_architected_audit` | `eca` / `p2a_review_architecture` | `document_id`*, `monthly_budget_usd` |
| 3 | `guardrail_remediation` | `eca` / `p2a_preview_finding_autofix` | `document_id`*, `finding_id` |
| 4 | `iac_drift_triage` | `eca` / `p2a_compare_workspace_drift` | `document_id`*, `source_rel_path` |
| 5 | `cost_review` | `workbench` / `p2a_estimate_pricing` | `document_id`*, `page_id`, `region` |

### 7.7 Ready-to-Paste MCP Client JSON Configs

Cách nhanh nhất và chính xác nhất cho máy của bạn là sinh tự động (chỉ đọc, không ghi đè file cấu hình client):

```bash
# 10 client hỗ trợ: claude, cursor, windsurf, antigravity, vscode, claude-code, cline, zed, codex, gemini-cli
prompt2aws mcp-config --client cursor --transport stdio --profile architect --binary-path auto --verify
prompt2aws mcp-config --client vscode --transport http --profile architect --verify
```

**Mẫu 1 — `stdio` cho Claude Desktop / Cursor / Antigravity / Windsurf / Claude Code / Codex / Gemini CLI:**
```json
{
  "mcpServers": {
    "prompt2aws": {
      "command": "prompt2aws-mcp",
      "args": [
        "--workspace", "/path/to/your/repo",
        "--db", "/path/to/your/repo/.prompt2aws/prompt2aws.sqlite",
        "--profile", "architect"
      ]
    }
  }
}
```

**Mẫu 2 — `stdio` cho VS Code (`.vscode/mcp.json`), Zed (`settings.json`) và Cline (`cline_mcp_settings.json`):**

*VS Code (`.vscode/mcp.json`):*
```json
{
  "servers": {
    "prompt2aws": {
      "type": "stdio",
      "command": "prompt2aws-mcp",
      "args": ["--workspace", "/path/to/your/repo", "--profile", "architect"]
    }
  }
}
```

*Zed (`settings.json`):*
```json
{
  "context_servers": {
    "prompt2aws": {
      "source": "custom",
      "command": "prompt2aws-mcp",
      "args": ["--workspace", "/path/to/your/repo", "--profile", "architect"]
    }
  }
}
```

*Cline (`cline_mcp_settings.json`):*
```json
{
  "mcpServers": {
    "prompt2aws": {
      "command": "prompt2aws-mcp",
      "args": ["--workspace", "/path/to/your/repo", "--profile", "architect"],
      "disabled": false,
      "autoApprove": []
    }
  }
}
```

**Mẫu 3 — Streamable HTTP (`/mcp`) sử dụng env-var token an toàn (không bao giờ hardcode token thô):**
> Khởi chạy server trước: `prompt2aws-server --enable-mcp-http --mcp-http-token-env P2A_MCP_HTTP_TOKEN --mcp-profile architect` (hoặc lấy token từ Web Canvas: `Setting` → `MCP HTTP Endpoint & Token`).

*Cursor (`.cursor/mcp.json`):*
```json
{
  "mcpServers": {
    "prompt2aws": {
      "url": "http://127.0.0.1:47831/mcp",
      "headers": {
        "Authorization": "Bearer ${env:P2A_MCP_HTTP_TOKEN}"
      }
    }
  }
}
```

*VS Code (`.vscode/mcp.json`):*
```json
{
  "servers": {
    "prompt2aws": {
      "type": "http",
      "url": "http://127.0.0.1:47831/mcp",
      "headers": {
        "Authorization": "Bearer ${env:P2A_MCP_HTTP_TOKEN}"
      }
    }
  }
}
```

*Claude Code (`.mcp.json`):*
```json
{
  "mcpServers": {
    "prompt2aws": {
      "type": "http",
      "url": "http://127.0.0.1:47831/mcp",
      "headers": {
        "Authorization": "Bearer ${P2A_MCP_HTTP_TOKEN}"
      }
    }
  }
}
```

*Gemini CLI (`.gemini/settings.json`):*
```json
{
  "mcpServers": {
    "prompt2aws": {
      "httpUrl": "http://127.0.0.1:47831/mcp",
      "headers": {
        "Authorization": "Bearer ${P2A_MCP_HTTP_TOKEN}"
      }
    }
  }
}
```

*OpenAI Codex (`~/.codex/mcp.json`):*
```json
{
  "mcpServers": {
    "prompt2aws": {
      "url": "http://127.0.0.1:47831/mcp",
      "bearer_token_env_var": "P2A_MCP_HTTP_TOKEN"
    }
  }
}
```
> *Ghi chú bảo mật (`UNSUPPORTED_CLIENT_HTTP_ENV`):* `prompt2aws mcp-config --transport http` chỉ sinh cấu hình tự động cho `vscode`, `cursor`, `claude-code`, `codex` (`bearer_token_env_var`), và `gemini-cli`. Với `claude`, `windsurf`, `antigravity`, `cline`, `zed`, hệ thống từ chối nhúng token thô và khuyến nghị dùng `--transport stdio`.

---

## 8. HTTP Server REST & SSE API Summary

### 8.1 Quy Tắc Bảo Mật, Xác Thực & Giới Hạn Request

- **Bind mặc định:** `127.0.0.1:47831`. Mọi route đều bị kiểm tra `Host` & `Origin` loopback (`403` nếu không phải `127.0.0.1` / `localhost` / `[::1]`).
- **Xác thực `/api/v1/*`:** Bắt buộc header `X-P2A-Token` (so sánh constant-time). **Từ chối tuyệt đối** token trên URL query string, `Authorization: Bearer`, và `X-P2A-Mcp-Token` (tách biệt miền Web User vs MCP Agent).
- **Giới hạn kích thước body:** `4 MiB` cho toàn bộ API tiêu chuẩn; **`8 MiB`** riêng cho 2 endpoint hỗ trợ Vision upload (`POST /api/v1/documents/generate`, `POST /api/v1/documents/{id}/ai/propose`).
- **Bất biến Read-Only:** Mọi HTTP `GET` handler chỉ đọc thuần — không ghi SQLite hay disk.
- **Static & MCP routes (ngoài `/api/v1/*`):** `GET /`, `GET /favicon.ico`, `GET /assets/{*asset_path}`, và (khi bật `--enable-mcp-http`) `POST /mcp` (thêm `GET`/`DELETE /mcp` nếu có `--enable-mcp-http-legacy`).

### 8.2 Danh Mục Toàn Bộ `/api/v1/*` Endpoints Theo Nhóm

| Nhóm | Method & Route | Chức năng chính |
| :--- | :--- | :--- |
| **Documents & Samples** | `GET, POST /api/v1/documents` | Liệt kê hoặc tạo tài liệu canonical mới |
| | `GET, DELETE /api/v1/documents/{id}` | Đọc hoặc xóa tài liệu (yêu cầu CAS + approval) |
| | `POST /api/v1/documents/{id}/delete-approval` | Tạo/xác nhận approval token xóa tài liệu |
| | `POST /api/v1/documents/replace-preview` | Xem trước diff khi import/thay thế toàn bộ tài liệu |
| | `POST /api/v1/documents/{id}/replace-commit` | Commit thay thế tài liệu đã duyệt (CAS + limits + validator) |
| | `POST /api/v1/documents/from-sample` | Khởi tạo tài liệu từ 1 trong 7 built-in samples |
| | `POST /api/v1/documents/{id}/reset-sample` | Khôi phục tài liệu mẫu về trạng thái gốc |
| | `POST /api/v1/documents/{id}/save-copy` | Lưu tài liệu mẫu (`Example`) thành bản sao bền vững |
| **Pages, Layout & Commands** | `POST /api/v1/documents/{id}/pages` | Thêm trang mới (qua limits + validator + CAS) |
| | `PATCH, DELETE /api/v1/documents/{id}/pages/{page_id}` | Đổi tên hoặc xóa trang |
| | `GET /api/v1/documents/{id}/layout` | Lấy `LayoutResult` tất định cho trang hiện tại |
| | `POST /api/v1/documents/{id}/layout-patch` | Ghi `layout_overrides` (ghim tọa độ/kích thước/waypoint; không đổi topology) |
| | `POST /api/v1/documents/{id}/topology-patch` | Áp dụng `TopologyPatch` có kiểm tra CAS & validator |
| | `POST /api/v1/documents/{id}/commands/add-element` | Thêm nhanh node/container/annotation từ Canvas |
| | `POST /api/v1/documents/{id}/commands/auto-layout` | Chạy lại auto-layout (hoặc clear pins) |
| | `POST /api/v1/documents/{id}/commands/move-node-parent` | Di chuyển node sang container cha khác |
| | `POST /api/v1/documents/{id}/commands/duplicate` | Nhân bản phần tử nguyên vẹn 100% canonical fields (atomic) |
| **Versions & Undo/Redo** | `GET /api/v1/documents/{id}/versions` | Liệt kê lịch sử version snapshot |
| | `GET /api/v1/documents/{id}/versions/{vid}/diff` | Xem diff chi tiết so với version `{vid}` |
| | `POST /api/v1/documents/{id}/versions/{vid}/restore` | Khôi phục về version `{vid}` (CAS + approval) |
| | `POST /api/v1/documents/{id}/undo` | Logical Undo theo `document_history_cursor` |
| | `POST /api/v1/documents/{id}/redo` | Logical Redo theo `document_history_cursor` |
| **AI Architect** | `POST /api/v1/documents/generate` *(max `8 MiB`)* | Sinh preview kiến trúc mới từ prompt / Vision / Long-Spec |
| | `POST /api/v1/documents/{id}/ai/propose` *(max `8 MiB`)* | Sinh AI `TopologyPatch` preview trên tài liệu hiện có |
| | `POST /api/v1/documents/{id}/ai/ask` | Hỏi đáp kiến trúc chỉ đọc |
| | `POST /api/v1/documents/{id}/ai/commit` | Commit AI proposal sau khi người dùng nhấn `Approve & Commit` |
| | `GET, DELETE /api/v1/documents/{id}/ai/messages` | Đọc hoặc xóa lịch sử hội thoại AI của tài liệu |
| | `POST /api/v1/ai/distill-spec` | Chưng cất Long-Spec thành Markdown Architecture Brief |
| | `POST /api/v1/documents/{id}/spec/generate` | Sinh Markdown Architecture Specification (`offline` deterministic hoặc `ai` enhanced) |
| **AWS SSO & MiniStack Sandbox** | `POST /api/v1/aws/sso/{start,poll,roles,credentials,clear}` | Đăng nhập AWS SSO inline (device flow) trên web |
| | `POST /api/v1/documents/{id}/ministack/{plan,deploy,teardown,simulate-hybrid}` | Khởi lập, triển khai, hủy hoặc mô phỏng hybrid trên local MiniStack (loopback-only) |
| | `POST /api/v1/ministack/console` | Thực thi thao tác trên 8 Mini-Console (S3/SQS/DynamoDB/Lambda/SNS/EventBridge/API GW/CloudWatch Logs) |
| **Session BYOK & Models** | `GET, POST /api/v1/session/byok` | Xem trạng thái hoặc nạp API key vào RAM khả biến (`RAM-Only`) |
| | `DELETE /api/v1/session/byok/{provider}` | Xóa sạch session BYOK key khỏi RAM |
| | `POST /api/v1/session/byok/test` | Kiểm tra kết nối provider BYOK |
| | `GET, POST /api/v1/session/models` | Liệt kê hoặc tạo/cập nhật model profiles (kèm `reasoning_effort` & `max_output_tokens`) |
| | `POST /api/v1/session/models/test` | Probe kiểm tra model profile |
| | `DELETE /api/v1/session/models/{id}` | Xóa model profile (và dọn sạch secret tương ứng) |
| **Governance & Waivers** | `GET /api/v1/documents/{id}/review` | Chạy đánh giá 38 luật Well-Architected & guardrails offline (G1) |
| | `POST /api/v1/documents/{id}/review/aws-live` | Chạy đối chiếu Live AWS Governance: Security Hub / Config / WA Tool (G2) |
| | `POST /api/v1/documents/{id}/review/runs` | Lưu/chạy phiên đánh giá theo cấu hình budget/strict |
| | `POST /api/v1/documents/{id}/review/autofix-preview` | Xem trước Auto-Fix patch + layout diff + `cost_delta` (`committed = false`) |
| | `GET /api/v1/governance/aws-workloads` | Liệt kê danh sách AWS Well-Architected Tool workloads |
| | `GET, POST /api/v1/workspace/waivers` | Liệt kê hoặc tạo workspace waiver có thời hạn |
| | `PUT, DELETE /api/v1/workspace/waivers/{wid}` | Cập nhật hoặc xóa waiver |
| **IaC & Drift** | `GET /api/v1/documents/{id}/workbench/terraform` | Sinh IaC (`?format=terraform\|cloudformation\|cdk&page_id=...`) |
| | `POST /api/v1/documents/{id}/iac/validate` | Chạy static HCL validator & sandboxed IaC CLI validation |
| | `GET, POST /api/v1/documents/{id}/iac/bundle.zip` | Tải gói IaC dạng ZIP (mặc định hoặc tùy chỉnh AI) |
| | `POST /api/v1/documents/{id}/iac/ai-enhance` | Đề xuất nâng cấp Terraform HCL bằng AI (kèm diff preview) |
| | `GET /api/v1/workspace/iac-files` | Liệt kê các file IaC hợp lệ trong workspace |
| | `GET /api/v1/workspace/iac-files/content` | Đọc nội dung 1 file IaC trong allowlist workspace (cho Drift IDE) |
| | `POST /api/v1/documents/{id}/drift/compare-path` | So sánh drift với file IaC trên workspace |
| | `POST /api/v1/documents/{id}/drift/compare-cloud` | So sánh sơ đồ trực tiếp với tài nguyên AWS Live / MiniStack |
| | `POST /api/v1/documents/{id}/drift/sync-apply` | Áp dụng đồng bộ 2 chiều (3-way atomic `pending_fs` → `fs_promoted` dưới lease) |
| **Pricing, Sim & Discovery** | `GET, POST /api/v1/documents/{id}/workbench/pricing` | Ước tính offline (P1) & tính toán What-If chỉ trên RAM |
| | `POST /api/v1/documents/{id}/workbench/pricing/live` | Lấy báo giá Live AWS Price List API (P2, cache SQLite v9 TTL 24h) |
| | `POST /api/v1/pricing/sync` | Đồng bộ AWS Public Bulk Price List (index `index.csv.gz` streamed) về cache cục bộ; mặc định phạm vi dịch vụ theo `document_id`, bỏ trống `document_id` để sync toàn bộ |
| | `GET /api/v1/pricing/catalog` | Tra cứu danh mục SKU & dịch vụ trong bảng giá |
| | `POST /api/v1/documents/{id}/workbench/simulate` | Chạy mô phỏng XorShift64 có giới hạn |
| | `GET /api/v1/discovery/targets` | Liệt kê các target khả dụng (`mock`, `ministack`, `ministack-live`, `aws-live`) |
| | `POST /api/v1/discovery/preview` | Quét chỉ đọc tài nguyên AWS/MiniStack trả preview (không auto-save) |
| **Import, Export & Catalog** | `POST /api/v1/documents/import-yaml` | Nhập `.p2a.yaml`/`.p2a.json` |
| | `POST /api/v1/import/drawio` | Nhập `.drawio`/`.xml` (`requires_approval = true`) |
| | `POST /api/v1/import/mermaid` | Nhập `.mmd`/Mermaid flowchart hoặc `sequenceDiagram` (`requires_approval = true`) |
| | `POST /api/v1/import/iac-preview` | Nhập `.tf`/TF JSON/CloudFormation sang preview |
| | `POST /api/v1/documents/{id}/export` | Xuất 1 file (`svg\|png\|pdf\|drawio\|mermaid\|yaml\|json\|drawio_multipage\|pdf_multipage`) |
| | `POST /api/v1/documents/{id}/export-bundle` | Xuất gói ZIP nhiều trang (`svg_zip\|png_zip`, timeout `30s`, scale `1.0..4.0`) |
| | `GET /api/v1/catalog/search`, `/metadata` | Tìm kiếm dịch vụ AWS & metadata catalog |
| | `POST /api/v1/catalog/sync` | Đồng bộ bộ AWS Architecture Icons cục bộ |
| | `GET /api/v1/catalog/icons/{*asset_path}` | Phục vụ SVG icon tĩnh từ catalog |
| **MCP, Health & SSE** | `GET /api/v1/mcp/token` | Lấy endpoint `/mcp` & trạng thái/token hiện tại (`WebUser` only, `Cache-Control: no-store`) |
| | `POST /api/v1/mcp/token/rotate` | Xoay vòng `mcp_http_token` mới (giữ grace `300s` cho token cũ) |
| | `GET /api/v1/mcp-proposals` (+ `/documents/{id}/mcp-proposals`) | Liệt kê proposal chờ duyệt trong MCP Approval Inbox |
| | `GET /api/v1/mcp-proposals/{pid}/preview` (+ doc-scoped) | Xem trước diff & layout của proposal `{pid}` |
| | `POST /api/v1/mcp-proposals/{pid}/decide` (+ doc-scoped) | Duyệt (`Approve & Commit`) hoặc từ chối (`Reject`) proposal `{pid}` |
| | `GET /api/v1/health` | Kiểm tra sức khỏe server & trạng thái DB/catalog |
| **System Update** | `GET /api/v1/system/update/check` | Kiểm tra bản phát hành GitHub mới nhất của repo chính thức (chỉ đọc, cache 6h, không chấp nhận đổi repo) |
| | `POST /api/v1/system/update/apply` | Tải, xác thực SHA-256 `SHA256SUMS.txt`, thay 3 binary nguyên tử (`*.prev`) và khởi động lại sạch sau khi checkpoint WAL SQLite (`restart: true`) |
| | `POST /api/v1/system/update/rollback` | Khôi phục 3 binary cũ từ backup `*.prev` và khởi động lại (`restart: true`) |
| | `POST /api/v1/session/refresh` | Làm mới phiên Web token |
| | `GET /api/v1/events` | Luồng SSE live sync (`schema_version=1`, tối đa `16` stream đồng thời, keep-alive `20s`) |

---

## 9. End-to-End Playbooks Cho AI Agents (4 Decision Trees)

Các quy trình dưới đây được thiết kế thành cây quyết định từng bước để AI Agent thực thi trơn tru hoặc hướng dẫn người dùng chính xác.

### Playbook A: Thiết Kế Kiến Trúc Từ Prompt, Ảnh Sơ Đồ (Vision 2-Pass) Hoặc PRD Dài (Long-Spec)

```mermaid
flowchart TD
    START["Đầu vào của người dùng"] --> KIND{"Loại đầu vào?"}
    KIND -->|"Prompt ngắn"| GEN["Gọi p2a_generate_architecture_preview<br/>hoặc CLI: prompt2aws generate / Web: AI Drawer -> Generate"]
    KIND -->|"Ảnh kiến trúc<br/>(PNG/JPEG/WebP <= 4 MiB)"| IMG{"Độ phân giải >= 720x500?"}
    IMG -->|"Nhỏ hơn"| WARN["Cảnh báo low-res & khuyên tải ảnh rõ hơn"] --> VIS["Vision 2-Pass (Patch/Generate; tắt trong Ask)<br/>CLI: --image path.png"]
    IMG -->|"Đạt chuẩn"| VIS
    KIND -->|"PRD / Spec dài<br/>(<= 200K chars / 1 MiB)"| DIST{"Spec > 1 trang hoặc nhiễu?"}
    DIST -->|"Có"| BRIEF["Chưng cất trước:<br/>MCP p2a_distill_spec / CLI prompt2aws distill<br/>Web: SpecEditorModal -> Distill to Brief"] --> LONG["Generate với spec-mode=multi-page, max-pages 1..4<br/>(max_output_tokens mặc định 16384)"]
    DIST -->|"Gọn sẵn"| LONG
    GEN & VIS & LONG --> VAL["p2a-schema + p2a-validator + Self-Healing (<= 3 vòng)"]
    VAL --> PREV["Xem trước diff trên Canvas / p2a_render_preview_image"]
    PREV --> OK{"Người dùng đồng ý?"}
    OK -->|"Đồng ý"| COMMIT["Web: Approve & Commit | CLI: --yes hoặc proposals approve --mark-only<br/>MCP: p2a_commit_proposal (CHỈ chạy sau khi người dùng duyệt ở Web/CLI)"]
    OK -->|"Muốn sửa thêm"| PATCH["Chuyển sang Patch mode (chỉ tạo TopologyPatch theo ID,<br/>giữ nguyên layout_overrides)"]
```

**Checklist bắt buộc cho AI Agent:**
1. Kiểm tra danh mục slug hợp lệ bằng `p2a_search_catalog` trước khi tự viết `TopologyPatch` (đọc `p2a://schemas/topology-patch` để lấy đúng 13 operations và cấu trúc chuẩn).
2. Nếu dùng model suy luận (DeepSeek Reasoner, Gemini 2.5, o3, Claude thinking) bị rỗng output → chỉnh `reasoning_effort` xuống `none`/`low` hoặc tăng `max_output_tokens` (xem mục 10.4).
3. Đưa quy tắc bảo mật/IAM/API chi tiết vào `Edge.description` (tối đa `16 KiB`/cạnh), giữ nhãn cạnh hiển thị ngắn gọn `<= 42` ký tự.

### Playbook B: Đồng Bộ Code / IaC Trong Repo Lên Local Web Canvas Qua MCP

**Mục tiêu:** AI Agent đọc codebase hoặc Terraform hiện có của dự án, chuyển thành sơ đồ AWS sống động trên Local Web Canvas mà vẫn bảo vệ nguyên tắc con người phê duyệt.

1. **Khởi tạo & kiểm tra ngữ cảnh:**
   - Gọi `p2a_list_documents` kiểm tra đã có tài liệu cho repo chưa. Nếu chưa, gọi `p2a_create_document` với `sample_id: "blank"` (hoặc đọc file IaC bằng `p2a_list_workspace_iac_files`).
   - Đọc `p2a://policy` để biết workspace có bật `read_only` hay giới hạn toolset/profile không.
2. **Đưa kiến trúc vào dạng Proposal (KHÔNG sửa trực tiếp):**
   - *Nếu repo đã có Terraform / CloudFormation:* Gọi `p2a_import_iac_preview` hoặc `p2a_import_cloudformation_preview` (hoặc `p2a_compare_workspace_drift` → `p2a_propose_iac_to_diagram` nếu đã có sẵn diagram).
   - *Nếu phân tích từ mã nguồn ứng dụng (microservices, API, DB):* Gọi `p2a_get_topology` lấy `document_revision` & `topology_fingerprint` → tra đúng AWS slug bằng `p2a_search_catalog` → gọi `p2a_propose_topology_patch` (tuyệt đối không kèm tọa độ).
3. **Kiểm tra trực quan & bàn giao cho con người duyệt:**
   - Gọi `p2a_validate_architecture` và `p2a_render_preview_image` (hoặc đọc `p2a://documents/{id}/preview.png`) để tự rà soát sơ đồ.
   - Thông báo `proposal_id` cho người dùng và hướng dẫn 1 trong 2 cách duyệt:
     - **Web Canvas:** Chạy `prompt2aws open --doc <id> --proposal <pid> --print-url` → mở trình duyệt → nhấn nút **`MCP`** trên góc phải Header → chọn proposal → **`Preview on Canvas`** → **`Approve & Commit`**.
     - **CLI:** Chạy `prompt2aws proposals show <pid>` → `prompt2aws proposals approve <pid> --doc <id> --expected-revision <N> --yes`.
4. **Xử lý nếu gặp lỗi `409` / `EDIT_GATE_CONFLICT`:** Đọc lại `p2a_get_topology` lấy revision & fingerprint mới nhất, xây dựng lại patch trên nền mới và gửi proposal mới.

### Playbook C: Kiểm Toán Well-Architected & Chi Phí AWS Toàn Diện (G1 + G2 + P1 + P2)

```text
Bước 1 [G1 Offline Well-Architected]
  MCP: p2a_review_architecture   |  CLI: prompt2aws review --doc <id> --budget <USD>
  Web: Tools -> Findings
  ├── Mục "Verification Checklist — Needs Config" (Unknown):
  │     -> Hướng dẫn người dùng chọn node -> Right Inspector -> "AWS Posture"
  │        (12 nhóm dịch vụ / 27 trường) để điền cấu hình thực tế -> Re-evaluate.
  └── Mục "Actionable Findings" (Open):
        -> Với 19 rules có Autofix: gọi p2a_preview_finding_autofix (CLI: --autofix <ID> / Web: Preview Fix)
           để xem trước TopologyPatch + chênh lệch chi phí cost_delta (USD/mo) -> duyệt hoặc gửi sang AI Patch.
        -> Với ngoại lệ hợp lệ có thời hạn: tạo Waiver trong WaiverManagerPanel (ghi atomic vào default_waivers_file).

Bước 2 [G2 Live AWS Governance — Tùy chọn khi có AWS Read-Only Profile & feature aws-live]
  MCP: p2a_review_aws_live       |  CLI: prompt2aws review --doc <id> --live-aws --profile <P> --region <R>
  Web: Findings -> AwsLiveGovernancePanel -> chọn Security Hub / AWS Config / WA Tool -> Run live review
  -> Tự đối chiếu bằng ExactArn / ExactResourceId; giữ nguyên các finding AWS chưa khớp để không sót rủi ro.

Bước 3 [P1 Offline Pricing & What-If]
  CLI: prompt2aws pricing sync --regions us-east-1,ap-southeast-1   (Web: Pricing -> Sync Prices)
  MCP: p2a_estimate_pricing      |  CLI: prompt2aws price --doc <id> --workload production --budget <USD> --json
  Web: Tools -> Pricing -> thử thay đổi SKU/quantity/workload -> Run What-If (RAM-only) -> Save nếu chốt.

Bước 4 [P2 Live AWS Price List API — 14 dịch vụ chuẩn, cache SQLite v9 TTL 24h]
  CLI: prompt2aws price --doc <id> --online --profile <P> --region <R> [--force-refresh] --json
  Web: Pricing -> chuyển mode "Live AWS" -> chọn AWS Profile -> Refresh (khi cần bỏ qua cache 24h).
```

### Playbook D: Sinh IaC, Kiểm Soát Drift & Thiết Lập Cổng CI/CD Guardrail

1. **Sinh & kiểm tra IaC cục bộ:**
   - Gọi `p2a_generate_terraform` (CLI: `prompt2aws terraform --doc <id> --format terraform|cloudformation|cdk --out ./infra --dry-run`; Web: `Tools` → `Terraform` → `Download All Files (ZIP)`).
   - Chạy `p2a_validate_iac` (CLI: `prompt2aws iac validate ./infra`) để kiểm tra tĩnh HCL + sandboxed `terraform validate`.
2. **Kiểm soát Drift 2 chiều an toàn:**
   - Chạy `prompt2aws sync diff --doc <id> --source ./infra --kind terraform --fail-on-drift --json` (MCP: `p2a_compare_workspace_drift` / `p2a_get_drift_report`).
   - Xem kỹ danh sách `stale_candidate` (tài nguyên biến mất ngoài thực tế — không bao giờ tự xóa).
   - Khi đồng bộ `Diagram -> IaC`: chạy `prompt2aws sync propose ... --direction diagram-to-iac` rồi `prompt2aws sync apply <pid> --yes` (thực thi 3-way atomic `pending_fs` → `fs_promoted` có kiểm tra manifest SHA-256 dưới `WorkspaceLeasePort`).
3. **Thiết lập Cổng CI/CD 1 lệnh (GitHub Actions / GitLab CI):**
   ```bash
   # Khởi tạo policy chuẩn CI một lần
   prompt2aws policy init --preset ci-balanced --yes

   # Chạy cổng kiểm tra toàn diện trong pipeline CI (non-TTY safe, exit 1 nếu vi phạm)
   prompt2aws --error-format json ci-check \
     --dir architectures/ \
     --use-workspace-policy \
     --fail-on high \
     --fail-on-expired-waivers \
     --iac infra/terraform \
     --sarif-out reports/well-architected.sarif \
     --pr-comment-out reports/pr-comment.md \
     --yes
   ```
   - Upload `reports/well-architected.sarif` lên GitHub Code Scanning và đăng `reports/pr-comment.md` vào Pull Request.

---

## 10. Environment Variables, Scripts, Security Model & Troubleshooting

### 10.1 Bảng Đầy Đủ Environment Variables

#### A. Biến Lõi `P2A_*` & `PROMPT2AWS_*`

| Biến môi trường | Mặc định / Vai trò |
| :--- | :--- |
| `P2A_WORKSPACE_DIR` | Thư mục gốc workspace (bị ghi đè bởi `--workspace`) |
| `P2A_DB_PATH` | Đường dẫn SQLite WAL `v9` (mặc định `<workspace>/.prompt2aws/prompt2aws.sqlite`, bị ghi đè bởi `--db`) |
| `P2A_CATALOG_DIR` | Thư mục AWS icons/catalog đã sync (bị ghi đè bởi `--catalog`) |
| `P2A_CACHE_DIR` | Thư mục cache gốc (icon mặc định `~/.prompt2aws/icons`; làm thư mục cha fallback cho pricing) |
| `P2A_PRICING_DIR` | Thư mục lưu `aws-pricing.generated.json` (mặc định `$P2A_CACHE_DIR/pricing` hoặc `~/.prompt2aws/pricing`) |
| `P2A_MCP_HTTP_TOKEN` | Biến chuẩn lưu 64-char hex token cho Streamable HTTP `/mcp` (`--mcp-http-token-env` & `mcp-config --transport http`) |
| `PROMPT2AWS_HOME` | Ghi đè thư mục chứa `~/.prompt2aws/profiles.json` toàn cục |
| `PROMPT2AWS_REPO`, `PROMPT2AWS_VERSION`, `PROMPT2AWS_INSTALL_DIR`, `PROMPT2AWS_VERIFY_COSIGN` | Tham số điều khiển cho bộ cài đặt `scripts/install.ps1` và `scripts/install.sh` |
| `P2A_BLESS`, `NO_COLOR`, `CLICOLOR` | `P2A_BLESS`: cập nhật golden layout tests khi phát triển; `NO_COLOR`/`CLICOLOR`: tắt màu trên CLI `stderr` |

#### B. BYOK Provider API Keys, AWS Credentials & Build/OS Vars

Thứ tự ưu tiên lấy secret AI: **1) OS Keyring (`service = prompt2aws`) → 2) `P2A_<ACCOUNT_UPPER>` → 3) `<ACCOUNT_UPPER>`**:

| Nhóm | Biến môi trường chính xác | Ghi chú |
| :--- | :--- | :--- |
| **OpenAI** | `P2A_OPENAI_API_KEY`, `OPENAI_API_KEY` | Dùng cho provider `openai` |
| **Google Gemini** | `P2A_GEMINI_API_KEY`, `GEMINI_API_KEY` | Dùng cho provider `gemini` |
| **AWS Bedrock** | `P2A_BEDROCK_API_KEY`, `BEDROCK_API_KEY` | Dạng `ACCESS_KEY_ID:SECRET_ACCESS_KEY[:SESSION_TOKEN]`, hoặc tự fallback sang `AWS_*` / `~/.aws/credentials` |
| **OpenAI Compatible** | `P2A_OPENAI_COMPATIBLE_API_KEY`, `OPENAI_COMPATIBLE_API_KEY` | OpenRouter, DeepSeek, Kimi, Groq, MiniMax... |
| **Anthropic Compatible** | `P2A_ANTHROPIC_COMPATIBLE_API_KEY`, `ANTHROPIC_COMPATIBLE_API_KEY` | Claude API / proxy tương thích Anthropic |
| **Per-Profile Key** | `P2A_P2A_AI_MODEL_<PROFILE_ID_UPPER>` | Fallback env cho account `p2a.ai.model.<profile_id>` (OS Keyring là chính) |
| **AWS Credentials** | `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `AWS_PROFILE`, `AWS_SHARED_CREDENTIALS_FILE`, `AWS_REGION` | Dùng cho SigV4 (`aws-live` discovery, live governance, live pricing, Bedrock) |
| **Windows GNU Build** | `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS`, `CC`, `AR` | Được thiết lập tự động bởi `. .\scripts\windows-gnu-env.ps1` (`LIBRARY_PATH` **không** được repo dùng) |
| **OS / IaC Sandbox** | `XDG_CONFIG_HOME`, `APPDATA`, `HOME`, `USERPROFILE`, `PATH`, `SYSTEMROOT` | Allowlist duy nhất truyền vào tiến trình con trong `iac_sandbox.rs` |

### 10.2 Bảng Tham Chiếu `scripts/*.ps1` (& `install.sh`)

| Script | Tham số chính | Mục đích |
| :--- | :--- | :--- |
| `scripts/install.ps1` | `-Repo`, `-Version`, `-InstallDir`, `-VerifyAttestation` | Cài 3 binary trên Windows, kiểm tra `SHA256SUMS.txt` (+ optional `gh attestation verify`) |
| `scripts/install.sh` | Env `PROMPT2AWS_REPO`, `PROMPT2AWS_VERSION`, `PROMPT2AWS_INSTALL_DIR`, `PROMPT2AWS_VERIFY_COSIGN` | Cài 3 binary trên Linux/macOS, kiểm tra SHA-256 |
| `scripts/windows-gnu-env.ps1` | *(dot-source, không tham số)* | Cấu hình shell `x86_64-pc-windows-gnu` (self-contained linker + `dlltool.exe`, `CC`, `AR`) |
| `scripts/sync-aws-pricing-snapshot.ps1` | `-Regions` (`us-east-1,ap-southeast-1,eu-west-1`), `-Services`, `-CliBinary`, `-Json` | Chạy `prompt2aws pricing sync` cập nhật bảng giá bulk công khai (0 AWS creds) |
| `scripts/verify-aws-sandbox-readonly.ps1` | `-Profile`, `-UseEnvCredentials`, `-Region`, `-DateStamp`, `-CredentialsFile`, `-OutputDir`, `-CliBinary`, `-VerifyCallerIdentity`, `-VerifyGovernanceLive`, `-VerifyPricingLive`, `-RequireFixtureResources`, `-ExpectPartialFailureService` | Chạy kiểm thử chấp nhận AWS Read-Only (discovery + tùy chọn live governance & live pricing), xuất báo cáo đã redact tại `artifacts/verification/<date>/aws-manual-acceptance.json` |
| `scripts/import-aws-csv-profile.ps1` | `-CsvPath`, `-ProfileName` (`p2a-readonly`), `-TargetIniPath` (`~/.aws/credentials`), `-WhatIf`, `-SkipAcl` | Chuyển AWS Console access-key CSV sang INI zero-echo có rollback nguyên tử & NTFS ACL chỉ chủ sở hữu |
| `scripts/check-architecture-gates.ps1` | `-FunctionsOnly` | Kiểm tra tự động toàn bộ **11 Architecture Gates 4.0** (Hexagonal, Pure Core, Entropy, Lease, Frontend AST, SSOT Parity, Audit) |
| `scripts/generate-release-manifest.ps1` | `-RepoRoot`, `-OutputPath`, `-ArtifactsDir`, `-McpBinaryPath`, `-ReleaseVersion`, `-Commit`, `-SigningStatus`, `-AwsLiveStatus`, `-DependencyRiskRegister`, `-CheckOnly` | Sinh/đối chiếu release manifest trực tiếp từ hằng số Rust & `prompt2aws-mcp` `tools/list` |
| `scripts/verify-live-ai.ps1` | `-Provider` (`mock\|ollama\|openai\|gemini\|bedrock`), `-Model`, `-Limit` (`10`) | Chạy 10 bài test `fixtures/ai-prompts/benchmark-suite.json` ở chế độ `--dry-run --json` |
| `scripts/verify-ministack-live.ps1` | `-Endpoint` (`http://127.0.0.1:4566`), `-Region` (`us-east-1`) | Kiểm tra `/_ministack/health` và chạy `prompt2aws discover --target ministack-live --dry-run` |
| `scripts/run-verification-evidence.ps1` | `-DateStamp`, `-IncludeE2E` | Thu thập bộ bằng chứng kiểm thử workspace & E2E |
| `scripts/run-long-spec-benchmark.ps1` | `-Mode`, `-EnvFile`, `-OutPath`, `-MaxRetries`, `-CliBinary` | Chạy benchmark đánh giá pipeline Long-Spec |
| `scripts/run-vision-benchmark.ps1` | `-Phase`, `-EnvFile`, `-ManifestPath`, `-ImagesDir`, `-OutDir`, `-TierFilter`, `-MaxHeal` | Chạy benchmark đánh giá pipeline Vision 2-Pass |

### 10.3 Mô Hình Bảo Mật Tóm Lược

- **Connection-Bound DNS-Pinned SSRF Defense:** Mọi kết nối outbound đi qua `OutboundNetPolicy` phân giải DNS, chặn private/link-local/metadata IP (trừ loopback được cho phép tường minh cho Ollama/MiniStack) và **ghim IP trực tiếp ở tầng socket** để vô hiệu hóa DNS rebinding.
- **Zero Browser Storage & Key Hygiene:** Không dùng `localStorage`/`sessionStorage`; session BYOK chỉ sống trong RAM (`RAM-Only`), xóa sạch bằng `zeroize` khi đóng phiên hoặc `clear_api_key`; khóa bền vững nằm trong OS Keyring. `Redactor` (`p2a-security-core`) tự động che secret trước khi ghi log, audit hoặc trả lỗi.
- **HMAC-SHA256 One-Time Approval Tokens:** Tạo từ `OsEntropySource` (CSPRNG `getrandom`, chỉ nằm duy nhất trong `p2a-security`), có nonce chống phát lại (replay protection).
- **Single-Owner Workspace Lease:** Mọi thao tác ghi đột biến (đặc biệt 3-way Drift Sync) giữ khóa độc quyền `FileWorkspaceLeaseManager`, trả `LOCK_BUSY` (`PortErrorCategory::Conflict`) thay vì gây hỏng file khi có 2 tiến trình ghi song song.
- **Strict Loopback MiniStack Local Sandbox:** Mọi endpoint `sandbox deploy/teardown/console/simulate-hybrid` và `p2a_ministack_sandbox` đều bị kiểm tra bắt buộc qua `validate_loopback_http_endpoint` (`127.0.0.1` / `localhost` / `[::1]`; từ chối IMDS `169.254.169.254`, origin khác hoặc `https://`).
- **Zero Auto-Deploy / Zero `terraform apply`:** Mọi tương tác cloud (`aws-live` discovery, governance, pricing) đều là **Read-Only SigV4**.

### 10.4 Troubleshooting — Khắc Phục Các Sự Cố Phổ Biến

#### 1. Model Suy Luận (Thinking / Reasoning Models) Cạn `max_tokens` Trong Quá Trình Suy Nghĩ
Triệu chứng: AI trả về nội dung rỗng, JSON bị cắt cụt, hoặc báo lỗi `finish_reason=length` / `MAX_TOKENS` dù prompt hợp lệ.

| Provider / Model | Cơ chế nội bộ của `prompt2aws` | Cách xử lý dứt điểm |
| :--- | :--- | :--- |
| **DeepSeek** (`deepseek-reasoner`, R1...) | Tự động bỏ `response_format: json_object` để tránh vòng lặp khoảng trắng. Nếu model dùng hết `max_tokens` vào `reasoning_content`, `message.content` sẽ rỗng (`finish_reason=length`). | Mở `Advanced: Reasoning & Token Budget` (hoặc CLI `--reasoning-effort` / `--max-output-tokens`): hạ `reasoning_effort` xuống `none` / `low`, tăng `max_output_tokens` (ví dụ `16384`–`32768`), hoặc chuyển sang `deepseek-chat` (non-thinking). |
| **OpenAI Reasoning** (`o1`, `o3`, `o4-mini`, `gpt-5*`) | Tự động bỏ `temperature`, gửi `max_completion_tokens` thay vì `max_tokens`, truyền `reasoning_effort` khi khác `auto`. | Tăng `max_output_tokens` (mặc định Long-Spec `16384`) hoặc hạ `reasoning_effort` xuống `low`. |
| **Google Gemini** (`gemini-2.5-*`, `gemini-3-*`) | Ánh xạ `reasoning_effort` → `thinkingConfig.thinkingBudget` (`none=0`, `low=1024`, `medium=4096`, `high=8192`, luôn chặn dưới `max_output_tokens - 512`; riêng `gemini-2.5-pro` cấm `0`, sàn tối thiểu `128`). | Khi gặp `finishReason=MAX_TOKENS` hoặc text rỗng do thoughts ăn hết budget: hạ `reasoning_effort` xuống `low`/`none` (trên Flash) và tăng `max_output_tokens`. |
| **Anthropic / Bedrock Claude** (`claude-3-7`, `claude-4`) | Bật `thinking.budget_tokens` (`low=2048`, `medium=4096`, `high=8192`, kẹp trong `1024..max_tokens-1`, bỏ `temperature`; `none` đặt `thinking.type="disabled"`). | Nếu phản hồi bị cắt ngắn, đặt `reasoning_effort = none` (tắt extended thinking) hoặc nâng `max_output_tokens` cao hơn `budget_tokens` ít nhất `8192` token. |
| **Ollama Local** (`qwen3`, `deepseek-r1`, `deepseek-reasoner`, `qwq`) | Mặc định gửi `think=false` khi `auto`/`none` và `think=true` khi `low`/`medium`/`high`; tự mở rộng `num_ctx` lên tới `131,072`. | Giữ `reasoning_effort = auto` hoặc `none` khi sinh JSON kiến trúc để nhanh và tránh cạn token; đảm bảo đủ VRAM cho `num_ctx` lớn. |

#### 2. Xung Đột Phiên Bản HTTP `409` / CLI Exit Code `3` (`EDIT_GATE_CONFLICT`)
- **Nguyên nhân:** Tài liệu đã tăng `document_revision` hoặc đổi `topology_fingerprint` (do tab Web khác, CLI hoặc MCP agent vừa commit).
- **Cách xử lý:**
  - *Web Canvas:* Dùng `ConflictResolutionModal` → nhấn `Reload Latest Canvas` (hoặc `Reload & Re-run AI Prompt` cho AI commit).
  - *CLI:* Đọc lại revision hiện tại (`prompt2aws docs show <id> --json`) rồi chạy lại với `--expected-revision <NEW_REV>`.
  - *MCP:* Gọi lại `p2a_get_topology`, dựng lại `TopologyPatch` với `base_topology_fingerprint` mới.

#### 3. Endpoint `/mcp` Không Hoạt Động (`404`/`405`), Lỗi `401` Hoặc `-32020`
- **`404 Not Found` trên `/mcp`:** Server chưa được build kèm `--features mcp-http` hoặc chưa truyền cờ `--enable-mcp-http` khi khởi chạy (`prompt2aws serve` đã có sẵn `mcp-http`, chỉ cần thêm `--enable-mcp-http`).
- **`405 Method Not Allowed` (`Allow: POST`) trên `GET /mcp` hoặc `DELETE /mcp`:** Mặc định server chạy chuẩn stateless `2026-07-28` chỉ mở `POST /mcp`. Nếu client cũ cần SSE session `2025-06-18`/`2025-03-26`, thêm cờ `--enable-mcp-http-legacy`.
- **`400` / JSON-RPC `-32020`:** Client gửi header `Mcp-Session-Id` trong chế độ modern `2026-07-28` (chỉ được phép ở legacy mode), hoặc thiếu header bắt buộc `MCP-Protocol-Version` / `Mcp-Method` / `Mcp-Name`.
- **`401 Unauthorized`:** Dùng nhầm Web `X-P2A-Token` cho `/mcp`, đặt token trên URL query, hoặc token hết hạn `12h` / vượt grace `300s` sau khi rotate. Lấy lại token từ Web Canvas (`Setting` → `MCP HTTP Endpoint & Token`) và cập nhật `P2A_MCP_HTTP_TOKEN`.
- **`UNSUPPORTED_CLIENT_HTTP_ENV` khi chạy `mcp-config --transport http`:** Client đó chưa có cú pháp env-var an toàn cho HTTP header; chuyển sang `--transport stdio`.

#### 4. Lỗi Build Windows GNU (`dlltool`, `libgcc`, `linker`)
- **Cách xử lý:** Chạy `. .\scripts\windows-gnu-env.ps1` trong chính phiên PowerShell hiện tại (nhớ có dấu chấm `. ` phía trước để dot-source), kiểm tra đã cài `MartinStorsjo.LLVM-MinGW.MSVCRT` qua `winget`. Không đặt biến `RUSTFLAGS` toàn cục xung đột với `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS`.

#### 5. Cổng `47831` Đã Bị Chiếm (`AddrInUse`) Hoặc Stale Runtime Descriptor
- **Cách xử lý:** Dùng `--auto-port` hoặc `--port 0` khi chạy nhiều workspace song song. Nếu server cũ bị tắt đột ngột để lại `.prompt2aws/server-runtime.json` rác, chạy `prompt2aws doctor --fix --yes`.

#### 6. Xác Minh AWS Live Sandbox Chỉ Đọc (`aws-live`) & Lỗi `UnsupportedCapability`
- **Lỗi `UnsupportedCapability` khi chạy `--online`, `--live-aws`, `--target aws-live`:** Binary chưa được biên dịch với feature `aws-live`. Build lại với `--features aws-live`.
- **Nạp AWS key an toàn & kiểm thử nghiệm thu Read-Only:**
  ```powershell
  # Nhập CSV từ AWS Console sang ~/.aws/credentials (zero-echo, NTFS ACL chặt)
  .\scripts\import-aws-csv-profile.ps1 -CsvPath .\p2a-readonly_accessKeys.csv -ProfileName p2a-readonly

  # Chạy kiểm thử nghiệm thu Read-Only cho Discovery + Live Governance + Live Pricing
  .\scripts\verify-aws-sandbox-readonly.ps1 -Profile p2a-readonly -Region us-east-1 -VerifyCallerIdentity -VerifyGovernanceLive -VerifyPricingLive
  ```
- **Gặp `LOCK_BUSY` khi chạy `sync apply`:** Một tiến trình khác đang giữ `FileWorkspaceLeaseManager` trên workspace. Chờ tiến trình kia hoàn tất rồi chạy lại (không tự xóa file lock khi còn tiến trình đang chạy).
