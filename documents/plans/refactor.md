# Kế hoạch refactor nền tảng `prompt2aws`

**Trạng thái:** Đã thực thi và xác minh hoàn tất **R0 → R10** (`2026-12-03`; ADR: [ADR-009](file:///d:/Project/prompt2aws/documents/adr/ADR-009-foundation-refactor-r0-r10.md); Bằng chứng thực thi: [documents/evidence](file:///d:/Project/prompt2aws/documents/evidence), **93/93 Rust tests PASS**, **6/6 Architecture Gates PASS**, **12/12 Pure WASM crates PASS**, **0 vulnerabilities**)

**Phạm vi:** Đánh giá current state, target architecture, toàn bộ Phase 1–9, code/scaffold hiện tại và các tài liệu kiến trúc; không triển khai code chức năng trong tài liệu này.

**Kết luận ngắn:** Chưa cần thiết kế lại toàn bộ. Kiến trúc lõi hiện tại vẫn đúng hướng: Rust modular monolith, Hexagonal/Clean Architecture, local-first, canonical topology tách `layout_overrides`, nhiều cửa vào dùng chung `p2a-application`. Tuy nhiên cần một đợt **refactor nền tảng bắt buộc trước khi coi Phase 3–9 là đã sẵn sàng production**.

---

## 1. Kết luận thiết kế

### 1.1. Không cần thay kiến trúc tổng thể

Giữ nguyên:

```text
CLI / Local Web / MCP / WASM / Tauri
                 ↓
         p2a-application
                 ↓
        ports + domain services
                 ↓
 schema / catalog / validator / layout / export / IaC / simulation
                 ↓
     adapters / persistence / security / infrastructure
```

Canonical contract vẫn là:

```text
ArchitectureDocument
├── meta
├── pages
│   ├── topology
│   ├── layout_overrides
│   └── projections.drawio
├── profiles
└── extensions
```

Không đưa tọa độ, kích thước, waypoint hoặc style canvas trở lại `topology`.

### 1.2. Cần refactor trước khi triển khai tiếp

Có 8 nhóm cần xử lý:

1. **Truthfulness của trạng thái phase/gate:** nhiều tài liệu ghi PASS/hoàn tất, nhưng code hiện tại và môi trường cần artifact command/log để xác minh riêng.
2. **Dependency direction và composition root:** mọi cửa vào phải gọi `p2a-application`; adapter cụ thể phải được wiring ở infrastructure/composition root.
3. **Ownership của module:** chốt `p2a-export`, `p2a-iac`, `p2a-simulation`, Draw.io codec, approval, audit và capability matrix.
4. **Schema/DB/API/MCP migration:** bổ sung compatibility matrix, migration ID, backup, rollback, idempotency.
5. **Concurrency:** SQLite WAL chưa đủ; cần optimistic CAS theo `document_revision` và single-writer policy.
6. **Approval/security:** approval token phải bind proposal/action/actor/revision/fingerprint/expiry/nonce, chống replay.
7. **Artifact provenance/atomicity:** mọi export, proposal, discovery, pricing, simulation, catalog và layout snapshot phải có provenance và rollback.
8. **WASM/feature boundaries:** pure crates phải compile theo feature-level; không kéo HTTP/TLS/OS/DB/Tauri/AWS SDK vào WASM.

---

## 2. Bằng chứng current state

### 2.1. Workspace và code đã tồn tại

`Cargo.toml` hiện đã khai báo các nhóm crate/app lớn:

```text
p2a-schema
p2a-catalog
p2a-validator
p2a-layout
p2a-export
p2a-iac
p2a-simulation
p2a-ports
p2a-security
p2a-ai
p2a-adapters
p2a-persistence
p2a-infrastructure
p2a-application
p2a-wasm
prompt2aws-cli
prompt2aws-server
prompt2aws-mcp
prompt2aws-desktop
```

Đây là bằng chứng **source/scaffold tồn tại**, không tự động chứng minh mọi phase đã hoàn thành.

### 2.2. Application seam hiện tại

`crates/p2a-application/src/lib.rs` hiện đã có:

- `LayoutService` điều phối validator → layout.
- `ExportArchitectureService` điều phối validator → layout → export.
- `ImportArchitectureService` parse → canonicalize → validate.
- Các module AI/cloud/pricing/workspace.

Đây là nền tảng đúng. Refactor cần làm là làm rõ contract, provenance, concurrency và adapter wiring; không cần thay bằng microservices.

### 2.3. Schema hiện tại

`p2a-schema` đã có:

- `schema_version: 1`.
- `spec_revision: 1.2`.
- `topology`/`layout_overrides` separation.
- `TopologyPatch`/`LayoutPatch`.
- `fingerprint_topology`, `fingerprint_layout`, `fingerprint_full`.
- `CatalogRef` và opaque Draw.io projection.
- `SimulationRun` ngoài canonical document.
- `ContainerLayoutOverride.direction` optional cho D10.

Điểm cần bổ sung không phải là thay canonical model, mà là migration/compatibility report và giới hạn kích thước/độ sâu rõ ràng.

### 2.4. Quality gate đã kiểm tra trong phiên rà soát

Đã kiểm tra:

- `cargo check -p p2a-schema`: pass.
- `cargo fmt --all -- --check`: pass.
- Tính toàn vẹn Markdown: code fence cân bằng, không có trailing whitespace.

Chưa thể coi toàn bộ test/workspace gate đã pass trong phiên này vì môi trường Windows GNU gặp:

```text
linker thiếu libgcc_eh/libgcc
```

Workspace WASM cũng từng bị dependency/feature `getrandom` chặn. Vì vậy mọi tài liệu Phase 3–9 đã được điều chỉnh để không coi các con số PASS trong bản nháp là evidence runtime cho đến khi có log/artifact xác minh.

### 2.5. Các vấn đề tài liệu đã phát hiện

- Bản kiến trúc cũ từng dùng tên `ArchFlow/archflow`; đã chuẩn hóa hướng dẫn mới về `prompt2aws`/`p2a-*`.
- Bản model minh họa cũ từng có `position` trong node và `canvas_projection`; đã sửa theo topology/layout/projection contract.
- Master roadmap từng làm Phase 8 phụ thuộc quá chặt vào Phase 7; đã tách Phase 8 offline khỏi online/MiniStack.
- Phase 9 từng yêu cầu native/WASM byte-identical; đã đổi thành canonical normalized output equivalence.
- Phase 8 từng chưa chốt owner IaC/simulation; kế hoạch refactor chốt crate owner riêng.

---

## 3. Target architecture sau refactor

### 3.1. Ranh giới crate

| Nhóm | Owner | Không được chứa |
|---|---|---|
| Canonical domain | `p2a-schema` | HTTP, DB, SDK, UI |
| Catalog/rules | `p2a-catalog` | I/O runtime, HTTP, cache path |
| Validation | `p2a-validator` | Mutation âm thầm, filesystem, SDK |
| Layout | `p2a-layout` | Catalog runtime, I/O, network, OS |
| Export/import | `p2a-export` | Persistence trực tiếp, application policy |
| Terraform | `p2a-iac` | Terraform apply/destroy, cloud SDK |
| Simulation | `p2a-simulation` | AWS SDK, wall clock không kiểm soát, unbounded workload |
| Contracts | `p2a-ports` | Tokio-specific type trong pure port |
| AI pure logic | `p2a-ai` | HTTP, provider SDK, secret storage |
| Security | `p2a-security` | Business workflow, commit document |
| Provider adapters | `p2a-adapters` | Canonical business policy, direct persistence |
| Persistence | `p2a-persistence` | AI/cloud/layout algorithm |
| Wiring/config | `p2a-infrastructure` | Canonical business rule |
| Use cases | `p2a-application` | HTTP DTO, SQL query, CLI formatting |
| Inbound | CLI/server/MCP/WASM/Tauri | Direct outbound adapter calls |

### 3.2. Composition root

Chỉ các composition root được phép lắp implementation:

```text
prompt2aws-cli/main.rs
prompt2aws-server/main.rs
prompt2aws-mcp/main.rs
prompt2aws-desktop/Tauri setup
p2a-wasm/lib.rs (chỉ pure implementations)
```

Mỗi cửa vào gọi `p2a-application`; không import trực tiếp OpenAI/AWS/SQLite implementation để thực hiện nghiệp vụ.

### 3.3. Ownership quyết định

- Draw.io transport: `frontend/drawio-bridge` chỉ lo iframe/`postMessage`.
- Draw.io codec/fidelity: `p2a-export`.
- Preview/validation/approval/commit: `p2a-application`.
- Raw opaque projection contract: `p2a-schema`.
- Terraform: `p2a-iac`.
- Simulation: `p2a-simulation`.
- Approval decision: `p2a-application`/policy port.
- Token signing/expiry/replay: `p2a-security`.
- Audit persistence: `p2a-persistence` qua `AuditLogPort`.
- Catalog semantic capability: curated catalog rules.
- Runtime provider capability: adapter capability matrix.
- Final action policy: application policy là giao của hai nguồn trên.

---

## 4. Kế hoạch refactor theo thứ tự

### R0 — Chốt contract và trạng thái evidence

**Mục tiêu:** Không refactor code trước khi biết contract nào là nguồn sự thật.

Công việc:

1. Cập nhật trạng thái phase từ “PASS/hoàn tất” sang “reported baseline” nếu thiếu artifact.
2. Tạo `docs/evidence/` hoặc thư mục artifact tương đương cho:
   - test output.
   - clippy/fmt output.
   - WASM check output.
   - audit/deny output.
   - baseline metrics.
3. Tạo compatibility matrix:

```text
schema_version / spec_revision
catalog_schema / content_hash
layout_engine_version
exporter_version
DB migration version
API v1
MCP tool schema version
```

4. Chốt các quyết định:
   - E1 PNG/resvg MPL-2.0.
   - `p2a-iac` và `p2a-simulation` crate owner.
   - custom web canvas hay Draw.io bridge là mode chính.
   - native/WASM parity definition.

**DoD:** Có bảng compatibility/provenance và không còn tài liệu nào gọi scaffold là implementation PASS nếu chưa có evidence.

### R1 — Chuẩn hóa naming và tài liệu kiến trúc

Công việc:

1. Dùng `prompt2aws`/`p2a-*` trong mọi tên mới.
2. Loại bỏ tên lịch sử khỏi path, crate, binary, schema field.
3. Đồng nhất kiến trúc đề xuất với Schema DSL revision 1.2.
4. Canonical model trong tài liệu chỉ có `topology`, `layout_overrides`, `projections`.
5. Cập nhật ADR nếu quyết định mới thay đổi ownership hoặc flow.

**Rollback:** Chỉ thay tài liệu/path alias; không đổi schema ID đã phát hành nếu chưa có migration.

**DoD:** grep không còn tên legacy ở vị trí normative; tài liệu kiến trúc và master roadmap cùng dependency matrix.

### R2 — Chuẩn hóa application boundary và dependency direction

Công việc:

1. CLI/server/MCP/WASM/Tauri chỉ gọi `p2a-application`.
2. Adapter cụ thể chỉ được wiring tại composition root.
3. Tách `p2a-ports` pure cancellation abstraction khỏi Tokio.
4. Kiểm tra dependency graph tự động trong CI:
   - pure crates không kéo `tokio`, `axum`, `rusqlite`, `reqwest`, AWS SDK, keyring.
   - adapter crates không được domain import ngược.
5. Giữ `p2a-layout` chỉ phụ thuộc `p2a-schema`.
6. Giữ `p2a-application` không chứa HTTP DTO/SQL/CLI formatting.

**DoD:** `cargo tree`/script dependency gate pass; composition tests pass; pure feature WASM check pass.

**Rollback:** Giữ compatibility re-export/feature adapter trong một release; không di chuyển business logic bằng rename không có transition.

### R3 — Chuẩn hóa schema/document/catalog migration

Công việc:

1. Viết compatibility matrix cho schema 1.1 → 1.2.
2. Migration report gồm:
   - source version.
   - target version.
   - changed fields.
   - warnings.
   - preserved opaque/extensions.
   - rollback backup.
3. Catalog update:
   - active content hash.
   - staged directory.
   - atomic pointer/swap.
   - giữ bản trước để rollback.
4. CatalogRef/resource identity:
   - stable `entry_id`.
   - ARN/resource ID merge policy.
   - unknown resource giữ warning/opaque.
5. Giới hạn document:
   - max bytes.
   - max nesting depth.
   - max nodes/edges/extensions/opaque XML.

**DoD:** Migration idempotent, reject future version, round-trip fixture và rollback test pass.

### R4 — Chuẩn hóa persistence, CAS và recovery

Công việc:

1. Thêm `schema_migrations(version, checksum, applied_at)`.
2. Backup DB trước migration.
3. Thêm recovery khi process chết giữa transaction.
4. Thêm `expected_document_revision` vào mọi write use case/repository.
5. Stale revision trả conflict, không last-write-wins.
6. Chốt single-writer/lock policy cho CLI, Web Server, MCP.
7. `runtime_runs` có owner, status, engine version, fingerprint, retention/expiry.
8. Atomic project file save: temp → flush/fsync policy → rename → rollback.
9. Kiểm tra junction/symlink/path traversal trên Windows.

**DoD:** Hai writer đồng thời không mất update; crash recovery; backup restore; migration upgrade test; audit event đầy đủ.

**Rollback:** Restore DB backup + file pointer trước; không xóa version history khi restore document.

### R5 — Chuẩn hóa approval, proposal và audit

Công việc:

1. Tạo model dùng chung:

```text
ProposalId
ApprovalToken
ApprovalRequest
ApprovalDecision
AuditEvent
```

2. Approval token bind:

```text
proposal_id
action
actor
document_id
expected_revision
fingerprint
expiry
nonce
```

3. One-time use/replay protection.
4. `--yes` chỉ là explicit intent; không bypass token/policy/Edit Gate.
5. Audit phân biệt:
   - user.
   - ai.
   - canvas.
   - cli.
   - mcp-agent:<client>.
6. Technical log, business audit và security log tách riêng.
7. Redact trước log/persist/AI/provider.

**DoD:** replay token bị từ chối; stale proposal bị từ chối; audit không chứa secret; destructive action luôn requires approval.

### R6 — Chuẩn hóa Phase 3 export/import

Công việc:

1. `p2a-export` nhận layout result đã có provenance.
2. Draw.io absolute ↔ relative coordinates có test round-trip.
3. XML/SVG limits:
   - max bytes/depth/cell/symbol.
   - chặn DOCTYPE/ENTITY/external resource.
   - chặn script/event/javascript URI/ID collision.
4. Preserve unknown fields/extensions/opaque pages.
5. Export/import preview không tự ghi đè.
6. CLI/application atomic output và rollback.
7. E1 PNG chỉ làm sau khi approve MPL-2.0 hoặc chọn tool optional.
8. Mermaid lossiness report.

**DoD:** Golden round-trip, security fixtures, native/WASM canonical parity, fidelity report.

### R7 — Chuẩn hóa Phase 4 AI

Công việc:

1. CLI không gọi trực tiếp `p2a-adapters`.
2. `p2a-ai` dùng wire contract tối thiểu, không truyền layout/opaque/raw secret.
3. Redaction/prompt injection defense cho label/XML/AWS metadata/log.
4. Provider egress policy:
   - online/offline.
   - provider/model.
   - data residency.
   - context limit.
5. Self-healing giới hạn rounds + time + tokens + cost.
6. Proposal provenance và atomic commit.
7. Mock adapter là đường offline.

**DoD:** no coordinate/XML injection, no secret leakage, conflict/approval/retry tests.

### R8 — Chuẩn hóa Phase 5–6 local server/MCP

Công việc:

1. API `/api/v1` versioned, stable DTO/error envelope.
2. SSE event schema/version, cancellation, backpressure, max streams.
3. Local token:
   - process/session scoped.
   - expiry/rotation.
   - constant-time compare.
   - không nằm trong URL/referrer/log.
4. Host/Origin/CSRF/DNS rebinding tests.
5. MCP protocol negotiation, malformed frames, cancellation, shutdown, replay token.
6. MCP và Web Server dùng chung application/repository/lock policy.
7. Tool/resource response bounded/paginated/redacted.

**DoD:** offline E2E, two-writer conflict, API/MCP contract tests, token security tests.

### R9 — Chuẩn hóa Phase 7–8 Cloud Workbench

Công việc:

1. Discovery result provenance/scan ID/capability snapshot.
2. Pagination/throttle/AccessDenied/partial failure mocks.
3. Stable ARN/resource ID merge; stale/deleted resource policy.
4. AWS account/region/partition/IAM boundary.
5. MiniStack DNS rebinding/redirect/loopback policy.
6. `p2a-iac`:
   - HCL escaping/injection/cycle.
   - no provider credentials.
   - atomic bundle/rollback.
   - approval bind fingerprint/revision.
7. `p2a-simulation`:
   - bounded trace/memory/events/time.
   - terminal cancellation/timeout/limit status.
   - deterministic native/WASM.
   - retention policy.
8. Pricing:
   - source/hash/effective date/TTL/currency/confidence.
   - online vs offline discrepancy report.

**DoD:** offline workbench, mock cloud contracts, artifact provenance, no destructive execution.

### R10 — Chuẩn hóa Phase 9 release

Công việc:

1. WASM input/resource/time budget và no-network default.
2. WASM parity theo canonical normalized output.
3. Tauri IPC version/capability/path allowlist.
4. CSP, signing/notarization, SBOM, update signature verification.
5. Release manifest bind:

```text
app version
schema/spec revision
DB migration
catalog hash
layout/export engine version
artifact hashes
```

6. Update/migration failure rollback.
7. Layout 2F patch độc lập, metric threshold/trade-off, runtime/memory budget, rollback.

**DoD:** cross-platform smoke, recovery, signing/provenance, release gates có log thật.

---

## 5. Migration và rollback contract dùng chung

Mọi thay đổi có khả năng ảnh hưởng dữ liệu hoặc artifact phải đi qua:

```text
read current version
    ↓
create backup/checkpoint
    ↓
validate preconditions
    ↓
stage new output / transaction
    ↓
validate postconditions + fingerprints
    ↓
atomic publish
    ↓
audit success

failure:
    ↓
rollback pointer/transaction/backup
    ↓
audit failure
```

### Không hỗ trợ downgrade âm thầm

- Schema tương lai: reject.
- DB migration tương lai: vào recovery mode, không tự hạ schema.
- Catalog content hash không khớp: giữ bản active.
- Proposal stale: conflict/rebase, không last-write-wins.
- Export/import lỗi giữa chừng: file đích cũ phải còn nguyên.
- Release update lỗi: khôi phục bản app/database/catalog trước.

---

## 6. Quality gates refactor

### Gate tài liệu/contract

- [ ] Master roadmap và 9 phase dùng cùng dependency matrix.
- [ ] Không còn tên legacy `archflow-*` ở normative path/name.
- [ ] Canonical model không có position/layout trong topology.
- [ ] Ownership Draw.io/IaC/simulation/approval/audit đã chốt.
- [ ] Compatibility matrix schema/API/MCP/DB/catalog đã có.

### Gate Rust/dependency

```powershell
. .\scripts\windows-gnu-env.ps1
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -j 2 -- -D warnings
cargo test --workspace --all-features -j 2
cargo tree -e features
cargo audit
cargo deny check
```

Pure crate WASM phải chạy theo nhóm/feature:

```powershell
cargo check -p p2a-schema -p p2a-catalog -p p2a-validator -p p2a-layout -p p2a-application --target wasm32-unknown-unknown -j 2
cargo check -p p2a-export --no-default-features --target wasm32-unknown-unknown -j 2
cargo check -p p2a-iac -p p2a-simulation -p p2a-ports -p p2a-ai --target wasm32-unknown-unknown -j 2
```

### Gate security/data

- [ ] Migration upgrade/recovery.
- [ ] CAS/two-writer conflict.
- [ ] Approval replay/stale token.
- [ ] XML/SVG/AI/HTTP/MCP limits.
- [ ] Secret redaction.
- [ ] Path/junction traversal.
- [ ] Atomic output rollback.
- [ ] Discovery partial failure/throttling.
- [ ] Simulation cancellation/limit.

### Gate artifact

Mỗi artifact phải có:

```text
schema/spec version
document revision
fingerprint(s)
engine/exporter version
catalog hash nếu liên quan
actor/source
fidelity/status
created/expiry/retention nếu runtime
```

---

## 7. Những gì chưa cần làm

Không mở rộng phạm vi refactor thành:

- Microservices.
- Multi-tenant SaaS.
- Realtime collaboration xuyên Internet.
- Terraform apply/destroy platform.
- Full AWS deployment automation.
- Hỗ trợ mọi cloud provider.
- Tối ưu layout 2F trước khi baseline ổn định.
- BYOK AI trực tiếp trong WASM nếu chưa có data-egress consent.
- Thay React/Web Canvas bằng framework khác chỉ vì công nghệ.
- Thay SQLite bằng PostgreSQL khi sản phẩm vẫn local-first.

---

## 8. Thứ tự thực hiện đề xuất

```text
R0 Evidence + decisions
    ↓
R1 Naming + canonical architecture docs
    ↓
R2 Application boundary + dependency gates
    ↓
R3 Schema/catalog migration contract
    ↓
R4 Persistence CAS + migration/recovery
    ↓
R5 Approval/audit/security contract
    ↓
R6 Export/import hardening
    ↓
R7 AI egress/proposal hardening
    ↓
R8 Server/MCP API/concurrency hardening
    ↓
R9 Cloud/IaC/simulation artifact hardening
    ↓
R10 WASM/Tauri/release hardening
    ↓
Resume phase-specific feature work
```

Không nên bắt đầu viết tính năng mới của Phase 3–9 trước khi hoàn thành tối thiểu **P0: R0–R5**.

---

## 9. P0/P1/P2 ưu tiên

### P0 — Chặn triển khai feature tiếp theo

1. Chốt tên/nguồn kiến trúc chính thức `prompt2aws`.
2. Chốt ownership `p2a-iac`, `p2a-simulation`, Draw.io, approval, audit.
3. Sửa dependency direction về composition root/application.
4. Chốt schema/DB/API/MCP compatibility và migration contract.
5. Chốt CAS/concurrency và approval token.
6. Chốt E1 MPL-2.0 hoặc loại PNG khỏi MVP.
7. Tái xác minh quality gates bằng artifact thật.

### P1 — Trước Local Web/MCP/Cloud Workbench

1. Persistence backup/recovery/retention.
2. API/SSE/MCP versioning và bounded output.
3. Prompt injection/data-egress policy.
4. XML/SVG/AI/HTTP limits.
5. Discovery merge/stale-resource policy.

### P2 — Trước v1 release

1. IaC/pricing/simulation provenance/rollback.
2. Native/WASM parity.
3. Tauri signing/update rollback/SBOM.
4. Layout 2F quantitative acceptance.
5. Cross-platform migration/recovery matrix.

---

## 10. Decision log

| Decision | Kết luận |
|---|---|
| Có thiết kế lại toàn bộ không? | **Không.** Giữ modular monolith + Hexagonal/Clean + local-first. Refactor boundary/contracts trước feature. |
| Có tách microservices không? | **Không.** Chưa có bằng chứng scale/vận hành cần tách. |
| Draw.io là canonical model không? | **Không.** `p2a-schema` topology/layout/projection là canonical; Draw.io là codec/projection. |
| Terraform nằm ở đâu? | `p2a-iac` riêng, không nhồi vào `p2a-export`. |
| Simulation nằm ở đâu? | `p2a-simulation` pure riêng; MiniStack hybrid ở adapter/application. |
| Approval nằm ở đâu? | Decision ở application/policy; token security ở `p2a-security`; persistence audit ở `p2a-persistence`. |
| WASM parity là gì? | Canonical normalized output tương đương, không phải bundle byte-identical. |
| Khi nào tiếp tục Phase 3–9? | Sau P0 R0–R5 và quality evidence thật. |

---

## 11. Kết luận

Thiết kế 9 phase hiện tại **không cần đập bỏ**. Nó đã có nền tảng tốt và các module tương lai đã được phân ranh tương đối rõ. Nhưng cần thực hiện refactor nền tảng trước khi phát triển tiếp để tránh các lỗi khó sửa về sau:

- application boundary bị bypass;
- schema/DB/API không migrate được;
- Web/MCP/CLI ghi đè lẫn nhau;
- approval token bị replay;
- artifact không truy xuất được nguồn;
- WASM bị kéo dependency native/network;
- tài liệu tuyên bố PASS nhưng không có evidence;
- Draw.io/IaC/simulation/audit có nhiều owner.

**Quyết định cuối:** giữ nguyên kiến trúc tổng thể, thực hiện refactor theo R0–R10, chặn feature mới ở P0 cho đến khi contract/migration/concurrency/approval/evidence được chốt và kiểm chứng.