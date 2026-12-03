# Kế hoạch triển khai Giai đoạn 1: `p2a-catalog` & `p2a-validator`

- **Trạng thái:** Đã rà soát theo ba repo tham khảo; chờ duyệt trước khi viết mã nguồn.
- **Phạm vi:** Triển khai `crates/p2a-catalog` (kho icon AWS tự đồng bộ 2 tầng + `rules.curated.yaml`), `crates/p2a-validator` (kiểm duyệt phạm vi AWS `Global / Regional / VPC / AZ / Subnet` và best practices), và tích hợp vào `apps/prompt2aws-cli`.
- **Nền tảng phụ thuộc:** Xây dựng trực tiếp trên Bước 0 đã hoàn thành (`crates/p2a-schema`, các Golden Fixtures, `apps/prompt2aws-cli`). Cần bổ sung `p2a-catalog` và `p2a-validator` vào Cargo workspace trước khi triển khai logic.
- **Tài liệu chuẩn bắt buộc tuân thủ:** `.agents/AGENTS.md`, `documents/schema/schema-dsl-spec.md` (revision 1.2), `documents/kiến trúc tổng thể.md`.

## 0. Kết quả rà soát trước triển khai

Bản kế hoạch ban đầu đúng hướng và đã bao phủ phần lớn điểm mạnh cần hấp thụ. Revision này bổ sung các chốt kỹ thuật sau để tránh triển khai xong nhưng không reproducible, không offline thật hoặc mâu thuẫn với catalog/schema hiện tại:

1. `p2a-catalog` là **core parser/registry thuần bytes**, không tự đọc file, mạng hoặc clock. Việc đọc `rules.curated.yaml`, catalog snapshot và ghi cache là trách nhiệm của loader/adapter ở CLI hoặc infrastructure; snapshot nhúng dùng `include_bytes!`/build artifact.
2. “WASM-ready” là thuộc tính phải kiểm chứng bằng build target/test riêng, không tuyên bố tuyệt đối chỉ vì crate không có I/O. ZIP parser, hash và YAML/JSON parsing phải được kiểm tra trên target WASM phù hợp.
3. Bản ghi catalog generated dùng `CatalogIconEntry.id` làm stable ID; `CatalogRef.entry_id` trong Schema tham chiếu đúng giá trị đó. Không tạo thêm một hệ ID thứ hai.
4. `rules.curated.yaml` phải có thứ tự ưu tiên rõ: hard error placement, contextual warning placement, rồi fallback rule. Không dùng `allowed_parent_kinds` theo cách khiến Golden Fixture #1 bị chặn sai.
5. Golden architecture fixture phải được kiểm tra against catalog fixture đầy đủ. Một số tên trong OpenArchFlow không chắc tồn tại trong gói `aws-icons` hiện tại (ví dụ `aws-sdk`); chúng phải dùng `icon_ref`/custom namespace hoặc được bổ sung vào test catalog có provenance, không được giả định là official `aws-icons` entry.
6. Runtime cache phải chứa normalized catalog + assets đã validate, không chỉ raw ZIP; fallback nhúng phải có asset pack thật hoặc báo rõ capability thiếu, không tuyên bố offline icon rendering nếu chỉ có metadata.
7. ZIP security và atomic replacement phải có test contract trên Windows: path separator/backslash, drive/UNC path, symlink-like entry, zip bomb limits, staged replacement và rollback.

### Evidence đã đối chiếu

- **`aws-icons`:** `scripts/refresh.mjs`, `public/catalog.json`, `README.md`: canonical one-SVG-per-icon, category/service/resource/group, alias/acronym, longest-prefix resource mapping, archive/content hash, local archive mode và weekly refresh.
- **`OpenArchFlow`:** `src/lib/providers/aws/services.ts`, `src/lib/providers/aws/index.ts`, `src/lib/store.ts`, `src/lib/persistence.ts`, `src/lib/aws/discovery.ts`: service registry dùng alias ngắn, state có simulation/IaC/pricing, discovery resource và versioned export nhưng không phải curated AWS scope validator.
- **`next-ai-draw-io`:** `lib/chat-tools.ts`, `packages/mcp-server/src/edit-gate.ts`, `packages/mcp-server/src/xml-validation.ts`, `packages/mcp-server/src/pages.ts`, `packages/mcp-server/src/persistence.ts`: ID-based operations, structural fingerprint bỏ qua serialization noise, page-scoped IDs, XML validation và bounded autosave/history.

Các repo trên chỉ là evidence/pattern tham khảo; target contract của `prompt2aws` vẫn là Rust types trong `p2a-schema`.

---

## 1. Kiến trúc phụ thuộc & Bất biến ranh giới

Toàn bộ Bước 1 tuân thủ chặt chẽ **Hexagonal Architecture** và giữ khả năng biên dịch lõi sang **WebAssembly (WASM)**:

```text
apps/prompt2aws-cli (Inbound CLI + Sync I/O Adapter: ureq + rustls + cache)
        │
        ├──→ crates/p2a-validator   (pure validation, no I/O, no document mutation)
        │           │
        │           ▼
        ├──→ crates/p2a-catalog     (pure archive/catalog/rule resolution over bytes/types)
        │           │
        └───────────┴──→ crates/p2a-schema (canonical types, error codes, validation base)
```

CLI/infrastructure loader chịu trách nhiệm I/O:

```text
CLI/infrastructure loader
    ├── đọc archive/catalog/rules local
    ├── HTTP allowlist + redirect/size/timeout checks
    ├── gọi pure functions của p2a-catalog
    ├── ghi output vào staging
    ├── đọc lại và validate staged output
    └── atomic replace hoặc rollback
```

`p2a-catalog` và `p2a-validator` không được chứa `ureq`, filesystem, environment, OS path, wall clock hoặc database dependency.

### Các bất biến không được vi phạm
1. **`p2a-catalog` và `p2a-validator` tuyệt đối không import HTTP client, filesystem OS, clock không kiểm soát hay database.**
2. **Không trộn file generated với file curated:** `catalog.generated.json` (và `assets/`) tách rời hoàn toàn khỏi `rules.curated.yaml`.
3. **Validator không tự sửa dữ liệu âm thầm:** Chỉ trả về `ValidationReport` (tách bạch `Severity::Error` chặn xử lý và `Severity::Warning` không chặn) kèm gợi ý read-only.
4. **Local-first:** Không cần Internet vẫn chạy được `validate`, `icons search` và tra cứu catalog nhờ snapshot metadata + asset pack đã validate nhúng sẵn trong binary; cache local ở `~/.prompt2aws/icons/` chỉ là lớp override cập nhật mới hơn. Nếu binary chỉ nhúng metadata mà không nhúng SVG, phải ghi rõ capability `metadata-only` thay vì tuyên bố offline rendering đầy đủ.
5. **Không `unwrap()` / `expect()` / `panic!()` / `unsafe`** trong đường chạy production (bị chặn ngay từ workspace lints trong `Cargo.toml`).
6. **WASM-ready phải được kiểm chứng:** pure crates không chứa I/O/OS dependency; thêm build/check target hoặc feature matrix để xác nhận `p2a-schema`, `p2a-catalog`, `p2a-validator` thực sự compile trên target WASM phù hợp.

---

## 2. Thiết kế chi tiết `crates/p2a-catalog`

### 2.1. Cấu trúc module dự kiến

```text
crates/p2a-catalog/
├── Cargo.toml
├── data/
│   ├── catalog.generated.sample.json   # Snapshot metadata nhúng mặc định
│   ├── assets/                          # SVG pack nhúng hoặc manifest rõ capability
│   └── rules.curated.yaml              # Luật kiến trúc AWS do con người duy trì
└── src/
    ├── lib.rs          # Public API & re-exports
    ├── error.rs        # Typed CatalogError (stable error codes, retryable flag)
    ├── archive.rs      # Parser gói ZIP AWS thuần Rust (&[u8] -> SyncedCatalogOutput)
    ├── svg_clean.rs    # Làm sạch Category SVG (bỏ viền #879196, crop viewBox 90->80)
    ├── acronym.rs      # Sinh viết tắt AWS (Simple Storage Service -> S3, Elastic Compute Cloud -> EC2)
    ├── registry.rs     # CatalogRegistry: resolve entry_id, lookup alias/slug/aka, fuzzy suggest
    └── rules.rs        # Nạp rules.curated.yaml, ResolvedRule (Curated vs Fallback), báo dịch vụ mới
```

### 2.2. Hợp đồng 3 lớp dữ liệu (theo `schema-dsl-spec.md` §9)

`p2a-catalog` dùng đúng stable ID do `p2a-schema::CatalogIconEntry.id` quy định. `CatalogRef.entry_id` phải match chính xác ID này; không được tạo format ID thứ hai trong `p2a-catalog`.

| Lớp | Vai trò | Nguồn tạo | Cho phép sửa tay? |
| :--- | :--- | :--- | :---: |
| `assets/` | 1 file SVG chuẩn lớn nhất cho mỗi icon (`categories/`, `services/<cat>/`, `resources/<cat>/`, `groups/`) | Sinh tự động từ AWS ZIP | Không |
| `catalog.generated.json` | Metadata phân cấp, `entry_id` ổn định, `slug`, `aka`, `service_entry_id` (nullable), `archive_sha256`, `content_hash`, `release_date` | Sinh tự động từ AWS ZIP | Không |
| `rules.curated.yaml` | Phạm vi `AwsScope`, `allowed_parent_kinds`, `contextual_parent_kinds`, `CapabilityMatrix`, `drawio_shape`, `terraform_resource`, `aliases` đặc biệt | Con người / PR review | Có |

> **Quy tắc mở rộng cho `CuratedServiceRule`:** Bổ sung các trường tùy chọn, nhưng chỉ sau khi cập nhật `p2a-schema` và JSON Schema projection cùng test migration:
>
> ```yaml
> contextual_parent_kinds: []
> forbidden_parent_kinds: []
> ```
>
> - `allowed_parent_kinds` biểu diễn placement hợp lệ trực tiếp.
> - `contextual_parent_kinds` biểu diễn placement có thể hợp lệ theo ngữ cảnh, nhưng cần Warning/gợi ý như VPC Endpoint.
> - `forbidden_parent_kinds` biểu diễn placement bị cấm cứng.
> - Không dùng `allowed_parent_kinds` một mình để suy ra mọi AWS semantics nếu rule cần contextual warning.
> - Các field mới phải có `serde(default)` và fixture backward-compatible.

### 2.3. Pipeline giải nén & chuẩn hóa gói ZIP AWS (`archive.rs`)

Nhận trực tiếp `bytes: &[u8]` + metadata (`archive_url`, `retrieved_at`) và thực hiện tuần tự:

1. **Kiểm tra an toàn archive (ZIP bomb & path traversal):**
   - Giới hạn tổng số file duyệt (tối đa `20_000` entries).
   - Giới hạn kích thước giải nén cho từng file SVG (tối đa `2 MiB`) và tổng dung lượng SVG giải nén (tối đa `128 MiB`).
   - Từ chối mọi entry chứa `..`, ký tự null hoặc đường dẫn tuyệt đối.
2. **Lọc file:** Bỏ `__MACOSX/`, bỏ dotfile, bỏ toàn bộ `.png`; chỉ giữ `.svg`.
3. **Phân loại 4 nhóm chuẩn của gói `Icon-package_*.zip`:**
   - `Category-Icons/.../Arch-Category_<Name>_64.svg`: chỉ lấy bản `64`, chạy `clean_category_svg()` gỡ `<rect ... stroke="#879196" ...>` và crop `viewBox="0 0 90 90"` → `viewBox="5 5 80 80"`.
   - `Architecture-Service-Icons/<Cat>/.../Arch_<Name>_<Size>.svg`: chọn kích thước lớn nhất cho mỗi `(category, slug)`, tính `aka` bằng `service_acronym()`.
   - `Resource-Icons/<Cat>/.../Res_<Name>_<Size>[_Dark|_Light].svg`: chuẩn hóa `CATEGORY_ALIASES` (`iot → internet-of-things`, `management-governance → management-tools`), lưu cả `asset` và `asset_dark` (nếu có), tìm `service_entry_id` bằng longest-prefix match (có hỗ trợ `SERVICE_ALIASES`). **Nếu không khớp được service nào → đặt `service_entry_id: None` và vẫn giữ nguyên icon.**
   - `Architecture-Group-Icons/.../<Name>_<Size>[_Dark].svg`: lưu cả bản sáng và bản tối (`asset_dark`).
4. **Kiểm tra trùng ID & Tính hash deterministic:**
   - Nếu phát hiện 2 entry sinh cùng `entry_id` → trả `Err(CatalogError::DuplicateEntryId)` (chặn ghi đè cache!).
   - Sắp xếp tất cả `categories`, `icons`, và danh sách `assets` theo khóa tăng dần.
   - Tính `archive_sha256` (trên raw ZIP bytes) và `content_hash` (SHA-256 trên canonical catalog bỏ `retrieved_at` + toàn bộ `(asset_path, svg_bytes)` đã sắp xếp).
   - `content_hash` phải bao phủ đúng catalog + bytes asset mà runtime sẽ đọc; không dùng hash metadata-only nếu asset pack được phân phối cùng catalog.
5. **Phân tích khác biệt với `rules.curated.yaml` (`CatalogSyncSummary`):**
   - Trả về `unchanged: bool` (nếu `content_hash` giống bản cũ → không cần ghi đĩa), số lượng `categories / services / resources / groups`, và danh sách `uncovered_service_ids` (các dịch vụ mới có trong ZIP AWS nhưng chưa có rule trong `rules.curated.yaml`) để CI/PR hiển thị rõ.

### 2.4. `CatalogRegistry` & `rules.curated.yaml` Baseline

- **Tra cứu đa chiều (`CatalogRegistry`):**
  - `get(entry_id)` — tra cứu chính xác theo stable ID (`service:compute:aws-lambda`).
  - `resolve_alias(query)` — tra cứu không phân biệt hoa/thường qua: `entry_id` → curated `aliases` → catalog `aka` (`s3`, `ec2`) → `slug`.
  - `search(query, limit)` — tìm theo substring trong `id`, `name`, `slug`, `aka`, `category` (phục vụ lệnh `prompt2aws icons search` và `CatalogHint` cho AI).
  - `suggest_similar(invalid_input, limit)` — dùng khoảng cách Levenshtein (tối đa khoảng cách ≤ 3) để gợi ý tên đúng khi người dùng hoặc AI gõ sai.
  - `rule_for(entry_id) -> ResolvedRule`:
    - `ResolvedRule::Curated(&CuratedServiceRule)` nếu đã có rule trong `rules.curated.yaml`.
    - `ResolvedRule::Fallback(FallbackRule)` nếu chưa có rule (suy luận capability tối thiểu `can_render = true`, `requires_approval = true` và đánh dấu `is_fallback = true` để validator phát cảnh báo `VALIDATOR_UNKNOWN_CURATED_RULE`).
- **Phạm vi `rules.curated.yaml` baseline cho Bước 1 (~45 dịch vụ cốt lõi):**
  - Bao phủ các entry ID **thực sự có trong catalog fixture được test**, không chỉ tên alias từ OpenArchFlow. Golden Fixture #1 gồm: `cloudfront`, `s3`, `waf`, `appsync`, `cognito`, `dynamodb`, `lambda`, `amplify`, `athena`, `cur`, `neptune`, `opensearch`, `fargate`, `ecs`, `ecr`, `codebuild`, `resource:general-icons:users`, `resource:general-icons:container-image`.
  - `aws-sdk` và các khái niệm không có official `aws-icons` entry phải được biểu diễn bằng `icon_ref`/custom namespace hoặc catalog fixture riêng; không thêm rule giả vào `aws-icons` generated catalog.
  - Bổ sung nhóm dịch vụ AWS cốt lõi phổ biến nhất: `ec2`, `alb`, `nlb`, `elb`, `api-gateway`, `route-53`, `rds`, `aurora`, `elasticache`, `sqs`, `sns`, `eventbridge`, `step-functions`, `kinesis`, `iam`, `kms`, `secrets-manager`, `cloudwatch`, `nat-gateway`, `internet-gateway`, `vpc-endpoint`, `efs`, `eks`, `glue`, `redshift` khi entry ID và asset path đã được xác nhận trong catalog snapshot.
  - Baseline phải có `can_render: true` cho entry được render; capability khác chỉ bật khi có adapter/contract test tương ứng.

---

## 3. Cơ chế Sync 2 tầng & Bảo mật I/O (`ureq` + `rustls` trong `apps/prompt2aws-cli`)

### 3.1. Tại sao chọn `ureq` + `rustls` ở Bước 1?
- Thuần Rust (TLS qua `rustls`), đồng bộ, cực nhẹ, không kéo `tokio` runtime hay `windows-sys` vào CLI — biên dịch mượt ngay trên toolchain `stable-x86_64-pc-windows-gnu` hiện tại và giữ binary gọn.
- Khi đến các phase sau cần HTTP server/MCP async (`axum` + `tokio`), lớp sync CLI vẫn tách biệt và có thể dùng chung `p2a-catalog::archive::parse_aws_icon_zip(&bytes)` mà không sửa một dòng nào trong core.

### 3.2. Hai tầng cập nhật icon

| Tầng | Lệnh CLI | Đích lưu | Mục đích |
| :--- | :--- | :--- | :--- |
| **Tầng 1 (Repo / Build-time)** | `prompt2aws icons sync [--archive <zip> \| --url <url>] --out <dir>` | Thư mục chỉ định (vd: trong repo / artifact release) | Dành cho maintainer & GitHub Actions hàng tuần sinh `catalog.generated.json` + `assets/` và báo dịch vụ AWS mới |
| **Tầng 2 (Runtime Cache)** | `prompt2aws icons update [--archive <zip> \| --url <url>]` | `~/.prompt2aws/icons/` (override được bằng biến môi trường `P2A_CACHE_DIR`) | Dành cho người dùng đã cài binary cập nhật nóng icon mới mà không cần tải lại binary |

**Thứ tự ưu tiên nạp catalog khi chạy CLI:**
1. Thư mục chỉ định tường minh qua `--catalog <dir>` (nếu có), sau khi validate schema/hash/asset manifest.
2. Cache local `~/.prompt2aws/icons/` (nếu tồn tại và pass kiểm tra schema + `content_hash` + asset availability).
3. Snapshot nhúng sẵn trong binary (`p2a-catalog/data/`) — đảm bảo validate/search offline; chỉ tuyên bố offline rendering khi snapshot nhúng đủ SVG assets.

Cache loader phải kiểm tra catalog và rules tương thích với cùng schema contract; catalog mới hơn nhưng rules cũ phải trả trạng thái `partial_rule_coverage`, không bị coi là fully validated.

### 3.3. Quy tắc bảo mật & an toàn dữ liệu cho Sync/Update (theo `AGENTS.md` §14 & §15)
1. **Chặn SSRF:**
   - Chỉ chấp nhận scheme `https://`.
   - Allowlist host mặc định: `aws.amazon.com`, `*.awsstatic.com`, `github.com`, `objects.githubusercontent.com`, `raw.githubusercontent.com`.
   - Từ chối IP literal, `localhost`, loopback và dải mạng nội bộ.
2. **Giới hạn tài nguyên mạng:**
   - Connect timeout: `15s`, tổng request timeout: `120s`.
   - Redirect tối đa: `5` bước (mỗi bước redirect đều kiểm tra lại allowlist host!).
   - Giới hạn kích thước đọc: trang HTML discovery ≤ `5 MiB`; gói ZIP ≤ `150 MiB`.
3. **Staged Atomic Replacement (không bao giờ làm hỏng cache đang chạy):**
   - Toàn bộ đầu ra mới được ghi vào thư mục tạm `.staging-<timestamp>` cùng filesystem → chạy xác minh đọc lại `GeneratedCatalog` + khớp `content_hash` → chỉ khi pass 100% mới hoán đổi sang thư mục đích. Nếu có lỗi bất kỳ bước nào, xóa thư mục staging và giữ nguyên catalog đang hoạt động.
   - Nếu `content_hash` khớp bản hiện có → thoát sạch với thông báo *"Catalog is already up to date; nothing written."*

---

## 4. Thiết kế chi tiết `crates/p2a-validator`

### 4.1. Cấu trúc module dự kiến

```text
crates/p2a-validator/
├── Cargo.toml
└── src/
    ├── lib.rs             # ArchitectureValidator, ValidatorOptions, validate()
    ├── codes.rs           # Stable error/warning codes (VALIDATOR_*)
    ├── context.rs         # Pre-indexed page graph (container map, ancestor chain, adjacency)
    ├── catalog_check.rs   # Kiểm tra CatalogRef, fallback rule, gợi ý sửa tên
    ├── aws_scope.rs       # Luật phân cấp container AWS & phạm vi Global/Regional/VPC/AZ/Subnet
    └── best_practices.rs  # Cảnh báo best practice tách biệt hoàn toàn với blocking error
```

### 4.2. Luật kích hoạt theo Profile của từng Page
- **Tầng 1 (Schema & Graph Invariants):** Luôn chạy cho mọi page (ủy quyền `p2a_schema::validate_document`).
- **Tầng 2 (Catalog Resolution):** Chạy cho mọi node có gắn `catalog_ref` (bất kể profile gì).
- **Tầng 3 & Tầng 4 (AWS Hierarchy, AWS Scope & Best Practices):**
  - Chạy tự động cho các page có `"aws"` trong `page.profiles`, **hoặc** khi page không khai báo `profiles` nhưng có chứa container/node thuộc hệ AWS (`aws_cloud`, `vpc`, `catalog_id == "aws-icons"`).
  - **Không chạy** trên các page thuần logical (`profiles: ["logical"]` như Golden Fixture #2) để giữ đúng cam kết canonical model không khóa vào một provider.

### 4.3. Ma trận kiểm tra phân cấp Container AWS (Tầng 3A — Blocking `Error`)

Khi đi lên cây cha của một container, các khung `component_group` (và `custom`) được xem là **trong suốt** — ta xét cha có kiểu AWS gần nhất phía trên:

| `ContainerKind` | Cha AWS hợp lệ | Nếu vi phạm |
| :--- | :--- | :--- |
| `aws_cloud` | Chỉ ở Root | `Error` (`VALIDATOR_INVALID_CONTAINER_HIERARCHY`) |
| `aws_account` | Root, `aws_cloud` | `Error` |
| `region` | Root, `aws_cloud`, `aws_account` | `Error` |
| `vpc` | Root, `aws_cloud`, `aws_account`, `region` | `Error` (vd: cấm đặt `vpc` bên trong `private_subnet`) |
| `availability_zone` | `region`, `vpc` | `Error` |
| `public_subnet` / `private_subnet` | `vpc`, `availability_zone` | `Error` (cấm subnet lơ lửng ngoài VPC) |
| `security_group` / `auto_scaling_group` | `vpc`, `availability_zone`, `public_subnet`, `private_subnet` | `Error` |
| `on_premises` / `external_zone` | Root | `Error` (cấm đặt bên trong `aws_cloud` / `vpc`) |
| `component_group` | Mọi vị trí (kế thừa scope từ cha gần nhất) | Hợp lệ |

### 4.4. Ma trận kiểm tra Phạm vi đặt Node AWS (Tầng 3B)

Mỗi node có `catalog_ref` sẽ được đối chiếu giữa **vị trí thực tế** (loại container AWS gần nhất chứa nó, bỏ qua `component_group`) và **luật trong `rules.curated.yaml`**:

| Tình huống | Mức độ | Mã lỗi / cảnh báo | Ví dụ điển hình |
| :--- | :---: | :--- | :--- |
| `entry_id` không tồn tại trong `catalog.generated.json` | **Error** | `VALIDATOR_UNKNOWN_CATALOG_ENTRY` | `service:compute:aws-lambdaa` (kèm gợi ý `service:compute:aws-lambda`) |
| `entry_id` có trong catalog nhưng chưa có trong `rules.curated.yaml` | **Warning** | `VALIDATOR_UNKNOWN_CURATED_RULE` | Dịch vụ AWS vừa mới phát hành (vẫn render fallback được) |
| Đặt node vào container bị cấm / sai phạm vi cứng | **Error** | `VALIDATOR_INVALID_AWS_SCOPE` | Đặt `CloudFront`, `Route 53`, `IAM`, `S3`, `DynamoDB` vào trong `private_subnet` hoặc `public_subnet` |
| Đặt node VPC-only ra ngoài `vpc` | **Error** (khi `strict_aws`) / **Warning** (mặc định) | `VALIDATOR_MISSING_VPC_BOUNDARY` | Đặt `RDS`, `Neptune`, `EC2`, `ElastiCache`, `NAT Gateway` thẳng dưới `aws_cloud` mà không bọc trong `vpc` |
| Đặt dịch vụ Regional vào trong subnet thuộc `contextual_parent_kinds` | **Warning** | `VALIDATOR_CONTEXTUAL_VPC_PLACEMENT` | Đặt `ECR` trong `private_subnet` (như Golden Fixture #1 — gợi ý dùng VPC Endpoint thay vì chặn cứng) |
| Node `kind: service` thiếu `catalog_ref` trên page AWS | **Warning** (hoặc **Error** khi `strict_aws`) | `VALIDATOR_MISSING_CATALOG_REF` | Service chưa gắn icon/catalog |

### 4.5. Bộ cảnh báo Best Practice (Tầng 4 — Chỉ phát `Warning`, không bao giờ chặn render)

| Mã cảnh báo | Điều kiện kích hoạt | Thông điệp hướng dẫn |
| :--- | :--- | :--- |
| `VALIDATOR_BP_PUBLIC_DATABASE` | Node database (`RDS`, `Aurora`, `Neptune`, `ElastiCache`, `DocumentDB`) nằm trong `public_subnet` | Khuyến nghị chuyển database vào `private_subnet` |
| `VALIDATOR_BP_MISSING_NAT_OR_ENDPOINT` | Node nằm trong `private_subnet` có cạnh đi ra dịch vụ ngoài `vpc` (hoặc external) nhưng trong cùng `vpc` không có `nat_gateway` hay `vpc_endpoint` | Gợi ý bổ sung NAT Gateway hoặc VPC Endpoint cho outbound traffic |
| `VALIDATOR_BP_ISOLATED_NODE` | Node dịch vụ không có cạnh nào nối tới hoặc đi ra (bỏ qua nếu trang chỉ có 1 node) | Cảnh báo thành phần cô lập chưa nối luồng kiến trúc |

---

## 5. Mở rộng CLI (`apps/prompt2aws-cli`)

Cập nhật CLI mỏng (không chứa business logic):

```text
prompt2aws validate <file> [--strict-aws] [--catalog <dir>] [--json]
prompt2aws icons sync [--archive <zip> | --url <url>] --out <dir>
prompt2aws icons update [--archive <zip> | --url <url>]
prompt2aws icons search <query> [--limit <n>] [--catalog <dir>]
prompt2aws icons info [--catalog <dir>]
```

- Lệnh `validate` trả mã thoát `0` khi **không có blocking error** (vẫn in `WARNING` ra `stderr` hoặc đủ danh sách khi bật `--json`), và trả mã thoát `1` khi có ít nhất 1 `Error`.
- Lệnh `icons sync` / `icons update` in rõ `archive_sha256`, `content_hash`, thống kê số lượng `categories/services/resources/groups`, và danh sách dịch vụ mới chưa có trong `rules.curated.yaml`.

---

## 6. Dependency mới & Kiểm tra License / WASM

### 6.0. Cargo workspace phải được cập nhật trước khi code

Bước 1 bắt đầu bằng việc thêm members và dependencies tối thiểu vào root `Cargo.toml`/crate manifests:

```text
crates/p2a-catalog
crates/p2a-validator
apps/prompt2aws-cli -> p2a-catalog + p2a-validator
```

Giữ `p2a-schema` là contract owner. Không đưa `ureq`, filesystem, archive staging hoặc OS cache logic vào `p2a-catalog`/`p2a-validator`.

| Crate | Mục đích | Dùng ở crate nào? | License | Ghi chú WASM & Build |
| :--- | :--- | :--- | :--- | :--- |
| `zip` (`default-features = false, features = ["deflate"]`) | Giải nén gói ZIP AWS trong bộ nhớ (`Cursor<&[u8]>`) | `p2a-catalog` | MIT | Thuần Rust, 100% WASM-compatible, không kéo C library |
| `ureq` (`default-features = false, features = ["rustls", "gzip"]`) | Tải trang HTML discovery và file ZIP AWS qua HTTPS | Chỉ `apps/prompt2aws-cli` | MIT / Apache-2.0 | Đồng bộ, nhẹ, không kéo `tokio` hay `windows-sys` |

*(Cả hai license đều phải được xác minh trong `deny.toml`/`cargo deny`; không coi license ghi trong kế hoạch là bằng chứng cuối cùng. Việc tìm thư mục cache dùng adapter CLI/infrastructure (`P2A_CACHE_DIR`, `USERPROFILE`/`HOME`), không đưa OS path logic vào pure crates.)*

---

## 7. Kế hoạch Test & Tiêu chí nghiệm thu (Definition of Done)

### 7.1. Test bắt buộc cho `p2a-catalog`
1. **Synthetic AWS ZIP test:** Tạo gói ZIP nhỏ trong test chứa đủ 4 thư mục (`Category-Icons` có viền `#879196`, `Architecture-Service-Icons` nhiều size, `Resource-Icons` gồm Light/Dark + resource không map được service, `Architecture-Group-Icons` Light/Dark) → kiểm tra parse đủ số lượng, chọn đúng size lớn nhất, crop đúng `viewBox="5 5 80 80"`, sinh đúng acronym `S3` / `EC2`, giữ nguyên resource có `service_entry_id: None`.
2. **Determinism & Idempotency:** Chạy parser 2 lần trên cùng ZIP (hoặc đổi thứ tự file trong ZIP) → ra cùng `content_hash` byte-for-byte.
3. **Security & Failure safety:** Từ chối ZIP chứa path traversal (`../evil.svg`), từ chối ZIP có duplicate `entry_id`, đảm bảo cache cũ không bị ghi đè khi sync lỗi.
4. **Curated vs Fallback:** Dịch vụ có trong `rules.curated.yaml` trả về `ResolvedRule::Curated`; dịch vụ mới chỉ có trong `catalog.generated.json` trả về `ResolvedRule::Fallback` (vẫn render được) và xuất hiện trong `uncovered_service_ids`.

### 7.2. Test bắt buộc cho `p2a-validator`
1. **Golden Fixture #1 ([aws-workload-discovery.p2a.yaml](file:///d:/Project/prompt2aws/fixtures/schema/aws-workload-discovery.p2a.yaml)):** Đạt **0 blocking error** (có thể có warning ngữ cảnh như `ECR` trong `private_subnet` / thiếu NAT Gateway, hoàn toàn hợp lý). Trước khi chốt fixture phải kiểm tra mọi `catalog_ref.entry_id` tồn tại trong catalog fixture; entry không phải official icon phải chuyển sang `icon_ref` hoặc được đánh dấu test-only.
2. **Golden Fixture #2 ([logical-architecture.p2a.yaml](file:///d:/Project/prompt2aws/fixtures/schema/logical-architecture.p2a.yaml)):** Profile `["logical"]` bỏ qua AWS rules → **0 error, 0 false-positive AWS warning**, nhưng vẫn kiểm tra `catalog_ref` nếu node có gắn catalog.
3. **Catalog/asset contract:** Load generated catalog, rules và asset manifest từ fixture; kiểm tra stable ID, service-resource nullable mapping, content hash và không dùng generated catalog thiếu asset để tuyên bố render offline.
3. **Vi phạm phân cấp Container:** `private_subnet` ở root, `vpc` nằm trong `private_subnet`, `aws_cloud` nằm trong `region`, `on_premises` nằm trong `vpc` → đều bị chặn bằng `VALIDATOR_INVALID_CONTAINER_HIERARCHY`.
4. **Vi phạm phạm vi AWS Node:** `CloudFront` trong `private_subnet`, `S3` trong `private_subnet`, `IAM` trong `public_subnet` → đều bị chặn bằng `VALIDATOR_INVALID_AWS_SCOPE` nếu curated rule xác nhận placement bị cấm cứng; contextual placement phải phát warning riêng, không dùng một allowlist đơn giản để chặn mọi trường hợp.
5. **Fallback & Fuzzy suggestion:** `entry_id` gõ nhầm trả về `VALIDATOR_UNKNOWN_CATALOG_ENTRY` kèm gợi ý đúng; icon mới chưa có curated rule trả về `VALIDATOR_UNKNOWN_CURATED_RULE` (severity `Warning`, không chặn).
6. **Best Practices:** `RDS` trong `public_subnet` → `VALIDATOR_BP_PUBLIC_DATABASE` (`Warning`); `private_subnet` gọi ra ngoài không có NAT/Endpoint → `VALIDATOR_BP_MISSING_NAT_OR_ENDPOINT` (`Warning`).

### 7.3. Quality Gate trước khi chốt Bước 1
```powershell
cargo fmt --check
cargo clippy --workspace --all-targets --all-features -j 2 -- -D warnings
cargo test --workspace -j 2
cargo run -p prompt2aws-cli -j 2 -- validate fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -j 2 -- validate fixtures/schema/logical-architecture.p2a.yaml
cargo run -p prompt2aws-cli -j 2 -- icons search s3
```

---

## 8. Tiêu chí không được tuyên bố hoàn thành

Không được gọi Bước 1 là hoàn thành nếu thiếu một trong các điều kiện sau:

- `cargo fmt --check`, `cargo clippy` và `cargo test` phù hợp đã chạy hoặc có gap được ghi rõ.
- `p2a-catalog` parse được fixture ZIP tối thiểu và reject duplicate/path traversal/ZIP bomb cases.
- Catalog generated, asset manifest và curated rules được validate độc lập.
- Cache cũ không bị thay thế khi bất kỳ bước parse/hash/schema/asset validation nào thất bại.
- Catalog/resource ID của Golden Fixture đã được đối chiếu, không giả định tên alias từ OpenArchFlow là official `aws-icons` entry.
- `p2a-validator` không mutate document và phân biệt error/warning/fallback/contextual warning.
- Golden Fixture #1 đạt 0 blocking error; Golden Fixture #2 không có false-positive AWS warning.
- Offline mode được kiểm chứng với snapshot embedded/cache hợp lệ.
- Security tests cho SSRF, redirect, size limit, ZIP path traversal, Windows path và atomic rollback đã chạy.

---

## 9. Thứ tự triển khai khi được duyệt

1. **Chặng 1A:** Cập nhật root workspace/manifests; nếu cần thì cập nhật `CuratedServiceRule` trong `p2a-schema` (thêm `contextual_parent_kinds`/`forbidden_parent_kinds` optional), JSON Schema projection, migration và backward-compatible fixtures.
2. **Chặng 1B:** Khởi tạo `crates/p2a-catalog` (archive parser thuần bytes, SVG cleaner, acronym generator, registry, generated/curated loader contract, rules baseline + unit/fixture tests). Xác nhận catalog IDs/assets thật trước khi viết rules.
3. **Chặng 1C:** Khởi tạo `crates/p2a-validator` (4 tầng kiểm tra + profile gating + AWS hierarchy/scope/contextual warning + best practices + ma trận tests).
4. **Chặng 1D:** Nối vào `apps/prompt2aws-cli` (`validate --strict-aws`, `icons sync`, `icons update`, `icons search`, `icons info`) bằng adapter I/O; thêm allowlist SSRF, ZIP limits, staged atomic cache, rollback và Windows path tests.
5. **Chặng 1E:** Chạy catalog/validator trên hai Golden Fixtures và các catalog/asset fixtures; kiểm tra exit code/JSON output, WASM compile/check phù hợp, rồi mới chạy quality gate toàn workspace và báo cáo kết quả chi tiết.
