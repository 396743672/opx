# 02 · 技术方案 Spec — 备份文件远程传输

> 项目：opx（Tauri 2 + Rust `opx-core` + Vue 3，Windows 11 / Linux）
> 作者：高见远（首席架构师） · 日期：2026-12-17 · 状态：设计稿（待 team-lead 一致性对齐 + 用户确认）
> 本轮范围：**只出设计，不写代码、不开分支**。确认后另起 `feature/backup-transfer` 分支实现。
> 上游消费：`PROJECT_STATE.md` 四个已锁定决策；PM 的 `01-research-and-decisions.md`（fact 直接引用，见 §0.3）。
> 下游：前端 / 后端 / 设计师（依赖本文 §2 数据模型出 UI）。
> **范围变更（2026-12-17）**：新增「远端目录分层」（年/月/日 + 软件名版本），六项取舍已由用户决策卡拍板，本文同步设计；**本地备份链路零改动**。变更落点：§0.1/0.2/0.3/0.4、§1.1/1.2、§2.3/2.4、§3.2/3.3/3.4/3.5(新增)、§5.1/5.2/5.5(新增)、§7、§8.1、§9、§0.5/§10.1、§11.1/11.3、§12 ADR-007、§13。

---

## §0 规格契约（spec-as-contract 落地）

本节按知识库 `spec-as-contract.md` 写成**自包含契约**：点名文件与接口、钉死范围与版本、内嵌已知坑、以端到端验证收尾。

### 0.1 目标与成功标准

把 `create_snapshot()` 产出的 `<app_data>/backups/<installed_id>/<ts>.zip` 可靠传到远端，支持手动与自动两种触发、多种后端分阶段接入、凭证优先 OS 凭据库。

成功长什么样（可验收）：

- [ ] 手动：在快照行点「上传到…」选目标 → 远端出现同名 zip，sha256 与本地一致（证据：`upload_snapshot` 命令 + `backup-transfer-progress` 事件）
- [ ] 自动：定时备份完成后按配置自动上传，同一 `(snapshot_id, dest_id)` 不重复传（证据：transfer state 唯一键）
- [ ] 凭证：Windows 写入后跨进程/重启可读；OS 库不可用时降级本地加密配置，不以明文落盘（证据：`CredentialStore` trait + 降级事件）
- [ ] 失败可恢复：中断后续传、显式重试、可取消、有历史（证据：transfer state + `retry_transfer_job`）
- [ ] 首期覆盖三种目标：本地目录 / SFTP / WebDAV 均可完成「上传 + sha256 一致」（证据：§9 Phase 1 验证点）
- [ ] **远端目录分层**：新增目的地可选「按年/月/日 + 软件名版本」路径预设，上传后远端落点形如 `<年>/<月>/<日>/<软件名-版本>/<snapshot_id>.zip`；日期取**快照生成时间**而非上传时间，同一快照重传仍进同一日期夹（证据：`render_remote_path` 单测 + §10.1 渲染用例）
- [ ] **旧数据零影响**：本地备份目录/manifest 完全不动；已有目的地（默认预设）与已上传的远端文件保持原样、可读、不迁移（证据：§3.5 默认预设与迁移说明 + `model.rs` serde roundtrip 旧 JSON 用例）

### 0.2 本次不做（out-of-scope）—— 杜绝镀金

- **不写任何实现代码、不开分支**、不改 `crates/` / `src/` / `src-tauri/` 任何源码（本轮唯一产物是本文）。
- 不做远端**恢复/下载**（本轮只做「上传」方向；从远端拉取恢复到本地是后续需求）。
- **先不接网盘**（用户已定「后续再扩展」）：本期不实现任何网盘 adapter；模型仅保留 `cloud_provider` 字段与注册表扩展位作为能力预留，OAuth/PKCE 仅作设计说明，不进本期交付与验收。未来接哪家另起决策。
- 不引入官方网盘 SDK crate（统一用项目已有 `reqwest` 手写 REST，见 §8.4）。
- 不改现有 `SnapshotMeta` 的必需字段语义（sha256 以独立记录承载，见 §5.4）。
- 不自动删除本地快照（远端保留策略只作用于远端）。
- **【范围变更边界】本地备份链路零改动**：本地 `backups_root` 布局（`<app_data>/backups/<installed_id>/<ts>.zip`）、`manifest.json`、`create_snapshot()`、恢复/删除逻辑一律不触碰。远端分层只在「上传到远端」这一步渲染路径；旧远端文件保持可读、不迁移、不重命名（用户已拍板）。
- 本轮不写分层渲染的实现代码（仅补进本设计稿），待定稿后与整个功能一起开分支实现。

### 0.3 版本锚定（联网核实，抓取日 2026-12-17）

| 依赖 | 项目现状 / 建议版本 | 事实来源 | 用途与本 Spec 的约束 |
|---|---|---|---|
| `reqwest` | **0.13.4**（已锁 Cargo.lock，features blocking/json/stream） | Cargo.lock | WebDAV（Phase 1，PROPFIND/PUT/MKCOL）；网盘 API 仅预留不实现；零新增 HTTP 依赖 |
| `tokio` | **1.52.3**（已锁） | Cargo.lock | 异步调度、Semaphore、CancellationToken |
| `sha2` | **0.10.9**（已锁） | Cargo.lock | 流式 sha256 校验 |
| `hmac` / `sha1` / `base64` / `rand_core` | 已锁（0.12 / 0.10 / 0.23 / 0.6） | Cargo.lock | 随机 nonce / 编码 / 网盘签名预留（本期不实现） |
| `keyring` | **3.6.3**（已锁，仅 `cfg(not(windows))`） | Cargo.lock | Linux Secret Service；**Windows 不用它**（见 §4.2） |
| `windows-sys` | **0.52**（已锁，含 `Win32_Security_Credentials`） | Cargo.toml:102 | Windows Credential Manager，复用 `lock_screen_win.rs` 同款模式 |
| `ssh2` | 建议 **0.9.7**（2026-11-05，libssh2 bindings，非纯 Rust，`vendored-openssl` 可静态链接） | crates.io API | Phase 1 SFTP。同步 API → 用 `spawn_blocking` 隔离 |
| `suppaftp` | 建议 **13.1.0**（2026-11-28，MSRV 1.88 / edition 2024） | crates.io API + docs.rs | Phase 2 FTPS。**注意 MSRV，实现前确认 rustc ≥ 1.88** |
| `aes-gcm` | 建议 **0.11.1**（crates.io max_stable_version） | crates.io API | 本地加密降级（AES-256-GCM） |
| `pavao` | 建议 **0.3.1**（2026-09-02，基于 libsmbclient 原生依赖） | PM 调研 | Phase 3 SMB，Linux 需 `libsmbclient-dev`，Windows 兼容是风险 |
| `tokio-util` | 需新增（CancellationToken） | — | 取消令牌；实现前确认 workspace 内是否已有 |

> **API 精确签名已联网核对**（不凭记忆）：suppaftp 13.1.0 的异步客户端是 `AsyncFtpStream`，连接 `AsyncFtpStream::connect(addr).await` → `into_secure(AsyncNativeTlsConnector::from(TlsConnector::new()), domain).await` → `login(user, pass).await`；续传 `resume_transfer(offset: usize)`；查询大小 `size(path) -> FtpResult<usize>`；追加 `append_file` / `append_with_stream`；上传 `put_file` / `put_with_stream`；建目录 `mkdir`；切换 `cwd`；退出 `quit`。**注意**：tokio+native-tls 必须用组合 feature `tokio-async-native-tls`（单独开 `native-tls` + `tokio` 不生效，官方文档明确警告）；无独立名为 `resume` 的 feature。

### 0.4 内嵌已知坑（硬约束，实现时必须事前规避）

1. **Windows 跨进程 keyring 读不到**：`keyring 3.x` 在 Windows 写死 `CRED_PERSIST_ENTERPRISE`，非域单机 `CredWriteW` 成功但新进程 `CredReadW` 返回 `ERROR_NOT_FOUND`。项目 `lock_screen_win.rs` 已踩过并改用 `CRED_PERSIST_LOCAL_MACHINE`。**本功能 Windows 侧一律不得使用 keyring crate**，必须走 windows-sys Credential Manager + `CRED_PERSIST_LOCAL_MACHINE`（§4.2）。
2. **GUI 进程 spawn 控制台子程序黑窗**：一律走 `utils::process::hidden()`（内部带 `CREATE_NO_WINDOW`），禁止裸 `Command::new`（本地目录 backend 若调用 `robocopy`/系统工具时适用）。
3. **相对路径 exists() 前先解析**：远端配置里的本地挂载路径、本地目录目标，校验存在性前先 `paths::resolve_data_path()` / `resolve_install_path()`，否则便携布局下解析错位。
4. **敏感文件写盘**：凭证降级密文文件、master key 文件、transfer state（含远端路径与状态）一律走 `paths::write_file_restricted`（清只读→写→收紧），**禁止 write 后单独 restrict**。
5. **图标子集重生成**：新增/更换 mdi 图标（如 `mdi:cloud-upload-outline`）必须跑 `node scripts/gen-icons.mjs`，且脚本必须扫 `crates/`（provider 的 icon 字段只在 crates/）；图标库锁定 `@iconify-json/mdi` 离线子集，全项目统一不混用。
6. **全局组件唯一来源**：弹窗关闭按钮只用全局 `.dialog-close`；软件分类图标底色只用全局 `.icon-chip[data-category]`。新 UI 复用，不另造。
7. **Web 非安全上下文**（`http://<局域网IP>:17580`）：`crypto.randomUUID` / `navigator.clipboard` / `crypto.subtle` 不可用，生成 id 用 `utils::id::newId()`；对话框类按钮 `v-if="isDesktop"`；Tauri window/dialog API 在浏览器不存在。
8. **前端 invoke 唯一入口**：所有新增命令从 `@/utils/ipc` 导入（i18n 错误转译唯一入口）；事件订阅从 `@/utils/transport` 的 `listen`（双通道，桌面 Tauri / 浏览器 WS）。
9. **i18n key 产生端与词条表同改**：后端错误串 `i18n:backupTransfer<Xxx>`，必须在 `en-US.ts` 与 `zh-CN.ts` 双份补齐（§8.6）。
10. **EventSink 形状**：`emit` 是同步、`dyn` 对象安全（只收 `Value`）；用 `EventSinkExt::emit_ser` 推结构化进度，元组→数组、结构体→对象，别把结构体手改 `json!` 造成静默形状变更。

### 0.5 端到端验证步骤（收尾即验收，Phase 1 完成后跑）

```bash
# 1. 后端基线（并行连跑 ≥3 次全绿）
cargo test --lib && cargo test --lib && cargo test --lib
# 2. 前端类型
npx vue-tsc --noEmit
# 3. 端到端核心成功流（Tauri 桌面）
#    a. 有已装实例 → 手动创建一个 Hot 快照，记下 snapshot_id
#    b. 添加「本地目录」+「SFTP」+「WebDAV」三个 destination，录入凭证
#    c. 手动上传到三者 → 断言收到 backup-transfer-progress(phase=done) 与 completed(status=Succeeded)
#    d. 三端远端 `sha256sum <snapshot_id>.zip` 与本地 `sha256sum backups/<id>/<snapshot_id>.zip` 逐字节一致
#       （WebDAV 需含 PROPFIND 列出 + PUT 上传 + 服务端返回 checksum 的比对记录）
#    e. 再次点上传同一快照 → 断言直接返回 skipped（幂等，未产生新传输）
#    e2.（范围变更）新建一目的地选「日期+软件」预设 → 上传 → PROPFIND/ls 断言落点
#        <yyyy>/<MM>/<dd>/<name_version>/<snapshot_id>.zip，其中日期=该快照 created_at 的本地日期；
#        停掉传输后 retry → 断言仍落同一日期夹（时间基准不漂移）
# 4. 关键错误流
#    f. 停掉 SFTP 服务 → 手动上传 → 断言退避重试后 failed，error_code=i18n:backupTransferUnreachable，
#       前端显示中文文案（非裸 key）；重启服务 → retry → 断点续传成功
#    g. Windows：录入凭证后重启应用再读 → 断言可读（LOCAL_MACHINE 生效，未触发降级事件）
#    h. Linux headless（无 D-Bus）：录入凭证 → 断言 emit backup-credential-degraded，本地 enc 文件非明文
```

---

## §1 约束识别（五类）

| 约束类 | 本项目的具体约束 | 对架构的影响 |
|---|---|---|
| **规模** | 单实例快照 zip 常见 10–500 MiB，极端上 GiB；实例数个位数；destination 每个实例数个 | 必须流式 + 分片；不能整文件读入内存；并发上限默认 2 |
| **延迟** | 60s 调度 tick；传输是后台长任务，不阻塞 UI；命令行立即返回 job_id | 命令层非阻塞 + 事件回报；UI 首屏预算不受影响 |
| **成本** | 不引入付费服务；不新增系统级守护进程；优先复用已锁定 crate | WebDAV（Phase 1）/网盘（预留）用已锁 reqwest 手写；SMB 在后续阶段评估原生依赖 |
| **合规** | 备份含用户数据；凭证不落明文、不进日志；内网探测边界；跨境网盘需提示 | 凭证分层 + TLS 强校验 + 内网目标显式授权 + 日志脱敏 |
| **团队能力** | 团队熟 Rust/Vue、不熟小众协议库；`opx-core` 严禁依赖 tauri | 传输服务落 `opx-core`（纯平台无关）；协议库选主流（ssh2/suppaftp 而非冷门） |

### 1.1 术语（四行：术语 / 人话 / 决定 / 代价）

```
[术语] 目的地（Destination）
[人话] 用户填的「传到哪里去」的一条配置：类型 + 地址 + 路径 + 凭证引用
[决定] 一条 JSON 记录，kind 为字符串 + 类型专属字段；运行时经注册表分派到 backend
[代价] 中：后加新类型要加 variant + backend 实现，但不动核心调度

[术语] 幂等键（Idempotency Key）
[人话] 同一个快照传到同一个目标，重复点也不会传第二遍的「身份证」
[决定] (snapshot_id, destination_id) 联合唯一；远端文件名确定性命名含 snapshot_id
[代价] 低：唯一索引/状态查询兜底，几乎无运行成本

[术语] 凭据降级（Credential Degradation）
[人话] 系统钥匙串用不了时，auto 把密码加密后存本地文件，并明确告诉你
[决定] OS 凭据库失败 → AES-256-GCM 密文落受限文件，emit 事件通知，不静默兜底
[代价] 高：安全性从 OS 隔离降到文件权限；威胁模型收窄，须在 UI 明示

[术语] 断点续传（Resumable Transfer）
[人话] 传一半断了，下次从断点接着传，不从头再来
[决定] 8 MiB 分片 + transfer state 记录已完成偏移；复用各协议 offset API
[代价] 中：状态文件要原子写、要防损坏；协议 API 不一致（FTP REST / SFTP seek）

[术语] 远端路径模板（Path Template）—— 范围变更新增
[人话] 决定备份 zip 在远端哪个文件夹下；可以用日期、软件名、版本拼目录，而不是只有一个固定路径
[决定] Destination.path_template: Option<String>，默认/日期+软件两个预设 + 自定义；变量从 SnapshotMeta 与 manager 取，enqueue 冻结进 job
[代价] 高：数据布局决策——后补要重排已上传文件，故默认预设保持旧路径、预设以 null 兼容旧配置；改名不迁移旧数据

[术语] 快照生成时间（SnapshotMeta.created_at）
[人话] 这份备份打包出来的那一刻，不是上传的那一刻
[决定] 日期层级只从 created_at 解析，冻结进 job；重试/补传不重取系统时间
[代价] 中：必须在 enqueue 时锁定到 job，否则半夜跨日重试会进错日期夹
```

### 1.2 技术决定三行表（人话 + 代价，给用户看的风险地图）

| 决定 | 我选了什么 | 一句话人话 | 改的代价 |
|---|---|---|---|
| 传输服务落点 | `opx-core::services::backup_transfer` | 传输逻辑跟备份逻辑住一起，桌面和 Web 两个壳都能用 | 低：纯 Rust 模块，不绑 UI |
| Phase 1 后端 | 本地目录 + SFTP（ssh2）+ WebDAV（reqwest） | 首期做能落地的三种：拷贝到挂载盘 + SSH 安全传服务器 + 直传 NAS/WebDAV 服务 | 中：ssh2 是 C 库但静态链接可移植；WebDAV 零新增依赖 |
| 凭证存储 | OS 凭据库优先，失败降级本地加密 | 能用系统钥匙串就用，用不了就加密存本地并告诉你 | **高**：一旦接受本地降级，安全边界下降，需 UI 明示 |
| 幂等 | `(snapshot_id, dest_id)` 唯一 | 同一个快照对同一目标只传一次，重复点直接跳过 | 低 |
| 保留策略 | 每目标滚动保留 N 个（默认 5） | 远端只留最近几份，旧的自动删，跟本地一致 | 中：删远端不可逆，需确认+默认保守 |
| **【范围变更】远端目录分层** | 路径模板：`null` 默认 + 日期/软件预设 + 自定义 | 新备份可按「哪天打的、哪个软件什么版本」自动分夹归档，找起来快；老的照旧不动 | **高（数据布局）**：改预设只影响新上传，旧文件不迁移；软件改名后新旧分夹，需 UI 说明 |

---

## §2 总体架构与分层

### 2.1 分层图与依赖方向

```
┌──────────────────────────────────────────────────────────────┐
│  表现层  Vue 3                                                │
│  BackupRestoreDialog.vue（快照行「上传到…」/ 传输历史 Tab）   │
│  SettingsPage.vue 新增「备份传输」tab（目的地管理 / 自动上传）│
│  · 显式命令保存，不进 400ms watch（见 §3.1 硬约束）           │
│  ── invoke 统一走 @/utils/ipc · listen 走 @/utils/transport ──│
└───────────────────────┬──────────────────────────────────────┘
                        │ Tauri IPC / HTTP(17580) 双通道
┌───────────────────────▼──────────────────────────────────────┐
│  壳层  src-tauri/src/commands/backup_transfer.rs（薄壳）      │
│  · 只做参数校验 + 调 core + 错误转 i18n:key，不含业务逻辑     │
│  · 注册进 lib.rs invoke_handler + http_registry.rs（Web 通道）│
└───────────────────────┬──────────────────────────────────────┘
                        │ 直接调用（无 tauri 依赖）
┌───────────────────────▼──────────────────────────────────────┐
│  业务层  opx-core::services::backup_transfer/（新增模块）      │
│  ├─ service.rs       TransferService：编排/队列/去重/并发     │
│  ├─ backend.rs       TransferBackend trait + 注册表           │
│  ├─ backends/        local_dir.rs · sftp.rs · webdav.rs       │
│  │                   (ftps 后续阶段 / smb / cloud_api 预留)   │
│  ├─ credential.rs    CredentialStore trait + 两平台实现 + 降级│
│  ├─ state.rs         传输状态/断点/历史持久化（原子写）        │
│  ├─ integrity.rs     流式 sha256 + 校验                        │
│  └─ policy.rs        保留/超时/退避/分片 默认值与 resolve      │
└──────────────┬──────────────────────┬────────────────────────┘
               │ 消费快照             │ 事件回报
┌──────────────▼──────────┐  ┌────────▼───────────────────────┐
│ 既有 backup.rs          │  │ 既有 event::EventSink（dyn）     │
│ create_snapshot → meta  │  │ → 桌面 Tauri emit / Web WS 广播 │
│ backup_scheduler.rs     │  └────────────────────────────────┘
│ 成功 hook → enqueue     │
└─────────────────────────┘
```

**依赖铁律**：箭头只向下。`opx-core` 不得依赖 `tauri` / `tauri-plugin-*`（沿用 `Cargo.toml:15` 约定）；壳层依赖 core。传输服务通过 `Arc<dyn EventSink>` 回报进度，与现有 `backup.rs:202` / `backup_scheduler.rs:89` 的 sink 注入方式逐字节一致。

### 2.2 与 `backup` / `backup_scheduler` 的解耦方式

- **不修改 `create_snapshot()` 的返回契约**：它继续返回 `SnapshotMeta`。传输服务在「快照完成后」被调用，输入是 `SnapshotMeta` + 由 `installed_id`/`snapshot_id` 推导出的本地 zip 路径（`backups_root(installed_id).join(format!("{id}.zip"))`）。传输服务**读**这个 zip，不参与打包。
- **自动触发是「钩子」不是「内嵌」**：在 `run_scheduler` 的 `Ok(meta)` 分支追加一行 `transfer_service.enqueue_after_snapshot(&meta).await`（注入进 `AppContext`，与 sink 同生命周期）。迁移期可先用一个独立 `Arc<TransferService>` 由 `lib.rs` 注入，避免改动 `run_scheduler` 签名（它当前是 `manager, websites, sink` 三参，见 `backup_scheduler.rs:86`）。**推荐**：把 `run_scheduler` 扩成四参（加 `transfer: Arc<TransferService>`），一次性改到位，避免未来再改。
- **手动触发走命令层**，与 scheduler 无关；两者最终都进同一个 `TransferService::enqueue()`，因此去重/并发/幂等只有**一个**实现点（不散落两处）。

### 2.3 传输抽象 trait（定义 / 实现 / 消费者三角闭合）

```rust
/// 定义：一个可上传的远端目标后端（平台无关，对象安全）
#[async_trait]
pub trait TransferBackend: Send + Sync {
    fn kind(&self) -> &'static str;                       // "local_dir" | "sftp" | ...
    async fn test(&self, dest: &Destination) -> Result<TestResult, TransferError>;
    /// 上传单个分片；offset>0 表示续传。返回本次已写字节数。
    async fn upload_chunk(
        &self, dest: &Destination, cred: Option<&Secret>, job: &TransferJob,
        offset: u64, chunk: &[u8], cancel: &CancellationToken,
    ) -> Result<u64, TransferError>;
    async fn remote_size(&self, dest: &Destination, job: &TransferJob) -> Result<Option<u64>, TransferError>;
    async fn apply_retention(&self, dest: &Destination, keep: usize) -> Result<(), TransferError>;
}

/// 定义：凭证仓库（Windows/Linux 各自实现，降级实现兜底）
pub trait CredentialStore: Send + Sync {
    fn get(&self, dest_id: &str) -> Result<Option<Secret>, CredError>;
    fn set(&self, dest_id: &str, secret: &Secret) -> Result<BackendKind, CredError>;
    fn delete(&self, dest_id: &str) -> Result<(), CredError>;
    fn backend(&self) -> BackendKind;                      // OsKeyring | LocalEncrypted
}
```

**能力缝三角闭合表**（填不满 = 架构没落地）：

| 能力 | 定义 | 实现 | 消费者 | 默认值 | 失败语义 |
|---|---|---|---|---|---|
| 远端上传 | `TransferBackend` | `LocalDirBackend` / `SftpBackend` / `WebdavBackend`（Phase1）；ftps/smb 后续，cloud_api 仅预留不实现 | `TransferService::run_job` | 无默认后端，未知 kind 加载即报错 | 连接失败→退避重试→`failed` + i18n 错误码 |
| 凭证存取 | `CredentialStore` | Windows CredManager / Linux keyring / LocalEncrypted(降级) | 各 backend 取 `Secret` | OS 凭据库优先 | OS 库失败→降级并 emit 事件，不静默 |
| 完整性校验 | `integrity::sha256_file` | sha2 流式 | `run_job` 完成后 | 强制校验，不可关 | 不匹配→`failed`，标 `IntegrityMismatch`，不删本地 |
| 进度回报 | `EventSink`（既有） | TauriEventSink / WsEventSink（既有） | Vue 对话框/设置页 | 每 256 KiB 或 1% 进度节流 | 序列化失败丢弃并告警，不打断传输 |
| 取消 | `CancellationToken`（tokio-util） | 每 job 一个 token，注册表持有 | 命令 `cancel_transfer_job` + 调度器关停 | 不取消 | 取消→状态 `Cancelled`，保留断点供续传 |

> **孤儿能力检查**：表中每一项都有真实消费者。Spec 里不写「预留接口/未来可扩展」的空中能力；`cloud_api` 是用户明确要求的**能力预留**——只保留注册表扩展位与 `cloud_provider` 字段，**不实现 backend、不注册**，不算「写了没人用」的孤儿能力；ftps/smb 在对应阶段才注册。

### 2.4 数据流（快照产出 → 传输队列 → 远端）

```
[手动] 对话框点上传 ─┐
                    ├→ TransferService::enqueue(snapshot_id, [dest_ids])
[自动] scheduler hook ┘         │
                                ├─ 0. §5.5：解析 PathRenderContext（meta+manager），冻结进 job
                                │    render_remote_path → RemotePath{dir, filename}
                                ├─ 去重：查 state，若 (snap,dest)=Succeeded/Skipped → 跳过
                                ├─ 并发门：Semaphore(默认 2)，超出排队
                                ▼
                        ┌───────────────┐
                        │  Job Runner   │  每 job 持 CancellationToken
                        └───────┬───────┘
                                │ 1. 流式算本地 zip sha256（或从缓存读）
                                │ 2. credential.get(dest_id)
                                │ 3. remote_size → 与本地 state.offset 比较 → 定续传点
                                │ 4. 分片 8 MiB 循环 upload_chunk(offset)
                                │    └─ 每片成功 → 原子更新 state.offset → emit progress
                                │ 5. 完成 → 远端 rename 临时名→正式名 → 校验 sha256 sidecar
                                │ 6. state 标 Succeeded → 写 history → apply_retention
                                ▼
                远端：<base>/<dir>/<filename>
                     默认预设 dir = <source_key>/<installed_id>/
                     日期预设 dir = <yyyy>/<MM>/<dd>/<name_version>/
                     filename   = <snapshot_id>.zip
```

临时文件名用 `<snapshot_id>.zip.part`，完成后原子 rename 为 `<snapshot_id>.zip`——保证远端不会出现「传了一半被当成完整快照」；`.part` 落在同一 `dir`，故 rename 是同目录原子操作。`dir` 由 §3.5 模板渲染，`filename` 恒为 snapshot_id（模板不参与文件名）。

---

## §3 目的地配置数据模型

### 3.1 持久化位置与格式

| 数据 | 路径 | 格式 | 权限 |
|---|---|---|---|
| 目的地配置 | `<app_data>/backup_transfer/destinations.json` | `{ version: 1, items: Destination[] }` | 普通（不含凭证，仅引用 id） |
| 传输状态/断点 | `<app_data>/backup_transfer/state.json` | `{ version: 1, jobs: {...} }` | `write_file_restricted`（含远端路径） |
| 传输历史 | `<app_data>/backup_transfer/history.jsonl` | 每行一条 `TransferRecord`（只追加） | `write_file_restricted` |
| 凭证（降级） | `<app_data>/backup_transfer/credentials.enc.json` | AES-256-GCM 密文 | `write_file_restricted` + master key 同法 |
| 自动上传配置 | 并入 `destinations.json` 每项的 `auto_upload` 字段 | — | — |

config 文件独立成文件、**不塞进 `settings.json`**：existing `AppSettings`（`models/settings.rs`）已经很大，且 SettingsPage.vue 是 400ms watch 自动保存，目的地/凭证高频变动不该触发全局设置保存链路。

**硬约束（用户已定 UI 落点，必须遵守）**：

1. **目的地配置放「系统设置页新增一个 tab 页」**（`SettingsPage.vue` 内加「备份传输」tab），**否决独立路由页**。数据流不变：仍写 `destinations.json` 独立文件。
2. **目的地字段不得进入 `AppSettings` 模型**（Rust `models/settings.rs` 与 TS `src/models/settings.ts` 均不得新增目的地相关字段），因为 `AppSettings` 走整对象序列化 + 400ms watch 自动保存。
3. **目的地字段不得进 `SettingsPage.vue` 的 400ms watch 依赖数组**：该 tab 的保存走**显式命令** `save_backup_destination` / `test_backup_destination`（见 §7），与全局 settings 的自动保存链路**隔离**；用户在该 tab 的编辑需点「保存/测试连接」才落盘，不随其他设置项自动保存。
4. 凭证录入同属该 tab，走 `set_destination_credential`，不进自动保存链路。

### 3.2 Rust 模型（点名接口）

```rust
// crates/opx-core/src/services/backup_transfer/model.rs
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    LocalDir,   // Phase 1
    Sftp,       // Phase 1
    Webdav,     // Phase 1（用户确认主环境含 NAS/WebDAV，从 Phase 2 提前）
    Ftps,       // Phase 2
    Smb,        // 后续阶段
    CloudApi,   // 能力预留：保留枚举与 cloud_provider 字段，本期不实现 backend
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Destination {
    pub id: String,                    // utils::id 生成（后端 uuid::Uuid::new_v4）
    pub name: String,
    pub kind: DestinationKind,         // 用字符串落盘，未知值 → 反序列化失败并整体报错（大声失败）
    pub enabled: bool,
    pub auto_upload: bool,             // 自动上传开关
    pub installed_ids: Vec<String>,    // 空=对该实例生效？约定：空=全部实例
    pub remote_base: String,           // 远端根路径（本地目录为绝对路径）
    /// 远端相对目录模板（Option 是兼容锚点：None/缺省 = 传统预设 `{source_key}/{installed_id}/`，旧配置零影响）。
    /// 两个内置预设 + 自定义模板，详见 §3.5。用户在添加目的地向导第 2 步选（见 03-ui-ux-design.md）。
    pub path_template: Option<String>,
    pub keep_count: usize,             // 远端保留数，默认 5
    pub credential_backend_hint: Option<BackendKind>, // 降级标记
    pub cloud_provider: Option<String>,// 仅 CloudApi 用
    pub created_at: String,            // RFC3339
    pub updated_at: String,
    pub deleted_at: Option<String>,    // 软删：删目标不删历史
    // 类型专属字段用扁平可选字段，避免 JSON 深层嵌套与 TS 端对齐困难：
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub tls_mode: Option<String>,      // "explicit" | "implicit" | "none"
    pub accept_invalid_certs: bool,    // 默认 false；true 需 UI 显式警告
}

pub struct TransferJob {
    pub id: String,
    pub snapshot_id: String,
    pub installed_id: String,
    pub destination_id: String,
    pub source_key: String,
    // ↓ 以下三个字段是 §3.5 路径模板渲染的输入，enqueue 时一次性解析并随 job 携带：
    //   重试/断点续传直接用 job 里的值，不重新查 manager、不取当前时间 → 日期/软件夹不漂移。
    pub software_name: String,         // 已装实例显示名（如 PostgreSQL），来自 manager，非 source_key
    pub software_version: String,      // 已装实例版本（如 16.2），来自 manager
    pub snapshot_created_at: String,   // = SnapshotMeta.created_at（RFC3339，快照生成时间，非上传时间）
    pub remote_path: Option<RemotePath>, // 渲染结果（冻结），续传/重试复用；#[serde(default)]
    pub status: JobStatus,             // Queued|Running|Succeeded|Failed|Cancelled|Skipped
    pub bytes_total: u64,
    pub bytes_sent: u64,
    pub sha256: Option<String>,
    pub error_code: Option<String>,    // i18n:key，绝不写 secret
    pub created_at: String,
    pub finished_at: Option<String>,
}

/// 路径模板渲染上下文（enqueue 时从 SnapshotMeta + manager 解析一次，冻结进 job）。
pub struct PathRenderContext<'a> {
    pub source_key: &'a str,           // ← SnapshotMeta.source_key
    pub installed_id: &'a str,         // ← job.installed_id
    pub software_name: &'a str,        // ← InstalledSoftware.display name（manager 查 installed_id）
    pub software_version: &'a str,     // ← InstalledSoftware.version（manager 查 installed_id）
    pub snapshot_created_at: &'a str,  // ← SnapshotMeta.created_at，年/月/日从此解析
}

/// 渲染结果（相对 remote_base 的目录 + 文件名），纯函数，单测直接调。
pub struct RemotePath {
    pub template: String,              // 生效的模板字符串（预设展开后的值）
    pub dir: String,                   // 渲染后的相对目录，如 "2026/12/17/PostgreSQL-16.2/"
    pub filename: String,              // 恒为 "<snapshot_id>.zip"
}
```

**枚举 vs 注册表决策**（ADR-002，见 §12）：**两者都要，分工不同**。
- 配置层用 `DestinationKind` 枚举 + serde：编译期穷尽匹配、落盘可读；未知 kind 反序列化**整体失败**（配置错误大声失败，符合主理人「配置错误必须大声失败」，绝不静默跳过）。
- 运行时用注册表 `HashMap<DestinationKind, Arc<dyn TransferBackend>>`：加新 backend 只注册不改 `TransferService`。
- 不用「字符串 type + 全局 match 大杂烩」（反模式：改一处漏一处）。

### 3.3 TS 模型（字段逐一对齐）

```ts
// src/models/backupTransfer.ts（新增）
export type DestinationKind = 'local_dir' | 'sftp' | 'ftps' | 'webdav' | 'smb' | 'cloud_api'
export type BackendKind = 'OsKeyring' | 'LocalEncrypted'
export type JobStatus = 'Queued' | 'Running' | 'Succeeded' | 'Failed' | 'Cancelled' | 'Skipped'

export interface Destination {
  id: string
  name: string
  kind: DestinationKind
  enabled: boolean
  auto_upload: boolean
  installed_ids: string[]
  remote_base: string
  path_template: string | null  // null=默认预设 {source_key}/{installed_id}/；见 §3.5 三个选项
  keep_count: number
  credential_backend_hint: BackendKind | null
  cloud_provider: string | null
  host: string | null
  port: number | null
  username: string | null
  tls_mode: 'explicit' | 'implicit' | 'none' | null
  accept_invalid_certs: boolean
  created_at: string
  updated_at: string
  deleted_at: string | null
}
export interface TransferJob {
  id: string
  snapshot_id: string
  installed_id: string
  destination_id: string
  source_key: string
  software_name: string        // 渲染输入：显示名，enqueue 冻结
  software_version: string     // 渲染输入：版本，enqueue 冻结
  snapshot_created_at: string  // 渲染输入：快照生成时间（RFC3339），非上传时间
  remote_path: { template: string, dir: string, filename: string } | null
  status: JobStatus
  bytes_total: number
  bytes_sent: number
  sha256: string | null
  error_code: string | null
  created_at: string
  finished_at: string | null
}
// TS 端不得出现 Rust 没有的字段；渲染输入三字段为新增，仅用于历史/详情展示与重传复用，前端不手填。
```

> **新增路径模板相关类型的取值口径**（设计师绑定下拉预设时用，见 §3.5）：`path_template` 的 null 代表默认预设，两个内置预设是字面量字符串常量，前端不得自行拼变量串当默认值。TS 端建议在 `src/models/backupTransfer.ts` 旁导出 `PATH_TEMPLATE_PRESETS`（`{ labelKey, value }[]`），`value` 与 §3.5 表格逐字节一致。

> **对齐纪律**：Rust struct 与 TS interface 字段名、可选性、`serde(rename_all="snake_case")` 必须一致。实现阶段用 `cargo test` 的 serde roundtrip 测试 + `vue-tsc` 双保险；前端不得给 Destination 加「前端专属」字段（要加先改 Rust）。

### 3.4 迁移策略（三阶段，不一步到位）

- 首次引入：文件不存在 → 建空 `{version:1, items:[]}`，不写盘报错。
- 后续加字段（如新增 `bandwidth_limit_kbps`）：用 `#[serde(default)]` 让旧 JSON 可读（expand）；UI 写回时补齐（migrate）；观察一个版本后视情况 contract（本项目 config 文件小，通常保留默认值即可，无需真删字段）。
- `version` 字段用于不兼容升级：读到未知大版本 → **明确报错 + 提示用户**（不静默清零配置，不同于现有 `backup.rs:67` 的 `unwrap_or_default()`——那是快照清单的历史行为，本模块不沿用）。
- 软删 `deleted_at` 的目的：删目标后历史仍可按 `destination_id` 追溯；不物理删配置行。
- **路径模板字段的兼容**：`path_template` 本就存在且为 `Option<String>`，`None`/旧 JSON 缺字段一律走默认预设（§3.5.2），**无需数据迁移**；用户不改配置则远端路径与旧版逐字节一致。

---

### 3.5 远端路径模板机制（范围变更新增）

> 需求：远端按 `<年>/<月>/<日>/<安装软件名称+版本>/<snapshot_id>.zip` 分层。**只改远端**：本地 `<app_data>/backups/<installed_id>/<ts>.zip`、manifest、恢复/删除、旧数据全部不触碰（§0.2 边界声明）。

#### 3.5.1 模板变量语法与数据源（唯一权威表）

模板变量用 `{var}` 占位，渲染时逐段替换。数据源分两类：**快照元数据**（`SnapshotMeta`，来自 `create_snapshot` → manifest）与**已装实例信息**（manager 查询，enqueue 时解析）。日期变量**只认快照元数据**，绝不取系统当前时间。

| 变量 | 含义 | 取值来源 | 示例值 | 备注 |
|---|---|---|---|---|
| `{source_key}` | 软件内部 key | `SnapshotMeta.source_key`（= `InstalledSoftware.key`） | `postgresql` / `nginx` | 传统预设用；机器可读 |
| `{installed_id}` | 已装实例 id | job.installed_id（`SnapshotMeta` 无此字段，由 enqueue 入参带入） | `ins_8f3a…` | 同一 key 多实例区分 |
| `{name}` | 软件**显示名** | `InstalledSoftware.name`（manager 按 installed_id 查） | `PostgreSQL` / `nginx` | 人可读；**不是** `SnapshotMeta.name` |
| `{version}` | 软件版本 | `InstalledSoftware.version`（manager 按 installed_id 查） | `16.2` / `1.24.0` | 人可读；与 `SnapshotMeta.source_version` 同源但取实例现状 |
| `{name_version}` | 显示名+版本拼接 | `{name}` + `-` + `{version}` 拼接后统一清洗 | `PostgreSQL-16.2` | 新增预设用；拼接规则见 3.5.4 |
| `{yyyy}` | 快照生成年（4 位） | `SnapshotMeta.created_at`（RFC3339）解析 | `2026` | 时间基准见 3.5.3 |
| `{MM}` | 快照生成月（2 位补零） | 同上 | `12` | |
| `{dd}` | 快照生成日（2 位补零） | 同上 | `17` | |

**关键区分（实现时别踩）**：`SnapshotMeta.name`（`models/software.rs:243`，"用户自定义名称 P1-B1"）是**用户对快照起的备注名，可为 null**，不是软件显示名。`{name}` 必须走 manager 的 `InstalledSoftware.name`（`models/software.rs:114`），enqueue 时查得并冻结进 `TransferJob.software_name`。同理 `{version}` 取 `InstalledSoftware.version`（`models/software.rs:113`）；`SnapshotMeta.source_version`（`models/software.rs:234`）虽同源，但历史快照的 source_version 是**当时**版本，而需求要「安装软件名称+版本」，故以 enqueue 时实例现状为准并冻结——同一快照重传不会漂移。

> **依赖核对**：解析 RFC3339 用项目已锁的 `chrono 0.4`（`crates/opx-core/Cargo.toml:19`，features 含 serde），无新增依赖。`created_at` 由 `backup.rs:262` 的 `Local::now().to_rfc3339()` 生成，带时区偏移。

#### 3.5.2 三个选项：两个预设 + 自定义（Option 字段）

`path_template: Option<String>` 的取值语义钉死如下——`None` 是**兼容锚点**，旧配置缺字段反序列化后即 `None`，远端路径与旧版一致（§3.4）。用户在「添加目的地」向导第 2 步用**下拉预设 + 自定义输入二选一**选择（UI 由设计师在 `03-ui-ux-design.md` 承接，本文只签契约值）：

| 选项 | `path_template` 落盘值 | 渲染出的远端相对目录（示例） | 语义 |
|---|---|---|---|
| **默认（传统）** | `null`（或不写该字段） | `postgresql/ins_8f3a…/` | 保持现状；已有目的地、旧数据零影响。等价于预设值 `{source_key}/{installed_id}/` |
| **按年/月/日 + 软件（新）** | `"{yyyy}/{MM}/{dd}/{name_version}/"` | `2026/12/17/PostgreSQL-16.2/` | 本次新增需求；人可读 + 按快照生成日归档 |
| **自定义（高级）** | 用户手填的模板串，可组合 §3.5.1 任一变量 | 取决于模板 | 高级用户自由拼；仍走同一套清洗与归一化（§3.5.4/§8.1） |

**契约约束**：
- 两个内置预设的 `value` 是**字面量字符串常量**，前端下拉直接写死，不得自行拼装当默认值；`null` 与 `{source_key}/{installed_id}/` 渲染结果必须完全一致（单测断言，§10.1）。
- 选「默认」时字段写回 `null`（不是空串 `""`）——`""` 视为自定义空模板，加载时按配置错误大声失败（§3.5.5）。
- 文件名恒为 `<snapshot_id>.zip`，**模板只决定目录，不决定文件名**；模板末尾有无 `/` 都归一化，渲染结果统一为「相对目录 + 文件名」两段（§3.5.4）。

#### 3.5.3 时间基准钉死：快照生成时间，不是上传时间

- 日期变量 `{yyyy}/{MM}/{dd}` **只从 `SnapshotMeta.created_at` 解析**（RFC3339，如 `2026-12-17T09:31:04+08:00`），取其中日期部分。**禁止**用 `Utc::now()` / `Local::now()` / 传输完成时间 / job.created_at（那是入队时间）。
- enqueue 时把 `meta.created_at` 原样写入 `TransferJob.snapshot_created_at`，渲染再从该字段解析 → 同一快照重传、断点续传、显式 retry 都读同一个值，日期夹不漂移（用户已拍板）。
- 时区口径：按 `created_at` 自带的偏移解析（`chrono::DateTime::parse_from_rfc3339` → `.format("%Y/%m/%d")`），不强制转 UTC——否则 `+08:00` 的午夜快照会被算到前一天。快照 zip 名的时间戳（`backup.rs:253` `Local::now()`）与 `created_at` 同一时刻生成，口径一致。
- 解析失败（旧 manifest 字段缺失/格式非法）→ 渲染大声失败并报 `i18n:backupTransferInvalidTemplate`，**不回退到当前日期**（配置/数据错误不静默兜底，对齐 runtime-defensive 边界规则）。

#### 3.5.4 清洗规则（含空格/特殊字符）

渲染发生在两个边界：①用户保存目的地时（模板串本身）；②每次 enqueue 渲染时（变量替换后的最终路径）。两段都必须过同一套清洗，纯函数 `render_remote_path(ctx, template) -> Result<RemotePath, TransferError>`（单测直接调）：

1. **变量替换**：先把 `{var}` 按 §3.5.1 替换成原始值；未知变量（如 `{foo}`）→ 直接失败，报 `i18n:backupTransferInvalidTemplate` 并点名未知变量，不静默留空。
2. **非法字符清洗**（对每个变量值逐段）：Windows/Unix 远端通用非法字符 `< > : " / \ | ? *`、控制字符（`U+0000–U+001F`）一律删去；连续空白折叠为单个 `-`；首尾空白/`-`/`.` 去掉。故 `name="PostgreSQL 16"` → `PostgreSQL-16`，`name="a/b\\c"` → `abc`（`/`、`\` 被删，无法跨段）。
3. **`{name_version}` 拼接**：先各自按上条清洗，再用单个 `-` 连接；`name` 或 `version` 清洗后为空 → 用 `source_key` 兜底 `name`、用 `SnapshotMeta.source_version` 兜底 `version`，仍为空则该变量渲染为空串并告警（不静默吞掉整个路径）。
4. **禁止跨段**：清洗后任何段不得含 `/` 或 `\`（已被步骤 2 删除），不得等于 `.` 或 `..`；渲染后整条相对路径做归一化复核，仍走 §8.1 的 `..`/绝对路径逃逸检测——**新模板与旧模板共用同一道 §8.1 防护，无第二套逻辑**。
5. **文件名恒定性**：文件名固定 `snapshot_id + ".zip"`（`snapshot_id` 服务端生成 `\d{8}_\d{6}(-\d+)?`），不受模板与清洗影响 → 无 zip-slip（§8.1）。
6. **长度上限**：渲染后整条相对路径 ≤ 1024 字节、单段 ≤ 255 字节，超限 → `i18n:backupTransferInvalidTemplate`（避免远端 FS 报错与超长路径）。

> 清洗只放在上述边界（配置保存 + enqueue 渲染）。`render_remote_path` 内部替换后不再逐字段防御性复检——按 runtime-defensive「跨出去的才校验，没跨出去的信类型」，避免同进程内噪音校验。

#### 3.5.5 能力缝三角闭合（渲染能力）

| 能力 | 定义 | 实现 | 消费者 | 默认值 | 失败语义 |
|---|---|---|---|---|---|
| 路径模板渲染 | `render_remote_path(ctx, template)` | `backup_transfer/path_template.rs`（纯函数） | `TransferService::enqueue` / Job Runner 计算远端落点 | 模板 `None` → `{source_key}/{installed_id}/` | 未知变量/非法字符/超长→`i18n:backupTransferInvalidTemplate`，job `failed`，不静默 |
| 渲染上下文解析 | `PathRenderContext`（§3.2） | enqueue 中：`meta` 取 source_key/created_at，manager 查 name/version，installed_id 来自入参 | `render_remote_path` | 无默认，缺字段即失败 | manager 查不到实例→`i18n:backupTransferSoftwareNotFound`（新增 key，§8.6），不猜 name |
| 远端落点计算 | `RemotePath{dir,filename}` | `remote_base.join(dir).join(filename)` 再归一化 | 各 backend 的 `upload_chunk`/`remote_size` | 文件名恒 `<snapshot_id>.zip` | 归一化后越界→`InvalidPath`，中断 job |

> **孤儿能力检查**：三项均有真实消费者（enqueue + 三个 backend）。不预留「未来扩展」的空接口。

---

## §4 凭证方案（OS 凭据库优先 + 本地加密降级）

### 4.1 分层决策

```
CredentialStore（trait）
   ├─ WindowsCredentialStore  [cfg(windows)]  ← windows-sys Credential Manager，CRED_PERSIST_LOCAL_MACHINE
   ├─ UnixKeyringStore        [cfg(not(windows))] ← keyring 3（Secret Service / Keychain）
   └─ LocalEncryptedStore     [all]  ← 降级兜底：AES-256-GCM 密文 + 受限文件
```

选择顺序（显式 `resolve` 步骤，**不藏在执行逻辑里**）：

```rust
fn resolve_credential_backend(cfg: &AppConfig) -> BackendKind {
    // 默认：优先 OS；用户可强制 local_encrypted（排障用）
    match cfg.credential_backend {
        Some(Forced(k)) => k,
        _ if os_keyring_available() => OsKeyring,
        _ => LocalEncrypted,
    }
}
```
`os_keyring_available()` 是加载时探测（Windows: 尝试 CredRead 一个探针 target；Linux: `Entry::new` + 一次 get，捕获 `NoKeyringStore`），结果记入 state。**不静默兜底**：探测失败即 emit `backup-credential-degraded` 事件并在设置页显示当前后端。

### 4.2 Windows：必须绕开 keyring 的跨进程坑（重点）

**已知坑复述**：非域单机上，`keyring 3.x` 把 `CRED_PERSIST_ENTERPRISE` 写死，`CredWriteW` 返回成功，但**新进程/重启后** `CredReadW` 同一 target 返回 `ERROR_NOT_FOUND`——表现就是「设了凭证却永远读不回」。

**本项目解法**（复用 `lock_screen_win.rs` 已验证的模式，不是重新发明）：

- Windows 侧**不引入/不使用 keyring crate 的 Windows 后端**（Cargo.toml 已把它限制在 `cfg(not(windows))`，保持现状）。
- 用 `windows-sys 0.52` 直接调 `CredWriteW` / `CredReadW` / `CredDeleteW`，`Persist` 字段填 `CRED_PERSIST_LOCAL_MACHINE`（`lock_screen_win.rs:14,45` 同款），target 命名 `opx.backup.<dest_id>`。
- 这样凭据对**同用户所有进程可见、可跨重启读取**，满足定时备份可能在后台进程/重启后读凭证的场景。
- 读取区分 `ERROR_NOT_FOUND`（视为无凭证，正常）与其他错误（视为降级触发）。
- 写入成功后做**同进程回读校验**（`CredReadW` 立即读一次比对），回读失败 → 判定该后端不可用 → 降级（把这次写入迁到 LocalEncryptedStore），避免再次踩「写成功读不回」。

### 4.3 Linux：Secret Service + 降级

- 用 `keyring 3.6.3`：`Entry::new("opx.backup", dest_id)`，`set_password` / `get_password` / `delete_credential`；`Error::NoEntry` → 无凭证（正常）。
- **降级触发条件**（任一满足）：
  1. `Entry::new` 返回错误（无 D-Bus session：headless `opx-server` systemd 场景、SSH 会话、最小化桌面）；
  2. `get/set` 返回 `NoKeyringStore` / `PlatformFailure`（非 `NoEntry`）；
  3. Windows 侧回读校验失败（§4.2）。
- 降级后写本地 enc 文件，emit `backup-credential-degraded { dest_id, reason }`，设置页标「凭证存本地（加密）」。
- 不使用 `keyring 4.x`：项目锁 3.6.3 已满足需求，升级无收益且引入 `v1` feature 变更风险；保持锁定。

### 4.4 本地加密降级实现（绝不落明文）

- **加密**：AES-256-GCM（`aes-gcm 0.11.1`）。每条凭证随机 12 字节 nonce，密文 + nonce + tag 存 `credentials.enc.json`；key 32 字节随机。
- **master key 落点**：`<app_data>/backup_transfer/master.key`，二进制 32 字节，走 `write_file_restricted`（Unix 0600 / Windows 收紧 ACL）。写入后内存中 `Secret` 用 `zeroize` 清零（`aes-gcm`/`zeroize` 实现阶段确认依赖）。
- **威胁模型（诚实说明）**：此降级防的是「配置文件被拷贝/误提交 git 后泄露明文」与「其他系统账号读取」，**不防同账号已登录的恶意进程**（它能读 master.key）。这正是一等公民用 OS 凭据库的原因；UI 必须明示。
- **恢复**：master.key 丢失 → 所有本地凭证不可解（不可恢复），需用户重新录入；设置页提供「重新录入凭证」入口，绝不用默认 key 顶上（配置错误大声失败）。
- **脱敏红线**：任何 `tracing` 日志、错误串、事件 payload、审计 jsonl 都不出现 secret / token / 密码，只出现 `dest_id` 与错误码（对齐 `security-baseline.md` §六）。

### 4.5 能力缝：凭证 backend 三者齐全

定义 `CredentialStore`（有）｜实现 Win / Unix / LocalEncrypted（有）｜消费者：各 backend `upload_chunk` 取 `Secret`（有）。失败语义：OS 失败→降级+事件（不静默），本地 enc 解密失败→`failed` + `i18n:backupTransferCredentialCorrupt`。

---

## §5 触发链路

### 5.1 手动触发

- UI：`BackupRestoreDialog.vue` 快照行增加按钮「上传到…」（`mdi:cloud-upload-outline`，需重跑 `gen-icons.mjs`）；点开一个目标选择弹层（复用全局 `.dialog-close`）。确认 → `upload_snapshot(installed_id, snapshot_id, dest_ids)`。
- 命令**异步非阻塞**：立即返回 `Vec<TransferJob>`（status=Queued）；进度由事件推送。
- Web 端：按钮 `v-if="isDesktop"`（凭证录入/目标管理属桌面能力）；Web 端可查看历史与状态（若 headless 也跑了 transfer service）。
- **【范围变更】命令签名不变**：`upload_snapshot(installed_id, snapshot_id, dest_ids)` 三参照旧——额外渲染输入由后端 enqueue 时自行查得（§5.5），前端不传 name/version/created_at，不新增命令、不新增参数。

### 5.2 自动触发（scheduler hook）

- 在 `backup_scheduler::run_scheduler` 的 `Ok(meta)` 分支调用 `transfer.enqueue_after_snapshot(&meta, &installed_id, &manager)`：遍历 `destinations.json` 中 `enabled && auto_upload && installed_ids 匹配` 的目标入队。**【范围变更】签名较原设计多传 `installed_id` + `manager`**：meta 不含 installed_id，且 name/version 需要 manager 查（§5.5）；这是内部 Rust 调用，不是 Tauri 命令（§7 契约无变化）。调用点在 hook 内，与 §2.2 的「推荐把 run_scheduler 扩成四参加 `transfer: Arc<TransferService>`」一并落地。
- **避免重复上传**：入队前查 state，`(snapshot_id, dest_id)` 若已 `Succeeded/Skipped` 则跳过（返回 `Skipped` 记录）。scheduler 每 60s tick，但同一快照只产生一次成功入队。
- **配置即开关**：`auto_upload=false` 或全局 feature flag `backup_transfer_enabled=false`（默认关）时，hook 直接 return。该 flag 是 `destinations.json` 的顶层字段，**只通过改配置文件灰度/回滚，不新增 UI 开关命令**（用户已定「配置文件灰度」）；UI 仅只读显示当前开关状态。详见 §11.2。

### 5.3 失败重试、并发、取消

- **重试**：仅对可重试错误（连接失败/超时/5xx/429）做指数退避 + 抖动：`delay = min(base * 2^attempt, max) * (0.5 + rand*0.5)`，最多 3 次；4xx（除 429）、凭证错误、`IntegrityMismatch` **不自动重试**（对齐 `reliability.md` §三）。total budget 默认 10 min。
- **并发**：全局 `Semaphore(2)`；同 `(snap,dest)` 用 per-key `Mutex` 去重；手动与自动撞车时也只跑一个。
- **取消**：每 job 一个 `CancellationToken`，存内存注册表；`cancel_transfer_job` 调 `cancel()`；关停应用时批量 cancel 并把状态落 `Cancelled`（下次启动不自动续传被取消的 job，需用户显式 retry）。

### 5.4 事件契约（经 EventSink → 前端）

| 事件名 | payload（结构体，用 `emit_ser`） | 时机 |
|---|---|---|
| `backup-transfer-progress` | `{ job_id, snapshot_id, destination_id, bytes_sent, bytes_total, percent, phase }` | 每 256 KiB 或 1%，节流 |
| `backup-transfer-completed` | `{ job_id, status, destination_id, snapshot_id, error_code? }` | job 终态（成功/失败/取消/跳过） |
| `backup-credential-degraded` | `{ destination_id, reason, backend }` | OS 库不可用、降级发生时 |

- `phase` 取值：`hashing | connecting | uploading | verifying | done`。
- 前端订阅从 `@/utils/transport` 的 `listen`（桌面 Tauri / 浏览器 WS 双通道）；错误串用 `translateError` 兜底（事件 payload 不经过 ipc.ts 的转译）。
- **sha256 承载方式**：`TransferJob.sha256` + 远端同名 `.sha256` sidecar 文件（明文 hex，非敏感）；不改 `SnapshotMeta`（§0.2）。

### 5.5 渲染上下文解析（enqueue 一次性冻结）

> 范围变更新增。手动（§5.1）与自动（§5.2）两条触发最终都进同一个 `TransferService::enqueue()`，解析只在**这一个点**做（单一实现点，不散落）。

```rust
// enqueue 伪码：解析一次，冻结进 job，后续 Job Runner 只读 job 字段
fn build_job(meta: &SnapshotMeta, installed_id: &str, manager: &Manager,
             dest: &Destination) -> Result<TransferJob, TransferError> {
    // 1. 快照元数据直接取（source_key / created_at 时间基准）
    let source_key = &meta.source_key;
    let created_at = &meta.created_at;          // 快照生成时间，非 now()
    // 2. 已装实例信息：manager 按 installed_id 查，拿人可读 name/version
    let sw = manager.find_installed(installed_id)
        .ok_or(TransferError::SoftwareNotFound(installed_id.to_string()))?;
    // 3. 冻结进 job —— 重试/续传直接用，不再查 manager、不再取 now()
    let mut job = TransferJob { source_key: source_key.clone(),
        software_name: sw.name.clone(), software_version: sw.version.clone(),
        snapshot_created_at: created_at.clone(), /* …其余字段… */ };
    // 4. 渲染相对目录（纯函数，含清洗/归一化，见 §3.5.4）
    let ctx = PathRenderContext { source_key, installed_id,
        software_name: &job.software_name, software_version: &job.software_version,
        snapshot_created_at: &job.snapshot_created_at };
    let remote = render_remote_path(&ctx, dest.path_template.as_deref())?;
    job.remote_path = Some(remote);              // 落 state.job 供续传复用
    Ok(job)
}
```

**要点**：
- `meta.created_at` 来自 `create_snapshot`（`backup.rs:262` `Local::now().to_rfc3339()`），**不是上传时间**；同一快照重传解析到同一 `job.snapshot_created_at` → 日期夹不漂移。
- `sw.name`/`sw.version` 来自 manager（`InstalledSoftware`），**不是** `SnapshotMeta.name`（那是用户备注名，可为 null，见 §3.5.1 关键区分）。
- `find_installed` 查不到实例 → `i18n:backupTransferSoftwareNotFound`，job 直接 failed，不猜名字、不用 source_key 冒充显示名（配置/数据错误大声失败）。
- `remote_path` 落进 state.json job 记录（§3.1 state 文件本就受限写）；续传/重试读它，避免重复渲染带来的漂移与不确定性。字段新增走 §3.4 的 `#[serde(default)]` expand，旧 state 可读。

---

## §6 可靠性设计

### 6.1 分片与断点续传

- 分片大小默认 **8 MiB**（`policy::DEFAULT_CHUNK_SIZE`，可配置）；流式读 zip，不整文件入内存。
- 状态：`state.json` 记录每 job 的 `bytes_sent`（已确认偏移）与 `sha256`；每片成功后原子写（同目录临时文件 + rename，沿用 `backup.rs:88-95` 的 tempfile + fsync + persist 模式）。
- 续传起点：先 `remote_size` 拿远端 `.part` 大小，取 `min(远端part大小, state.bytes_sent)` 做校验对齐；不一致则以 `0` 重传该片（防止远端脏数据）。
- 各协议 offset API 映射：SFTP 用 ssh2 `Sftp::open` 定位写 + seek；WebDAV（Phase 1）用 `Content-Range` / 范围 PUT（服务端不支持则整文件重传）；FTPS 用 suppaftp `resume_transfer(offset)` + `append_file`（Phase 2）；网盘分片 API 仅预留不实现。

### 6.2 校验（sha256）

- 上传前流式算本地 zip sha256（sha2 0.10.9），记入 job。
- 完成后校验远端文件 sha256（SFTP/本地目录直接算；WebDAV 服务端若返回 checksum 则比对，无则本地重算远端下载流）与本地一致；写 `.sha256` sidecar。
- 不匹配 → `IntegrityMismatch` 失败，**不自动重试**，保留本地 zip，前端提示。

### 6.3 超时 / 重试预算（逐层递减，对齐 reliability.md §二）

| 层 | 超时 | 说明 |
|---|---|---|
| 前端命令等待 | 30s（仅入队，通常毫秒级返回） | 长任务不在此等 |
| Tauri command | 10s（业务上限，入队操作） | 命令层 |
| 单 job 总预算 | 10 min（可配） | 含重试 |
| 单次连接/握手 | 15s | 外部 API 级 |
| 单片传输 | 60s | 网络级 |

每层外层 > 内层；禁止无限等待、禁止无上限重试。

### 6.4 幂等

- 唯一键 `(snapshot_id, destination_id)`：state 里唯一；重复请求返回既有 job（`Skipped`），不产生新传输。
- 远端确定性命名 `<snapshot_id>.zip`：即使重复上传也覆盖同一路径（配合 `.part` rename 不会出现半截文件）。
- **【范围变更】目录确定性**：`dir` 由 enqueue 冻结的 `PathRenderContext`（含 `snapshot_created_at` 与 name/version）渲染，走 §3.5.3 时间基准；重复请求因唯一键命中既有 job（返回 `Skipped`），直接复用冻结的 `remote_path`（§5.5），不会因重传时的系统日期/软件版本变化而落到不同目录。
- 状态 TTL：history 记录保留 90 天（可配），state 中已完成 job 超期归档到 history 后清理，避免无限增长。

### 6.5 远端保留策略

- 每 destination `keep_count`（默认 5，与本地 `snapshot_keep` 对齐）：按快照 `created_at` 倒序保留最近 N 个，旧的删 zip + `.sha256`。
- **删除不可逆**：默认保守（5），UI 明示；删远端不影响本地快照。
- `apply_retention` 在 job 成功后执行；删失败告警但不回滚已成功的上传（记录 `RetentionFailed` 到 history）。

### 6.6 RPO / RTO 与备份恢复（需业务方确认）

| 项 | 草案 | 说明 |
|---|---|---|
| RPO（能丢多少） | ≤ 上次成功上传间隔（默认定时 60min；手动则=上次手动） | 远端比本地最多落后一个备份周期；**待业务方确认** |
| RTO（多久恢复） | 取决于下载带宽 + 恢复脚本，草案 ≤ 30min（500 MiB / 常见带宽） | 本轮不实现远端恢复，RTO 为预留目标；**待业务方确认** |
| 异地副本 | 至少一份远端不在本机磁盘 | 满足 reliability.md「异地」要求 |
| 恢复演练 | 每阶段验证点含「远端下载 → sha256 → 本地 restore_snapshot」 | 未演练不算可用 |

备份范围六类资产（本功能相关）：数据库=快照 zip 内 data_dirs；对象存储=远端 destination；配置=`destinations.json`；密钥=OS 凭据库/本地 enc key；定时任务=`backup_schedules.json` + auto_upload；第三方=网盘 OAuth token（预留，未实现）。恢复路径：远端下载 zip → 校验 sha256 → 放入 `backups/<id>/` → 调用既有 `restore_snapshot`（需停服 + 版本校验）。

### 6.7 降级清单（依赖挂了显示什么）

| 依赖 | 降级表现 |
|---|---|
| OS 凭据库 | 通知 + 本地加密兜底；功能不中断 |
| 远端不可达 | 退避重试 → `failed` + i18n 提示；本地快照不受影响 |
| Web 通道/WS 断开 | 传输在桌面端继续；Web 端显示「上次状态」，重连后补推 |
| WebDAV 服务端差异（Phase 1，PROPFIND/checksum 行为不一） | 降级为「整文件重传 + 本地重算 sha256」，不阻断上传 |
| 网盘 API 变更（预留，未实现） | 不涉本期；未来接入时单 adapter 失败不影响其他 destination |

---

## §7 Tauri 命令契约（API 契约由架构师签发）

> **归属约定**：本节即本功能的 API 契约（端点/字段/错误码/并发约定），由架构师签发。后端可追加「实现注记」小节说明实现细节，但**不得改契约字段**；要改必须先回到本节修订并经 team-lead 同步前后端。

错误语义统一：命令返回 `Result<T, String>`，错误串是 `i18n:backupTransfer<Xxx>`（前端 `@/utils/ipc` 自动转译）。命令均 `pub async fn`，薄壳只做参数校验 + 调 core。

> **【范围变更·无新命令】**：远端目录分层不新增任何 Tauri 命令、不改任何命令入参/返回结构。`path_template` 字段在 §3.2/§3.3 已存在，本次只是给它增加预设取值；向导选预设后仍走既有 `save_backup_destination(dest)` 落盘。前端不传 name/version/created_at（后端 enqueue 自取，§5.5），命令表维持 14 条不变。`enqueue_after_snapshot` 增加的入参是 Rust 内部调用，非 IPC 契约。新增错误 key `i18n:backupTransferSoftwareNotFound` / `i18n:backupTransferInvalidTemplate`（见 §8.6），命令返回错误串格式不变。

| 命令名 | 入参 | 返回 | 错误语义 | 长任务? |
|---|---|---|---|---|
| `list_backup_destinations` | — | `Vec<Destination>` | 配置版本不认识→`i18n:backupTransferConfigVersion` | 否 |
| `save_backup_destination` | `dest: Destination` | `Destination` | 路径非法→`InvalidPath`；未知 kind→`UnknownKind`；模板非法（未知变量/超长）→`i18n:backupTransferInvalidTemplate` | 否 |
| `delete_backup_destination` | `id: String` | `()` | 软删，永不物理删 | 否 |
| `test_backup_destination` | `id: String` | `TestResult{ok, latency_ms, error_code?}` | 超时→`Unreachable`；凭证缺失→`CredentialMissing` | 否（带 15s 超时） |
| `set_destination_credential` | `dest_id, secret: String` | `BackendKind`（实际落点） | 不回显 secret | 否 |
| `get_destination_credential_status` | `dest_id` | `{backend, has_secret}` | 不返回 secret 本身 | 否 |
| `upload_snapshot` | `installed_id, snapshot_id, dest_ids: Vec<String>` | `Vec<TransferJob>` | 快照不存在→`SnapshotNotFound`；无目标→`NoDestination` | **是**（立即返 job，进度走事件） |
| `list_transfer_jobs` | `installed_id?` | `Vec<TransferJob>` | — | 否 |
| `get_transfer_job` | `job_id` | `TransferJob` | 不存在→`JobNotFound` | 否 |
| `retry_transfer_job` | `job_id` | `TransferJob` | 仅 Failed/Cancelled 可重试，否则`InvalidState` | 是 |
| `cancel_transfer_job` | `job_id` | `()` | 仅 Queued/Running 可取消 | 否 |
| `list_transfer_history` | `installed_id, page, limit` | `Page<TransferRecord>` | 分页默认 20，上限 100 | 否 |
| `set_auto_upload` | `installed_id, dest_ids: Vec<String>, enabled: bool` | `()` | — | 否 |
| `get_transfer_policy` / `set_transfer_policy` | `policy: TransferPolicy` | `TransferPolicy` | 越界值→`InvalidPolicy` | 否 |

`TransferPolicy` 默认值（显式 resolve，不藏在逻辑里）：
`chunk_size=8MiB · concurrency=2 · max_retries=3 · connect_timeout=15s · chunk_timeout=60s · job_budget=10min · keep_count=5 · history_ttl_days=90`。取值范围与「何时改」在 `policy.rs` 注释写清；非法值加载时报 `i18n:backupTransferInvalidPolicy`，不静默兜底。

---

## §8 安全设计

### 8.1 路径穿越防护（远端路径）

- 用户填的 `remote_base` + **渲染后的** `path_template`（`RemotePath.dir`，§3.5）拼接后**归一化**，禁止 `..`、绝对路径逃逸（本地目录目标）、反斜杠伪装；解析后必须仍在允许根内（对齐 `security-baseline.md` §二）。**【范围变更确认】新日期+软件预设与默认预设共用这一道归一化，没有第二套逻辑**：模板渲染产出相对目录后仍走 `remote_base.join(dir)` → 归一化 → 越界检测（§3.5.5 能力缝表）。
- 远端文件名只用 `snapshot_id`（服务端生成的 `\d{8}_\d{6}(-\d+)?`，来自 `backup.rs:253` resolve_snapshot_id），不接受用户自定义文件名 → 天然无 zip-slip。**模板只能决定目录、不能决定文件名**（§3.5.4 第 5 条），故新预设不引入 zip-slip 面。
- **变量值不可信清洗**：`{name}`/`{version}` 来自已装实例，含空格/特殊字符；在 enqueue 渲染边界按 §3.5.4 统一删除 `< > : " / \ | ? *` 与控制字符、折叠空白为 `-`、拒绝 `.`/`..`/跨段，再进入上面的归一化。清洗后 `name="PostgreSQL"` → 段 `PostgreSQL`，`version="16.2"` → `16.2`，拼接段 `PostgreSQL-16.2`；即便显示名含 `/` 也无法跨段逃逸。
- 模板串本身在**保存目的地时**（`save_backup_destination`）与渲染时两次校验未知变量/超长，配置错误加载即失败（§3.5.4/§3.5.5），不在传输中途才发现。
- 本地目录目标校验存在性前先 `paths::resolve_data_path()` / `resolve_install_path()`（硬约束 #3）。

### 8.2 SSRF / 内网探测边界

- 用户配置的 URL（WebDAV Phase 1 / 网盘 API 预留）协议白名单：`https` 强制，`http` 仅允许回环/用户显式开启的局域网地址。
- 拒绝链路本地元数据地址 `169.254.169.254/16`、`127/8`、`::1`（除显式本地目录），按 `security-baseline.md` §二 SSRF 规则。
- **内网目标是合法用例**（用户自己的 NAS）：不硬拒，但 UI 必须显式提示「目标是内网地址」，并要求勾选确认；重定向后**重新校验**目标 IP。
- 超时 + 响应体上限，防慢速攻击。

### 8.3 TLS 校验

- 默认**强制校验证书**，禁止静默跳过。`accept_invalid_certs=true` 只能在 UI 显式勾选后出现，且设置页常驻红色警告「已关闭证书校验，存在中间人风险」。
- FTPS 用显式 TLS（`into_secure` 在 login 前，符合 docs.rs 示例），优先 native-tls 系统根证书。
- 网盘 OAuth 用系统 CA，token 不进 URL query（放 Authorization header）。

### 8.4 不引入官方 SDK crate

所有 HTTP 类目标统一用已锁 `reqwest` 手写 REST，不引入官方 SDK crate。

**本期实现（Phase 1）**：
- WebDAV：`PROPFIND`（列目录/探查 checksum）/ `MKCOL`（建目录）/ `PUT`（上传）/ `DELETE`（保留策略）；标准方法，无成熟独立客户端 crate，避免 `webdav 0.1.0` 那种 types-only 依赖。

**设计预留、本期不实现**（用户已定「先不接网盘，后续扩展」；此处仅保留设计说明，未来接哪家另起决策）：
- 认证统一走 OAuth2 PKCE(S256)，`token_access_type=offline` 拿 refresh token，token 只放 Authorization header（§8.3）。
- Dropbox：`upload_session/start` + `append_v2`（块 ≤150 MiB、append 为 4 MiB 倍数）+ `finish`——对桌面应用最友好，未来优先候选。
- Google Drive：`files.create?uploadType=resumable`；OneDrive：Graph `createUploadSession`（切片 320 KiB 倍数、<60 MiB）；百度网盘：OAuth 授权码/设备码，access_token 30 天可刷新。
- 腾讯云盘：能力预留位（注册表 + `cloud_provider` 字段已在模型中），无本期实现。
- 阿里云盘个人版、夸克网盘：**不建议接入**（无官方开放写入 API / 逆向接口合规风险）。

### 8.5 进程边界（desktop-app.md 落地）

- `opx-core` 无 tauri 依赖；命令层是白名单（只暴露 §7 列出的命令），参数在命令层校验（渲染进程不可信）。
- 不暴露 `exec` / 任意路径读写；本地目录目标限定在用户所选路径，spawn 系统工具走 `hidden()`。
- 凭证只在 Rust 侧流转，前端只传 secret 一次（写入时），之后只拿 status。

### 8.6 i18n key 约定（产生端 + 词条表同改）

后端错误码前缀 `i18n:backupTransfer`，首批清单（en-US.ts / zh-CN.ts **双份**）：

| key | 中文文案（示例） |
|---|---|
| `backupTransferUnreachable` | 无法连接远端，已重试 3 次 |
| `backupTransferCredentialMissing` | 未配置凭证 |
| `backupTransferCredentialCorrupt` | 本地凭证已损坏，请重新录入 |
| `backupTransferIntegrityMismatch` | 校验失败：远端文件与本地不一致 |
| `backupTransferInvalidPath` | 远端路径不合法 |
| `backupTransferUnknownKind` | 不支持的目标类型 |
| `backupTransferConfigVersion` | 配置版本不兼容，请升级 |
| `backupTransferRetentionFailed` | 上传成功，但清理旧远端文件失败 |
| `backupTransferDesktopOnly` | 该操作请在桌面端完成 |
| `backupTransferInvalidPolicy` | 传输参数超出允许范围 |
| `backupTransferInvalidTemplate`（新增） | 路径模板不合法：含未知变量、非法字符或超长 |
| `backupTransferSoftwareNotFound`（新增） | 找不到该快照对应的已装实例，无法确定软件名称/版本 |

事件 payload 的错误串不经过 ipc.ts，前端显示点用 `translateError` 兜底（/ipc.ts 注释已说明这一约定）。

---

## §9 分阶段迭代计划

### Phase 1 — 最小可用（本地目录 + SFTP + WebDAV）

- 范围：§2 传输服务骨架 + `LocalDirBackend` + `SftpBackend(ssh2 0.9.7)` + **`WebdavBackend(reqwest PROPFIND/PUT/MKCOL)`** + 凭证两平台 + 本地加密降级 + sha256 + 幂等 + 断点续传 + 手动/自动触发 + 前端 UI（对话框「上传到…」+ **设置页新开「备份传输」tab 做目的地管理、显式命令保存**）+ **【范围变更】§3.5 远端路径模板（默认/日期+软件预设 + 自定义）+ §5.5 渲染上下文解析**。
- 验证点：
  - §0.5 全链路（含 Windows 跨进程凭证、Linux headless 降级、幂等、断点续传）；
  - **WebDAV 实机**：Nginx/WebDAV 服务（或支持 WebDAV 的 NAS）上传 + 下载回读 sha256 一致 + 服务端 `PROPFIND`/checksum 行为差异记录（不支持 checksum 时走本地重算降级）；
  - **【范围变更】路径分层实机**：选「日期+软件」预设上传一快照 → `PROPFIND`/`ls` 断言落点为 `<yyyy>/<MM>/<dd>/<name_version>/<snapshot_id>.zip`，日期=快照生成日；重传同快照断言路径不变；默认预设与旧配置断言路径仍为 `<source_key>/<installed_id>/<snapshot_id>.zip`。
- 门槛：`cargo test --lib` ≥325 passed 且并行连跑 ≥3 次全绿；`npx vue-tsc --noEmit` 通过；配置灰度 flag 默认关。

### Phase 2 — FTPS

- 范围：仅 `FtpsBackend(suppaftp 13.1.0)`（显式 TLS，login 前 `into_secure`）；沿用已建的 state/校验/保留策略，无新增核心能力。
- 验证点：真实 FTPS 服务器，证书校验开/关两态上传 + sha256 一致 + `resume_transfer(offset)` 断点续传；MSRV 确认 rustc ≥1.88。

### Phase 3 — SMB（网盘仅预留、不实现）

- 范围：`SmbBackend(pavao 0.3.1，Linux 原生依赖)`；**网盘不做落地**——仅保留 `CloudApi` 枚举、`cloud_provider` 字段与注册表扩展位（能力预留），OAuth/PKCE 见 §8.4 设计说明，不写 adapter、不接任何厂商。未来接哪家（腾讯云盘 / Dropbox 等）另起决策卡。
- 验证点：Windows+Linux 双平台 SMB（Windows 若 pavao 不稳，降级为 UNC 路径 + `hidden()` 拷贝）。
- 风险：SMB Windows 兼容；网盘 API 漂移（未实现，无本期风险）。

---

## §10 测试策略（TDD：先写失败测试）

### 10.1 单元测试清单（实现前先写，红灯→绿灯）

| 模块 | 必测用例 |
|---|---|
| `model.rs` | Destination serde roundtrip；未知 kind 反序列化**失败**；旧 JSON（缺新字段）可读 |
| `policy.rs` | `resolve` 默认值；越界值报错；并发/超时边界 |
| `state.rs` | 原子写无残留临时文件；断点 offset 原子更新；损坏 state 的处理 |
| `credential.rs` | 降级判定（模拟 OS 失败→LocalEncrypted）；密文非明文；解密失败错误码 |
| `integrity.rs` | 已知内容 sha256 对；篡改后不匹配 |
| `backend.rs` | 注册表分派；未注册 kind 报错 |
| `service.rs` | 幂等（同 job 两次只跑一次）；退避计算（含抖动上下界）；取消后状态 |
| 路径校验 | `../` 逃逸、绝对路径、反斜杠伪装被拒；合法路径通过 |
| `path_template.rs`（范围变更） | ① 默认预设 `None` 与 `{source_key}/{installed_id}/` 渲染结果逐字节一致；② 「日期+软件」预设渲染 `{yyyy}/{MM}/{dd}/{name_version}/` → `2026/12/17/PostgreSQL-16.2/`（用例：`created_at=2026-12-17T09:31:04+08:00`、`name=PostgreSQL`、`version=16.2`）；③ **特殊字符清洗**：`name="Postgres SQL/16.2"` → `Postgres-SQL162`，含 `< > : " \| ? *` 被删、空白折叠为 `-`、不产生跨段；④ **时间基准不漂移**：同一 `snapshot_created_at` 两次渲染日期一致，且 `created_at=+08:00` 午夜不被算到前一天（不转 UTC）；⑤ 快照重传（不同上传时间、不同 job.created_at）渲染出同一 `dir`；⑥ 未知变量 `{foo}` / 空模板 `""` / 超长段 → `InvalidTemplate`；⑦ `{name}` 不得等于 `SnapshotMeta.name`（用带备注名的 meta 断言取的是 manager 的显示名）；⑧ manager 查不到实例 → `SoftwareNotFound` |

### 10.2 需实机 / `#[ignore]` 测试

- 真实 SFTP 服务器（docker `atmoz/sftp` 或测试机）：上传 + 断点续传 + sha256。
- 真实 WebDAV（Nginx/WebDAV 服务或支持 WebDAV 的 NAS）：Phase 1，上传 + PROPFIND + sha256 回读比对。
- 真实 FTPS（显式 TLS，证书校验两态）：Phase 2。
- 网盘 API sandbox：本期不测（网盘仅预留、未实现）；未来接入时另加，token 绝不入库入码。
- Windows Credential Manager 跨进程：单独进程写入 → 主进程读取（验证 LOCAL_MACHINE 修复）。
- Linux headless 无 D-Bus：验证降级路径。
- 用 `#[ignore = "requires external SFTP server"]` 标注，CI 默认跳过，手工跑。

### 10.3 编译与测试基线（不可退化）

```bash
cargo test --lib                 # 基线：325 passed（项目现状）
# 本功能落地后仍须 ≥325 passed，且并行连跑 ≥3 次全绿：
cargo test --lib && cargo test --lib && cargo test --lib
npx vue-tsc --noEmit             # 前端类型零错误
```
新增测试只增不减；任何基线退化视为阻断。

---

## §11 风险与回滚

### 11.1 设计层风险与缓解

| 风险 | 影响 | 缓解 |
|---|---|---|
| Windows 凭证跨进程读不到 | 自动上传永久失败 | 不用 keyring，走 LOCAL_MACHINE + 写入回读校验（§4.2） |
| 本地加密降级安全边界低 | 凭证可能同机泄露 | UI 明示 + OS 库优先 + master.key 受限权限 + 不防同账号（诚实标注） |
| ssh2 是 C 库 / 供应链 | 构建兼容性 | `vendored-openssl` 静态链接；仅 Phase 1 用，收敛在 `backends/sftp.rs` |
| suppaftp MSRV 1.88 | 老 Rust 工具链编译失败 | 实现前确认 rustc；不满足则该阶段延后或锁低版本 |
| pavao Windows 兼容 | SMB 在 Windows 不可用 | Windows 降级为 UNC 路径 + `hidden()` 拷贝；单 adapter 隔离 |
| WebDAV 服务端差异（PROPFIND/checksum） | 上传或校验失败 | checksum 缺失时降级为本地重算 + 整文件重传（§6.1/§6.7） |
| 网盘 API 漂移 | 不影响本期（未实现） | 未来接入时单 adapter 隔离 + 失败告警不影响其他目标 |
| 大文件内存 | OOM | 全程流式 + 8 MiB 分片，不整文件读入 |
| 远端误删 | 数据丢失 | keep_count 默认 5 + UI 明示 + 只删远端不动本地 |
| **【范围变更】软件改名/改名版本后历史路径不一致** | 同一软件改显示名或升级后，新快照进新目录，旧目录文件仍在但不再续写；用户按名找旧备份可能困惑 | **不迁移旧数据**（用户已拍板）：旧目录文件保持可读；新快照按 enqueue 冻结的名称进新目录；UI 说明「按当前软件名归档」；不自动 rename 已上传文件（rename 远端=破坏幂等与历史，禁止） |
| **【范围变更】name/version 含特殊字符导致远端非法路径** | 上传失败或越界 | enqueue 渲染边界统一清洗（§3.5.4）+ §8.1 归一化复核；`name="a/b"` 被删斜杠不跨段；单测覆盖 |
| **【范围变更】同 key 多实例显示名相同** | 两实例的快照落到同名软件目录 | 软件层用 `{name_version}`，同 key 同版本两实例会共目录；但**文件名恒为 snapshot_id**（唯一），不会覆盖；如需区分实例请用默认预设或自定义加 `{installed_id}` |

### 11.2 灰度 / 关闭自动上传

- **灰度方式（用户已定：配置文件灰度，不加 UI 开关命令）**：全局 feature flag `backup_transfer_enabled` 作为 `destinations.json` **顶层字段**，**默认关闭**；通过改配置文件启用/禁用，**§7 命令契约维持 14 条不变，不新增 `set_transfer_enabled`**。UI 仅**只读显示**当前开关状态，不提供开关控件。
- 关闭时 `scheduler` hook 与手动命令都直接返回（手动也禁用，便于回滚）。
- **分级开关**：全局 flag → destination.enabled → destination.auto_upload，三级任一关都不传。
- 灰度顺序：开发者自身 → 5% 用户（若有遥测）→ 全量；观察错误率/失败重试率。
- **回滚**：把 `destinations.json` 顶层 flag 置 false 即停传（不删配置、不删凭证）；如需彻底回退，恢复备份前版本的 `destinations.json`（本功能不改动既有 `settings.json` / `backup_schedules.json`，回滚面小）。
- 凭证 master.key / OS 凭据保留（回滚不删，避免用户重录）；重新上线后可继续用。

### 11.3 决策门（需 team-lead 发决策卡给用户，我不替用户定）

> 更新（2026-12-17）：用户对原决策卡已拍板 —— ① 网盘**先不接**（仅预留能力）；② 灰度选**配置文件**方式；③ UI 落点为**系统设置页新 tab**（否决独立路由页）。以下仅剩尚未确认的点。
> 更新（2026-12-17 范围变更）：**远端目录分层的六项取舍已由用户决策卡全部拍板，无新增待决项**——① 只改远端/本地零改动；② 软件层用「显示名+版本」非内部 key；③ 旧数据保留可读不迁移；④ 默认+日期软件两预设 + 自定义、向导选择、不破坏旧配置；⑤ 日期取快照生成时间；⑥ 本轮只入设计稿、定稿后随功能一起开分支。架构侧不再发决策卡。

1. **RPO/RTO 数值**：§6.6 草案（RPO≤60min、RTO≤30min）是否满足业务预期？这影响是否需要更激进的定时频率。
2. **本地加密降级的接受度**：四个锁定决策之一（已定「降级本地加密配置」），需用户确认理解「不防同账号恶意进程」的安全边界，UI 需明示——属于确认而非重新选择。
3. **SMB 启动时机**：Phase 3 的 `pavao` 依赖 libsmbclient 原生库，Windows 兼容待验证；是否在 Phase 2 后单独评估再启，或按当前计划推进。

---

## §12 ADR（每条五段：状态 / 背景 / 决定 / 后果 / 关联决策）

> 本轮按 team-lead 要求集中在本文内嵌；实现阶段可拆为独立 `docs/decisions/ADR-0xx.md`（格式照模板，五段缺一不可）。

### ADR-001 传输服务落点
- **状态**：提议（待用户确认）
- **背景**：需要让桌面壳与 headless 壳都能用同一套上传逻辑；`opx-core` 禁依赖 tauri。
- **决定**：`opx-core::services::backup_transfer`，经 `Arc<dyn EventSink>` 回报进度。
- **后果**：正——两壳复用、可单测；负——core 需新增 ssh2(C 库)/aes-gcm 等依赖，构建面变大。
- **关联决策**：ADR-003（backend 隔离降低依赖扩散面）。

### ADR-002 目的地模型：枚举 + 注册表
- **状态**：提议
- **背景**：既要编译期穷尽/可读配置，又要方便加新后端。
- **决定**：配置用 `DestinationKind` 枚举（serde 字符串，未知值报错），运行时用 `HashMap<Kind, Arc<dyn TransferBackend>>` 注册表。
- **后果**：正——加后端只注册不改调度；负——加类型要同时改枚举/TS/注册三处。
- **关联决策**：ADR-001。

### ADR-003 Windows 凭证绕开 keyring
- **状态**：提议（强约束）
- **背景**：`keyring 3.x` 在非域单机 `CRED_PERSIST_ENTERPRISE` 写后读不回；项目 `lock_screen_win.rs` 已踩坑。
- **决定**：Windows 用 windows-sys + `CRED_PERSIST_LOCAL_MACHINE`，写入回读校验；不用 keyring Windows 后端。
- **后果**：正——跨进程/重启可读；负——自维护少量 Win32 代码，需与 lock_screen 保持一致。
- **关联决策**：ADR-004。

### ADR-004 凭证降级为本地 AES-GCM
- **状态**：提议（用户已锁定方向，需确认安全边界）
- **背景**：headless Linux / 非域单机 OS 凭据库可能不可用；凭证不能落明文。
- **决定**：OS 库失败 → AES-256-GCM 密文 + 受限 master.key + emit 降级事件；不静默。
- **后果**：正——功能不中断、不落明文；负——安全边界降到文件权限，不防同账号恶意进程，需 UI 明示。
- **关联决策**：ADR-003。

### ADR-005 幂等键 `(snapshot_id, destination_id)`
- **状态**：提议
- **背景**：手动/自动可能同时触发同一快照的上传；重试需防重复。
- **决定**：state 唯一键 + 远端确定性命名 `.zip.part → .zip` rename。
- **后果**：正——重复点/重试不产生多次传输；负——需维护 state 唯一性与 TTL 归档。
- **关联决策**：ADR-006。

### ADR-006 完整性校验与保留策略
- **状态**：提议
- **背景**：远端文件可能损坏；远端不能无限增长。
- **决定**：强制 sha256（sidecar）+ 每目标滚动保留 5 个（保守默认）。
- **后果**：正——可验证、可追溯；负——校验耗时、删远端不可逆（UI 明示）。
- **关联决策**：ADR-005。

### ADR-007 远端目录分层路径模板（范围变更）
- **状态**：已定（用户决策卡拍板六项，2026-12-17）
- **背景**：用户要远端按「年/月/日 + 安装软件名版本」归档；同时不能影响本地备份链路与旧远端数据。关键约束：同一快照重传须进同一日期夹、软件层用人可读名称而非内部 key/source_key。
- **决定**：沿用 `Destination.path_template: Option<String>`（§3.2 早已存在）：`null`=默认 `{source_key}/{installed_id}/`（兼容旧配置），新增预设 `{yyyy}/{MM}/{dd}/{name_version}/` + 自定义。变量取自 `SnapshotMeta`（source_key/created_at）与 manager（name/version），enqueue 时解析一次冻结进 `TransferJob`（§5.5）；日期基准钉死 `created_at` 不取上传时间；文件名恒 `<snapshot_id>.zip` 不受模板影响。无新增 Tauri 命令。
- **后果**：正——可读归档、重传不漂移、旧数据零影响、无新命令；负——数据布局是高代价决策（改预设只影响新上传、软件改名新旧分夹不迁移），同 key 同版本多实例共目录（靠 snapshot_id 唯一避免覆盖）。
- **关联决策**：ADR-002（Destination 模型，path_template 字段早已存在）、ADR-005（幂等，文件名恒 snapshot_id）。

---

## §13 知识库落地对账（读完必落地，逐条写明按哪条改了什么）

| 知识库 | 落地条款 | 本文对应改动 |
|---|---|---|
| `spec-as-contract.md` | 自包含：点名文件/接口 + out-of-scope + 版本锚定 + 内嵌坑 + 端到端验证 | §0.1–0.5 全部具备；§0.2 明确不做远端恢复/网盘全接入；§0.3 钉死版本；§0.4 内嵌 10 条坑；§0.5 端到端命令 |
| `data-modeling.md` | 状态用字符串+CHECK 而非 DB ENUM；软删；版本/审计字段；迁移三阶段 | §3.2 `DestinationKind` 落盘为字符串、含 `deleted_at`/`created_at`/`updated_at`/`version`；§3.4 expand→migrate→contract；未用数据库故无 tenant_id（单机多用户非多租户，明确 N/A） |
| `security-baseline.md` | 路径归一化校验、SSRF 防护、凭证不进日志、密钥不入库、TLS 强校验 | §8.1/8.2/8.3/8.4/§4.4 逐条落地；审计与日志只记 dest_id 与错误码 |
| `reliability.md` | 幂等键客户端生成+唯一兜底、超时逐层递减、退避抖动、降级清单、RPO/RTO、异地/演练 | §5.3/6.3/6.4/6.6/6.7 逐条落地；RPO/RTO 标注待业务确认 |
| `desktop-app.md` | 进程边界、IPC 白名单+参数校验、无 exec/eval、离线/休眠唤醒、体积预算 | §2.1/8.5 落地；事件双通道降级；休眠唤醒后 job 状态重连补推（§6.7） |
| `runtime-defensive.md`（范围变更） | 校验只放在九个边界、配置错误大声失败、默认值显式 resolve、能力缝三角闭合 | §3.5.4 清洗放在「保存目的地 + enqueue 渲染」两边界且内部不重复校验；§3.5.3 时间基准显式取自 meta.created_at 不兜底当前时间；§3.5.5 渲染三能力定义/实现/消费者齐全；§5.5 渲染上下文单点解析冻结 |

---

> **交付状态**：本文为设计交付物。请 team-lead 做一致性对齐（尤其与 PM 的 `01-research-and-decisions.md` 及 designer 的 `03-ui-ux-design.md`：§3.5 预设 `value` 字面量需与向导下拉逐字节一致），并把 §11.3 三个原决策点发决策卡给用户。**范围变更六项已拍板，架构侧无新增决策卡**。用户确认后再开分支进入实现——本轮不动源码、不开分支；路径分层与整个功能一起在 Phase 1 落地（§9）。**本地备份链路零改动（§0.2）。**
