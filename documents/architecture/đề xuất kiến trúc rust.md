# Đề xuất kiến trúc dự án `prompt2aws` Rust

> **Ghi chú revision:** Tài liệu này là bản đề xuất kiến trúc ban đầu. Tên chính thức của repository là `prompt2aws`; các tên lịch sử còn sót trong phần nháp đã được đánh dấu để không được dùng làm crate, binary, path hoặc schema field mới.

**Trạng thái:** Đề xuất kiến trúc đích

**Phạm vi:** Dự án mới kết hợp các điểm mạnh của OpenArchFlow và next-ai-draw-io

**Định hướng:** Rust, modular monolith, Hexagonal/Clean Architecture, SOLID và local-first

**Ngày:** 2026-12-01

---

## 1. Tóm tắt quyết định

Dự án đề xuất hiện được chuẩn hóa thành **`prompt2aws` Rust**. Đây là một ứng dụng thiết kế, chỉnh sửa, phân tích và mô phỏng kiến trúc hệ thống bằng AI. Các tên lịch sử trong tài liệu này chỉ là nhãn bản nháp; mã nguồn mới phải dùng tên `prompt2aws`/`p2a-*` theo `.agents/AGENTS.md`.

Kiến trúc được chọn:

> **Rust modular monolith theo Hexagonal/Clean Architecture, với local-first persistence và các companion runtime tùy chọn.**

Ứng dụng sẽ có một backend Rust trung tâm, một frontend web tương tác với Draw.io và một mô hình kiến trúc trung gian làm nguồn dữ liệu chuẩn.

```text
Frontend web / Desktop shell / MCP client
                  |
                  v
       Rust Application Server
                  |
       Application Use Cases
                  |
           Domain Core Model
                  |
   ---------------------------------
   |        |        |       |      |
  AI      Cloud   Draw.io  IaC  Simulation
 adapter  adapter adapter adapter engine
                  |
        SQLite + local project files
```

### Quyết định kiến trúc chính

1. **Không dùng Draw.io XML hoặc React Flow JSON làm nguồn dữ liệu duy nhất.**
2. Tạo một **Canonical Architecture Model** bằng Rust để biểu diễn nodes, edges, metadata, cloud bindings, simulation và version.
3. Draw.io XML, React Flow JSON, Mermaid và Terraform là các **projection/export format** của model trung gian.
4. Frontend giai đoạn đầu nên giữ **React/TypeScript** để tận dụng tốt Draw.io iframe, `postMessage` và hệ sinh thái UI.
5. Rust đảm nhiệm domain, application use cases, API, AI orchestration, cloud adapter, simulation, persistence, security và MCP core.
6. Chạy local mặc định bằng một Rust binary duy nhất, phục vụ API và frontend tĩnh tại `127.0.0.1`.
7. SQLite là persistence chính trên máy người dùng; cloud sync là tùy chọn, không phải yêu cầu để dùng tính năng cơ bản.
8. Các thao tác nguy hiểm như deploy, destroy, ghi đè project hoặc xóa resource phải có policy và bước xác nhận rõ ràng.
9. MCP server là companion process sử dụng lại các crate domain/application, nhưng không biến hệ thống thành microservices.
10. Chỉ tách service độc lập khi có nhu cầu vận hành hoặc scale thực tế; không tách microservice ngay từ đầu.

---

## 2. Cơ sở đề xuất từ hai mã nguồn tham khảo

Đây là kiến trúc **đề xuất cho dự án mới**, không phải tuyên bố rằng hai repo cũ đã có kiến trúc Rust. Các điểm dưới đây là những khả năng nên kế thừa.

### 2.1 Điểm mạnh nên kế thừa từ OpenArchFlow

| Khả năng | Cách kế thừa trong prompt2aws |
|---|---|
| React Flow graph với nodes và edges | Chuyển thành projection tùy chọn của canonical model |
| AI sinh kiến trúc cloud | Đưa vào `GenerateArchitectureUseCase` |
| AWS resource discovery | Tạo `CloudDiscoveryPort` và AWS/MiniStack adapter |
| Sinh Terraform | Tạo `IaCGenerationPort` và Terraform adapter |
| Simulation request flow | Tạo simulation engine thuần domain, có hybrid cloud executor tùy chọn |
| MiniStack | Dùng cùng cloud contract với AWS, thay endpoint bằng local emulator |
| Google Drive hoặc backup cloud | Để ở lớp sync adapter, không làm nguồn dữ liệu chính |
| P2P/collaboration | Để trong phase sau, dựa trên operation log và sync protocol |

Bằng chứng tham khảo chính:

- `D:/Project/References/OpenArchFlow/src/lib/store.ts`: state nodes/edges, persistence và các trạng thái tính năng.
- `D:/Project/References/OpenArchFlow/src/app/api/generate/route.ts`: luồng sinh diagram bằng AI.
- `D:/Project/References/OpenArchFlow/src/lib/aws/discovery.ts`: discovery resource và relationship.
- `D:/Project/References/OpenArchFlow/src/lib/simulation/SimulationEngine.ts`: mô phỏng request flow.
- `D:/Project/References/OpenArchFlow/src/lib/iac/terraform/generator.ts`: sinh Terraform.
- `D:/Project/References/OpenArchFlow/src/lib/collaboration.ts`: Yjs/WebRTC collaboration.

### 2.2 Điểm mạnh nên kế thừa từ next-ai-draw-io

| Khả năng | Cách kế thừa trong prompt2aws |
|---|---|
| Chat điều khiển diagram | AI trả về structured commands hoặc operations, không sửa XML tùy ý |
| Draw.io iframe | Frontend bridge giao tiếp qua `postMessage` |
| Preview trước khi commit | Application có transaction preview/commit/revert |
| Version history | Lưu snapshot và operation metadata trong SQLite |
| Undo/restore | Domain command và version repository |
| Nhiều AI provider | `AiProviderPort` với adapter cho từng provider |
| MCP server | `prompt2aws-mcp` gọi các use case đã được bảo vệ |
| Electron desktop | Dùng Rust server local, frontend web hoặc Tauri shell |
| URL/file context | Tách thành fetcher có SSRF protection và giới hạn dữ liệu |
| Screenshot validation | Tạo validation pipeline tùy chọn sau khi render diagram |

Bằng chứng tham khảo chính:

- `D:/Project/References/next-ai-draw-io/components/canvas/drawio-frame.tsx`: Draw.io iframe và `postMessage`.
- `D:/Project/References/next-ai-draw-io/contexts/diagram-context.tsx`: load, preview, commit, revert và export.
- `D:/Project/References/next-ai-draw-io/stores/versions-store.ts`: version history.
- `D:/Project/References/next-ai-draw-io/app/api/chat/route.ts`: chat streaming và provider resolution.
- `D:/Project/References/next-ai-draw-io/packages/mcp-server/src/index.ts`: MCP entry point và session.
- `D:/Project/References/next-ai-draw-io/packages/mcp-server/src/persistence.ts`: filesystem autosave/history.

### 2.3 Những điểm không nên sao chép nguyên trạng

1. Không để mỗi frontend tự sở hữu một model diagram khác nhau.
2. Không gửi credential cloud từ frontend tới adapter mà không qua policy/security layer.
3. Không để AI tạo trực tiếp XML hoặc Terraform rồi thực thi ngay.
4. Không để API route chứa toàn bộ business logic.
5. Không coi browser localStorage là nơi lưu secret lâu dài.
6. Không đưa toàn bộ khả năng AWS, simulation và MCP vào một module khổng lồ.
7. Không bắt đầu bằng microservices chỉ vì có nhiều integration.

---

## 3. Mục tiêu và ngoài phạm vi

### 3.1 Mục tiêu

prompt2aws cần hỗ trợ các nhóm chức năng sau:

- Tạo architecture document từ prompt tự nhiên.
- Chỉnh sửa diagram trực tiếp trong Draw.io.
- Chuyển đổi giữa diagram trực quan và cloud architecture graph.
- Lưu project, version, undo/redo và export khi offline.
- Import/export Draw.io XML, SVG, Mermaid, JSON và Terraform.
- Discover resource AWS hoặc MiniStack.
- Gắn cloud resource thực tế vào node trong diagram.
- Mô phỏng request flow, latency, failure và dependency.
- Sinh Terraform có validation và plan preview.
- Dùng nhiều AI provider, bao gồm API cloud và local model.
- Cung cấp MCP để AI agent làm việc có kiểm soát với project.
- Có thể chạy local mà không cần database cloud bắt buộc.

### 3.2 Ngoài phạm vi giai đoạn đầu

- Multi-tenant SaaS hoàn chỉnh.
- Billing và subscription.
- Identity platform phức tạp.
- Collaboration realtime xuyên Internet ngay từ MVP.
- Tự động deploy production mà không có approval.
- Hỗ trợ đầy đủ mọi cloud provider ngay từ đầu.
- Biến Terraform generator thành một Terraform execution platform.
- Đảm bảo round-trip hoàn hảo cho mọi extension tùy biến của Draw.io ngay trong phiên bản đầu tiên.

---

## 4. Nguyên tắc kiến trúc

### 4.1 Domain trước framework

Domain không được phụ thuộc vào Axum, AWS SDK, SQLite, Draw.io SDK, HTTP client hay một AI SDK cụ thể.

```text
Được phép:
Application -> Domain
Adapter -> Application ports
Infrastructure -> Adapter configuration

Không được phép:
Domain -> Axum
Domain -> AWS SDK
Domain -> SQLite
Domain -> OpenAI SDK
```

### 4.2 Ports and Adapters

Core chỉ biết các trait/port. Adapter bên ngoài triển khai port đó.

Ví dụ:

```rust
#[async_trait::async_trait]
pub trait AiProviderPort: Send + Sync {
    async fn generate_commands(
        &self,
        request: AiGenerationRequest,
    ) -> Result<AiCommandStream, ApplicationError>;
}
```

Use case không cần biết implementation là OpenAI, Gemini, Bedrock hay Ollama.

### 4.3 Local-first

Ứng dụng phải dùng được khi không có Internet đối với các chức năng cốt lõi:

- Mở project.
- Chỉnh sửa diagram.
- Undo/redo.
- Version history.
- Lưu project.
- Import/export.
- Simulation thuần local.
- Sinh Terraform cơ bản.

Các tính năng cần mạng sẽ có trạng thái rõ ràng:

```text
local-only
online-required
online-optional
pending-sync
failed-retryable
```

### 4.4 Một model, nhiều projection

Canonical Architecture Model là nguồn sự thật nghiệp vụ. Các định dạng khác chỉ là projection hoặc export.

```text
Canonical Architecture Model
    ├── Draw.io XML projection
    ├── React Flow projection
    ├── Mermaid projection
    ├── Terraform projection
    ├── AWS discovery projection
    └── Simulation graph projection
```

### 4.5 AI là trợ lý, không phải authority

AI có thể đề xuất:

- Node.
- Edge.
- Property.
- Mapping cloud service.
- Terraform resource.
- Simulation parameter.

Nhưng domain validator, policy engine và người dùng mới quyết định việc commit hoặc deploy.

### 4.6 Command thay vì mutation tùy ý

Mọi thay đổi diagram đi qua command có cấu trúc:

```text
AddNode
UpdateNode
RemoveNode
AddEdge
UpdateEdge
RemoveEdge
MoveNode
SetProperty
ImportCloudResource
ApplyTerraformMapping
```

Command có thể:

- Validate.
- Preview.
- Ghi history.
- Undo.
- Replay.
- Audit.

### 4.7 SOLID thực dụng

- Một use case có một mục tiêu nghiệp vụ chính.
- Trait nhỏ, không tạo interface kiểu `EverythingProvider`.
- Dependency injection bằng constructor.
- Ưu tiên composition thay vì inheritance.
- Không tạo abstraction trước khi có ít nhất một nhu cầu thực tế hoặc một adapter thứ hai.

---

## 5. Mô hình C4 cấp hệ thống

### 5.1 System context

```mermaid
flowchart TB
    user[Người dùng]
    agent[AI Agent qua MCP]
    prompt2aws[prompt2aws]
    ai[AI Provider hoặc Local Model]
    aws[AWS Account]
    ministack[MiniStack Local Emulator]
    drive[Cloud Sync tùy chọn]
    docker[Docker/Local Runtime]

    user -->|Thiết kế, chat, approve| prompt2aws
    agent -->|Tool calls có kiểm soát| prompt2aws
    prompt2aws -->|Sinh/chỉnh sửa bằng AI| ai
    prompt2aws -->|Discover/deploy/pricing/logs| aws
    prompt2aws -->|Emulate resources| ministack
    prompt2aws -->|Backup/sync tùy chọn| drive
    ministack --> docker
```

Các mối quan hệ trên là **target-state proposal**, không phải runtime observation của dự án mới.

### 5.2 Containers logic trong một modular monolith

```text
prompt2aws process
├── HTTP/WebSocket API
├── MCP integration endpoint hoặc MCP companion client
├── Application use cases
├── Domain model và policies
├── AI orchestration
├── Diagram/Draw.io conversion
├── Cloud integration
├── Simulation engine
├── IaC generation
├── Persistence repository
└── Security, audit và configuration
```

Ở góc nhìn triển khai, đây vẫn là một backend process. Các module bên trên không phải microservice độc lập.

---

## 6. Bounded contexts và module nghiệp vụ

### 6.1 Workspace/Project Context

**Trách nhiệm:**

- Tạo, mở, đóng và đổi tên project.
- Quản lý nhiều document/page.
- Quản lý project metadata.
- Quản lý trạng thái local/dirty/synced.

**Không chịu trách nhiệm:**

- Gọi AI.
- Gọi AWS.
- Parse toàn bộ Draw.io XML.

**Entity chính:**

```text
Project
Document
Page
ProjectSettings
WorkspaceSession
```

### 6.2 Architecture Modeling Context

**Trách nhiệm:**

- Nodes, edges, groups, layers.
- Cloud service metadata.
- Dependency và constraint.
- Validation graph.
- Stable IDs.

Đây là bounded context trung tâm.

### 6.3 Diagram/Canvas Context

**Trách nhiệm:**

- Chuyển canonical model sang Draw.io XML.
- Nhận XML từ Draw.io.
- Giữ raw XML để tránh mất dữ liệu không nhận diện.
- Preview, commit, revert.
- Export SVG/PNG/XML.

Context này là adapter/projection, không sở hữu toàn bộ business meaning của architecture model.

### 6.4 AI Orchestration Context

**Trách nhiệm:**

- Chọn provider/model.
- Xây dựng context prompt.
- Stream kết quả.
- Parse structured command.
- Validate command.
- Retry và fallback.
- Redact secret trước khi gửi context.

AI không được gọi trực tiếp repository hoặc deploy port nếu không qua policy.

### 6.5 Cloud Integration Context

**Trách nhiệm:**

- Discovery resource.
- Đọc trạng thái.
- Pricing.
- Deploy/teardown.
- Logs.
- Mapping resource với node.

AWS và MiniStack dùng chung port, khác nhau ở adapter/configuration.

### 6.6 Simulation Context

**Trách nhiệm:**

- Xây simulation graph.
- Chạy deterministic simulation.
- Tính latency, failure, throughput, queue và trace.
- Chạy hybrid operation với MiniStack khi được bật.

Simulation thuần local phải không cần AWS credential.

### 6.7 Infrastructure as Code Context

**Trách nhiệm:**

- Map node sang Terraform resource.
- Sinh `main.tf`, `variables.tf`, `outputs.tf`.
- Sinh plan metadata.
- Validate mapping.
- Đánh dấu phần chưa hỗ trợ.

AI có thể nâng chất lượng output, nhưng static generator phải có baseline độc lập.

### 6.8 Versioning/History Context

**Trách nhiệm:**

- Snapshot.
- Command history.
- Undo/redo.
- Compare.
- Restore.
- Audit metadata.

Không nên dùng event sourcing đầy đủ trong MVP; dùng snapshot + command log có giới hạn là đủ.

### 6.9 Sync/Collaboration Context

**Trách nhiệm:**

- Export/import backup.
- Outbox cho cloud sync.
- Conflict detection.
- Realtime collaboration trong phase sau.

Local project vẫn phải hoạt động khi context này bị tắt.

### 6.10 MCP/Agent Context

**Trách nhiệm:**

- Expose tool schema.
- Tạo session.
- Đọc model.
- Apply command.
- Validate.
- Simulate.
- Export.
- Request approval trước hành động nguy hiểm.

MCP không được bypass application policies.

---

## 7. Canonical Architecture Model

### 7.1 Nguyên tắc

Canonical model phải:

- Có stable ID.
- Serializable thành JSON.
- Có version schema.
- Không phụ thuộc Draw.io hoặc React Flow.
- Hỗ trợ node không phải cloud resource.
- Có thể biểu diễn cả sơ đồ khái niệm và resource thực tế.
- Có extension/opaque data cho provider-specific fields.

### 7.2 Mô hình khái niệm

```text
ArchitectureDocument
├── meta
├── pages[]
│   ├── topology
│   │   ├── containers[]
│   │   ├── nodes[]
│   │   ├── edges[]
│   │   └── annotations[]
│   ├── layout_overrides
│   └── projections.drawio (opaque/fidelity data)
├── profiles (iac/pricing/simulation/ministack input only)
├── extensions (namespaced)
└── schema_version/spec_revision
```

### 7.3 Rust domain model minh họa

```rust
pub struct ArchitectureDocument {
    pub id: DocumentId,
    pub schema_version: u32,
    pub name: String,
    pub pages: Vec<ArchitecturePage>,
    pub cloud_bindings: Vec<CloudBinding>,
    pub simulation_profiles: Vec<SimulationProfile>,
}

pub struct ArchitecturePage {
    pub id: PageId,
    pub name: String,
    pub topology: Topology,
    pub layout_overrides: LayoutOverrides,
    pub projections: PageProjections,
}

pub struct ArchitectureNode {
    pub id: NodeId,
    pub kind: NodeKind,
    pub label: String,
    pub properties: PropertyBag,
    pub provider_binding: Option<ProviderResourceRef>,
    pub opaque_extensions: Vec<OpaqueExtension>,
}

// Position, size, waypoint and visual state belong only to LayoutOverrides.
// Raw Draw.io data belongs to PageProjections; neither is canonical topology.

pub struct ArchitectureEdge {
    pub id: EdgeId,
    pub from: NodeId,
    pub to: NodeId,
    pub relation: RelationKind,
    pub label: Option<String>,
    pub properties: PropertyBag,
}

pub enum CanvasProjection {
    Drawio {
        raw_xml: Option<String>,
        projection_version: u32,
    },
    Other,
}
```

Mô hình trên là khung đề xuất; tên type và field có thể thay đổi khi viết code.

### 7.4 Node kind

Nên hỗ trợ tối thiểu:

```text
Concept
System
Service
Database
Queue
EventBus
User
ExternalSystem
CloudResource
Container
Function
Gateway
Group
Annotation
```

### 7.5 Cloud binding

Một node khái niệm có thể được gắn với resource thực tế:

```text
Node: Order API
    └── CloudBinding
        provider: aws
        resource_type: api_gateway
        resource_id: arn:...
        environment: staging
        discovered_at: timestamp
```

Không nên biến mọi node thành cloud resource. Sơ đồ phải hỗ trợ cả abstraction level cao.

### 7.6 Raw XML và lossless round-trip

Draw.io có thể chứa shape, style hoặc plugin-specific data mà canonical model chưa hiểu. Vì vậy mỗi page nên lưu:

1. Canonical normalized model.
2. Raw Draw.io XML gần nhất.
3. Projection metadata.
4. Cảnh báo khi conversion có thể làm mất thông tin.

Nếu người dùng chỉ chỉnh một node đã nhận diện, converter có thể cập nhật có chọn lọc. Nếu không chắc chắn, phải yêu cầu người dùng xác nhận trước khi ghi đè raw XML.

---

## 8. Hexagonal/Clean Architecture

### 8.1 Các vòng phụ thuộc

```text
┌─────────────────────────────────────────────┐
│ Infrastructure                              │
│ Axum, SQLite, AWS SDK, HTTP, filesystem     │
├─────────────────────────────────────────────┤
│ Outbound/Inbound Adapters                   │
│ Routes, MCP, DTO, repositories, providers   │
├─────────────────────────────────────────────┤
│ Application                                 │
│ Use cases, policies, ports, orchestration   │
├─────────────────────────────────────────────┤
│ Domain                                      │
│ Entities, value objects, commands, rules    │
└─────────────────────────────────────────────┘
```

Dependency chỉ hướng vào trong:

```text
Infrastructure -> Adapters -> Application -> Domain
```

`Domain` không import các crate framework.

### 8.2 Domain layer

Nên chứa:

- Entity.
- Value object.
- Domain command.
- Domain event nếu cần.
- Invariant.
- Validation rule.
- Error nghiệp vụ.

Ví dụ invariant:

- Edge chỉ được trỏ tới node tồn tại.
- Node ID không trùng trong một page.
- Không cho phép edge tự trỏ nếu relation không hỗ trợ self-loop.
- Cloud binding phải có provider và resource reference hợp lệ.
- Terraform mapping chưa hỗ trợ phải được đánh dấu, không được âm thầm bỏ qua.

### 8.3 Application layer

Nên chứa use case:

```text
CreateProject
OpenProject
ApplyDiagramCommand
PreviewAiChanges
CommitAiChanges
RestoreVersion
ImportDrawio
ExportDrawio
GenerateTerraform
DiscoverCloudResources
SimulateArchitecture
DeployToMiniStack
RequestCloudDeploymentApproval
```

Use case điều phối port nhưng không biết HTTP hoặc SQL.

### 8.4 Adapter vào

Các adapter vào:

- Axum HTTP routes.
- WebSocket/SSE handler.
- MCP tool handler.
- CLI command.
- Desktop bridge.

Adapter vào chỉ làm:

1. Parse request.
2. Xác thực session/policy.
3. Gọi use case.
4. Map result sang DTO/stream.

### 8.5 Adapter ra

Các adapter ra:

- SQLite repository.
- Filesystem repository.
- AWS SDK adapter.
- MiniStack adapter.
- AI provider adapter.
- Draw.io converter.
- Terraform writer.
- URL fetcher.
- OS keyring.
- Cloud sync adapter.

---

## 9. Ports đề xuất

### 9.1 Persistence ports

```rust
#[async_trait::async_trait]
pub trait DocumentRepository: Send + Sync {
    async fn get(&self, id: DocumentId) -> Result<Option<ArchitectureDocument>, RepositoryError>;
    async fn save(&self, document: &ArchitectureDocument) -> Result<(), RepositoryError>;
}

#[async_trait::async_trait]
pub trait VersionRepository: Send + Sync {
    async fn append(&self, version: DocumentVersion) -> Result<(), RepositoryError>;
    async fn list(&self, document_id: DocumentId) -> Result<Vec<DocumentVersion>, RepositoryError>;
}
```

### 9.2 AI ports

```rust
#[async_trait::async_trait]
pub trait AiProviderPort: Send + Sync {
    async fn complete(
        &self,
        request: AiRequest,
    ) -> Result<AiResponse, AiProviderError>;
}
```

AI response nên là structured command:

```rust
pub struct AiResponse {
    pub text: Option<String>,
    pub commands: Vec<DiagramCommand>,
    pub usage: TokenUsage,
    pub finish_reason: FinishReason,
}
```

### 9.3 Cloud ports

Tách nhỏ theo Interface Segregation:

```rust
#[async_trait::async_trait]
pub trait CloudDiscoveryPort: Send + Sync {
    async fn discover(&self, request: DiscoveryRequest) -> Result<DiscoveryResult, CloudError>;
}

#[async_trait::async_trait]
pub trait CloudDeploymentPort: Send + Sync {
    async fn deploy(&self, request: DeploymentRequest) -> Result<DeploymentResult, CloudError>;
    async fn destroy(&self, request: DestroyRequest) -> Result<DestroyResult, CloudError>;
}

#[async_trait::async_trait]
pub trait CloudPricingPort: Send + Sync {
    async fn estimate(&self, request: PricingRequest) -> Result<PricingResult, CloudError>;
}

#[async_trait::async_trait]
pub trait CloudLogsPort: Send + Sync {
    async fn query(&self, request: LogQuery) -> Result<LogResult, CloudError>;
}
```

AWS và MiniStack có thể cùng triển khai các port này ở mức khả năng thực sự hỗ trợ.

### 9.4 Conversion ports

```rust
pub trait DrawioCodec: Send + Sync {
    fn import(&self, xml: &str) -> Result<ImportResult, DiagramCodecError>;
    fn export(&self, document: &ArchitectureDocument) -> Result<String, DiagramCodecError>;
}

pub trait TerraformGenerator: Send + Sync {
    fn generate(&self, document: &ArchitectureDocument) -> Result<TerraformBundle, IacError>;
}
```

### 9.5 Security ports

```rust
#[async_trait::async_trait]
pub trait SecretStore: Send + Sync {
    async fn get(&self, key: SecretKey) -> Result<Option<SecretValue>, SecretError>;
    async fn put(&self, key: SecretKey, value: SecretValue) -> Result<(), SecretError>;
}

pub trait PolicyPort: Send + Sync {
    fn authorize(&self, action: Action, context: &ActionContext) -> AuthorizationDecision;
}
```

---

## 10. Cấu trúc repository Rust đề xuất

> **Chuẩn hóa tên:** Cây thư mục dưới đây là target cũ của bản nháp. Khi triển khai repository thật, dùng tên chính thức `prompt2aws-*` và `p2a-*` theo `.agents/AGENTS.md`; không tạo `prompt2aws-*`.

Khuyến nghị dùng Cargo workspace. Đây vẫn là một modular monolith về mặt nghiệp vụ; việc tách crate giúp compiler hỗ trợ ranh giới module.

```text
prompt2aws/
├── Cargo.toml
├── Cargo.lock
├── README.md
├── LICENSE
├── docs/
│   ├── architecture.md
│   ├── adr/
│   ├── api/
│   └── threat-model.md
├── apps/
│   ├── prompt2aws-server/
│   │   └── src/main.rs
│   ├── prompt2aws-mcp/
│   │   └── src/main.rs
│   └── prompt2aws-cli/
│       └── src/main.rs
├── crates/
│   ├── domain/
│   │   └── src/
│   │       ├── architecture.rs
│   │       ├── diagram.rs
│   │       ├── commands.rs
│   │       ├── versions.rs
│   │       ├── simulation.rs
│   │       └── errors.rs
│   ├── application/
│   │   └── src/
│   │       ├── use_cases/
│   │       ├── policies/
│   │       └── services/
│   ├── ports/
│   │   └── src/
│   │       ├── persistence.rs
│   │       ├── ai.rs
│   │       ├── cloud.rs
│   │       ├── canvas.rs
│   │       ├── iac.rs
│   │       └── security.rs
│   ├── adapters-ai/
│   │   └── src/
│   │       ├── openai.rs
│   │       ├── gemini.rs
│   │       ├── bedrock.rs
│   │       └── ollama.rs
│   ├── adapters-cloud/
│   │   └── src/
│   │       ├── aws.rs
│   │       ├── ministack.rs
│   │       └── mock.rs
│   ├── adapters-diagram/
│   │   └── src/
│   │       ├── drawio.rs
│   │       ├── mermaid.rs
│   │       └── react_flow.rs
│   ├── adapters-iac/
│   │   └── src/
│   │       └── terraform.rs
│   ├── adapters-persistence/
│   │   └── src/
│   │       ├── sqlite.rs
│   │       ├── filesystem.rs
│   │       └── migrations/
│   ├── adapters-security/
│   │   └── src/
│   │       ├── keyring.rs
│   │       ├── local_auth.rs
│   │       └── redaction.rs
│   ├── interface-http/
│   │   └── src/
│   │       ├── routes/
│   │       ├── dto/
│   │       ├── sse.rs
│   │       └── websocket.rs
│   ├── interface-mcp/
│   │   └── src/
│   │       ├── tools.rs
│   │       ├── resources.rs
│   │       └── session.rs
│   └── infrastructure/
│       └── src/
│           ├── config.rs
│           ├── container.rs
│           ├── logging.rs
│           └── runtime.rs
├── frontend/
│   ├── web/
│   └── drawio-bridge/
├── migrations/
├── fixtures/
├── tests/
│   ├── contract/
│   ├── integration/
│   └── e2e/
├── docker/
│   ├── Dockerfile
│   └── compose.local.yml
└── scripts/
```

### 10.1 Vì sao dùng nhiều crate nhưng vẫn là modular monolith?

Các crate trên không nhất thiết chạy thành các service riêng. Có thể build thành:

```text
prompt2aws-server
    ├── domain crate
    ├── application crate
    ├── ports crate
    ├── adapter crates
    └── infrastructure crate
```

Chỉ có `prompt2aws-mcp` là binary companion riêng vì MCP client thường khởi chạy process qua stdio. Hai binary dùng chung domain/application/ports.

---

## 11. Lựa chọn frontend

### 11.1 Khuyến nghị cho MVP: React/TypeScript + Rust backend

Đây là lựa chọn khuyến nghị.

```text
React/TypeScript
├── Workspace UI
├── Draw.io iframe
├── postMessage bridge
├── Chat streaming UI
└── Canvas interaction
        |
        | HTTP/SSE/WebSocket
        v
Rust/Axum
├── Domain
├── Use cases
├── Persistence
├── AI
├── AWS/MiniStack
└── Simulation/IaC
```

Lý do:

- Draw.io tích hợp tự nhiên với JavaScript/iframe.
- Có thể tái sử dụng ý tưởng từ next-ai-draw-io.
- UI component và streaming ecosystem trưởng thành.
- Rust vẫn kiểm soát domain và backend.
- Giảm rủi ro kỹ thuật so với viết lại toàn bộ canvas bằng WebAssembly.

### 11.2 Phương án toàn Rust

Có thể dùng Leptos hoặc Dioxus cho UI, nhưng vẫn cần JavaScript bridge cho:

- iframe Draw.io.
- `postMessage`.
- Một số thao tác export và browser API.

Phương án này chỉ nên chọn nếu mục tiêu chính là giảm TypeScript hoặc xây UI không phụ thuộc Draw.io.

### 11.3 Desktop

Có hai hướng:

1. **Tauri + Rust server/frontend:** phù hợp khi muốn footprint nhỏ và tận dụng Rust.
2. **Electron:** phù hợp nếu cần tái sử dụng nhiều code UI JavaScript hiện có.

Khuyến nghị dài hạn: Tauri. Khuyến nghị ngắn hạn khi tái sử dụng frontend nhiều: Electron hoặc chạy browser local.

---

## 12. Luồng dữ liệu chính

### 12.1 Người dùng chat để tạo architecture

```mermaid
sequenceDiagram
    participant U as Người dùng
    participant F as Frontend
    participant A as Rust API
    participant UC as Generate Use Case
    participant AI as AI Adapter
    participant D as Domain Validator
    participant S as SQLite

    U->>F: Nhập prompt
    F->>A: POST /api/documents/{id}/ai/commands
    A->>UC: Generate commands
    UC->>AI: Gửi context đã redact
    AI-->>UC: Structured commands
    UC->>D: Validate commands
    D-->>UC: Preview result
    UC-->>A: Preview + warnings
    A-->>F: Stream preview
    U->>F: Approve commit
    F->>A: POST commit
    A->>UC: Apply commands
    UC->>D: Validate invariant
    UC->>S: Save document/version
    A-->>F: Updated document
```

AI không được tự động deploy trong luồng này.

### 12.2 User chỉnh sửa Draw.io

```text
Draw.io iframe
    ↓ postMessage autosave/export
Frontend bridge
    ↓ XML + operation metadata
Rust API
    ↓ DrawioCodec
Canonical model + raw XML
    ↓ validate
Version repository + SQLite
    ↓
Frontend cập nhật trạng thái saved
```

Nếu parser không hiểu một phần XML, hệ thống giữ `raw_xml` và báo warning thay vì âm thầm loại bỏ phần đó.

### 12.3 AWS discovery

```text
User chọn account/region
    ↓
Policy kiểm tra quyền
    ↓
CloudDiscoveryUseCase
    ↓
AwsCloudAdapter hoặc MiniStackAdapter
    ↓
Resource DTO
    ↓
Mapping/normalization
    ↓
CloudBinding + nodes/edges preview
    ↓
User approve import
    ↓
Commit vào document
```

Discovery nên là preview trước, không tự động ghi đè document đang mở.

### 12.4 Simulation

```text
Canonical Architecture Model
    ↓
Simulation graph builder
    ↓
Validation topology
    ↓
Deterministic simulation engine
    ↓
Metrics, trace, errors
    ↓
SimulationRun persisted locally
```

Hybrid MiniStack execution chỉ bật ở adapter riêng và phải có timeout, resource limit, cleanup policy.

### 12.5 Terraform

```text
Canonical model
    ↓
Static Terraform mapper
    ↓
Terraform baseline
    ↓
Optional provider documentation context
    ↓
Optional AI enhancement
    ↓
HCL parse/validation
    ↓
Export bundle + warnings
```

Không gọi `terraform apply` mặc định. Nếu sau này hỗ trợ apply, phải có approval riêng và execution sandbox.

---

## 13. Local-first persistence

### 13.1 Storage chính

Khuyến nghị:

- SQLite làm metadata và canonical document store.
- File system lưu asset lớn, raw export và attachment.
- SQLite bật WAL mode.
- Mỗi project có ID ổn định.

Ví dụ layout:

```text
~/.prompt2aws/
├── config.toml
├── projects/
│   └── {project-id}/
│       ├── project.db
│       ├── assets/
│       ├── exports/
│       ├── attachments/
│       └── logs/
├── cache/
└── backups/
```

Đường dẫn thực tế nên cấu hình được và không hard-code trong domain.

### 13.2 Bảng đề xuất

```text
projects
documents
pages
nodes
edges
projection_artifacts
cloud_bindings
simulation_profiles
simulation_runs
document_versions
command_log
attachments
sync_outbox
audit_events
provider_configs
```

Không cần tạo mọi bảng ngay trong MVP. Có thể bắt đầu với:

```text
projects
documents
versions
attachments
```

Sau đó chuẩn hóa nodes/edges khi query graph trở thành nhu cầu rõ ràng.

### 13.3 Snapshot và command log

MVP nên lưu:

- Snapshot canonical document sau mỗi commit.
- Command log cho các thay đổi gần đây.
- Version metadata: actor, source, timestamp, prompt/tool ID, warnings.

Không nên triển khai event sourcing đầy đủ ngay từ đầu vì chi phí replay/migration cao hơn lợi ích trong giai đoạn đầu.

### 13.4 Offline queue

Mỗi thao tác online có thể có trạng thái:

```text
queued
running
succeeded
failed
retryable
requires_approval
```

Ví dụ:

- Cloud discovery chờ mạng.
- Google Drive sync chờ token.
- AI request retry khi provider tạm thời lỗi.
- Deploy không được tự retry nếu có nguy cơ tạo resource trùng.

### 13.5 Cloud sync

Cloud sync chỉ đồng bộ:

- Project snapshot.
- Version metadata.
- Attachment được chọn.

Không đồng bộ secret cloud vào file backup mặc định. Conflict resolver phải hiển thị diff trước khi merge.

---

## 14. AI architecture

### 14.1 Provider abstraction

Mỗi provider triển khai `AiProviderPort`:

```text
OpenAIAdapter
GeminiAdapter
BedrockAdapter
OllamaAdapter
OpenAICompatibleAdapter
MockAiAdapter
```

### 14.2 Model routing

Application có `ModelRouter` quyết định:

- Provider.
- Model.
- Context window.
- Có hỗ trợ tool call hay không.
- Có hỗ trợ vision hay không.
- Có được phép gửi dữ liệu cloud hay không.

### 14.3 Context layers

Prompt context nên chia thành:

```text
System policy
    ↓
Domain instructions
    ↓
Document summary
    ↓
Selected nodes/edges
    ↓
User request
    ↓
Optional provider documentation
```

Không gửi toàn bộ raw credential hoặc file không liên quan.

### 14.4 Structured tool contract

MVP nên có các command:

```text
display_diagram
edit_diagram
append_diagram
set_node_property
connect_nodes
remove_elements
explain_architecture
suggest_cloud_mapping
```

Các command cần approval:

```text
deploy_cloud_resources
destroy_cloud_resources
write_external_file
sync_to_remote
```

### 14.5 AI validation pipeline

```text
LLM output
    ↓ parse JSON/schema
Command validator
    ↓ graph invariant validator
Policy validator
    ↓ preview
Human approval nếu cần
    ↓ commit
Version repository
```

Nếu AI output không hợp lệ:

1. Không commit.
2. Hiển thị lỗi có cấu trúc.
3. Retry giới hạn.
4. Fallback sang static/manual workflow.

---

## 15. Draw.io integration

### 15.1 Frontend bridge

Frontend quản lý iframe và gửi/nhận message:

```text
Frontend -> Draw.io: init, configure, load, export
Draw.io -> Frontend: autosave, export, selection, ready
```

Bridge nên có:

- Origin validation.
- Correlation ID.
- Timeout.
- Message schema version.
- Không nhận arbitrary command từ origin không tin cậy.

### 15.2 Rust DrawioCodec

Codec có nhiệm vụ:

- Parse phần XML cần thiết.
- Map cell/shape/edge sang canonical node/edge.
- Giữ style và custom data.
- Export canonical model về XML.
- Tạo warning khi mapping không đầy đủ.

Không nên để codec giả vờ hỗ trợ mọi XML nếu chưa có test fixture.

### 15.3 Projection strategy

Có ba chế độ:

1. **Architecture mode:** canonical model là nguồn chính; XML được render lại từ model.
2. **Diagram editing mode:** raw XML là nguồn gần nhất; hệ thống normalize các phần nhận diện được.
3. **Mixed mode:** giữ cả raw XML và normalized model, yêu cầu user resolve conflict khi hai nguồn lệch nhau.

Khuyến nghị MVP: Architecture mode + mixed fallback cho XML chưa nhận diện.

---

## 16. AWS và MiniStack

### 16.1 Một port, nhiều adapter

```text
CloudDiscoveryPort
CloudDeploymentPort
CloudPricingPort
CloudLogsPort
```

Implementation:

```text
AwsCloudAdapter
MiniStackCloudAdapter
MockCloudAdapter
```

MiniStack dùng AWS-compatible SDK nhưng endpoint, credentials và capability matrix khác AWS thật.

### 16.2 Capability matrix

Mỗi provider cần khai báo rõ:

```text
service
can_discover
can_deploy
can_destroy
can_read_logs
can_price
supports_local
requires_approval
```

Không được đánh dấu MiniStack hỗ trợ một thao tác chỉ vì AWS có thao tác đó.

### 16.3 Credentials

- Backend đọc credential từ OS keyring, environment hoặc cấu hình được mã hóa.
- Frontend chỉ nhận capability/status, không nhận secret đầy đủ.
- AWS role nên có least privilege.
- MiniStack credential mặc định chỉ dùng ở local dev.
- Credential không đưa vào AI prompt.

### 16.4 Deploy flow

```text
Diagram nodes
    ↓
Capability check
    ↓
Resource plan
    ↓
Diff + estimated cost
    ↓
User approval
    ↓
Apply with idempotency key
    ↓
Persist binding/status
    ↓
Logs + audit event
```

---

## 17. Simulation engine

### 17.1 Hai chế độ

#### Pure simulation

- Không gọi cloud.
- Deterministic khi dùng cùng seed.
- Dùng cho latency/failure/throughput ước tính.
- An toàn khi offline.

#### Hybrid emulator execution

- Gọi MiniStack cho các thao tác được hỗ trợ.
- Có timeout và concurrency limit.
- Có cleanup strategy.
- Kết quả phải gắn nhãn `observed-in-emulator`, không coi là production metric.

### 17.2 Model simulation

Mỗi node có thể có:

```text
latency distribution
failure rate
throughput limit
concurrency limit
queue behavior
cache behavior
request/response size
```

Kết quả:

```text
SimulationRun
├── run_id
├── document_version
├── seed
├── start/end time
├── metrics
├── traces
├── failures
└── execution_mode
```

### 17.3 Bảo vệ tài nguyên

- Giới hạn số request mô phỏng.
- Giới hạn thời gian chạy.
- Cancel token.
- Giới hạn memory/event count.
- Không cho AI tự đặt workload vô hạn.

---

## 18. Terraform/IaC

### 18.1 Static generator là nền tảng

Generator tĩnh phải map được:

```text
ArchitectureNode -> Terraform resource
ArchitectureEdge -> dependency/reference
Node properties -> variables/arguments
Cloud bindings -> import/reference metadata
```

### 18.2 AI enhancement

AI chỉ được:

- Gợi ý resource.
- Điền property còn thiếu.
- Giải thích warning.
- Đề xuất provider documentation.

Sau đó cần:

```text
parse HCL
validate mapping
show diff
show warnings
```

### 18.3 Export bundle

```text
terraform/
├── main.tf
├── variables.tf
├── outputs.tf
├── versions.tf
├── README.md
├── prompt2aws-plan.json
└── warnings.json
```

`prompt2aws-plan.json` ghi rõ resource nào được sinh từ node nào để trace ngược.

---

## 19. MCP và AI agent

### 19.1 Kiến trúc

```text
Claude/Cursor/Codex/VS Code
          |
          | stdio
          v
     prompt2aws-mcp
          |
          | local HTTP/WebSocket + token
          v
   prompt2aws-server
          |
          v
   Application use cases
```

`prompt2aws-mcp` không được tự ghi SQLite hoặc gọi AWS trực tiếp. Nó phải gọi application API hoặc dùng application service được chia sẻ.

### 19.2 Tool tối thiểu

```text
list_projects
open_document
get_document
get_selection
apply_diagram_commands
preview_changes
commit_changes
restore_version
validate_document
simulate_document
export_drawio
export_terraform
suggest_cloud_mapping
request_discovery
request_deployment_approval
```

### 19.3 Session và security

- Session ID random.
- Token local ngắn hạn.
- Chỉ bind loopback mặc định.
- Không mở cổng LAN nếu chưa bật rõ.
- MCP tool phải trả warning và approval requirement.
- Log actor là `mcp-agent:<client>`.

---

## 20. Security architecture

### 20.1 Threats chính

- Prompt injection từ URL/document/diagram label.
- AI tạo command nguy hiểm.
- SSRF khi fetch URL.
- Lộ AWS/API credential.
- MCP localhost abuse.
- XSS hoặc message injection qua Draw.io iframe.
- Terraform/deploy ngoài ý muốn.
- Docker socket hoặc MiniStack bị lạm dụng.
- File path traversal khi import/export.

### 20.2 Controls bắt buộc

1. Bind local server vào `127.0.0.1` mặc định.
2. CSRF/origin validation cho browser API.
3. Token cho MCP local session.
4. Allowlist cho file path và export path.
5. SSRF protection, redirect limit và body-size limit.
6. Redact secret trước khi build AI context.
7. Lưu secret trong OS keyring hoặc secret provider; không lưu plaintext localStorage.
8. Approval trước deploy/destroy/external sync.
9. Audit log cho command và external action.
10. Timeout, quota và cancellation cho AI/cloud/simulation.
11. Content Security Policy cho iframe và web UI.
12. Dependency audit và signed release khi publish binary.

### 20.3 Trust boundaries

```text
[Local trusted app]
    ├── Domain/application
    ├── Local SQLite
    └── Local Draw.io asset

[Untrusted input]
    ├── User prompt
    ├── Imported XML
    ├── URL content
    ├── AI output
    └── MCP client input

[External trust boundary]
    ├── AI provider
    ├── AWS account
    ├── Cloud sync
    └── MiniStack/Docker
```

Mọi dữ liệu đi từ boundary ngoài vào domain phải qua validation.

---

## 21. API và runtime local

### 21.1 API style

Khuyến nghị:

- REST/JSON cho command/query thông thường.
- SSE cho AI streaming và log streaming.
- WebSocket chỉ khi cần realtime canvas/collaboration.
- DTO versioned, ví dụ `/api/v1`.

Endpoint khung:

```text
GET    /api/v1/projects
POST   /api/v1/projects
GET    /api/v1/documents/{id}
POST   /api/v1/documents/{id}/commands/preview
POST   /api/v1/documents/{id}/commands/commit
POST   /api/v1/documents/{id}/ai/stream
GET    /api/v1/documents/{id}/versions
POST   /api/v1/documents/{id}/restore
POST   /api/v1/documents/{id}/simulate
POST   /api/v1/documents/{id}/terraform
POST   /api/v1/cloud/discover
POST   /api/v1/cloud/deploy/plan
POST   /api/v1/cloud/deploy/apply
```

### 21.2 Runtime mặc định

```text
Browser
    ↓ http://127.0.0.1:8080
Rust prompt2aws-server
    ├── static frontend
    ├── REST API
    ├── SSE/WebSocket
    ├── SQLite
    └── local project files
```

Port nên cấu hình được. Không nên hard-code 8080 trong domain hoặc frontend build.

### 21.3 Docker local

Docker Compose tùy chọn:

```text
prompt2aws-server
ministack
ollama (optional)
```

Không nên bắt người dùng chạy Docker để dùng tính năng diagram cơ bản.

---

## 22. Testing và quality gates

### 22.1 Domain tests

- Node/edge invariant.
- Command apply/revert.
- Version restore.
- Simulation deterministic seed.
- Terraform mapping.
- ID/schema migration.

### 22.2 Application tests

- Mock AI provider.
- Mock cloud provider.
- Approval policy.
- Offline/online state.
- Retry/idempotency.

### 22.3 Adapter contract tests

- DrawioCodec fixture round-trip.
- AWS/MiniStack capability matrix.
- SQLite repository.
- AI provider response parsing.
- MCP tool schema.

### 22.4 Integration/E2E

- Mở project và sửa diagram.
- Chat tạo node/edge, preview rồi commit.
- Undo/restore.
- Export/import Draw.io.
- Simulation offline.
- Terraform export.
- MiniStack deploy với fixture.
- MCP session điều khiển canvas.

### 22.5 Quality gates CI

```text
cargo fmt --check
cargo clippy -- -D warnings
cargo test --workspace
cargo audit
cargo deny check
frontend lint/typecheck/test
Draw.io fixture round-trip
API contract tests
security tests cho SSRF/path/origin
```

Không được coi build pass là đủ; các invariant domain và security path phải có test riêng.

---

## 23. Observability và audit

### Logs

Structured JSON log gồm:

```text
request_id
session_id
project_id
document_id
actor
use_case
provider
duration_ms
result
error_code
```

### Metrics

- AI latency/error/token usage.
- Command validation failure.
- Draw.io conversion warning.
- Simulation duration.
- Cloud discovery count/error.
- Deployment plan/apply result.
- Offline queue size.

### Audit events

Ghi tối thiểu:

```text
ai_preview_created
command_committed
version_restored
cloud_discovery_requested
deployment_approved
deployment_applied
deployment_destroyed
external_sync_started
external_sync_completed
```

Không ghi secret hoặc raw prompt nhạy cảm vào log mặc định.

---

## 24. Roadmap triển khai

### Phase 0 — Architecture spike

Mục tiêu:

- Chốt canonical model tối thiểu.
- Chốt frontend bridge.
- Chốt SQLite schema ban đầu.
- Chứng minh Rust server phục vụ frontend.
- Import/export một file Draw.io mẫu.

Kết quả bắt buộc:

```text
Một node + một edge
React UI <-> Draw.io iframe <-> Rust API <-> SQLite
```

### Phase 1 — Local diagram editor

- Project/document/page.
- Draw.io load/save.
- Canonical model.
- Version snapshot.
- Undo/restore.
- JSON/XML/SVG export.
- Offline local operation.

### Phase 2 — AI editing

- Một provider cloud.
- Một local provider tùy chọn.
- Structured commands.
- Preview/commit/revert.
- Context selection.
- Redaction và token limit.

### Phase 3 — Cloud architecture

- AWS discovery read-only.
- MiniStack discovery/deploy.
- Capability matrix.
- Cloud binding.
- Cost estimate nếu credential/provider cho phép.

### Phase 4 — Simulation và Terraform

- Pure simulation.
- Trace/metrics.
- Terraform static generator.
- HCL validation.
- Provider documentation context.

### Phase 5 — MCP và desktop

- `prompt2aws-mcp` stdio.
- Local session/token.
- Agent preview/commit.
- Tauri hoặc desktop shell.

### Phase 6 — Collaboration/sync

- Backup sync.
- Conflict diff.
- Operation log sync.
- Realtime collaboration nếu có nhu cầu thực tế.

### Phase 7 — Cloud deployment mở rộng

- AWS deploy có approval.
- Plan/apply workflow.
- IAM least privilege templates.
- Multi-user/account boundary nếu sản phẩm chuyển thành SaaS.

---

## 25. Trade-offs

### React/TypeScript frontend thay vì toàn Rust

**Ưu điểm:**

- Tích hợp Draw.io dễ hơn.
- Tái sử dụng pattern của next-ai-draw-io.
- UI ecosystem mạnh.

**Nhược điểm:**

- Hai ngôn ngữ trong repository.
- Cần duy trì TypeScript bridge.

**Quyết định:** Chọn cho MVP; Rust vẫn là ngôn ngữ của domain/backend chính.

### SQLite thay vì database server

**Ưu điểm:**

- Local-first.
- Dễ backup.
- Không cần vận hành database.

**Nhược điểm:**

- Không phù hợp ngay với multi-user realtime lớn.
- Cần thiết kế sync nếu sau này thành SaaS.

**Quyết định:** Chọn cho local product; có thể thêm PostgreSQL adapter sau.

### Canonical model thay vì lưu riêng React Flow và Draw.io XML

**Ưu điểm:**

- Không khóa vào một canvas.
- Dễ sinh Terraform/simulation.
- MCP và AI dùng chung contract.

**Nhược điểm:**

- Tốn công thiết kế converter.
- Có rủi ro mất tính năng Draw.io chưa nhận diện.

**Quyết định:** Chọn canonical model + raw XML fallback.

### Modular monolith thay vì microservices

**Ưu điểm:**

- Debug và deploy đơn giản.
- Transaction local dễ hơn.
- Phù hợp với local-first.
- Chia module vẫn rõ ràng nhờ Rust crates.

**Nhược điểm:**

- Một process có thể lớn dần.
- Một lỗi resource-heavy có thể ảnh hưởng toàn app nếu thiếu isolation.

**Quyết định:** Chọn modular monolith; dùng worker/task isolation trước khi nghĩ đến microservices.

### AI cloud và local model

**AI cloud:** chất lượng tốt hơn, cần credential/network và có rủi ro dữ liệu.

**Local model:** riêng tư và offline hơn, nhưng cần tài nguyên máy và chất lượng không đồng đều.

**Quyết định:** Provider abstraction hỗ trợ cả hai; policy mặc định phải hiển thị dữ liệu nào rời khỏi máy.

---

## 26. Các quyết định chưa chốt

Các câu hỏi sau cần chốt trước khi code production:

1. Tên sản phẩm và schema ID chính thức là gì?
2. Frontend giữ React hay thử Leptos/Dioxus?
3. Dùng Draw.io embedded bản nào và cơ chế pin asset ra sao?
4. Canonical model ưu tiên architecture graph hay general-purpose diagram?
5. Có cần full lossless Draw.io round-trip ngay MVP không?
6. SQLite lưu nodes/edges dạng normalized tables hay document JSON trước?
7. Dùng OS keyring nào trên Windows/macOS/Linux?
8. AI provider đầu tiên là Ollama, OpenAI, Gemini hay Bedrock?
9. AWS discovery read-only có cần ngay phase đầu không?
10. MiniStack có đóng gói cùng app hay do người dùng tự chạy Docker?
11. Terraform chỉ export hay có plan/apply?
12. MCP server tự khởi động Rust server hay yêu cầu app đã chạy?
13. Có cần Tauri desktop trong MVP không?
14. Cloud sync cần Google Drive hay một storage abstraction trước?
15. Collaboration realtime có phải yêu cầu bắt buộc không?
16. Nếu chuyển thành multi-user SaaS, identity/tenant boundary sẽ thiết kế từ phase nào?

### Khuyến nghị thứ tự chốt

Chốt trước:

```text
canonical model
frontend bridge
storage format
AI command contract
security boundary
```

Chưa cần chốt ngay:

```text
provider thứ hai
cloud sync provider
realtime collaboration
desktop packaging
multi-tenant identity
```

---

## 27. Definition of Done cho MVP

MVP được xem là đạt khi:

- Người dùng mở app local mà không cần cloud database.
- Tạo project và document mới.
- Mở Draw.io canvas trong frontend.
- Tạo/chỉnh sửa node và edge.
- Lưu canonical model và raw XML vào SQLite.
- Có version history và restore.
- AI có thể đề xuất command, preview và commit sau approval.
- Có ít nhất một AI provider thật và một mock provider.
- Import/export Draw.io XML có fixture test.
- Export Mermaid và Terraform cơ bản.
- Simulation offline chạy deterministic.
- Backend bind loopback và có origin/token protection.
- Secret không lưu plaintext trong localStorage.
- Có test domain, integration và security cơ bản.
- Có tài liệu recovery/backup project.

---

## 28. Kết luận

Kiến trúc phù hợp nhất cho dự án mới là:

> **Local-first Rust modular monolith, áp dụng Hexagonal/Clean Architecture và SOLID, với React/TypeScript frontend ở giai đoạn đầu, canonical architecture model làm nguồn sự thật, Draw.io/MCP/AWS/MiniStack/Terraform là các adapter hoặc projection.**

Cấu trúc này kết hợp được:

- Khả năng cloud architecture, discovery, simulation và Terraform của OpenArchFlow.
- Khả năng chat editing, Draw.io canvas, versioning, multi-provider AI và MCP của next-ai-draw-io.
- Sự an toàn của domain core độc lập framework.
- Khả năng chạy local và offline.
- Đường nâng cấp sau này sang desktop, collaboration hoặc SaaS.

Không nên bắt đầu bằng việc port nguyên hai repo sang Rust. Nên bắt đầu bằng **canonical model + command contract + local persistence + một vertical slice hoàn chỉnh**. Vertical slice đầu tiên nên là:

```text
Create project
    -> edit Draw.io
    -> normalize model
    -> preview AI command
    -> commit version
    -> save SQLite
    -> export Draw.io/Terraform
```

Đây là lát cắt nhỏ nhưng kiểm chứng được các quyết định kiến trúc quan trọng nhất trước khi thêm AWS, MiniStack, simulation và MCP.

---

## Phụ lục A — Thuật ngữ

| Thuật ngữ | Ý nghĩa |
|---|---|
| Canonical model | Mô hình kiến trúc chuẩn, không phụ thuộc canvas hay provider |
| Projection | Biểu diễn canonical model trong format khác như Draw.io XML hoặc Terraform |
| Port | Trait/interface mà application dùng để giao tiếp với bên ngoài |
| Adapter | Implementation cụ thể của port |
| Use case | Một thao tác nghiệp vụ có mục tiêu rõ ràng |
| Local-first | Chức năng cốt lõi ưu tiên chạy và lưu tại máy người dùng |
| Modular monolith | Một hệ thống deploy chính nhưng chia module có ranh giới rõ |
| Companion runtime | Process phụ như MCP server dùng chung core nhưng có entry point riêng |
| Opaque extension | Dữ liệu provider/canvas chưa hiểu nhưng vẫn phải giữ lại |

## Phụ lục B — Nhãn mức độ chắc chắn

- **Target/proposed:** quyết định kiến trúc cho dự án mới.
- **Observed/reference:** khả năng quan sát từ hai repo tham khảo.
- **Assumption:** giả định cần xác nhận trước khi triển khai.
- **Open decision:** câu hỏi chưa chốt.
