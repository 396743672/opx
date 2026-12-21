# 04 · 备份远程恢复 / 下载还原 — 增量技术契约

> 项目：opx（Tauri 2 + Rust `opx-core` + Vue 3，Windows 11 / Linux）
> 作者：高见远（首席架构师） · 日期：2026-12-21 · 状态：契约稿（待 team-lead 一致性对齐）
> 本轮范围：**只出增量契约，不写实现代码、不开分支**。上游消费 `02-technical-spec.md`（下称「02 Spec」）与 team-lead 转达的用户三项决策。下游：前端 / 后端 / 设计师。
> 本契约是 **02 Spec 的增量**：02 Spec §1「本轮不做远端恢复」由本文解除；02 Spec §6.6「远端下载 → sha256 → backups/<id>/ → restore_snapshot」预留路径在本文落地为可签发契约。凡本文与 02 Spec 冲突处，**以本文为准**；凡本文未提及处，**沿用 02 Spec**。

---

## §0 规格契约（spec-as-contract 落地）

### 0.1 用户已拍板决策（不可改，本文据此设计）

| # | 决策 | 对契约的约束 |
|---|---|---|
| D1 | **元数据来源**：上传时补传 manifest sidecar 到远端；恢复时读它自动识别软件/版本并重建本地 manifest；旧备份无 sidecar 需手动补 | §2 定义 sidecar 格式 + 上传侧 finalize 写入；§4 定义重建 + 手动补录 |
| D2 | **入口**：设置页「备份同步」tab 新增「从远端恢复」区（与目的地配置同处） | §3.4 落点 `BackupSyncTab.vue`；**不新建路由页** |
| D3 | **凭证**：新系统重新录入目的地 + 凭证（百度重新 OAuth），不做凭证导出导入 | §3.3 三条新命令均依赖已录入凭证；§6.4 明确不提供凭证迁移 |

### 0.2 目标与成功标准（可验收）

- [ ] 在「备份同步」tab 选一个已录入凭证的目的地 → `list_remote_backups` 列出远端的 `<snapshot_id>.zip`（含日期分层目录、旧备份）（证据：`list_remote_backups` 命令 + `RemoteBackupEntry[]`）
- [ ] 选一条远端备份 + 目标已装实例 → `download_remote_backup` 完成 → 校验 sha256 → zip 落到 `<backups>/<新id>/<snapshot_id>.zip`，本地 manifest 重建（证据：`backup-restore-progress(done)` + `list_snapshots(新id)` 含该条）
- [ ] 新 sidecar 备份自动识别 source_key / source_version（无需手填）（证据：`RemoteManifestSidecar.snapshot` 合并进本地 manifest）
- [ ] 旧备份（无 sidecar）走手动补录 → 同样可被 `restore_snapshot` 识别（证据：`import_remote_manifest` 命令 + UI 表单）
- [ ] sha256 不符 → 不落 zip、不改 manifest、报 `i18n:backupTransferIntegrityMismatch`（证据：§7 AC-03）
- [ ] 五后端均可列出并下载（证据：§7 AC-08 ~ AC-12）

### 0.3 本次不做（out-of-scope）—— 杜绝镀金

- **不改 `restore_snapshot` 的任何代码**：下载/重建完成后，快照出现在常规「备份/恢复」对话框，由既有 `restore_snapshot(force)` 完成实际恢复；跨大版本 `force` 走既有流程（§4.3）。
- **不做下载断点续传（MVP）**：失败从 0 重下，理由见 §7 AC-14 / §9 ADR-010。
- **不做下载取消命令（MVP）**：trait 保留 `cancel: &CancellationToken` 参数（仅由应用关停触发），不暴露 `cancel_remote_download`（理由见 §9 ADR-010）。
- **不提供凭证导出/导入、不迁移百度 OAuth token**（D3）：新系统重新录入 + 重新授权。
- **不新建独立页面 / 独立对话框组件**：入口只在 `BackupSyncTab.vue` 内新增一个区（D2）。
- **不新增任何 Cargo 依赖**：list/download 复用 02 Spec §0.3 已锁 crate 的读 API（§1.4）。
- **不改上传侧幂等 / 保留策略 / 路径模板 / 凭证存储 / 事件骨架**（02 Spec §2–§6）；唯一上传侧改动是 `finalize` 多写一个 sidecar（§2.3）。
- **不改 `DownloadResult` 以外的命令返回**：既有 14 条传输命令契约不变。

### 0.4 版本锚定（沿用 02 Spec §0.3，抓取日 2026-12-17）

| 依赖 | 版本 | 本契约用到的读 API |
|---|---|---|
| `reqwest` | 0.13.4（已锁） | `GET` + `bytes_stream()`（WebDAV / 百度单文件下载）、PROPFIND（复用 `webdav.rs`） |
| `tokio` | 1.52.3（已锁） | 异步调度、超时 |
| `sha2` | 0.10.9（已锁） | `integrity::sha256_reader` 流式计算 |
| `ssh2` | 0.9.7（已锁） | `Sftp::readdir(path) -> Vec<(PathBuf, FileStat)>`、`Sftp::open(path) -> File`（`impl Read`）、`FileStat::len` |
| `suppaftp` | 13.1.0（已锁） | `nlst`（复用 `ftps.rs`）+ `retr`/等价流式下载 API（**实现前按 docs.rs 13.1.0 核对签名**，不确定则用 `AsyncFtpStream::retr` 等价读流，不引入新 crate） |
| `tempfile` | 已锁 | `NamedTempFile::new_in(target_dir)` + `persist_keeping_readonly`（Windows 只读位） |

> **零新增依赖**：list/download 全部使用上述 crate 既有的读接口；不引入官方网盘 SDK（沿用 02 Spec §8.4）。

### 0.5 内嵌已知坑（硬约束，实现时必须事前规避）

1. **远端 key 是外部不可信边界**：`remote_key` 由前端回传（虽源自 `list_remote`），必须在命令层当「用户输入」校验（§6.1）；不得直接拼接为本地路径。
2. **本地落点永远由 `target_installed_id` + 校验过的 `snapshot_id` 构造**，不经 `remote_key`；复用 `service::snapshot_zip_path()` 同款口径（`data_dir()/backups/<id>/<sid>.zip`）。
3. **Windows 只读位坑**：覆盖已存在的只读 zip 会失败；落地/写 sidecar/写 manifest 一律走 `paths::write_file_restricted`（清只读→写→收紧）或 `paths::persist_keeping_readonly`（临时文件 + rename，保留只读态）；**禁止 write 后单独 restrict**。
4. **校验顺序不可颠倒**：先取 sidecar → 下载 zip 并算 sha256 → 比对 → 通过才落 zip（§2.4）。比对失败必须删 staging，绝不落半截 zip。
5. **sha256 sidecar 命名**：上传侧写的是 `<snapshot_id>.zip.sha256`（不是 `<snapshot_id>.sha256`）；新增 manifest sidecar 用 **不同名** `<snapshot_id>.manifest.json`，二者不得混淆。
6. **`SnapshotMeta` 不复制字段**：sidecar 内嵌 `snapshot: SnapshotMeta`（`models/software.rs:227`，9 字段），前端 TS 直接复用 `src/models/software.ts:298` 的 `SnapshotMeta`，禁止另造一套近似结构。
7. **未知 schema_version 大声失败**：读到未知版本 sidecar → `ManifestInvalid`，不静默当旧备份处理。
8. **secret 不进日志/错误/事件**：沿用 `Secret` 的 `Debug` 脱敏 + `TransferError::detail()` 只带 id + 百度 `without_url()`。
9. **i18n 产生端与词条表同改**：新增错误码/阶段码必须 `zh-CN.ts` 与 `en-US.ts` 双份补齐（§3.5）。
10. **前端 invoke 唯一入口**：三条新命令从 `@/utils/ipc` 导入；进度事件从 `@/utils/transport` 的 `listen` 订阅（02 Spec §0.4 #8）。

### 0.6 端到端验证步骤（收尾即验收，Phase 实现完成后跑）

```bash
# 1. 后端基线（并行连跑 ≥3 次全绿）
cargo test --lib && cargo test --lib && cargo test --lib
# 2. 前端类型
npx vue-tsc --noEmit
# 3. 端到端核心成功流（Tauri 桌面，LocalDir 目的地）
#    a. 机器 A：有已装实例 → 手动建快照 → 上传到「本地目录」目的地（写 manifest sidecar）
#    b. 把该目录整体拷到机器 B（模拟新系统）→ 机器 B 重新装同软件（新 installed_id）+ 重新录入同一目的地
#    c. 设置页「备份同步」tab → 「从远端恢复」→ 选目的地 → 列出远端备份（应看到该 zip + has_manifest=true）
#    d. 选目标实例 → 下载 → 断言 backup-restore-progress(phase=done) 且 sha256 与源端一致
#    e. 切到常规备份/恢复对话框 → 断言该快照出现在新实例列表（source_key/version 正确）
#    f. 点恢复 → 成功（若跨大版本，先失败提示 force，再 force 成功）
# 4. 关键错误流
#    g. 篡改远端 zip 一个字节（或 .sha256 sidecar）→ 下载 → 断言失败 i18n:backupTransferIntegrityMismatch，
#       backups/<新id>/ 无该 zip，manifest 无该条，inbox staging 已清理
#    h. 删掉远端 .manifest.json（模拟旧备份）→ 下载 → 走手动补录表单 → 提交 → 恢复成功
#    i. HTTP 通道调用三条新命令 → 断言 409 desktop_only
```

---

## §1 增量 trait 契约（定义 / 实现 / 消费者三角闭合）

### 1.1 `TransferBackend` 增量方法（点名文件：`crates/opx-core/src/services/backup_transfer/backend.rs`）

现有 trait 只覆盖上传方向（`test` / `upload_chunk` / `remote_size` / `finalize` / `apply_retention`）。新增两方法、**修改一方法签名**：

```rust
#[async_trait]
pub trait TransferBackend: Send + Sync {
    // —— 以下为既有方法（不变）——
    fn kind(&self) -> &'static str;
    async fn test(&self, dest: &Destination) -> Result<TestResult, TransferError>;
    async fn upload_chunk(&self, dest: &Destination, cred: Option<&Secret>, job: &TransferJob,
        offset: u64, chunk: &[u8], cancel: &CancellationToken) -> Result<u64, TransferError>;
    async fn remote_size(&self, dest: &Destination, job: &TransferJob) -> Result<Option<u64>, TransferError>;
    /// 【签名变更】新增 manifest 参数：与 .sha256 一起写 sidecar（§2.3）
    async fn finalize(&self, dest: &Destination, job: &TransferJob, sha256_hex: &str,
        manifest: &RemoteManifestSidecar) -> Result<(), TransferError>;
    async fn apply_retention(&self, dest: &Destination, keep: usize) -> Result<(), TransferError>;

    // —— 以下为新增（下载方向）——
    /// 列出远端备份：递归扫描 dest.remote_base 下所有 <snapshot_id>.zip。
    /// 返回条目按 snapshot_id（= 文件名 stem）倒序（新→旧）。cred 可缺省（匿名后端）。
    async fn list_remote(&self, dest: &Destination, cred: Option<&Secret>)
        -> Result<Vec<RemoteBackupEntry>, TransferError>;

    /// 下载单个远端对象到 local_path（流式，边下边算 sha256）。
    /// entry 可为 zip 条目，也可为 entry.sidecar(kind) 派生的 sidecar 条目（§1.2）。
    /// cancel 被取消 → TransferError::Cancelled；不负责落地/校验，由 restore_service 负责（§2.4）。
    async fn download_remote(&self, dest: &Destination, cred: Option<&Secret>,
        entry: &RemoteBackupEntry, local_path: &Path, cancel: &CancellationToken)
        -> Result<DownloadedFile, TransferError>;
}
```

> **为什么 `finalize` 改签名而非另加方法**：sidecar 必须与 `.sha256` 在同一次 finalize 内原子写入，避免「zip 已提交但 sidecar 缺失」的中间态；另加方法会引入时序缝隙。`finalize` 的 5 个实现 + `backend.rs` 的 `Fake` 测试桩都要同步加 `manifest` 参数（机械改动）。

### 1.2 新模型（点名文件：`crates/opx-core/src/services/backup_transfer/model.rs`）

```rust
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteEntryKind { SnapshotZip, ManifestSidecar, ChecksumSidecar, Unknown }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteBackupEntry {
    pub key: String,                  // 后端原生完整远端键/路径；对前端不透明
    pub snapshot_id: String,          // 从文件名 stem 解析；sidecar 条目沿用父 id
    pub filename: String,             // basename，如 20261217_093104.zip
    pub kind: RemoteEntryKind,
    pub size_bytes: u64,              // 服务端未报告时 0（webdav/ftps 常见）
    pub modified_at: Option<String>,  // RFC3339（尽力），解析不了为 None
    pub has_manifest: bool,           // 仅 SnapshotZip 有意义：同目录存在 <id>.manifest.json
    pub has_checksum: bool,           // 仅 SnapshotZip 有意义：同目录存在 <id>.zip.sha256
}

impl RemoteBackupEntry {
    /// zip 条目 → 其校验 sidecar 条目（key = "<id>.zip.sha256"）
    pub fn checksum_entry(&self) -> Self { /* 派生，kind=ChecksumSidecar */ }
    /// zip 条目 → 其元数据 sidecar 条目（key = "<id>.manifest.json"）
    pub fn manifest_entry(&self) -> Self { /* 派生，kind=ManifestSidecar */ }
}

/// 内部类型：download_remote 的返回，不暴露给命令层前端。
#[derive(Debug, Clone)]
pub struct DownloadedFile {
    pub local_path: std::path::PathBuf,
    pub bytes_written: u64,
    pub sha256_hex: String,           // 下载流实时计算（integrity::sha256_reader）
}

/// 命令返回（§3）：不返回本地绝对路径给前端（安全面）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadResult {
    pub snapshot_id: String,
    pub installed_id: String,         // = target_installed_id
    pub destination_id: String,
    pub size_bytes: u64,
    pub sha256_hex: String,
    pub manifest_source: ManifestSource, // Sidecar | Manual | None
    pub error_code: Option<String>,   // i18n:key（失败态时携带）
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ManifestSource { Sidecar, Manual, None }

/// 旧备份手动补录的输入（§4.4）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualSnapshotMeta {
    pub source_key: String,           // 必填，非空
    pub source_version: String,       // 必填，非空
    pub created_at: String,           // RFC3339
    pub name: Option<String>,
    pub note: Option<String>,
}
// id = remote_key 解析出的 snapshot_id；major_version 由 source_version 计算；
// size_bytes = 已落地 zip 的实际大小；format = "zip"（服务端填充，前端不传）
```

`RemoteManifestSidecar` 定义见 §2.1（放 `model.rs`）。

### 1.3 五后端实现要点（每个都要能列出 + 下载单文件）

| 后端 | 文件 | `list_remote` 实现要点 | `download_remote` 实现要点 |
|---|---|---|---|
| **LocalDir** | `backends/local_dir.rs` | `walkdir::WalkDir::new(resolved_base)` 递归收集 `*.zip`（排除 `.part`），`strip_prefix(base)` 得相对 key；`has_manifest`/`has_checksum` 用 `Path::with_extension` 派生兄弟文件 `exists()`；`modified_at` 取 `metadata.modified()` 转 RFC3339 | `std::fs::File::open(full)` → `integrity::sha256_reader` 边读边写入 `local_path`（复用 `write_file_restricted` 口径， staging 目录新建无需清只读）；每帧检查 `cancel` |
| **SFTP** | `backends/sftp.rs` | `spawn_blocking` 内同步 `Sftp::readdir` 递归（深度上限 6 / 目录上限 300，防环）；`FileStat::len()` 取大小；`is_dir()` 判目录 | `spawn_blocking` 内 `Sftp::open(key)` → `File: Read` → 流式写 + 算 hash；每帧检查 `cancel` |
| **WebDAV** | `backends/webdav.rs` | `PROPFIND Depth: infinity`（复用 `parse_propfind_hrefs`，现有 `apply_retention` 已用）→ 过滤 `*.zip`；`size_bytes` 用 `parse_propfind_content_length`（尽力，失败 0） | `client.get(url)` → `bytes_stream()` → 流式写 + 算 hash；外层 `timeout(chunk_timeout)`；遵循 §8.2 SSRF / §8.3 TLS 校验 |
| **FTPS** | `backends/ftps.rs` | `nlst(Some(&base))` 递归（复用现有 `nlst`，`cwd` 切换 + 深度上限）；`size()` 尽力取大小 | `retr` / 等价流式 API 读流 → 写 + 算 hash；显式 TLS（login 前 `into_secure`，沿用 02 Spec §0.3）；**签名实现前按 docs.rs 13.1.0 核对** |
| **百度（CloudApi）** | `backends/baidu.rs` | `list_dir`（xpan `method=list`，现有函数）递归 BFS（深度 6 / 目录 300，复用 `apply_retention` 的遍历逻辑）；`size`/`server_mtime` 取元数据；token 失效走 `token()` 刷新 | xpan `method=download` 单文件：先取 dlink（`access_token` 仅 query，`without_url()` 脱敏）→ `client.get(dlink).bytes_stream()` 流式写 + 算 hash；token 失效 `force_refresh` 重试一次 |

> **Smb**：`DestinationKind::Smb` 枚举存在但未注册 backend（02 Spec §2.3）；`list_remote` / `download_remote` 不实现，注册表无此 key，选中即 `UnknownKind`。

### 1.4 async 边界与错误映射

- **所有新增 trait 方法为 async**（`#[async_trait]`，与既有方法一致）；LocalDir 同步 IO 直接在 async 内执行（本地 FS，无事件循环阻塞风险，沿用 `upload_chunk` 同款）；SFTP 用 `spawn_blocking` 隔离 ssh2 同步 API（沿用既有模式）。
- **错误归一化**：公共接口只暴露 `TransferError`（02 Spec §2.3 / runtime-defensive §三.2）。映射表：

| 场景 | 映射为 `TransferError` | i18n key |
|---|---|---|
| 远端连不上 / 握手失败 / 5xx | `Unreachable { dest_id }`（可重试） | `backupTransferUnreachable` |
| 凭证缺失 / 未授权 / token 失效且刷新失败 | `CredentialMissing` / `AuthRequired` / `AuthFailed` | 对应既有 key |
| 远端 key 不存在（下载/列目录 404） | **`RemoteNotFound(String)`**（新增，不可重试） | `backupTransferRemoteNotFound`（新增） |
| 校验 sidecar 缺失 | **`ChecksumMissing { snapshot_id }`**（新增，不可重试） | `backupTransferChecksumMissing`（新增） |
| sidecar 格式坏 / schema 版本未知 | **`ManifestInvalid(String)`**（新增，不可重试） | `backupTransferManifestInvalid`（新增） |
| sha256 不符 | `IntegrityMismatch { dest_id, snapshot_id }`（不可重试） | `backupTransferIntegrityMismatch`（既有） |
| 路径逃逸 / 非法 snapshot_id | `InvalidPath(String)`（不可重试） | `backupTransferInvalidPath`（既有） |
| 目标实例不存在 | `SoftwareNotFound(String)` | `backupTransferSoftwareNotFound`（既有） |
| 用户取消 | `Cancelled` | `backupTransferCancelled`（既有） |
| 其他 IO / 协议 | `Io(detail)`（detail 已脱敏） | `backupTransferUnreachable`（既有兜底） |

> 三个新错误变体须同步补进 `error.rs` 的 `i18n_name()` / `detail()` / `is_retryable()`（均不可重试），并补中英词条（§3.5），补 `retryable_matrix` 单测。

### 1.5 能力缝三角闭合表

| 能力 | 定义 | 实现 | 消费者 | 默认值 | 失败语义 |
|---|---|---|---|---|---|
| 远端列举 | `TransferBackend::list_remote` | 5 backend（§1.3） | `TransferService::list_remote_backups` → 命令 | 无默认，未知 kind → `UnknownKind` | 连接失败→`Unreachable`；目录不存在→空列表（非错误） |
| 远端下载 | `TransferBackend::download_remote` | 5 backend（§1.3） | `restore_service::download_verified` | 无默认 | `Cancelled` 保留 staging 供清理；IO 失败→`Io` |
| sidecar 写 | `finalize(manifest: &RemoteManifestSidecar)` | 5 backend（§2.3） | `runner::attempt_upload` | 无（强制写） | 写失败→finalize 失败→job failed，zip 保留（不静默） |
| 完整性校验 | `integrity::sha256_reader`（既有） | sha2 流式 | `restore_service::download_verified` | 强制，不可关 | 不符→`IntegrityMismatch`，删 staging，不落 zip |
| 元数据重建 | `software_manager::backup::upsert_snapshot_meta`（新增 pub API） | 复用 `read_manifest`+`write_manifest` | `restore_service::rebuild_manifest` | 按 id upsert | 目标实例不存在→`SoftwareNotFound`；写失败→命令失败，zip 已落地但 manifest 未更新（可重试 `import_remote_manifest`） |

> **孤儿能力检查**：五项均有真实消费者。不预留「未来扩展」空接口；`cancel` 参数有真实生产者（应用关停）但 MVP 无命令触发（§0.3 已声明 deferred，不算孤儿）。

---

## §2 manifest sidecar 格式（D1 落地）

### 2.1 文件名与 JSON 结构

- **文件名**：`<snapshot_id>.manifest.json`，与 `<snapshot_id>.zip` **同目录**（远端路径模板产生的任意层级下，均与该 zip 同级）。
- **与校验 sidecar 区别**：校验 sidecar 是 `<snapshot_id>.zip.sha256`（既上传侧 finalize 已写，明文 hex）。两者独立，不可混用。

Rust（`model.rs`）：

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteManifestSidecar {
    pub schema_version: u32,          // = 1；未知 → ManifestInvalid（大声失败）
    pub installed_id: String,         // 上传时的来源实例 id（仅溯源，不用于恢复落点）
    pub snapshot: SnapshotMeta,       // 复用 models/software.rs:227 的 9 字段，不复制
    #[serde(default)]
    pub cloud: Option<CloudMeta>,     // 仅 CloudApi（百度）填
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudMeta {
    pub provider: String,             // "baidu"
    pub remote_base: String,
    pub uploaded_at: String,          // RFC3339
}
```

JSON 示例：

```json
{
  "schema_version": 1,
  "installed_id": "9f3a...（旧实例 uuid）",
  "snapshot": {
    "id": "20261217_093104",
    "created_at": "2026-12-17T09:31:04+08:00",
    "source_key": "postgresql",
    "source_version": "16.2",
    "major_version": 16,
    "size_bytes": 52428800,
    "format": "zip",
    "name": null,
    "note": null
  },
  "cloud": { "provider": "baidu", "remote_base": "/apps/opx", "uploaded_at": "2026-12-17T09:35:00+08:00" }
}
```

> **`installed_id` 不参与恢复落点**：新系统 `installed_id` 是新的 uuid（D3）；sidecar 里的旧 id 仅作溯源展示，落点一律用命令入参 `target_installed_id`（§6.1）。

### 2.2 上传侧写入时机

- 位置：`runner::attempt_upload` 的 verifying 阶段，在 `backend.finalize(dest, &job, &hash, &manifest).await` 一行内完成（§1.1 签名变更）。
- `manifest` 来源：`runner` 在 finalize 前从本地 `backup::list_snapshots(&job.installed_id)` 找 `job.snapshot_id` 对应的 `SnapshotMeta`（本地 manifest 是权威源，无需另造）；组装 `RemoteManifestSidecar { schema_version: 1, installed_id: job.installed_id.clone(), snapshot: meta, cloud: dest.cloud_provider 决定 }`。若本地 manifest 找不到该条 → `SnapshotNotFound`（不应发生，大声失败）。
- 各 backend 在 finalize 内：写完 `.sha256` 后，把 `serde_json::to_vec_pretty(manifest)` 用各自写通道（local_dir 用 `write_file_restricted`；sftp/webdav/ftps 用各自的 put/write；百度用 `upload_small_file`）写到 `<id>.manifest.json`。
- **原子性**：zip 的 `.part → .zip` rename 与两个 sidecar 写入应在同一次 finalize 完成；任一 sidecar 写失败 → finalize 返回 Err → job `failed`（zip 已落，可重传覆盖，幂等键 `(snap,dest)` 保证）。

### 2.3 下载侧读取与校验顺序（不可颠倒）

```
download_remote_backup(dest_id, remote_key, target_installed_id)
  │
  ├─ 0. 命令层校验 remote_key（§6.1）→ 解析 snapshot_id；按 dest_id 取 Destination + cred
  ├─ 1. [先 sidecar]  staging 目录 <app_data>/backup_transfer/inbox/<download_id>/
  │      ├─ if has_checksum: download_remote(entry.checksum_entry()) → <id>.zip.sha256 → 读 expected hex（trim，大小写不敏感）
  │      └─ if has_manifest: download_remote(entry.manifest_entry()) → <id>.manifest.json → 暂存（步骤 5 解析）
  │      └─ 若 has_checksum=false → ChecksumMissing（无校验基线，拒绝继续）
  ├─ 2. [比 sha256]   download_remote(zip entry) → staging/<id>.zip.part，流式算 computed hash
  ├─ 3. 比对 computed == expected？不等 → 删整个 staging → IntegrityMismatch（不重试）
  ├─ 4. [再落 zip]    staging part → <backups>/<target_installed_id>/<id>.zip
  │      └─ tempfile in target_dir + persist_keeping_readonly（Windows 只读位 + 原子 rename）
  └─ 5. [重建 manifest] 见 §4（sidecar 自动 / 手动补录）
```

- `download_id` 用 `config::new_id()`（uuid v4）；staging 目录权限收紧（`restrict_file_permissions` 同款），失败/成功后清理。
- 步骤 1 的 `has_manifest=false` 不阻断流程：zip 仍可下载并校验，但 `manifest_source=None`，需走 §4.4 手动补录。
- 进度事件：步骤 1 → `phase=listing`；步骤 2 → `phase=downloading`；步骤 3 → `phase=verifying`；步骤 4 → `phase=landing`；完成 → `phase=done`（§3.4）。

---

## §3 新命令契约（API 由架构师签发；归属约定同 02 Spec §7）

> **归属约定**：本节即命令契约（参数 / 返回 / 错误 / 桌面独占）。后端可追加「实现注记」小节说明实现细节，**不得改契约字段**；要改必须先回到本节修订并经 team-lead 同步前后端。

### 3.1 命令表（3 条，返回类型在 `model.rs`）

错误语义统一：命令返回 `Result<T, String>`，错误串 `i18n:backupTransfer<Xxx>`（`err()` 经 `to_i18n_key()`）；全部 `pub async fn`，薄壳只做参数校验 + 调 core + 错误转 key。

| 命令名 | 入参 | 返回 | 错误语义 | 长任务? | 桌面独占? |
|---|---|---|---|---|:---:|
| `list_remote_backups` | `dest_id: String` | `Vec<RemoteBackupEntry>` | 目的地不存在→`NoDestination`；凭证缺失→`CredentialMissing` / `AuthRequired`；连接失败→`Unreachable` | 否（带 15s 超时） | **是（409）** |
| `download_remote_backup` | `dest_id: String`, `remote_key: String`, `target_installed_id: String` | `DownloadResult` | 非法 key→`InvalidPath`；远端不存在→`RemoteNotFound`；校验缺失→`ChecksumMissing`；sha 不符→`IntegrityMismatch`；目标实例不存在→`SoftwareNotFound` | **是**（后台执行，进度走事件；命令 await 完成） | **是（409）** |
| `import_remote_manifest` | `dest_id: String`, `remote_key: String`, `target_installed_id: String`, `manual: ManualSnapshotMeta` | `SnapshotMeta` | 字段非法→`InvalidPath` / `SoftwareNotFound`；zip 未落地→`RemoteNotFound` | 否 | **是（409）** |

> **`download_remote_backup` 为何是「长任务但同步返回」**：命令 await 下载完成并返回 `DownloadResult`，前端在 await 期间靠 `backup-restore-progress` 事件驱动进度条（不阻塞 UI 线程，Tauri async command 不占主线程）。好处：无需 job 持久化、无需第 4 条查询命令；代价：应用关停会中断下载（staging 下次启动清理，见 §0.3 不续传）。

### 3.2 命令层校验边界（点名文件：`src-tauri/src/commands/backup_transfer.rs`）

- `list_remote_backups` / `download_remote_backup` / `import_remote_manifest`：先按 `dest_id` 从 service 取 `Destination`（`deleted_at.is_none()`），再校验；目的地不存在→`NoDestination`。
- `remote_key` 校验（§6.1）：必须匹配 `^[\w\-./]+\.(zip|manifest\.json|zip\.sha256)$`，无 `..` 段、无反斜杠、无绝对路径、`snapshot_id` 段匹配 `\d{8}_\d{6}(-\d+)?`。
- `target_installed_id` 必须能在 `manager.find_installed()` 找到（否则 `SoftwareNotFound`）。
- `manual` 字段：`source_key` / `source_version` / `created_at` 非空；`created_at` 可 `chrono::DateTime::parse_from_rfc3339`；`major_version` 由 `source_version` 计算（首数字段）。

### 3.3 桌面独占注册（点名文件：`src-tauri/src/commands/http_registry.rs`）

三条命令**在 `http_registry.rs` 注册但 handler 直接返回 `desktop_only` 信封（409）**，与既有 `set_destination_credential` 等一致：

```rust
reg.register("list_remote_backups", |_ctx, _args| {
    Box::pin(async move { Err(ApiError::desktop_only("list_remote_backups")) })
});
reg.register("download_remote_backup", |_ctx, _args| {
    Box::pin(async move { Err(ApiError::desktop_only("download_remote_backup")) })
});
reg.register("import_remote_manifest", |_ctx, _args| {
    Box::pin(async move { Err(ApiError::desktop_only("import_remote_manifest")) })
});
```

理由：三条命令均依赖已录入凭证（D3：凭证只在桌面录入）+ 写本地 backups 目录；Web 通道无宿主凭证库能力。前端按 `code == "desktop_only"` 渲染「请到桌面端完成」提示；`BackupSyncTab.vue` 的该区整体 `v-if="isDesktop"`。

### 3.4 事件契约（经 `EventSink` → 前端；点名文件：`event_degrade.rs`）

新增两个事件（沿用 `emit_ser` 结构化负载）：

| 事件名 | payload | 时机 |
|---|---|---|
| `backup-restore-progress` | `DownloadProgress { dest_id, snapshot_id, bytes_downloaded, bytes_total, percent, phase }` | 步骤 2 每 256 KiB 或 1% 节流 + 步骤 1/3/4/5 相位切换 |
| `backup-restore-completed` | `DownloadCompleted { dest_id, snapshot_id, status, manifest_source, error_code? }` | 命令终态（成功/失败） |

- `phase` 取值：`listing | downloading | verifying | landing | done`（新增阶段码，§3.5）。
- 事件 payload 不经过 `ipc.ts` 转译，错误串前端用 `translateError` 兜底（02 Spec §5.4 同款）。
- 常量追加到 `event_degrade.rs`：`EV_RESTORE_PROGRESS` / `EV_RESTORE_COMPLETED`。

### 3.5 新增 i18n key（**产生端 + `zh-CN.ts` / `en-US.ts` 双份同改**）

| key | 中文文案（示例） | 用途 |
|---|---|---|
| `backupTransferRemoteNotFound` | 远端找不到该备份文件 | `RemoteNotFound` |
| `backupTransferChecksumMissing` | 远端缺少校验文件，无法验证完整性 | `ChecksumMissing` |
| `backupTransferManifestInvalid` | 远端元数据格式错误或版本不兼容 | `ManifestInvalid` |
| `backupTransferPhaseListing` | 读取远端信息 | 进度阶段 |
| `backupTransferPhaseDownloading` | 下载中 | 进度阶段 |
| `backupTransferPhaseLanding` | 写入本地备份 | 进度阶段 |
| `backupTransferRemoteRestoreTitle` | 从远端恢复 | §D2 区标题 |
| `backupTransferRemoteRestoreDesc` | 选择远端备份下载到本地，随后可在备份/恢复中还原 | 区说明 |
| `backupTransferSelectDestination` | 选择备份目的地 | 下拉标签 |
| `backupTransferSelectRemoteBackup` | 选择远端备份 | 列表标签 |
| `backupTransferSelectTargetInstance` | 恢复到实例 | 下拉标签 |
| `backupTransferRemoteNoBackup` | 该目的地暂无可恢复的备份 | 空状态 |
| `backupTransferDownload` | 下载并重建 | 主按钮 |
| `backupTransferManualMetaTitle` | 手动补录快照信息 | 旧备份表单标题 |
| `backupTransferManualMetaHint` | 这份备份缺少元数据，请填写来源软件与版本 | 表单说明 |
| `backupTransferFieldSourceKey` | 来源软件 | 表单字段 |
| `backupTransferFieldSourceVersion` | 来源版本 | 表单字段 |
| `backupTransferFieldCreatedAt` | 备份时间 | 表单字段 |
| `backupTransferMetaSourceSidecar` | 自动识别（来自备份元数据） | 结果标记 |
| `backupTransferMetaSourceManual` | 手动补录 | 结果标记 |

> 上述 key 需在 `src/locales/zh-CN.ts`（现约 1437 行起的 `backupTransfer*` 段）与 `src/locales/en-US.ts`（对应段）各补一份；`error.rs::i18n_name()` 补 3 个错误 key 的映射。

---

## §4 元数据重建流程（D1 + D3 落地）

### 4.1 新增 pub API（点名文件：`crates/opx-core/src/services/software_manager/backup.rs`）

```rust
/// 把一条快照元数据 upsert 进 <backups>/<installed_id>/manifest.json（原子写，按 id 去重）。
/// 复用本文件既有 read_manifest + write_manifest，不复制 manifest 写逻辑（避免 E32 重复）。
/// max_keep 与本地快照保留策略一致（AppSettings.snapshot_keep）。
pub fn upsert_snapshot_meta(installed_id: &str, meta: SnapshotMeta, max_keep: usize)
    -> anyhow::Result<()>;
```

> 这是本契约对本地备份模块的**唯一新增 API**；不改 `create_snapshot` / `restore_snapshot` / `delete_snapshot` 任何行为（02 Spec §0.2「本地链路零改动」继续成立）。

### 4.2 新系统 installed_id 与落点

- 新系统 `installed_id` 是安装软件时生成的新 uuid（D3）。下载落地路径 `<backups>/<target_installed_id>/<snapshot_id>.zip`。
- sidecar 内 `installed_id`（旧）与 `snapshot.source_key/version` 的职责分离：**前者仅溯源，不参与落点；后者重建进本地 manifest**（决定恢复时的 source_key / major_version 校验）。
- 重建后，该快照出现在常规「备份/恢复」对话框的 `list_snapshots(target_installed_id)` 列表中。

### 4.3 跨大版本 / 跨软件 `force` 处理

- **不在下载/重建阶段做 force 判断**：`upsert_snapshot_meta` 原样写入 sidecar 的 `source_key` / `source_version` / `major_version`。
- 实际恢复由既有 `restore_snapshot(force)` 完成（§0.3）：若 `meta.source_key != sw.key` 或 `major_version` 不一致且 `force=false` → 既有报错「如需继续请使用强制恢复」；用户在常规对话框勾选强制恢复 → `force=true` 成功。
- **契约结论**：新命令不引入 `force` 参数，完全复用既有校验与 UI，零重复实现。

### 4.4 旧备份（无 sidecar）手动补录

- 触发：`download_remote_backup` 返回的 `DownloadResult.manifest_source = None`（`has_manifest=false`）→ 前端在「从远端恢复」区就地展开手动补录表单（不新建页面，D2）。
- 表单字段（`ManualSnapshotMeta`）：

| 字段 | 来源 | 校验 |
|---|---|---|
| `source_key` | 用户从已装软件列表选或手填 | 非空 |
| `source_version` | 用户填 / 从目标实例版本带入 | 非空 |
| `created_at` | 用户填（datetime-local） | RFC3339 |
| `name` / `note` | 用户可选填 | — |
| `snapshot_id` | 由 `remote_key` 解析（只读展示） | 服务端填充 |
| `size_bytes` | 已落地 zip 实际大小（只读展示） | 服务端填充 |
| `major_version` | 由 `source_version` 计算（只读展示） | 服务端填充 |

- 提交 → `import_remote_manifest(dest_id, remote_key, target_installed_id, manual)` → 服务端构造 `SnapshotMeta { id: snapshot_id, size_bytes: 实际落地大小, format: "zip", major_version: 计算值, ..manual }` → `upsert_snapshot_meta` → 返回 `SnapshotMeta`。
- 前置条件：zip 已由 `download_remote_backup` 落地；否则 `RemoteNotFound`。
- 失败数据不消失（contract-prose §三）：表单保留已填内容，就地提示错误，不清空。

---

## §5 前端 TS 模型 + API 签名

### 5.1 模型（点名文件：`src/models/backupTransfer.ts`）

```ts
// 复用 src/models/software.ts 的 SnapshotMeta，不另造
import type { SnapshotMeta } from '@/models/software'

export type RemoteEntryKind = 'snapshot_zip' | 'manifest_sidecar' | 'checksum_sidecar' | 'unknown'
export type ManifestSource = 'sidecar' | 'manual' | 'none'
export type RestorePhase = 'listing' | 'downloading' | 'verifying' | 'landing' | 'done'

export interface RemoteBackupEntry {
  key: string
  snapshot_id: string
  filename: string
  kind: RemoteEntryKind
  size_bytes: number
  modified_at: string | null
  has_manifest: boolean
  has_checksum: boolean
}

export interface DownloadResult {
  snapshot_id: string
  installed_id: string
  destination_id: string
  size_bytes: number
  sha256_hex: string
  manifest_source: ManifestSource
  error_code: string | null
}

export interface ManualSnapshotMeta {
  source_key: string
  source_version: string
  created_at: string
  name: string | null
  note: string | null
}

// 事件 payload（§3.4）
export interface DownloadProgress {
  dest_id: string
  snapshot_id: string
  bytes_downloaded: number
  bytes_total: number
  percent: number
  phase: RestorePhase
}
export interface DownloadCompleted {
  dest_id: string
  snapshot_id: string
  status: string
  manifest_source: ManifestSource
  error_code?: string | null
}
```

> **对齐纪律**：Rust struct 字段与 TS interface 字段名、`serde(rename_all="snake_case")` 一致（`RemoteEntryKind` Rust `SnapshotZip` → TS `snapshot_zip`）。实现阶段用 serde roundtrip 单测 + `vue-tsc` 双保险。

### 5.2 API（点名文件：`src/api/backupTransfer.ts`）

```ts
import { invoke } from '@/utils/ipc'
import type { RemoteBackupEntry, DownloadResult, ManualSnapshotMeta, SnapshotMeta } from '@/models/backupTransfer'

export function listRemoteBackups(destId: string): Promise<RemoteBackupEntry[]> {
  return invoke<RemoteBackupEntry[]>('list_remote_backups', { destId })
}
export function downloadRemoteBackup(
  destId: string, remoteKey: string, targetInstalledId: string,
): Promise<DownloadResult> {
  return invoke<DownloadResult>('download_remote_backup', { destId, remoteKey, targetInstalledId })
}
export function importRemoteManifest(
  destId: string, remoteKey: string, targetInstalledId: string, manual: ManualSnapshotMeta,
): Promise<SnapshotMeta> {
  return invoke<SnapshotMeta>('import_remote_manifest', { destId, remoteKey, targetInstalledId, manual })
}
```

- 参数命名遵循 Tauri 约定：Rust `snake_case` → JS `camelCase`（与既有 `get_backup_schedule({ installedId })` 一致）。
- 进度订阅：`@/utils/transport` 的 `listen('backup-restore-progress', cb)` / `listen('backup-restore-completed', cb)`；错误串用 `translateError` 兜底。

### 5.3 UI 落点（点名文件：`src/modules/settings/components/BackupSyncTab.vue`）

- 在既有「备份目的地」区之后、`save-bar` 之前，新增一个 `v-if="isDesktop"` 的区：区标题 `backupTransferRemoteRestoreTitle` + 说明；三个下拉（目的地 / 远端备份 / 目标实例）+ 主按钮 `backupTransferDownload`；`manifest_source=none` 时就地展开手动补录表单（§4.4）。
- 远端列表进入时调 `listRemoteBackups(selectedDestId)`；空态用 `backupTransferRemoteNoBackup`。
- 下载中展示进度条（订阅 `DownloadProgress`），完成 Toast 挂在比该面板活得久的宿主上（contract-prose §三）。
- 图标：复用已锁 `@iconify-json/mdi` 离线子集；若引入新图标须跑 `node scripts/gen-icons.mjs`（02 Spec §0.4 #5）。全项目统一一套图标库，**禁止 emoji 作功能图标**。

---

## §6 安全与边界

### 6.1 路径逃逸防护（复用 02 Spec §8.1）

- `remote_key` 是**跨进程不可信输入**：命令层（§3.2）与 core 边界双重校验：`^[\w\-./]+\.(zip|manifest\.json|zip\.sha256)$`，拒绝 `..` 段、反斜杠、绝对路径、非法 `snapshot_id`。
- **本地落点不经 `remote_key`**：一律 `data_dir()/backups/<target_installed_id>/<snapshot_id>.zip`（`snapshot_id` 来自已校验的 key 解析结果）。天然无 zip-slip（文件名恒定 `<snapshot_id>.zip`）。
- sidecar 派生 key 用 `Path::with_extension`，同目录、同 basename，不引入跨段。
- 本地目录目的地的 `remote_base` 存在性校验前先 `paths::resolve_data_path()`（02 Spec §0.4 #3）。

### 6.2 下载写入约定（Windows 只读位坑）

- staging 落地 + 最终 zip 落地都用 `tempfile::NamedTempFile::new_in(target_dir)` + `paths::persist_keeping_readonly`（清只读→写→收紧，保留原只读态）。
- sidecar / manifest 写入用 `paths::write_file_restricted`。
- **禁止**先 `std::fs::write` 再单独 `restrict_file_permissions`（02 Spec §0.4 #4 的坑）。
- 失败路径清理 staging：`download_id` 目录用 `remove_dir_all` 前先 `symlink_metadata` 判是否符号链接，是则只 `unlink`（runtime-defensive 第一部分 #6）。

### 6.3 校验与重试边界

- sha256 校验**强制不可关**；不符→`IntegrityMismatch` 不可重试、删 staging、不落 zip。
- 可重试仅 `Unreachable` / `Timeout`（指数退避 + 抖动，最多 3 次，沿用 02 Spec §5.3）；`RemoteNotFound` / `ChecksumMissing` / `ManifestInvalid` / `IntegrityMismatch` / `InvalidPath` 一律不重试。
- 每条 trait 方法调用外层带超时：连接 15s、单文件下载 60s（`chunk_timeout` 口径），逐层递减（02 Spec §6.3）。

### 6.4 凭证与 secret

- 新系统重新录入目的地 + 凭证（D3）；百度重新走设备码 OAuth（`baidu_auth_start` / `baidu_auth_poll`，既有命令，桌面独占）。**本契约不新增凭证导出/导入命令**。
- secret 只经 `Secret` 在 Rust 侧流转；`Debug` 脱敏；不进日志/错误串/事件/审计（沿用 02 Spec §4.4 脱敏红线）；百度请求错误经 `without_url()` 去 query。
- `list_remote_backups` / `download_remote_backup` 取凭证失败 → 归一化 `CredentialMissing` / `AuthRequired` / `AuthFailed`，不把原始错误抛给前端。

### 6.5 result 分类

- 命令成功 → `DownloadResult.error_code = None`；失败 → 命令返回 `Err(i18n:key)`（`DownloadResult` 是成功态 DTO，失败态走命令 Err，不返回半截对象）。
- 事件 `backup-restore-completed` 的 `status` 取 `Succeeded | Failed`（与 `JobStatus` 口径一致）；`error_code` 仅失败时有值。
- 部分成功（zip 已落但 manifest 重建失败）→ 命令返回失败 + `error_code`，但 zip 保留；前端提示「可重试手动补录」，不清空已落地文件（§4.4 失败数据不消失）。

---

## §7 验收用例清单（≥8，含边界）

| # | 用例 | 断言 |
|---|---|---|
| AC-01 | LocalDir 目的地含日期分层目录 + 一个旧备份（无 sidecar）→ `list_remote_backups` | 返回全部 zip；新旧条目 `has_manifest` 分别为 true/false；`snapshot_id` 解析正确 |
| AC-02 | 新 sidecar 备份 → `download_remote_backup`（目标实例同软件同大版本） | `phase=done`；sha256 与源一致；zip 落 `<backups>/<新id>/<sid>.zip`；`list_snapshots(新id)` 含该条且 source_key/version 正确；`manifest_source=Sidecar` |
| AC-03 | **篡改远端 zip 一字节**（或篡改 `.sha256` sidecar）→ 下载 | 命令 Err = `i18n:backupTransferIntegrityMismatch`；`backups/<新id>/` 无该 zip；manifest 无该条；inbox staging 已删；不可重试 |
| AC-04 | **删远端 `.manifest.json`（模拟旧备份）** → 下载 → 手动补录表单提交 | 下载成功 `manifest_source=None`；表单字段校验生效（空 source_key 被拒）；`import_remote_manifest` 后可在常规对话框恢复 |
| AC-05 | **跨大版本**：sidecar source_version=16，目标实例=15 → 恢复 | 下载+重建成功；常规恢复 `force=false` 报「跨大版本…force」；`force=true` 成功（复用既有 `restore_snapshot`） |
| AC-06 | **路径逃逸**：`remote_key="../../etc/passwd"` / `C:\x\y.zip` / `foo/../bar.zip` | 命令层 + core 边界均拒 → `i18n:backupTransferInvalidPath`；无任何文件写入 |
| AC-07 | **`manifest_source` 标记**：sidecar 大小写不敏感 hex、trim 后比对 | `.sha256` 内容 `ABCD\n` 与计算值 `abcd` 比对通过 |
| AC-08 | **LocalDir** 后端 list + download | `walkdir` 递归找到全部 zip；下载 sha256 一致 |
| AC-09 | **SFTP** 后端（atmoz/sftp 测试机）list + download | `readdir` 递归 + `open` 下载 sha256 一致；`spawn_blocking` 不阻塞运行时 |
| AC-10 | **WebDAV** 后端（Nginx/WebDAV）list + download | `PROPFIND Depth: infinity` 列出 + `GET` 下载 sha256 一致；`size_bytes=0` 时进度条按流式字节推进不崩 |
| AC-11 | **FTPS** 后端（显式 TLS 测试机）list + download | `nlst` 列出 + `retr` 下载 sha256 一致；证书校验两态 |
| AC-12 | **百度（CloudApi）** 后端（sandbox）list + download 单文件 | xpan `list` 递归 + `download` dlink 流式 sha256 一致；token 失效自动刷新一次；日志无 access_token |
| AC-13 | **桌面独占**：HTTP 通道调三条新命令 | 三条均返回 409 `desktop_only`；前端在非桌面隐藏该区 |
| AC-14 | **断点续传决策验证**：下载中途杀进程 → 重启 → 重新下载 | staging 残留被清理；从 0 重下后 sha256 一致（确认 MVP 不续传但结果正确） |
| AC-15 | **i18n 双份**：新增错误码 + 阶段码 | `zh-CN.ts` / `en-US.ts` 均含 §3.5 全部 key；错误显示中文文案而非裸 key |
| AC-16 | **Windows 只读位**：目标已存在只读 `<sid>.zip` → 重新下载覆盖 | `persist_keeping_readonly` 成功覆盖；不出现 PermissionDenied |

---

## §8 ADR（每条五段：状态 / 背景 / 决定 / 后果 / 关联决策）

> 沿用 02 Spec §12 内嵌风格；实现阶段可拆为独立 `docs/decisions/ADR-0xx.md`。

### ADR-008 下载方向增量加在 `TransferBackend` trait 上
- **状态**：提议
- **背景**：上传/下载共用后端协议栈与凭证，另立 `DownloadBackend` trait 会重复注册表与 5 套实现。
- **决定**：在 `TransferBackend` 加 `list_remote` / `download_remote`，共用 `BackendRegistry` 与 `Secret` 取用。
- **后果**：正——单注册表、凭证/协议复用、测试集中；负——trait 增大，`finalize` 签名变更需同步 5 实现 + Fake 桩。
- **关联决策**：ADR-002（枚举 + 注册表）。

### ADR-009 sidecar 内嵌 `SnapshotMeta` 而非复制字段
- **状态**：提议
- **背景**：需要把软件/版本/时间带去新系统；`SnapshotMeta` 已有权威 9 字段定义。
- **决定**：sidecar 内嵌 `snapshot: SnapshotMeta` + `schema_version` + `installed_id` + 可选 `cloud`；TS 复用 `SnapshotMeta`。
- **后果**：正——零字段漂移、前后端同源；负——sidecar 与本地 manifest 结构耦合，schema 升级需升 `schema_version` 并大声失败。
- **关联决策**：ADR-009 依赖 02 Spec §12 ADR-006（sha256 sidecar）。

### ADR-010 下载不做断点续传 / 不做取消命令（MVP）
- **状态**：提议
- **背景**：下载是「一次性还原」而非后台同步；断点续传需新增 staging 状态持久化 + 各协议 offset 对照（复杂度约等于上传侧全套）；取消命令需 job 注册表 + 前端交互。
- **决定**：MVP 失败从 0 重下、应用关停中断下载（staging 清理）；trait 保留 `cancel` 参数仅用于关停，不暴露命令。
- **后果**：正——交付面小、无新状态文件；负——弱网大文件体验差、无法手动中断。若 v2 要补，走「staging 状态 + `Range`/`resume` offset」独立决策。
- **关联决策**：02 Spec §6.1（上传断点续传，与本决策刻意不对称）。

### ADR-011 下载命令同步返回 `DownloadResult` 而非另立 job
- **状态**：提议
- **背景**：上传侧用 job + 事件是因为多目标并发/去重/后台调度；下载是单目标、用户当场等待。
- **决定**：`download_remote_backup` await 完成并返回 `DownloadResult`，进度靠 `backup-restore-progress` 事件；不新增 job 表与查询命令。
- **后果**：正——命令面维持 3 条、无 job 持久化；负——关停会中断下载（ADR-010 已接受）。
- **关联决策**：ADR-010。

### ADR-012 三条新命令全部桌面独占
- **状态**：提议
- **背景**：D3 凭证只在桌面录入（OS 凭据库 / 本地加密），Web 通道无宿主凭证能力；下载写本地 backups 目录。
- **决定**：`http_registry.rs` 注册三条命令但返回 409 `desktop_only`，前端该区 `v-if="isDesktop"`。
- **后果**：正——凭证面不扩大、与既有凭证命令一致；负——Web 用户无法用远端恢复（用户决策 D3 的必然结果）。
- **关联决策**：02 Spec §4（凭证方案）。

---

## §9 知识库落地对账（读完必落地，逐条写明按哪条改了什么）

| 知识库 | 落地条款 | 本文对应改动 |
|---|---|---|
| `spec-as-contract.md` | 自包含：点名文件/接口 + out-of-scope + 版本锚定 + 内嵌坑 + 端到端验证 | §0.2–§0.6 全具备；§0.3 明确不做续传/取消/改 restore；§0.4 钉死版本；§0.5 十条坑；§0.6 端到端命令 |
| `contract-prose.md` | 写够契约就停；事实只有一个家；失败数据不消失 | sidecar 格式只在 §2.1 定义，TS 复用 `SnapshotMeta`（不复制）；§4.4 表单失败不清空；§5 只给签名不贴实现 |
| `runtime-defensive.md` | 校验只放边界、配置错误大声失败、能力缝三角闭合、清理到达静止 | §6.1 校验在命令层+core 边界；§0.5 #7 未知 schema 大声失败；§1.5 五能力闭合；§6.2 staging 清理先判符号链接 |
| `mechanical-gates.md` | 每条规则可执行；P0 零命中；CI 门禁 | §0.6 门禁命令；§7 AC-15 i18n 双份、AC-13 桌面独占可自动验；E32 重复代码由 `upsert_snapshot_meta` 复用规避 |
| `context-engineering.md` | 恰当高度 + 即时检索 + 落文件留指针 | 本文为可寻址产物；只引用代码行号/函数名作指针，不倾倒全文；本轮只回一页摘要给 team-lead |
| `data-modeling.md`（经 02 Spec §13 基线） | 软删、版本字段、迁移 expand→migrate→contract、无多租户 N/A | §2.1 `schema_version` 版本锚点 + 未知大声失败（expand 兼容旧「无 sidecar」= 走手动补录，非清零） |
| `security-baseline.md`（经 02 Spec §8 基线） | 路径归一化、SSRF、secret 不进日志、TLS 强校验 | §6.1 / §6.4 / §1.3 WebDAV+百度沿用 §8.2/§8.3 |

---

> **交付状态**：本文为增量契约交付物。请 team-lead 做一致性对齐（尤其与 PM 的 `01-research-and-decisions.md`、designer 的 `03-ui-ux-design.md` 的字段/文案对齐，以及 02 Spec §6.6 预留路径的措辞同步）。**本轮不动源码、不开分支**。实现阶段若发现契约与现实冲突，**先改本文再改代码**（活规格）。
> **需 team-lead 知悉的两项 deferred 决策**（非用户决策，架构侧已定方向，见 ADR-010/011）：MVP 不做下载断点续传与取消命令；若业务方坚持弱网续传，需另发决策卡升级范围。
