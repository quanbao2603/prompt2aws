# Đặc tả bản nháp Schema / DSL chuẩn AWS (`p2a-schema` v1, revision 1.2)

- **Phiên bản tương thích:** `schema_version: 1`; **revision đặc tả:** `1.2`.
- **Định dạng lưu trữ khuyến nghị:** YAML (`.p2a.yaml` — ưu tiên cho người đọc và Git diff) và JSON (`.p2a.json` — tương đương 1-1 cho API, MCP, WASM và AI structured output).
- **Crate sở hữu:** `crates/p2a-schema` (domain core thuần Rust, không phụ thuộc UI, mạng, SDK hay database).
- **Phạm vi:** AWS-first nhưng có profile mở rộng cho logical/general architecture; các projection Draw.io, SVG, Mermaid, Terraform và simulation không được trở thành canonical model.
- **Cơ sở tổng hợp:** Đối chiếu trực tiếp schema, persistence, edit gate và tool contract trong `next-ai-draw-io`, model/state/layout/simulation/IaC trong `OpenArchFlow`, pipeline catalog trong `aws-icons`, đồng thời tuân thủ tuyệt đối `documents/kiến trúc tổng thể.md` và `.agents/AGENTS.md`.

---

## 0. Kết quả rà soát bản nháp và phạm vi revision 1.2

Bản nháp ban đầu và revision 1.1 đã chọn đúng các bất biến quan trọng: tách topology/layout, stable ID, patch theo ID, fingerprint, opaque Draw.io và các optional slot cho cloud workbench. Revision 1.2 bổ sung hướng chảy tùy chọn ở layout override, giữ tương thích với file schema 1.1 và không thay đổi `schema_version`:

| Điểm cần chỉnh | Quyết định revision 1.2 |
|---|---|
| Schema bị mô tả quá hẹp là “100% ngữ nghĩa AWS” | Giữ AWS-first nhưng canonical model là **semantic architecture model**; AWS rules là profile/validator riêng |
| `service` bắt buộc trên mọi node | Đổi thành `catalog_ref` tùy chọn; node logical/actor/external vẫn hợp lệ nếu có `icon_ref` hoặc `kind` phù hợp |
| Slug bị coi là ID trực tiếp của `aws-icons` | Tách `catalog_ref.id`, `slug`, `category`, `asset`; giữ alias chỉ là lookup input |
| `move_node` nằm chung AI topology patch | Tách `TopologyPatch` và `LayoutPatch`; AI mặc định chỉ sinh topology patch |
| `base_fingerprint` chưa phân biệt topology/layout | Bắt buộc `base_topology_fingerprint` và `base_full_fingerprint`, kèm `document_revision` |
| Opaque chỉ lưu vài cell | Cho phép lưu projection metadata, raw page/document payload và opaque cell; không âm thầm mất dữ liệu nén/không parse được |
| Runtime simulation dễ bị trộn vào `.p2a.yaml` | File chỉ chứa profile/config; `SimulationRun` và metrics lưu ngoài document |
| Chưa có migration/validation contract rõ | Bổ sung schema identity, JSON Schema/generated contract, migration và compatibility rules |

Các phần dưới đây là **target design** cho `prompt2aws`; các repo tham khảo chỉ là evidence để chọn khả năng, không phải canonical contract của dự án.

## 1. Các bất biến thiết kế bắt buộc (Schema Invariants)

Để một định dạng duy nhất có thể phục vụ **cả vẽ/chỉnh tay (như `next-ai-draw-io`) lẫn hệ sinh thái Cloud Workbench (Terraform, Pricing, Discovery, MiniStack, Simulation như `OpenArchFlow`)** mà vẫn mở rộng được cho logical architecture, Schema v1 khóa cứng các bất biến sau:

1. **Tách tuyệt đối `topology` khỏi `layout_overrides`:**
   - `topology` chứa ngữ nghĩa kiến trúc và quan hệ; AWS là profile được kiểm tra thêm, không phải giới hạn của mọi document.
   - `layout_overrides` chứa tọa độ, kích thước, điểm bẻ dây, layer và theme do người dùng tinh chỉnh tay (AI và auto-layout **không bao giờ** tự ý ghi đè).
2. **Định danh ổn định (Stable IDs):**
   - Mọi `page`, `container`, `node`, `edge`, `annotation`, `layer` đều có `id` chuỗi ổn định (ví dụ: `vpc_main`, `lambda_gremlin`, `e_cf_s3`).
   - Không dùng chỉ số mảng (`0, 1, 2`) làm ID; ID không đổi khi thứ tự render hoặc bố cục thay đổi.
3. **Phân cấp lồng nhau tự nhiên vô hạn cấp:**
   - Khác với JSON phẳng của `OpenArchFlow`, mọi `container` và `node` đều hỗ trợ `parent` trỏ về ID của một `container` cha (`AWS Cloud → Region → VPC → AZ → Private Subnet → Component Group → Service`).
4. **Cạnh (Edge) hỗ trợ nối tới cả `node` lẫn `container`:**
   - Thực tế trên sơ đồ AWS chính chủ, một dịch vụ có thể nối trực tiếp vào một nhóm logic (ví dụ `WebUIBucket → Storage management component`). Do đó `from` và `to` chấp nhận ID của cả `node` lẫn `container`.
5. **Tách loại patch theo trách nhiệm:**
   - `TopologyPatch` chỉ sửa ngữ nghĩa (`containers`, `nodes`, `edges`, `annotations`).
   - `LayoutPatch` chỉ sửa `layout_overrides` và chỉ được phát sinh từ thao tác canvas hoặc lệnh layout tường minh.
   - AI/MCP không được dùng topology patch để ghi tọa độ hoặc waypoint.
6. **Ổ cắm mở rộng tách bạch khỏi lõi vẽ (Optional Domain Slots):**
   - Các trường cho `iac` (Terraform/CDK), `pricing`, `simulation`, `aws_ref` (Discovery/MiniStack) là **tùy chọn** (`Option<T>` trong Rust). Khi chỉ vẽ sơ đồ bằng prompt, file YAML cực kỳ gọn nhẹ; khi bật Terraform/Pricing/Simulation sau này, không cần đổi phiên bản Schema.
7. **Không lưu Secret và không lưu Runtime Metric tạm vào file kiến trúc:**
   - Schema v1 **cấm tuyệt đối** lưu API key, AWS credentials, token, session cookie, raw secret, log runtime hay metric tạm thời vào `.p2a.yaml`.
   - `simulation` trong document chỉ là profile/config đầu vào; `SimulationRun`, trace, metrics và logs phải nằm ở artifact/run store riêng, tham chiếu bằng `run_id` nếu cần.
8. **Bảo toàn dữ liệu chưa hiểu (Opaque Preservation):**
   - Khi nhập từ `.drawio` bên ngoài, phần shape/style/custom XML chưa ánh xạ được sang domain sẽ được giữ trong `projections.drawio` kèm warning rõ ràng.
   - Nếu page dùng compressed/encoded payload chưa parse được, phải giữ raw payload và metadata; không được giả định rằng chỉ lưu từng `mxCell` là đủ.
9. **Schema identity và migration rõ ràng:**
   - `schema_version` là version dữ liệu; `spec_revision` là revision tài liệu/contract.
   - Parser phải reject version tương lai, hỗ trợ migration tường minh từ version cũ và báo lỗi/warning có mã ổn định.
10. **Canonical model không khóa vào một provider:**
   - AWS service/resource reference là optional extension/profile.
   - Logical node, actor, external system hoặc custom shape được phép tồn tại mà không có AWS service slug.

---

## 2. Cấu trúc tổng thể của một tài liệu `prompt2aws`

Một file dự án `.p2a.yaml` có cấu trúc 5 tầng rõ ràng. Tầng `projections` và `extensions` không phải nguồn sự thật nghiệp vụ:

```yaml
schema_version: 1
spec_revision: "1.2"

meta:                          # Tầng 1: định danh, provenance và ngữ cảnh mặc định
  id: "proj_workload_discovery"
  title: "AWS Workload Discovery"
  description: "..."
  default_region: "us-east-1"
  aws_account_alias: "prod"    # Không lưu credential/secret
  catalog_ref:                  # Snapshot catalog đã dùng để resolve icon/rule
    catalog_id: "aws-icons"
    schema_version: 2
    content_hash: "sha256:..."
  tags: ["aws", "serverless", "discovery"]

pages:                         # Hỗ trợ đa trang; sơ đồ đơn có 1 page
  - id: "page_main"
    name: "System Architecture"
    direction: "LR"            # LR | TB | RL | BT
    profiles: ["aws"]           # Profile validator áp dụng cho page này

    topology:                  # Tầng 2: canonical semantic model
      containers: [ ... ]
      nodes: [ ... ]
      edges: [ ... ]
      annotations: [ ... ]

    layout_overrides:          # Tầng 3: thao tác canvas/lệnh layout tường minh
      layers: [ ... ]
      containers: { ... }
      nodes: { ... }
      edges: { ... }
      theme: { ... }
      # Optional local direction; parsed in revision 1.2, used by layout 2F.
      # direction: "TB"

    projections:               # Tầng 4: cache/opaque data của format bên ngoài
      drawio: { ... }

profiles:                      # Tầng 5: cấu hình semantic tùy chọn, không phải runtime result
  aws: { ... }
  iac: { ... }
  pricing: { ... }
  simulation: { ... }
  ministack: { ... }           # Chỉ non-secret: endpoint, region, enabled, capability mode

extensions:                    # Namespace mở rộng, phải có owner/schema riêng
  x-p2a-example: { ... }
```

> **Ghi chú tiện dụng cho người viết tay/CLI:** Parser có thể hỗ trợ dạng rút gọn (`topology:` trực tiếp ở cấp gốc) và chuẩn hóa nội bộ thành `pages[0]` với `id: "page_main"`. Writer chuẩn hóa lại về dạng đầy đủ. `profiles.simulation` chỉ là input/config; run, trace và metrics không được ghi vào document.

### 2.1. Serialization, validation và compatibility contract

- Rust types trong `p2a-schema` là canonical contract; JSON Schema/OpenAPI/TypeScript types nếu sinh ra chỉ là projection generated, không phải nguồn sự thật thứ hai.
- YAML là format authoring/Git diff; JSON là format API, MCP, WASM và AI wire/document exchange. Hai format phải normalize về cùng một semantic document.
- Writer phải sắp xếp entities/map key deterministic theo stable ID và không ghi các field mặc định nếu policy cho phép.
- Parser phải kiểm tra runtime schema, không cast JSON/YAML trực tiếp. Lỗi phải có code ổn định, path tới field và severity (`error`/`warning`).
- Reserved fields unknown phải bị reject hoặc warning tùy compatibility policy; extension chỉ được thêm dưới namespace `x-<owner>` và phải giữ nguyên khi round-trip.
- `schema_version` tăng khi thay đổi meaning/shape không backward-compatible. `spec_revision` phản ánh revision đặc tả; revision 1.2 bổ sung field layout optional và parser vẫn nhận file 1.1 với giá trị mặc định `None`.
- Parser phải reject `schema_version` tương lai; migration từ version cũ phải là hàm tường minh, deterministic và có test fixture.
- Numeric layout values phải finite; không chấp nhận `NaN`, `Infinity`, số âm bất hợp lệ hoặc offset ngoài range đã định nghĩa.
- Schema không chứa credential, token, cookie, secret, runtime metric hay path tuyệt đối của máy người dùng.

Luồng đọc/ghi chuẩn:

```text
YAML/JSON input
    ↓
Parse + runtime schema validation
    ↓
Migrate về internal schema hiện tại
    ↓
Domain invariant validation
    ↓
Canonicalize + fingerprint
    ↓
Application/use case
    ↓
Deterministic writer/export projection
```

---

## 3. Đặc tả chi tiết Tầng `topology` (Canonical semantic model)

### 3.1. `containers` — Khung bao phân cấp (Boundaries & Groups)

Mỗi container đại diện cho một ranh giới semantic: ranh giới hạ tầng AWS, boundary hệ thống, vùng external hoặc nhóm thành phần logic. AWS profile mới quyết định loại container nào hợp lệ trong một tài liệu cụ thể.

`ContainerKind` nên là open set ở wire format: các kind chuẩn có validator/display rule; kind chưa biết vẫn được giữ dưới dạng `custom` hoặc namespaced extension, không làm mất document.

| Trường | Kiểu | Bắt buộc | Mô tả |
| :--- | :--- | :---: | :--- |
| `id` | `string` | Có | ID ổn định duy nhất trong page (`^[a-zA-Z][a-zA-Z0-9_-]{0,63}$`). |
| `kind` | `ContainerKind` | Có | Loại khung semantic; AWS profile cung cấp rule/display mặc định cho các kind AWS. |
| `label` | `string` | Có | Tiêu đề hiển thị (vd: `"VPC"`, `"Private subnet"`, `"Data component"`). |
| `subtitle` | `string?` | Không | Thông tin phụ (vd: CIDR `"10.0.1.0/24"`, `"us-east-1a"`). |
| `parent` | `string?` | Không | ID của container cha. Bỏ trống = nằm ở cấp gốc (root). |
| `icon_ref` | `IconRef?` | Không | Override icon/group từ catalog; mặc định có thể suy từ `kind` và active profile. |
| `border_style` | `"solid" \| "dashed"?` | Không | Presentation mặc định; override chi tiết thuộc `layout_overrides`. |
| `metadata` | `Map<string, Value>?` | Không | Thuộc tính semantic có kiểu (CIDR, account ID giả danh, ghi chú kỹ thuật). |
| `iac` | `IacSlot?` | Không | Cấu hình override cho Terraform/CDK (vd: `aws_vpc`, `aws_subnet`). |
| `aws_ref` | `AwsResourceRef?` | Không | Liên kết tới tài nguyên thật khi quét từ AWS Discovery (ARN, resource ID). |

#### Danh sách `ContainerKind` chuẩn & Phạm vi AWS (`AwsScope`)

| `kind` | Phạm vi (`AwsScope`) | Cha hợp lệ điển hình (Validator kiểm tra) | Kiểu hiển thị mặc định |
| :--- | :--- | :--- | :--- |
| `aws_cloud` | `Global` | Root | Viền đen liền, icon AWS Cloud |
| `aws_account` | `Global` | Root, `aws_cloud` | Viền hồng đậm, icon AWS Account |
| `region` | `Regional` | `aws_cloud`, `aws_account` | Viền xanh dương đứt nét, icon Region |
| `vpc` | `VPC` | `aws_cloud`, `aws_account`, `region` | Viền xanh lá liền, icon VPC |
| `availability_zone` | `AZ` | `region`, `vpc` | Viền xanh dương nhạt đứt nét |
| `public_subnet` | `Subnet` | `vpc`, `availability_zone` | Nền xanh lá nhạt, icon ổ khóa mở |
| `private_subnet` | `Subnet` | `vpc`, `availability_zone` | Nền xanh dương nhạt, icon ổ khóa đóng |
| `security_group` | `Subnet` | `vpc`, `public_subnet`, `private_subnet` | Viền đỏ |
| `auto_scaling_group` | `Subnet` | `vpc`, `availability_zone`, `public_subnet`, `private_subnet` | Viền cam đứt nét, icon ASG |
| `component_group` | *Kế thừa từ cha* | Mọi container hoặc Root | Viền xám đứt nét (như *Web UI / Cost / Data component*) |
| `on_premises` | `External` | Root | Viền xám liền, icon Corporate Data Center |
| `external_zone` | `External` | Root | Khung ngoài AWS (Users, Internet, SaaS bên thứ 3) |

---

### 3.2. `nodes` — Thành phần kiến trúc, dịch vụ và tài nguyên

| Trường | Kiểu | Bắt buộc | Mô tả |
| :--- | :--- | :---: | :--- |
| `id` | `string` | Có | ID ổn định duy nhất trong page. |
| `kind` | `NodeKind` | Có | Bản chất semantic của node: `service`, `resource`, `actor`, `traffic_source`, `system`, `database`, `queue`, `external_system`, `custom`. |
| `label` | `string` | Có | Tên hiển thị chính (vd: `"Amazon S3 bucket"`). |
| `subtitle` | `string?` | Không | Dòng phụ dưới tên chính (vd: `"WebUIBucket"`, `"Gremlin Resolver"`). |
| `parent` | `string?` | Không | ID của container chứa node. Bỏ trống = nằm ở root. |
| `catalog_ref` | `CatalogRef?` | Không | Tham chiếu icon/semantic catalog; bắt buộc với AWS node khi profile `aws` yêu cầu, không bắt buộc với logical/actor/external node. |
| `icon_ref` | `IconRef?` | Không | Icon ngoài AWS catalog hoặc icon custom đã được cấp namespace. |
| `metadata` | `Map<string, Value>?` | Không | Thuộc tính semantic có kiểu; tránh nhồi mọi dữ liệu vào string map. |
| `iac` | `NodeIacSlot?` | Không | Ổ cắm Terraform/CDK (resource type, resource name, custom args). |
| `pricing` | `NodePricingSlot?` | Không | Ổ cắm ước tính chi phí (region, SKU, unit, quantity, usage profile). |
| `simulation` | `NodeSimProfile?` | Không | Profile cấu hình mô phỏng; không chứa metrics của run đã thực thi. |
| `aws_ref` | `AwsResourceRef?` | Không | Liên kết resource thật khi discovery/MiniStack (`arn`, `resource_id`, `region`, `source`). |
| `custom_data` | `Map<string, Value>?` | Không | Dữ liệu semantic mở rộng có namespace; dữ liệu XML chưa hiểu phải nằm trong `projections`, không nằm ở đây. |

#### 3.2.1. `CatalogRef` và quy ước định danh catalog

`aws-icons` cung cấp asset/catalog, không phải toàn bộ AWS semantic rule. Vì vậy Schema không dùng `service` slug đơn lẻ làm identity.

```yaml
catalog_ref:
  catalog_id: "aws-icons"
  entry_id: "service:compute:aws-lambda"
  kind: "service"                 # category | service | resource | group
  category: "compute"
  slug: "aws-lambda"
  asset: "icons/services/compute/aws-lambda.svg"
  aliases: ["lambda"]              # lookup convenience, không phải identity
  catalog_content_hash: "sha256:..."
```

Quy tắc:

- Identity ưu tiên `entry_id` ổn định theo format catalog (`service:<category>:<slug>`, `resource:<category>:<slug>`, `group:<slug>`), không dùng array index.
- `slug`, `category`, `asset`, `aliases` là metadata/lookup và có thể thay đổi khi catalog upstream được chuẩn hóa; migration phải giữ mapping cũ.
- Resource có thể có `service_entry_id` nullable. Nếu không map được resource về service, vẫn giữ asset dưới category thay vì loại bỏ.
- `aka`/acronym như `S3`, `EC2` chỉ là search alias, không được dùng làm canonical identity.
- `catalog_content_hash` và `source` dùng để trace icon/rule snapshot đã render document.
- Một `CatalogRef` có thể trỏ tới catalog ngoài AWS qua `catalog_id`/namespace; AWS profile mới quyết định entry đó có hợp lệ cho AWS node hay không.
- Khi AWS ra icon/service mới, catalog có thể nạp ngay ở fallback mode; curated AWS scope/capability rule được bổ sung độc lập sau đó.

Ví dụ AWS:

```text
service:compute:aws-lambda
service:storage:amazon-simple-storage-service
resource:general-icons:users
resource:containers:container-image
group:virtual-private-cloud-vpc
```

---

### 3.3. `edges` — Luồng dữ liệu & Quan hệ kết nối

| Trường | Kiểu | Bắt buộc | Mô tả |
| :--- | :--- | :---: | :--- |
| `id` | `string` | Có | ID ổn định duy nhất trong page. |
| `from` | `string` | Có | ID của `node` hoặc `container` nguồn. |
| `to` | `string` | Có | ID của `node` hoặc `container` đích. |
| `label` | `string?` | Không | Nhãn ngắn trên đường nối (vd: `"HTTPS"`, `"GraphQL"`, `"Triggers"`). |
| `direction` | `"one_way" \| "bidirectional" \| "none"` | Không | Mặc định `"one_way"` (`→`). Dùng `"bidirectional"` (`↔`) cho cặp như `Lambda ↔ Neptune`. |
| `relation` | `EdgeRelation?` | Không | Ngữ nghĩa kết nối phục vụ IaC & Simulation: `"traffic"`, `"data_read"`, `"data_write"`, `"event_trigger"`, `"deploy"`, `"monitoring"`, `"auth"`. |
| `style` | `EdgeSemanticStyle?` | Không | `dashed: bool`, `animated: bool` (hiệu ứng dòng chảy học từ `next-ai-draw-io`), `emphasis: "normal" \| "primary" \| "muted"`. |
| `iac_dependency` | `bool?` | Không | Gợi ý có suy luận `depends_on` khi xuất Terraform hay không (mặc định `true`). |
| `simulation_action` | `EdgeSimAction?` | Không | Ổ cắm mô phỏng (học từ `OpenArchFlow`: `type`: `"read" \| "write" \| "trigger"`, `query`, `payload_template`). |

---

### 3.4. `annotations` — Ghi chú thuyết trình (tách khỏi profile validator)

Cho phép gắn sticky notes, tiêu đề chú thích hoặc bảng chú giải trên canvas (học từ `NoteNode`/`AnnotationNode` của `OpenArchFlow`) mà **không bị AWS Validator báo lỗi là dịch vụ không tồn tại**:

- `id`, `kind`: `"note" | "callout" | "legend"`.
- `text`, `attach_to?: string`, `parent?: string`.
- Annotation là semantic presentation content; tọa độ/kích thước của nó vẫn nằm trong `layout_overrides.annotations` nếu cần.

---

## 4. Đặc tả chi tiết Tầng `layout_overrides` & `projections`

Đây là tầng **chỉ do thao tác kéo thả của người dùng (hoặc lệnh bố cục tường minh) ghi vào**. Khi AI chỉnh sửa `topology`, tầng này được **giữ nguyên toàn bộ** với mọi ID còn tồn tại.

Trong revision 1.2, `layout_overrides.containers[id].direction` là tùy chọn để chuẩn bị hướng cục bộ cho layout engine 2F. Layout engine 2B phải bỏ qua field này và dùng `pages[].direction`; parser/round-trip vẫn phải bảo toàn giá trị.

```yaml
layout_overrides:
  layers:
    - id: "layer_default"
      name: "Architecture"
      visible: true
      locked: false

  # Ghi đè tọa độ & kích thước cho từng container đã chỉnh tay
  containers:
    vpc:
      x: 520
      y: 240
      w: 360
      h: 420
      pinned: true             # true = auto-layout không được tự dịch chuyển
      locked: false            # khóa kéo thả trên Canvas (học từ FrameNode của OpenArchFlow)
      direction: "TB"          # tùy chọn revision 1.2; layout 2B bỏ qua, 2F sử dụng
      layer_id: "layer_default"

  # Ghi đè tọa độ cho từng node đã ghim tay
  nodes:
    appsync:
      x: 380
      y: 320
      pinned: true
      label_position: "bottom" # bottom | right | top | left
      layer_id: "layer_default"

  # Ghi đè đường đi & cổng nối cho từng cạnh đã bẻ dây thủ công
  edges:
    e_athena_results:
      source_port: { side: "bottom", offset: 0.5 }   # offset trong [0.0, 1.0]
      target_port: { side: "bottom", offset: 0.5 }
      waypoints:
        - { x: 950, y: 215 }
        - { x: 560, y: 215 }
      label_offset: { x: 0, y: -12 }
      color: "#545B64"

  # Cài đặt hiển thị toàn trang (học từ EdgeSettings của OpenArchFlow & minimalStyle của next-ai-draw-io)
  theme:
    preset: "aws_official"     # aws_official | minimal_bw | dark
    edge_routing: "orthogonal" # orthogonal | smooth_step | bezier | straight
    node_display: "icon"       # icon (chuẩn AWS) | card (kiểu OpenArchFlow)
```

### 4.0. Hợp đồng hệ tọa độ, lượng tử hóa và ngữ nghĩa override (revision 1.2)

- **Hệ tọa độ tuyệt đối của page:** Mọi `x, y` trong `layout_overrides` là tọa độ tuyệt đối trong không gian page (đơn vị px logic), không dịch gốc tọa độ tự động khi người dùng kéo phần tử sang giá trị âm.
  - Với **node**: `(x, y)` là góc trên-trái của thân icon (`body_rect`) hoặc thân card; `label_rect` tính tương đối theo `body_rect` và `label_position`.
  - Với **container**: `(x, y)` là góc trên-trái của viền ngoài (`outer_rect`).
  - Với **edge**: `waypoints` là tọa độ tuyệt đối; `label_offset` là vector dịch `(dx, dy)` cộng thêm vào vị trí nhãn tự động.
- **Lượng tử hóa tất định `f64 → i32`:** Layout engine tính toàn bộ hình học trên `i32`. Khi đọc `f64` từ `layout_overrides`, engine kiểm tra số hữu hạn (`LAYOUT_NON_FINITE_NUMBER`), kiểm tra miền `|v| ≤ coord_bound` (`LAYOUT_PIN_OUT_OF_RANGE`), và làm tròn bằng `f64::round_ties_even()` (chuẩn IEEE 754, tất định trên native và WASM). `PortAnchor.offset ∈ [0.0, 1.0]` được quy đổi sang phần nghìn `0..=1000`.
- **Ngữ nghĩa trường container:**
  - `w, h`: kích thước **tối thiểu** của `outer_rect`; container tự nới nếu nội dung cần lớn hơn và phát cảnh báo `LAYOUT_PINNED_SIZE_GROWN`.
  - `locked`: trạng thái khóa thao tác kéo thả trên UI/Canvas; layout engine bỏ qua.
  - `collapsed`: khi `true`, container co về khối thu gọn (`w = max(header_min_w, override_w, 160)`, `h = header_height + 16`), mọi hậu duệ đưa vào `hidden_ids`, các cạnh nối ra/vào hậu duệ được nâng lên container này.
  - `layers[*].visible` và `*.layer_id`: chỉ phục vụ hiển thị/render, không làm thay đổi hình học.
  - `direction`: trường tùy chọn revision 1.2; parser và round-trip bảo toàn, `fingerprint_topology` không đổi khi thay đổi field này.

### 4.1. Khối `projections` (Bảo toàn dữ liệu ngoài khi Import/Export)

Projection là dữ liệu phụ trợ/cache để giữ fidelity của format ngoài; không được dùng làm nguồn semantic truth. Khi nhập file `.drawio` có shape vẽ tay, hình ảnh tùy biến, thuộc tính XML chưa ánh xạ hoặc payload compressed chưa parse được:

```yaml
projections:
  drawio:
    format: "drawio-mxfile"
    source_version: "24.x"
    projection_schema_version: 1
    source_fingerprint: "sha256:..."
    compression: "plain_xml"       # plain_xml | deflate_base64 | unknown
    warnings:
      - code: "OPAQUE_SHAPE_PRESERVED"
        severity: "warning"
        cell_id: "custom_banner_99"
        message: "Shape tùy biến được bảo toàn nguyên bản khi xuất lại .drawio."
    opaque_cells:
      - cell_id: "custom_banner_99"
        parent_cell_id: "1"
        raw_xml: "<mxCell id=\"custom_banner_99\" .../>"
    opaque_pages:
      - page_id: "page_main"
        raw_payload: null
        encoding: null
        reason: null
```

Quy tắc import/export:

1. Normalize/fingerprint phải bỏ qua khác biệt serialization vô nghĩa của Draw.io nhưng không bỏ qua thay đổi nội dung người dùng.
2. Không fingerprint bằng byte string thô nếu Draw.io có thể đổi thứ tự attribute, whitespace, default geometry hoặc wrapper metadata.
3. Nếu không parse được page, giữ `raw_payload` + encoding + warning; không tự chuyển thành document rỗng.
4. Export phải báo `lossless`, `lossy` hoặc `opaque-preserved` để người dùng biết mức độ bảo toàn.
5. Opaque cell không được dùng làm node semantic nếu chưa qua explicit mapping.

---

## 5. Giao thức Patch/Diff tăng tiến & Edit Gate (Học từ `next-ai-draw-io`)

Thay vì bắt AI in lại 100% file kiến trúc mỗi lần sửa (nhược điểm của `OpenArchFlow`), mọi thao tác chỉnh sửa từ AI, CLI, MCP hoặc canvas đều đi qua patch nguyên tử (all-or-nothing). Tuy nhiên patch được tách thành **hai loại không được trộn lẫn**:

- `TopologyPatch`: sửa semantic model.
- `LayoutPatch`: sửa tọa độ/kích thước/waypoint/layer/theme.

AI mặc định chỉ được sinh `TopologyPatch`. `LayoutPatch` chỉ do canvas hoặc lệnh layout tường minh tạo ra.

### 5.1. Cấu trúc `TopologyPatch`

```yaml
patch_kind: "topology"
patch_version: 1
document_revision: 42
target_page_id: "page_main"
base_topology_fingerprint: "sha256:9f84c2..."
base_full_fingerprint: "sha256:7a1f..."       # dùng khi cần strict full-document gate
summary: "Thêm Amazon ElastiCache làm tầng cache trước Amazon Neptune"
source:
  actor: "ai"
  provider: "ollama"
  request_id: "req_123"

operations:
  - op: "add_node"
    node:
      id: "redis_cache"
      kind: "service"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:databases:amazon-elasticache"
        kind: "service"
        category: "databases"
        slug: "amazon-elasticache"
        asset: "icons/services/databases/amazon-elasticache.svg"
      label: "Amazon ElastiCache"
      subtitle: "Redis Cache"
      parent: "data_comp"

  - op: "add_edge"
    edge:
      id: "e_gremlin_redis"
      from: "gremlin_fn"
      to: "redis_cache"
      direction: "bidirectional"
      relation: "data_read"

  - op: "update_node"
    id: "neptune"
    changes:
      subtitle: "Primary Graph DB"

  - op: "delete_node"
    id: "old_node_id"
    cascade: false                      # Có con/cạnh liên quan -> requires_approval
```

`TopologyPatch` không được chứa `x`, `y`, `w`, `h`, `waypoints`, `source_port`, `target_port`, pixel offset hoặc raw Draw.io XML.

### 5.2. Cấu trúc `LayoutPatch`

```yaml
patch_kind: "layout"
patch_version: 1
document_revision: 42
target_page_id: "page_main"
base_full_fingerprint: "sha256:7a1f..."
source:
  actor: "canvas"
  request_id: "drag_123"
operations:
  - op: "pin_node"
    id: "redis_cache"
    position: { x: 640, y: 320 }
    size: { w: 160, h: 72 }
  - op: "set_edge_route"
    id: "e_gremlin_redis"
    source_port: { side: "right", offset: 0.5 }
    target_port: { side: "left", offset: 0.5 }
    waypoints: []
```

`LayoutPatch` không được đổi `service`, `kind`, `parent`, relation hoặc cloud binding. Nếu thao tác người dùng làm thay đổi semantic model, phải phát sinh `TopologyPatch` riêng.

### 5.3. Luật vận hành của Structural Fingerprint (Edit Gate)

- `p2a-schema` cung cấp hàm thuần:

```text
canonicalize(document) -> CanonicalBytes
fingerprint_topology(document) -> Sha256Hex
fingerprint_layout(document) -> Sha256Hex
fingerprint_full(document) -> Sha256Hex
```

- Canonicalization phải:
  - Chuẩn hóa thứ tự thực thể theo `id`.
  - Chuẩn hóa map key.
  - Không phụ thuộc thứ tự dòng, whitespace YAML/JSON hoặc thứ tự attribute serialization.
  - Không đưa runtime metrics, timestamp save hoặc cache metadata vào topology fingerprint.
- `topology_fingerprint`: `containers`, `nodes`, `edges`, `annotations` và semantic extensions đã được chuẩn hóa.
- `layout_fingerprint`: `layout_overrides`.
- `full_fingerprint`: topology + layout + projection identity cần thiết.
- `document_revision` là số tăng đơn điệu sau mỗi commit semantic hoặc layout; không dùng timestamp làm revision.

**Cơ chế chống xung đột:**

- Nếu người dùng chỉ kéo thả (`layout_fingerprint` đổi, `topology_fingerprint` không đổi) trong lúc AI tạo topology patch, patch có thể áp dụng an toàn và giữ nguyên layout mới.
- Nếu topology đổi so với `base_topology_fingerprint`, Edit Gate chặn ghi đè âm thầm và trả `conflict` kèm diff preview để chọn `rebase`, `merge` hoặc `cancel`.
- Layout patch phải khớp `base_full_fingerprint` hoặc có policy merge riêng; không được áp dụng tọa độ cũ lên topology mới nếu node/container đã đổi.
- Mọi patch apply là atomic: một operation lỗi thì không operation nào được commit.

---

## 6. AI Wire Format (Tối ưu token khi gửi cho LLM)

Khi giao tiếp với LLM (`p2a-ai` hoặc MCP), hệ thống **không gửi** `layout_overrides`, raw `projections`, secret hoặc runtime metrics. Payload gửi cho AI chỉ gồm:

1. `wire_version` và `request_id`.
2. `document_id`, `page_id` và `document_revision`.
3. `topology` rút gọn của trang đang xem (`containers`, `nodes`, `edges`).
4. `selection`: danh sách ID các node/container/edge người dùng đang chọn trên Canvas.
5. `catalog_hints`: `entry_id`, tên, slug, alias và capability liên quan từ `p2a-catalog`.
6. `validation_errors`: lỗi có cấu trúc từ `p2a-validator`, chỉ dùng trong self-healing.
7. `allowed_operations` và policy để model biết giới hạn.

AI response phải chứa `patch_kind: topology` và structured operations. Nếu provider trả XML, tọa độ, waypoint hoặc field ngoài contract, parser phải reject hoặc chuyển thành warning không thể commit; không tự đoán cách sửa.

Payload chỉ nên chứa phần document cần thiết cho task/selection. Không cam kết cứng một tỷ lệ token giảm cố định; benchmark phải đo trên fixture thực tế.

---

## 7. Golden Benchmark Fixture #1 (100% bức ảnh AWS mẫu ban đầu)

Dưới đây là biểu diễn trọn vẹn **toàn bộ kiến trúc trong bức ảnh AWS Workload Discovery** bạn gửi ở đầu cuộc trò chuyện bằng đúng Schema v1 — để kiểm chứng rằng mọi khung lồng 4 cấp, nhãn 2 dòng, mũi tên 1 chiều/2 chiều và cạnh nối vào container đều được mô tả tự nhiên, sắc nét:

```yaml
schema_version: 1

meta:
  id: "golden_aws_workload_discovery"
  title: "AWS Workload Discovery Architecture"
  default_region: "us-east-1"

pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"

    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"

        - id: "web_ui"
          kind: "component_group"
          label: "Web UI component"
          parent: "aws_cloud"

        - id: "storage_mgmt"
          kind: "component_group"
          label: "Storage management component"
          parent: "aws_cloud"

        - id: "cost_comp"
          kind: "component_group"
          label: "Cost component"
          parent: "aws_cloud"

        - id: "vpc_main"
          kind: "vpc"
          label: "VPC"
          parent: "aws_cloud"

        - id: "priv_subnet"
          kind: "private_subnet"
          label: "Private subnet"
          parent: "vpc_main"

        - id: "data_comp"
          kind: "component_group"
          label: "Data component"
          parent: "priv_subnet"

        - id: "discovery_comp"
          kind: "component_group"
          label: "Discovery component"
          parent: "priv_subnet"

        - id: "image_deploy"
          kind: "component_group"
          label: "Image deployment component"
          parent: "aws_cloud"

      nodes:
        # Bên ngoài AWS Cloud
        - id: "users"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "resource:general-icons:users"
            kind: "resource"
            category: "general-icons"
            slug: "users"
            asset: "icons/resources/general-icons/users.svg"
          label: "Users"
          kind: "actor"

        # Web UI component
        - id: "cloudfront"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-cloudfront", kind: "service", category: "networking-content-delivery", slug: "amazon-cloudfront", asset: "icons/services/networking-content-delivery/amazon-cloudfront.svg" }
          label: "Amazon CloudFront"
          parent: "web_ui"
        - id: "s3_web_ui"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3 bucket"
          subtitle: "WebUIBucket"
          parent: "web_ui"
        - id: "waf"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:aws-waf", kind: "service", category: "security-identity", slug: "aws-waf", asset: "icons/services/security-identity/aws-waf.svg" }
          label: "AWS WAF"
          parent: "web_ui"
        - id: "appsync"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:aws-appsync", kind: "service", category: "application-integration", slug: "aws-appsync", asset: "icons/services/application-integration/aws-appsync.svg" }
          label: "AWS AppSync"
          parent: "web_ui"
        - id: "cognito"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:amazon-cognito", kind: "service", category: "security-identity", slug: "amazon-cognito", asset: "icons/services/security-identity/amazon-cognito.svg" }
          label: "Amazon Cognito"
          parent: "web_ui"
        - id: "ddb_settings"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-dynamodb", kind: "service", category: "databases", slug: "amazon-dynamodb", asset: "icons/services/databases/amazon-dynamodb.svg" }
          label: "Amazon DynamoDB"
          subtitle: "Settings table"
          parent: "web_ui"
        - id: "lambda_settings"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }
          label: "AWS Lambda"
          subtitle: "Settings function"
          parent: "web_ui"

        # Storage management component
        - id: "amplify"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:front-end-web-mobile:aws-amplify", kind: "service", category: "front-end-web-mobile", slug: "aws-amplify", asset: "icons/services/front-end-web-mobile/aws-amplify.svg" }
          label: "AWS Amplify"
          parent: "storage_mgmt"
        - id: "s3_amplify"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3 bucket"
          subtitle: "AmplifyStorageBucket"
          parent: "storage_mgmt"

        # Dịch vụ dùng chung trong AWS Cloud
        - id: "aws_sdk"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:developer-tools:aws-sdk", kind: "service", category: "developer-tools", slug: "aws-sdk", asset: "icons/services/developer-tools/aws-sdk.svg" }
          label: "AWS SDK"
          parent: "aws_cloud"
        - id: "aws_config"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:management-tools:aws-config", kind: "service", category: "management-tools", slug: "aws-config", asset: "icons/services/management-tools/aws-config.svg" }
          label: "AWS Config"
          parent: "aws_cloud"

        # Cost component
        - id: "lambda_cost"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }
          label: "AWS Lambda"
          subtitle: "Cost function"
          parent: "cost_comp"
        - id: "athena"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:analytics:amazon-athena", kind: "service", category: "analytics", slug: "amazon-athena", asset: "icons/services/analytics/amazon-athena.svg" }
          label: "Amazon Athena"
          parent: "cost_comp"
        - id: "s3_cur"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3 bucket"
          subtitle: "CURBucket"
          parent: "cost_comp"
        - id: "cur"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:cloud-financial-management:aws-cost-and-usage-report", kind: "service", category: "cloud-financial-management", slug: "aws-cost-and-usage-report", asset: "icons/services/cloud-financial-management/aws-cost-and-usage-report.svg" }
          label: "AWS Cost & Usage Report (CUR)"
          parent: "cost_comp"
        - id: "s3_athena_results"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3 bucket"
          subtitle: "AthenaResultsBucket"
          parent: "cost_comp"

        # Data component (bên trong VPC -> Private subnet)
        - id: "lambda_gremlin"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }
          label: "AWS Lambda"
          subtitle: "Gremlin Resolver"
          parent: "data_comp"
        - id: "neptune"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-neptune", kind: "service", category: "databases", slug: "amazon-neptune", asset: "icons/services/databases/amazon-neptune.svg" }
          label: "Amazon Neptune"
          parent: "data_comp"
        - id: "lambda_search"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }
          label: "AWS Lambda"
          subtitle: "Search Resolver"
          parent: "data_comp"
        - id: "opensearch"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:analytics:amazon-opensearch-service", kind: "service", category: "analytics", slug: "amazon-opensearch-service", asset: "icons/services/analytics/amazon-opensearch-service.svg" }
          label: "Amazon OpenSearch Service"
          parent: "data_comp"

        # Discovery component (bên trong VPC -> Private subnet)
        - id: "fargate"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:containers:aws-fargate", kind: "service", category: "containers", slug: "aws-fargate", asset: "icons/services/containers/aws-fargate.svg" }
          label: "AWS Fargate"
          parent: "discovery_comp"
        - id: "ecs"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:containers:amazon-elastic-container-service", kind: "service", category: "containers", slug: "amazon-elastic-container-service", asset: "icons/services/containers/amazon-elastic-container-service.svg" }
          label: "Amazon Elastic Container Service"
          parent: "discovery_comp"
        - id: "ecr"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:containers:amazon-elastic-container-registry", kind: "service", category: "containers", slug: "amazon-elastic-container-registry", asset: "icons/services/containers/amazon-elastic-container-registry.svg" }
          label: "Amazon Elastic Container Registry"
          parent: "discovery_comp"

        # Image deployment component
        - id: "s3_discovery"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3 bucket"
          subtitle: "DiscoveryBucket"
          parent: "image_deploy"
        - id: "codebuild"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:developer-tools:aws-codebuild", kind: "service", category: "developer-tools", slug: "aws-codebuild", asset: "icons/services/developer-tools/aws-codebuild.svg" }
          label: "AWS CodeBuild"
          parent: "image_deploy"
        - id: "container_image"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:general-icons:container-image", kind: "resource", category: "general-icons", slug: "container-image", asset: "icons/resources/general-icons/container-image.svg" }
          label: "Container image"
          kind: "resource"
          parent: "image_deploy"

      edges:
        # Web UI flow
        - { id: "e01", from: "users", to: "cloudfront", relation: "traffic" }
        - { id: "e02", from: "cloudfront", to: "s3_web_ui", relation: "traffic" }
        - { id: "e03", from: "s3_web_ui", to: "cognito", relation: "auth" }
        - { id: "e04", from: "s3_web_ui", to: "waf", relation: "traffic" }
        - { id: "e05", from: "waf", to: "appsync", relation: "traffic" }
        - { id: "e06", from: "appsync", to: "cognito", relation: "auth" }
        - { id: "e07", from: "appsync", to: "lambda_settings", relation: "event_trigger" }
        - { id: "e08", from: "lambda_settings", to: "ddb_settings", relation: "data_write" }

        # Storage management flow (minh họa cạnh nối trực tiếp tới container)
        - { id: "e09", from: "s3_web_ui", to: "storage_mgmt", relation: "data_read" }
        - { id: "e10", from: "amplify", to: "s3_amplify", direction: "bidirectional", relation: "data_write" }

        # Cost flow
        - { id: "e11", from: "appsync", to: "lambda_cost", relation: "event_trigger" }
        - { id: "e12", from: "lambda_cost", to: "athena", relation: "data_read" }
        - { id: "e13", from: "athena", to: "s3_cur", relation: "data_read" }
        - { id: "e14", from: "cur", to: "s3_cur", relation: "data_write" }
        - { id: "e15", from: "s3_athena_results", to: "lambda_cost", relation: "data_read" }

        # Data component flow
        - { id: "e16", from: "appsync", to: "lambda_gremlin", relation: "event_trigger" }
        - { id: "e17", from: "lambda_gremlin", to: "neptune", direction: "bidirectional", relation: "data_write" }
        - { id: "e18", from: "appsync", to: "lambda_search", relation: "event_trigger" }
        - { id: "e19", from: "lambda_search", to: "opensearch", direction: "bidirectional", relation: "data_read" }

        # Discovery & Image deployment flow
        - { id: "e20", from: "fargate", to: "ecs", relation: "traffic" }
        - { id: "e21", from: "ecs", to: "ecr", relation: "data_read" }
        - { id: "e22", from: "fargate", to: "appsync", relation: "data_write" }
        - { id: "e23", from: "fargate", to: "aws_sdk", relation: "data_read" }
        - { id: "e24", from: "fargate", to: "aws_config", relation: "data_read" }
        - { id: "e25", from: "s3_discovery", to: "codebuild", relation: "event_trigger" }
        - { id: "e26", from: "codebuild", to: "container_image", relation: "deploy" }
        - { id: "e27", from: "container_image", to: "ecr", relation: "deploy" }
```

---

## 8. Bảng kiểm chứng độ phủ nghiệp vụ (Dung nạp cả 2 repo + `aws-icons`)

| Năng lực từ hệ sinh thái tham khảo | Được Schema v1/revision 1.2 hỗ trợ ở đâu? |
| :--- | :--- |
| Khung lồng nhau 4+ cấp chuẩn AWS (`Cloud → VPC → Subnet → Component`) | `topology.containers[].parent` + AWS profile/`ContainerKind` |
| Icon tự đồng bộ từ trang chủ AWS (`aws-icons`) | `meta.catalog_ref` + `nodes[].catalog_ref` + catalog `entry_id`/`content_hash` |
| Alias, service/resource relation và icon fallback | `CatalogRef.service_entry_id?`, alias lookup và `kind: resource` không bị loại nếu chưa map service |
| Chỉnh sửa tăng tiến không mất bố cục tay (`next-ai-draw-io`) | `TopologyPatch` + `LayoutPatch` + `document_revision` + fingerprint tách lớp |
| Structural edit gate không phụ thuộc serialization XML | canonical fingerprint theo page/cell tree, bỏ wrapper/whitespace/default metadata vô nghĩa |
| Đa trang, selection, connector animation, custom data | `pages[]`, wire-format `selection`, `edges[].style`, namespaced `custom_data` |
| Bảo toàn file `.drawio` khi import/export | `projections.drawio.opaque_cells` + `opaque_pages` + encoding/source fingerprint/warnings |
| Sinh Terraform/CDK (`OpenArchFlow`) | `nodes[].iac`, `containers[].iac`, `edges[].iac_dependency`, `profiles.iac` |
| Ước tính chi phí/BOM | `nodes[].pricing`, `profiles.pricing`; kết quả runtime lưu ngoài document |
| Quét AWS thật và deploy MiniStack | `nodes[].aws_ref`, `containers[].aws_ref`, `profiles.ministack`, capability profile |
| Mô phỏng traffic/latency | `nodes[].simulation`, `edges[].simulation_action`, `profiles.simulation`; run/trace/metrics ở run store |
| Layers, notes, theme và card/icon presentation | `layout_overrides.layers`, `topology.annotations`, `layout_overrides.theme` |
| Mở rộng logical/general architecture | node `kind` không cần `catalog_ref`, `icon_ref`/namespaced extensions và page profiles |
| Migration/compatibility | `schema_version`, `spec_revision`, parser reject future version và migration tường minh |

---

## 9. Contract của `p2a-catalog` và bài học từ `aws-icons`

`aws-icons` là nguồn tham khảo cho **asset/catalog pipeline**, không phải nguồn duy nhất cho AWS semantic rules. `p2a-catalog` phải giữ ba lớp riêng:

```text
assets/                 # SVG canonical, có thể generated
catalog.generated.json  # hierarchy, IDs, asset path, alias, provenance
rules.curated.yaml      # scope, capability, parent rules, display conventions
```

### 9.1. Generated catalog

Catalog generated nên có tối thiểu:

```yaml
schema_version: 2
source:
  page_url: "https://aws.amazon.com/architecture/icons/"
  archive_url: "..."
  archive_sha256: "sha256:..."
  release_date: "2026-07-31"
  retrieved_at: "2026-12-01T00:00:00Z"
content_hash: "sha256:..."
counts:
  categories: 0
  services: 0
  resources: 0
  groups: 0
icons: []
```

Mỗi entry cần giữ stable ID dạng:

```text
category:<category>
service:<category>:<slug>
resource:<category>:<slug>
group:<slug>
```

Resource có thể có `service_entry_id: null`; không được xóa asset chỉ vì longest-prefix matching chưa tìm thấy service. Alias/acronym chỉ dùng cho lookup.

### 9.2. Curated rules

Các dữ liệu sau không được hard-code lẫn trong refresh script nếu cần review độc lập:

- AWS scope (`Global`, `Regional`, `VPC`, `AZ`, `Subnet`, `External`).
- Parent/container legality.
- Capability (`render`, `discover`, `deploy`, `destroy`, `pricing`, `logs`).
- Terraform resource mapping.
- Simulation behavior.
- Draw.io shape/style mapping.
- Alias đặc biệt và migration mapping.

Catalog mới có thể render ở fallback mode trước khi curated rules được cập nhật; validator phải báo `unknown_rule` thay vì âm thầm coi là hợp lệ.

### 9.3. Sync và reproducibility

Pipeline `icons sync` phải hỗ trợ:

```text
network archive
local --archive
explicit --url
```

Trình tự bắt buộc:

```text
load archive
    ↓
validate archive/schema/duplicate IDs
    ↓
extract canonical SVG
    ↓
normalize names/aliases
    ↓
resolve service-resource relation
    ↓
compute archive/content hash
    ↓
write staged generated output
    ↓
run catalog tests
    ↓
replace cache only when validation passes
```

Nếu content hash không đổi thì không ghi lại generated output. Không thay thế catalog đang hoạt động bằng cache mới nếu archive, schema hoặc duplicate-ID validation thất bại.

---

## 10. Contract của `SimulationRun`, version và artifact ngoài document

Document chỉ mô tả cấu hình và liên kết; kết quả thực thi nằm ngoài canonical file.

```yaml
simulation:
  profile_id: "default"
  mode: "pure"                    # pure | ministack_hybrid
  seed: 42
  max_events: 10000
  timeout_ms: 30000
  node_profiles: { ... }
  edge_actions: { ... }
```

Artifact run riêng:

```yaml
run_id: "sim_2026_0001"
document_id: "proj_workload_discovery"
document_revision: 42
mode: "pure"
status: "succeeded"
started_at: "..."
finished_at: "..."
metrics: { ... }
traces: [ ... ]
errors: [ ... ]
```

`SimulationRun` có thể lưu ở SQLite/file run store và được tham chiếu từ UI/audit, nhưng không được làm dirty canonical document chỉ vì metrics thay đổi.

Tương tự, pricing result, CloudWatch logs, deployment result và AI token usage là runtime artifacts; document chỉ lưu profile, binding, plan reference hoặc provenance cần thiết.

---

## 11. Bằng chứng tham khảo và giới hạn kết luận

Các quyết định revision 1.2 được đối chiếu từ các file sau; các quyết định semantic của revision 1.1 vẫn được giữ nguyên:

### `OpenArchFlow`

- `src/lib/store.ts`: nodes/edges, simulation/pricing/IaC config và persistence state.
- `src/lib/persistence.ts`: versioned export/import và forward-compatibility check.
- `src/lib/layout-utils.ts`: layout projection tách khỏi state semantic ở mức UI hiện tại.
- `src/lib/simulation/SimulationEngine.ts`: simulation state và metrics runtime.
- `src/lib/iac/terraform/generator.ts`: static Terraform baseline.
- `src/lib/aws/discovery.ts`: resource discovery và relationship mapping.

### `next-ai-draw-io`

- `lib/chat-tools.ts`: tool contract, ID-based edit operations và client/server tool split.
- `packages/mcp-server/src/edit-gate.ts`: structural fingerprint bỏ qua serialization noise của Draw.io.
- `packages/mcp-server/src/persistence.ts`: autosave, bounded history và bảo vệ file unreadable.
- `contexts/diagram-context.tsx`: load/preview/commit/revert/export lifecycle.
- `packages/mcp-server/src/xml-validation.ts` và `pages.ts`: XML validation/page handling.

### `aws-icons`

- `scripts/refresh.mjs`: archive discovery, SVG selection, alias normalization, service-resource matching, hash và deterministic generation.
- `public/catalog.json`: catalog schema, stable ID, provenance, asset path, `aka`, counts và content hash.
- `README.md`: weekly refresh, local archive mode và canonical one-SVG-per-icon policy.

Các repo trên chứng minh các pattern/khả năng tham khảo; chúng không chứng minh rằng target `prompt2aws` đã triển khai các module tương ứng. Mọi mục trong tài liệu này vẫn là target design cho Rust và phải được kiểm chứng bằng schema tests/golden fixtures khi code hóa.

---

## 12. Checklist trước khi chốt Schema v1

- [ ] Có Rust types canonical trong `p2a-schema`.
- [ ] Có YAML và JSON round-trip test.
- [ ] Có runtime validation với path/error code/severity.
- [ ] Có migration test và reject future schema test.
- [ ] Có golden fixture AWS 4+ cấp.
- [ ] Có golden fixture logical architecture không có AWS `catalog_ref`.
- [ ] Có test topology patch giữ nguyên layout override.
- [ ] Có test layout patch không sửa topology.
- [ ] Có test fingerprint không phụ thuộc serialization noise.
- [ ] Có Draw.io plain XML fixture và compressed/unsupported fixture.
- [ ] Có test opaque preservation và lossiness warning.
- [ ] Có catalog fixture generated/curated tách biệt.
- [ ] Có fixture resource không map được service nhưng vẫn render.
- [ ] Có test không lưu secret/runtime metrics vào document.
- [ ] Có test deterministic writer/hash.
- [ ] Có JSON Schema/TypeScript projection generated từ Rust contract nếu frontend cần.

**Kết luận revision 1.2:** Bản nháp và revision 1.1 đã đúng hướng. Revision 1.2 bổ sung `ContainerLayoutOverride.direction` như một field layout optional, giữ `schema_version: 1`, tương thích file 1.1 và chuẩn bị cho layout engine 2F; layout engine 2B vẫn dùng hướng của page. Các bất biến về canonical model, AWS-first profile, topology/layout separation, patch, catalog, fingerprint, migration và opaque preservation không thay đổi.
