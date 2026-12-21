# 03 · 备份信息架构修复 — 增量契约

> 范围：Phase 1 契约（后端元数据扩展 + 前端 tab 结构 + 整机多选组件 + 远端恢复列表与自动匹配 + i18n + 验收）。
> **本文件是前后端的唯一契约源**：`API.md` 归属架构师；此处的字段名/枚举值/文案键一经签发，后端可加实现注记、前端可加样式，**不许改字段名与语义**。要改先回架构师改本文件。
> 基线提交：`9c66c53`（分支 `dev`）。抓取日 2026-12-21。

---

## §0 规格契约（spec-as-contract 落地）

### 0.1 用户已拍板决策（不可改，本文据此设计）

| # | 决策 | 落地节 |
|---|------|--------|
| D1 | 新增独立「备份目的地」tab：集中放目的地列表 / 凭证状态 / 测试连接 / 编辑删除 / 传输策略 / 自动上传开关；软件备份与整机备份**只引用** | §2 |
| D2 | 「从远端恢复」留在「软件备份」tab（原「备份同步」改名「软件备份」）；「整机备份」tab 独立，只做整机快照 | §2 |
| D3 | 远端备份列表读 sidecar 显示软件名/版本 + 自动匹配已装实例；旧备份无 sidecar 走现有手动补录 | §1 / §4 |

### 0.2 事实核对（实现前必读，避免按错误前提编码）

1. **`RemoteBackupEntry` 只有 8 个字段**，无软件元数据：`crates/opx-core/src/services/backup_transfer/model.rs:375`。TS 同构：`src/models/backupTransfer.ts:252`。
2. **`TransferBackend` 已有 `download_remote`，可直接读单个小文件**（`backend.rs:71`）。现有代码已用它下 sidecar：`restore_service.rs:145`（checksum）、`restore_service.rs:153`（manifest，`zip_entry.manifest_entry()`）。→ **本次不改 trait，不新增方法**（§1.1 方案 A）。
3. **`list_remote_backups` 目前只转调 `backend.list_remote`**，无任何 sidecar 读取：`restore_service.rs:31-41`。
4. **sidecar 已随上传落盘**（`runner.rs:220-240` → `finalize` 写 `<id>.manifest.json`），结构 `RemoteManifestSidecar { schema_version, installed_id, snapshot: SnapshotMeta, cloud? }`（`model.rs:455`）。解析入口 `parse_manifest_sidecar`（`restore_support.rs:190`）会校验 `schema_version == 1` 且 `snapshot.id == snapshot_id`。
5. **整机包也写 sidecar，且 `source_key = "fullmachine"`、`installed_id = "__fullmachine__"`**（`fullmachine/model.rs:146-147`、`fullmachine/upload.rs:1-6`、`runner.rs:427`）。整机远端包路径固定 `fullmachine/<id>.zip`（`fullmachine/upload.rs:52`）。
6. **已有泄漏**：`FullmachineTab.vue:84` 用 `key.startsWith('fullmachine/')` 过滤整机行，但 `BackupSyncTab` 的 `remoteRows`（`BackupSyncTab.vue:440`）只按 `kind==='snapshot_zip'` 过滤 → **整机包会混进软件备份的恢复列表**。本次一并隔离（§4.2），否则「软件名」列会出现「fullmachine」误导用户。
7. **`RemoteBackupEntry` 不落盘**：只在 5 个后端 + 2 处内部构造 + 命令返回处出现（清单见 §1.3）。**加字段只影响编译期构造点，不影响已存的 `state.json`**。
8. **`list_remote_backups` 是桌面独占命令**（`http_registry.rs:1354` → 409 `desktop_only`）。本次不改变其通道属性。
9. 多选问题源头：`FullmachineTab.vue:380` `<select v-model="fmUploadDestIds" multiple size="2">` + `:515` `.fm-control select[multiple]{min-height:64px}`，原生多选在 1/3 列宽里把选项压成两行深灰条；页面另有**同名**单选「选择备份目的地」（`:399`，还原用）。
10. 基线卡片脱敏 chip：`FullmachineTab.vue:353-355` 只渲染 `redacted_fields.length`，0 时显示裸 `0`，无文字、无 aria。
11. 深链现状：`UploadTargetDialog.vue:145` `router.push('/settings?tab=backupSync')`——拆分后目的地配置在 `backupDestinations`，**必须改指向**，否则用户点「管理目的地」落到没有目的地配置的 tab。
12. i18n 硬约束：`scripts/check-i18n.mjs` 在 build 时串行执行，中英 key 必须一一对应且消息能编译（`@` 需转义）；本项目此前踩过两次。

### 0.3 目标与成功标准（EARS，可验收）

- AC-01 当用户进入设置页时，页签栏应有 7 个 tab：常规 / 监控 / DDNS / 安全 / 软件备份 / 整机备份 / 备份目的地。
- AC-02 当用户访问 `/settings?tab=backupDestinations` 时，应直接激活「备份目的地」tab（刷新保持）。
- AC-03 当用户在「备份目的地」tab 时，应能完成：新增 / 编辑 / 删除 / 测试连接 / 开关自动上传 / 查看传输策略 / 点保存落盘（全套能力与拆分前等价）。
- AC-04 当用户在「软件备份」tab 时，页面不应出现目的地列表、测试连接、自动上传开关、传输策略、保存栏（这些已迁走），只保留「从远端恢复」。
- AC-05 当用户在「整机备份」tab 上传基线时，应能从目的地复选列表中**勾选 1..N 个目的地**（不再是原生 `<select multiple>`），勾选态必须一眼可辨（≥4.5:1 文字对比度、勾选框 16px、行高 ≥36px）。
- AC-06 当用户选定远端目的地后，「软件备份 → 从远端恢复」列表每行应显示：软件名 + 版本 + 文件名 + 时间 + 大小 + 元数据来源徽标；当 sidecar 缺失或损坏时，行仍显示且徽标区分「元数据无法读取」/「无元数据（需手动补录）」，**不隐藏该行、不失败整个列表**。
- AC-07 当用户选中一条带 sidecar 的远端备份行，且本机存在 `key` 与 `version` 完全一致的已装实例时，系统应自动预选该实例到「恢复到实例」下拉；当无同版本匹配但存在同 `key` 实例时，应**不预选**并显示版本差异提示。
- AC-08 当用户手动改过「恢复到实例」后（同一次行选择内），系统不应再用自动匹配覆盖该选择；当用户改选另一条远端备份行时，应重置手动标记并重新自动匹配。
- AC-09 当用户启动旧备份（无 sidecar）下载时，应沿用现有 `manifest_source=none` → 就地展开手动补录的流程，行为不变。
- AC-10 当整机基线 `redacted_fields` 为 0 时，chip 应显示「不含密钥」而非裸 `0`；>0 时显示「已移除敏感项 {n} 项」，并带 `title` 列出字段名。
- AC-11 当用户在「软件备份」或「整机备份」tab 遇到 0 个目的地时，应看到指向「备份目的地」tab 的引导文案与跳转。
- AC-12 当远端条目超出补读预算（>40 条 / >12s）时，超出部分 `manifest = null`，列表其余照常返回（HTTP 200 等价成功），命令不报错。

### 0.4 本次不做（out-of-scope）—— 杜绝镀金

- 不改 `TransferBackend` trait，不新增后端方法（用现成 `download_remote`）。
- 不新增/改名任何命令；不改变 `list_remote_backups` 的入参（仍只有 `destId`）。
- 不改 sidecar 的 JSON schema（`schema_version` 仍为 1，不新增字段）→ **不引入 `software_name` 到 sidecar**（软件名由前端解析，见 §4.1）。
- 不做远端列表分页、不做 sidecar 缓存/持久化索引、不做后台预取。
- 不重命名 `BackupSyncTab.vue` / `BackupDestinationsTab.vue` 的文件名以外的路径；不建 Pinia 共享 store；不改路由结构（仍走 `?tab=`）。
- 不改整机快照/增量模型、不改整机还原算法、不改 `fullmachine` 包布局。
- 不做「一键从远端列表直接恢复」（仍只到「下载并重建 manifest」这一步，恢复动作在快照/恢复对话框完成）。
- 不引入新 SVG 图标库，沿用项目现有 `mdi:*`（Iconify）。
- **不做全局样式抽取**（`src/styles/backup-shared.css` 之类）：`.dest-row/.kind-chip/.skeleton-list` 等已被 4 个文件各自 `scoped` 重复定义，全局化会改层叠/优先级，本轮无视觉回归基线（§2.4-A4）。只删 `FullmachineTab.vue:474` 起误粘的整块残留。

### 0.5 版本锚定（沿用既有契约，抓取日 2026-12-21）

- Tauri 2 + Vue 3（`<script setup lang="ts">`）+ TypeScript；vue-i18n（`legacy: false`，`useI18n()`）。
- Rust：`opx-core`（`futures = "0.3"`，`tokio = 1` features 含 `time/sync`，`tempfile = "3"` 均已在 `crates/opx-core/Cargo.toml`）——**不新增依赖**。
- 图标：`@iconify/vue` 的 `Icon` 组件，`mdi:*` 命名。禁 emoji。
- 契约前置文档：`docs/backup-transfer/04-remote-restore-spec.md`（§1.2 模型、§2.1 sidecar、§3.1 命令表）、`docs/fullmachine-snapshot/01-spec.md`（§4.1 命令表）、`docs/fullmachine-snapshot/02-ui-design.md`。

### 0.6 内嵌已知坑（硬约束，实现时必须事前规避）

| # | 坑 | 规避 |
|---|----|------|
| P1 | `RemoteBackupEntry` 在 5 个后端 + 2 处内部构造 + 2 处测试里以结构体字面量构造，加字段会**编译期全红**（这是好事：一处不能漏） | 按 §1.3 清单一次改齐，`manifest: None` |
| P2 | Windows 只读位：写文件走 `paths::write_file_restricted` / 覆盖用 `paths::persist_keeping_readonly`，否则二次操作 `PermissionDenied` | 补读 sidecar 只写 tempdir 新文件，**读后随 tempdir 析构删除**，不写业务目录 |
| P3 | 单个坏 sidecar 让整条列表失败，比不显示软件名更糟 | 补读阶段**只允许产出 `None`，永不 `Err`**（`list_remote` 的错误照旧上抛） |
| P4 | 百度/WebDAV/FTPS 单次请求延迟 200ms~1s，40 条串行 = 40s，用户会以为卡死 | 并发 4 + 总预算 12s + 只对 `has_manifest==true` 的条目发请求（§1.5） |
| P5 | sidecar 是**远端不可信内容**，可以是 10MB 垃圾 | `bytes.len() > 64 KiB` 直接判无效；`parse_manifest_sidecar` 校验 `schema_version`/`snapshot.id` |
| P6 | `v-model` + `@change` 在同一元素上，监听器顺序影响「手动改过」标记 | 不用 `@change` 判 remote 行切换，用 `watch(() => restoreRemoteKey)`（§4.4） |
| P7 | tab 用 `v-if` 挂载（`SettingsPage.vue:626-628`），切 tab 会**卸载组件丢状态** | 各 tab 自己 `onMounted` 拉数据；拆出的目的地 tab 不能依赖父组件预加载 |
| P8 | 中英 i18n 双份不同改，`check-i18n.mjs` 直接拦 build | §5 的 key 表逐条落两份，值与大小写照抄 |
| P9 | 目的地 tab 与软件备份 tab 都要用 `kindLabelKey` / 目的地数据结构，复制两份映射会漂移 | 抽 `src/modules/settings/components/destinationKind.ts`（纯函数，无状态），两处 import |
| P10 | 整机侧 `key.startsWith('fullmachine/')` 依赖路径约定，旧数据可能不满足 | 分类**双条件**：`manifest?.is_fullmachine === true || key.startsWith('fullmachine/')`（§4.2） |
| P11 | 删旧 save key 会**连坐**整机定时块的按钮文案与保存提示（`FullmachineTab.vue:464/269` 引用了 `backupSyncSave`/`backupSyncSaved`） | 先改引用（→ `save` / `fullmachineScheduleSaved`），再 grep 零引用，最后删 key（§5.2） |
| P12 | `--color-primary-soft` 这个 CSS 变量**不存在**（`main.css` 只有 `--color-primary`） | 选中底色用 `color-mix(in oklch, var(--color-primary) 6%, transparent)`（§3.2） |

### 0.7 端到端验证步骤（收尾即验收，Phase 3 完成后跑）

```bash
# 1. 后端基线（并行连跑 ≥3 次全绿）
cargo test -p opx-core
cargo clippy -p opx-core -- -D warnings

# 2. 前端类型 + i18n 守卫 + 构建
npx vue-tsc --noEmit
node scripts/check-i18n.mjs
npm run build

# 3. 端到端核心成功流（Tauri 桌面，LocalDir 目的地）
#    a. 装一个实例（如 nginx 1.24）→ 建快照 → 上传到 LocalDir 目的地 → 断言目录里有 <id>.zip + .zip.sha256 + .manifest.json
#    b. 设置页：断言 7 个 tab；点「备份目的地」→ 断言 URL ?tab=backupDestinations 且看到目的地卡片（含自动上传开关/测试连接/编辑/删除）
#    c. 断点：切「软件备份」→ 断言无目的地列表、无保存栏；只有「从远端恢复」
#    d. 「软件备份 → 从远端恢复」选该目的地 → 断言每行显示「nginx 1.24」+ 文件名 + 时间 + 大小 + 「自动识别（来自备份元数据）」
#    e. 选中该行 → 断言「恢复到实例」自动预选该 nginx 实例；手动改成另一个实例 → 断言不会被再次覆盖
#    f. 切「整机备份」→ 上传区断言为 checkbox 复选列表 → 勾 2 个目的地 → 上传 → 断言入队 2 个 job（传输历史 2 条）
#    g. 断言整机基线卡片里 redacted_fields=0 的条目显示「不含密钥」
# 4. 关键错误流
#    h. 删掉远端 .manifest.json → 重进「从远端恢复」→ 断言该行仍显示（文件名为标题 + 徽标「无元数据（需手动补录）」），
#       其余行照常显示软件名；下载 → 断言走手动补录表单（原流程不变）
#    i. 把远端 .manifest.json 写成非法 JSON / 改 schema_version=99 → 断言该行徽标「元数据无法读取」，
#       列表其余行正常，命令不报错
#    j. 断开目的地（改错地址）→ 断言列表错误态与重试按钮仍按原逻辑（补读不得把「连接失败」吞成空列表）
#    k. 扫一条 fullmachine/ 前缀的旧整机包 → 断言它不出现在「软件备份」的恢复列表里，只出现在「整机备份」的还原列表
# 5. 回归
#    npx vue-tsc --noEmit && node scripts/check-i18n.mjs
#    手动回归：目的地新增/编辑/删除/测试连接/自动上传开关/传输策略/保存栏 全部可用
```

---

## §1 后端元数据扩展契约

### 1.1 方案对比（三方案 + 每个写「代价」）

| 方案 | 做法 | 代价 | 结论 |
|---|---|---|---|
| **A（选它）** | 扩展 `RemoteBackupEntry` 加 `manifest: Option<RemoteManifestSummary>`；`list_remote_backups` 对 `has_manifest==true` 的 zip 条目复用现成 `download_remote(manifest_entry())` 读小文件并解析 | 中：7 处生产构造点要补 `manifest: None`；每条列表现场多 N 次小文件请求（有上限与预算） | ✅ 不改 trait、不改命令签名、旧前端不崩 |
| B | trait 新增 `read_small_file(dest, cred, key, max_bytes) -> Vec<u8>`，5 后端各实现 | 高：5 个后端 × 的鉴权/重试/超时/取消全部重写一遍；`download_remote` 已经能干这件事，属于重复能力 | ❌ 违反「能力缝三角闭合」（定义多一份、消费者没有） |
| C | 不改后端，前端选中某行时再调一条新命令按需读 sidecar | 高：新增命令 + 新增 HTTP 注册 + 新增错误码；列表仍然显示不出软件名（用户的核心诉求就是「列表里看出来」） | ❌ 解决不了问题 3 |

**选 A 的理由（一句话）**：数据已经躺在远端同一个目录里，`download_remote` 已经会取它，缺的只是「列表时顺手读一眼」。

### 1.2 模型增量（点名文件：`crates/opx-core/src/services/backup_transfer/model.rs`）

在 `RemoteBackupEntry` 之后新增：

```rust
/// 从 `<snapshot_id>.manifest.json` sidecar 读出的最小摘要（供列表展示与实例匹配）。
/// 仅展示/分类用：**绝不参与本地落点**（落点永远只由已校验的 snapshot_id 构造）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteManifestSummary {
    /// sidecar 的 schema_version（产出本结构前已校验 == 1）
    pub schema_version: u32,
    /// 上传时的来源实例 id；整机包恒为 "__fullmachine__"。仅溯源/分类，不参与落点
    pub installed_id: String,
    /// 来源软件 key（整机包恒为 "fullmachine"）；与 InstalledSoftware.key 同源，用于匹配
    pub source_key: String,
    /// 来源软件版本（与快照 source_version 逐字一致）
    pub source_version: String,
    /// 由 source_version 解析的主版本号；解析不出为 None
    pub major_version: Option<u32>,
    /// 快照创建时间（RFC3339，来自 sidecar，**优先于文件 mtime**）
    pub created_at: String,
    /// 快照名（用户命名，可空）
    pub name: Option<String>,
    /// 备注（可空）
    pub note: Option<String>,
    /// 派生分类：installed_id == "__fullmachine__" 或 source_key == "fullmachine"
    pub is_fullmachine: bool,
}
```

`RemoteBackupEntry` 增 1 个字段（**唯一增量**，其余 8 个字段名/类型/顺序不动）：

```rust
pub struct RemoteBackupEntry {
    pub key: String,
    pub snapshot_id: String,
    pub filename: String,
    pub kind: RemoteEntryKind,
    pub size_bytes: u64,
    pub modified_at: Option<String>,
    pub has_manifest: bool,
    pub has_checksum: bool,
    /// 新增：sidecar 解析成功才有；`has_manifest==true` 且本字段为 None = 「有文件但读不出」
    #[serde(default)]
    pub manifest: Option<RemoteManifestSummary>,
}
```

**序列化兼容性（硬要求）**：

1. JSON 侧：新增一个 `Option` 字段是**加法变更**。旧前端（已发布构建）反序列化时忽略未知字段 → 不崩；新前端遇到旧后端（无该字段）时按 `null` 处理（§4.1 `entry.manifest ?? null`，IPC 是九大校验边界之一，允许在此归一化）。
2. `#[serde(default)]` 必须有：`RemoteBackupEntry` 虽不落盘，但测试/夹具里出现过字面量 JSON，缺省即 `None`。
3. **不新增枚举取值**（`RemoteEntryKind` / `ManifestSource` 保持不变）。分类用 `is_fullmachine: bool`，不用新枚举 —— 少一个前后端要同步的东西。
4. 字段名对齐既有词汇表：`source_key` / `source_version` / `major_version` / `created_at` / `name` / `note` 逐字沿用 `SnapshotMeta`（`models/software.rs`），**不新造 `software_name` / `software_key`**（避免同一概念两套命名；展示名由前端解析，见 §4.1）。

> 备选被否：把 `SnapshotMeta` 直接塞进 `manifest`。否掉原因：它自带 `size_bytes` / `format` / `id`，与 entry 自身字段重复且可能不一致（zip 真实大小 vs sidecar 记录的大小），会让「以哪个为准」变成实现期的猜测。

### 1.3 构造点清单（一处不能漏；改完 `cargo check` 应零警告）

| 文件:行 | 角色 | 改法 |
|---|---|---|
| `crates/opx-core/src/services/backup_transfer/backends/baidu.rs:927` | 生产 | `manifest: None,` |
| `.../backends/ftps.rs:374` | 生产 | `manifest: None,` |
| `.../backends/local_dir.rs:211` | 生产 | `manifest: None,` |
| `.../backends/sftp.rs:297` | 生产 | `manifest: None,` |
| `.../backends/webdav.rs:278` | 生产 | `manifest: None,` |
| `.../backup_transfer/restore_service.rs:129` | 生产（下载内部构造的 zip_entry） | `manifest: None,` |
| `.../services/fullmachine/restore.rs:95` | 生产（整机还原内部 zip_entry） | `manifest: None,` |
| `.../backup_transfer/backends/local_dir.rs:371` | 测试 | `manifest: None,` |
| `.../backup_transfer/model.rs:663` | 测试 | `manifest: None,` |

**硬约束**：`checksum_entry()` / `manifest_entry()` 派生的条目（`model.rs:387-412`）也必须带 `manifest: None`（它们 `clone` 自父条目，须显式清零，避免「sidecar 条目也声称有 manifest」的循环语义）。

### 1.4 `list_remote_backups` 行为（点名文件：`crates/opx-core/src/services/backup_transfer/restore_service.rs`）

签名**不变**：

```rust
pub async fn list_remote_backups(
    svc: &TransferService,
    dest_id: &str,
) -> Result<Vec<RemoteBackupEntry>, TransferError>
```

行为分两段，错误语义**严格分离**：

```rust
// 段 1（原样保留，错误照旧上抛）：列远端
let dest = resolve_dest(svc, dest_id).await?;
let backend = svc.inner.backends.get(&dest.kind)?;
let cred = resolve_cred(svc, &dest)?;
let mut entries = tokio::time::timeout(
    Duration::from_secs(15),
    backend.list_remote(&dest, cred.as_ref()),
).await.map_err(|_| TransferError::Timeout)??;

// 段 2（新增，绝不 Err）：补读 sidecar
enrich_manifests(backend.as_ref(), &dest, cred.as_ref(), &mut entries).await;
Ok(entries)
```

`enrich_manifests` 规则（逐条钉死）：

1. **候选筛选**：仅 `e.kind == RemoteEntryKind::SnapshotZip && e.has_manifest`。`has_manifest == false` 的条目**一次请求都不发**（旧备份零开销）。
2. **顺序与上限**：按 `list_remote` 返回顺序（各后端已是 `snapshot_id` 倒序，旧的在后）取前 `SIDECAR_ENRICH_MAX = 40` 条；超出部分保持 `manifest: None`（AC-12）。
3. **并发**：`futures::stream::iter(cands).map(...).buffer_unordered(4)`（`SIDECAR_ENRICH_CONCURRENCY = 4`）。
4. **总预算**：整段 `tokio::time::timeout(Duration::from_secs(12), ...)`；超时后**已完成的写入、未完成的留 `None`**，不返回 `Err`。
5. **单条超时**：`Duration::from_secs(4)`。
6. **落地方式**：
   ```rust
   let tmp = tempfile::Builder::new().prefix("sidecar-probe").tempdir_in(
       paths::data_dir().join("backup_transfer"),   // 目录不存在先 create_dir_all
   )?;                                              // tempdir 析构即删，不碰业务目录（P2）
   let path = tmp.path().join(format!("{}.manifest.json", e.snapshot_id));
   backend.download_remote(dest, cred, &e.manifest_entry(), &path, &cancel).await?;
   let bytes = std::fs::read(&path)?;
   ```
7. **校验**：`if bytes.len() > SIDECAR_MAX_BYTES (64 * 1024) → None`（P5）；`parse_manifest_sidecar(&bytes, &e.snapshot_id)`（复用 `restore_support.rs:190`，内含 `schema_version == 1` 与 `snapshot.id == snapshot_id` 校验）→ `Err` 一律 `None`。
8. **映射**：
   ```rust
   RemoteManifestSummary {
       schema_version: sidecar.schema_version,
       installed_id: sidecar.installed_id.clone(),
       source_key: sidecar.snapshot.source_key.clone(),
       source_version: sidecar.snapshot.source_version.clone(),
       major_version: sidecar.snapshot.major_version,
       created_at: sidecar.snapshot.created_at.clone(),
       name: sidecar.snapshot.name.clone(),
       note: sidecar.snapshot.note.clone(),
       is_fullmachine: sidecar.installed_id == "__fullmachine__"
           || sidecar.snapshot.source_key == "fullmachine",
   }
   ```
   （`"__fullmachine__"` / `"fullmachine"` 建议直接引用 `fullmachine::model::{FULLMACHINE_SENTINEL_ID, FULLMACHINE_SOURCE_KEY}`，不写字面量两遍。）
9. **`has_manifest` 语义不变**（仍是「同目录存在该文件」，由后端列出时判定）；`manifest` 表示「读到了且合法」。两者组合即四象限，UI 按 §4.1 呈现：
   - `true + Some` → 已识别
   - `true + None` → 元数据无法读取
   - `false + None` → 无元数据（需手动补录）
   - `false + Some` → 不可达（不可能出现；若出现，以 `manifest` 为准）
10. **绝不影响已成功的其他字段**：`key` / `size_bytes` / `modified_at` 等一律由段 1 决定，补读不覆写。

### 1.5 性能与容量（给运维/QA 的对账数）

| 项 | 数值 | 依据 |
|---|---|---|
| 每条目额外请求 | 1 个（仅 `has_manifest` 为真时） | §1.4-1 |
| 并发度 | 4 | 弱网/网盘限流（百度 xpan 单用户并发建议 ≤5） |
| 单条超时 | 4s | 小于段 1 的 15s 总超时，保证「列表先回来」 |
| 补读总预算 | 12s | 最坏 40 条 ÷ 4 并发 × 单条 ~1.2s ≈ 12s |
| 单文件大小上限 | 64 KiB | sidecar 实际 ~500B |
| 典型耗时（LocalDir，5 条） | < 50ms | 本地磁盘顺序读 |
| 典型耗时（WebDAV，5 条） | 0.5~1.5s | 4 并发 RTT |
| 内存峰值 | ≤ 4 × 64 KiB | 并发 × 单文件上限 |

**降级语义（人话）**：读不到就把「软件名」空着，列表照常出来、照常能选能下 —— 不能让「读名字失败」变成「备份看不见了」。

### 1.6 命令签名与桌面独占（不改）

| 命令 | 入参 | 出参 | 通道 | 本次变化 |
|---|---|---|---|---|
| `list_remote_backups` | `destId: string` | `Vec<RemoteBackupEntry>` | 桌面独占（HTTP 409 `desktop_only`，`http_registry.rs:1354`） | 仅返回结构多 1 个字段 |
| `download_remote_backup` / `import_remote_manifest` / `download_and_restore_fullmachine` 等 | 不变 | 不变 | 不变 | 无 |

**明确不做**：不新增命令；不改 `destId` 入参（不加 `withMetadata: bool` 之类的开关——多一个开关就多一条没人测的分支）。

### 1.7 能力缝三角闭合表（定义 / 实现 / 消费者）

| 能力 | 定义 | 实现 | 消费者 | 默认值 | 失败语义 |
|---|---|---|---|---|---|
| 远端 sidecar 读取（列表补读） | `TransferBackend::download_remote`（`backend.rs:71`，既有）+ `RemoteManifestSummary`（`model.rs`，新增） | 5 后端既有实现全部直接可用（LocalDir/SFTP/WebDAV/FTPS/百度） | `restore_service::list_remote_backups` → `BackupSyncTab` 的 `remoteRows` | `manifest: None` | 补读失败 → `None`，不失败列表；`list_remote` 失败才上抛 |
| 整机包/实例包分类 | `RemoteManifestSummary::is_fullmachine` | 由 sidecar `installed_id`/`source_key` 派生 | `BackupSyncTab.remoteRows` 过滤、`FullmachineTab.fmRemoteRows` 过滤 | 无 |
| 实例自动匹配 | `pickAutoTarget()`（前端纯函数，§4.3） | `BackupSyncTab.vue` | 用户点「下载并重建」前的 `targetInstalledId` | 无匹配 → 不预选 | 匹配不到就空着并提示，不猜 |

> 表里没有「预留但无消费者」的能力 —— 本轮**不引入** sidecar 缓存、不引入 `software_name` 字段（§0.4）。

---

## §2 前端 tab 结构契约

### 2.1 7 个 tab（点名文件：`src/modules/settings/pages/SettingsPage.vue`）

```ts
// TAB_KEYS（:662）
const TAB_KEYS = [
  'general', 'monitor', 'dns', 'security', 'backupDestinations', 'backupSync', 'fullmachine',
] as const
```

| # | key（URL `?tab=`） | 中文标签 | 图标（mdi） | 组件 |
|---|---|---|---|---|
| 1 | `general` | 常规 | `mdi:tune` | 原样 |
| 2 | `monitor` | 监控 | `mdi:bell-outline` | 原样 |
| 3 | `dns` | DDNS | `mdi:dns-outline` | 原样 |
| 4 | `security` | 安全 | `mdi:shield-lock-outline` | 原样 |
| 5 | `backupDestinations`（新，tab 总数 6→7 的第 7 个） | **备份目的地** | `mdi:folder-network-outline` | `BackupDestinationsTab.vue`（新建） |
| 6 | `backupSync` | **软件备份**（原「备份同步」，**key 不变**） | `mdi:cloud-upload-outline` | `BackupSyncTab.vue`（瘦身） |
| 7 | `fullmachine` | 整机备份 | `mdi:backup-restore` | `FullmachineTab.vue` |

**为什么 key 不改名**：`?tab=backupSync` 已有外部跳转入口（`UploadTargetDialog.vue:145`）与用户书签。改名 = 静默 404 回落到 `general`（`SettingsPage.vue:663-665` 的回落逻辑），代价大于收益。标签文案改值即可（`backupSyncTab` 的值改为「软件备份」）。

**key 命名与顺序（2026-12-21 与设计师对齐，见 §2.5）**：
- key 用 **`backupDestinations`**，不用 `destinations`：与同组 `backupSync` / `fullmachine` 同前缀；与既有 i18n key `backupDestinations`、组件名 `BackupDestinationsTab` 同名，读写同一件事时脑子里只有一个词。URL 里也不歧义（`?tab=destinations` 脱离上下文读不出「哪门子目的地」）。
- 位置放**备份组之首（第 5 位）**：目的地是「软件备份」「整机备份」的共同前置配置，排在被消费者之前，用户从上往下读顺序就是「先配目的地，再配怎么备份」。tab 总数由 6 变 7（对应用户决策里「第 7 个 tab」= 数量从 6 增到 7）。
- 图标用 `mdi:folder-network-outline`（与同排的 `mdi:bell-outline` / `mdi:dns-outline` 同为 outline 风格，视觉重量一致）。

`settingsTabs` 追加：`{ key: 'backupDestinations', label: t('backupDestinations'), icon: 'mdi:folder-network-outline' }`（**复用既有 i18n key `backupDestinations`**，不新增 `backupDestinationsTab`）；`SettingsPage.vue` 模板新增 `<BackupDestinationsTab v-if="activeTab === 'backupDestinations'" />`。

### 2.2 组件拆分与归属（逐块写清「搬去哪」）

**新建 `src/modules/settings/components/BackupDestinationsTab.vue`**（预计 ~560 行；单文件 ≤300 行的规则对 `.vue` 组件按其「模板+脚本+样式」不可分割处理，见 §0.6 P7 说明——若超限，把目的地列表卡片拆成 `DestinationRow.vue`）

| 迁走的东西（原 `BackupSyncTab.vue` 行号） | 归属 |
|---|---|
| `save-hint` 提示条（:3-6）、`degraded` 横幅（:8-11） | 备份目的地 tab |
| `section-head` + 「添加目的地」按钮（:13-20） | 备份目的地 tab |
| 目的地列表（:22-78）：名称/kind chip/地址/实例数/保留数/凭证点/测试状态/自动上传开关/测试连接/编辑/删除 | 备份目的地 tab |
| 传输策略 `<details class="policy">`（:80-86） | 备份目的地 tab |
| `save-bar`（:272-279） | **只保留在备份目的地 tab**（软件备份 tab 无任何可保存字段 → 无保存栏） |
| `DestinationWizard`（:281-291） | 备份目的地 tab |
| 脚本：`destinations` `credStatus` `originalAutoUpload` `testResults` `testing` `dirtyIds` `loading` `loadError` `saving` `degraded` `wizardVisible` `editingDest` `policy`；函数 `markDirty` `load` `onCredentialDegraded` `openAdd` `openEdit` `onWizardSaved` `onWizardPersisted` `onAutoUpload` `runTest` `remove` `saveAll`；展示用 `kindLabelKey` `addressOf` `credClass` `credLabelKey` `testClass` `testLabel` `testError` `instanceNames` `instanceSummary` `policyRows` | 备份目的地 tab（**整块搬，逻辑不改语义**） |

**保留并瘦身 `BackupSyncTab.vue`**（预计 ~520 行）：

- 保留：「从远端恢复」整区（:89-268）、`DestinationWizard` 不再挂载、`instances` 加载、`listDestinations()` 拉取（**本 tab 自己拉**，用于恢复目的地下拉；不再拉凭证状态/策略）。
- 保留函数：`translate` `phaseLabel` `manifestSourceLabel` `formatTime` `formatSize` `isRetryableCode` `lastCompletedErrorCode` `loadRemoteBackups` `onRestoreDestChange` `startDownload` `resetManualForm` `toRfc3339` `manualFieldLabel` `validateManualField` `validateManual` `submitManual` + 状态 `restoreDestId` `restoreRemoteKey` `targetInstalledId` `remoteEntries` `remoteLoading` `remoteError` `remoteRetryable` `downloading` `progress` `restoreResult` `restoreError` `restoreRetryable` `manifestApplied` `activeRestore` `completedEvent` `readonlyMeta` `manualVisible` `manualSaving` `manualError` `manualForm` `manualErrors` + 新增 `targetTouched`（§4.4）。
- **删掉**：`save-hint`、`degraded`、`section-head`、目的地列表、`policy`、`save-bar`、`openAdd/openEdit/onWizard*/onAutoUpload/runTest/remove/saveAll/markDirty` 及相关 import（`SwitchBtn` `DestinationWizard`）。
- 新增：当 `destinations.length === 0` 时，在「从哪个目的地恢复」下拉处显示引导（文案 `fullmachineDestEmptyHint` 复用同一句 + 按钮跳 `backupDestinations`，见 §2.3）。

**保留 `FullmachineTab.vue`**：结构不变，改 §3 的三处（多选组件、标签区分、脱敏 chip）+ §2.3 的 0 目的地引导 + 两行 i18n 引用（`:464` → `$t('save')`、`:269` → `t('fullmachineScheduleSaved')`，§5.2）。

**新增 `src/modules/settings/components/destinationKind.ts`**（P9，纯函数、无状态、可单测）：

```ts
import type { DestinationKind } from '@/models/backupTransfer'

/** 目的地 kind → i18n key（值与 BackupSyncTab 现有实现逐字一致，不新增 key） */
export function kindLabelKey(kind: DestinationKind): string { /* 原 BackupSyncTab.kindLabelKey 原样搬 */ }
```

两处消费者：`BackupDestinationsTab.vue`（目的地行）、`FullmachineTab.vue`（复选行 kind chip）。

### 2.3 跨 tab 引导与深链（必须一起改，否则断头）

1. `UploadTargetDialog.vue:145`：`query: { tab: 'backupSync' }` → **`{ tab: 'backupDestinations' }`**（「管理目的地」得落在真能改目的地的地方）。
2. `BackupSyncTab.vue` / `FullmachineTab.vue` 的 0 目的地空态：显示 `t('fullmachineDestEmptyHint')` + 按钮（`t('addDestination')` 复用），点击执行：
   ```ts
   router.push({ path: '/settings', query: { ...route.query, tab: 'backupDestinations' } })
   ```
   （同页内切换：要同步父级 `activeTab`。**契约指定实现方式**：两 tab 通过 `inject('settingsSetTab')` 拿到 `SettingsPage` 提供的 `setTab(key)`；`provide` 未提供时降级用 `router.push`。理由：`router.replace` 会由 `watch(activeTab)` 触发，直接改 query 不会反向驱动 `activeTab`。）
3. i18n：`manageDestinations` 值里「跳设置页『备份同步』tab」必须改为「备份目的地」（§5）。

### 2.4 与设计师的对齐结论（2026-12-21，双方文档以此为准）

`docs/fullmachine-snapshot/04-ia-ui-design.md` 落稿后提出三处待对齐；架构师裁决如下（UI 结构/交互不变，只改绑定名与 key）：

| # | 设计师提案 | 裁决 | 理由 |
|---|---|---|---|
| A1 | 远端行用扁平三字段 `software_name` / `software_version` / `source_key`（可空） | ❌ 否。用 **`manifest: RemoteManifestSummary \| null`** 嵌套；字段名 `source_key` / `source_version`（不是 `software_name` / `software_version`） | ① 三个可空字段 = 4 种半残状态，嵌套 `Option` 只有「有/无」两态；② **`software_name` 后端给不出来**：sidecar 里没有软件显示名（`SnapshotMeta` 只有 `source_key`），硬造就得让列表依赖本机安装表 → 换机器就全是空；③ 同一结构还得带 `created_at`（时间以 sidecar 为准）和 `is_fullmachine`（列表隔离），扁平成 6 个可空字段更乱。**设计师需要改的绑定**：`row.source_key → row.manifest?.source_key`、`row.software_version → row.manifest?.source_version`；显示名走 §4.1 `softwareDisplayName()` |
| A2 | 自动匹配 `key + version` 全等；1 候选预选，多候选选第一个 + 提示，0 候选不预选 + 提示 | ✅ 采纳（与 §4.3/§4.4 一致）。并确认：`manifest` 非空时 `source_key` **必有值**（sidecar 强字段），匹配绝不按名字做 | `source_key` 是唯一稳定的软件身份；名字会重名、会随语言变 |
| A3 | tab key 用 `destinations`、位置第 5、icon `mdi:folder-network-outline`、label 复用 `backupDestinations` | 🟡 部分采纳：**位置第 5 + icon `mdi:folder-network-outline` + label 复用 `backupDestinations` 采纳**；**key 用 `backupDestinations`（不用 `destinations`）** | key 与同组 `backupSync`/`fullmachine` 同前缀，且与 i18n key、组件名同词；URL `?tab=destinations` 脱离上下文语义不明。设计师需改的 4 处：`TAB_KEYS`、`settingsTabs[].key`、`v-if`、`UploadTargetDialog.vue:145` 的 `query.tab` |
| A4 | `FullmachineTab.vue:472-475` 残留重复 `<style scoped>` + 误粘的 `.backup-sync-tab` 整块；建议抽 `src/styles/backup-shared.css` | 🟡 **清残留 ✅／抽全局 css ❌（本轮不做）** | 残留块是明确缺陷（实测：472 行 `<style scoped>` 未闭合即在 474 行又开一个，误粘了 BackupSyncTab 的全套规则，含 `.fm-control select[multiple]`），Phase 3B 必须删。但 `.dest-row/.dest-main/.dest-title/.dest-meta/.kind-chip/.skeleton-list/.field-error` 已被 4 个文件各自的 `<style scoped>` 重复定义（`BackupSyncTab`/`FullmachineTab`/`FullmachineRefillBanner`/`UploadTargetDialog`/`TransferHistoryTab`），挪成全局会**改变层叠与优先级**，在没有视觉回归基线的情况下风险 > 收益。规则：本轮各自 `scoped` 自带，抽公共样式记入技术债（§8.3），v2 再做 |

**设计师改完对齐后**，`04-ia-ui-design.md` §2/§9 的 tab 与字段名与本文件必须逐字一致；以本文件为准。

### 2.5 tab 间状态契约（禁止共享 store）

- 两个 tab 各自 `onMounted` 拉 `listDestinations()` / `listInstalledSoftware()`；**不建 Pinia store**（跨 tab 缓存会引入失效与竞态，收益仅为省一次本地 IPC）。
- 目的地 tab `saveAll()` 成功后**只** `toast(t('backupSyncSaved'))`；不广播事件、不刷新别的 tab（另 tab 在 `v-if` 下已卸载，切回去自然重拉）。
- 软件备份 tab 的「从远端恢复」是即时动作，**不进 `dirtyIds` / 不受保存栏约束**（沿用 `04-remote-restore-spec` §3 的既有心智）。

---

## §3 整机 tab 多选组件契约（点名文件：`FullmachineTab.vue`）

### 3.1 DOM 结构（替换 `FullmachineTab.vue:377-390` 的 `fm-control` 内 `<label class="field">…<select multiple>`）

```html
<div class="fm-control">
  <fieldset class="fm-dest-picker" :disabled="fmState !== 'idle'">
    <legend class="field-label">
      {{ $t('fullmachineUploadDestLabel') }}
      <span v-if="fmUploadDestIds.length" class="kind-chip tnum">{{ fmUploadDestIds.length }}</span>
    </legend>

    <p v-if="destinations.length === 0" class="section-desc">
      {{ $t('fullmachineDestEmptyHint') }}
      <button class="btn btn-sm" type="button" @click="goBackupDestinations">
        {{ $t('addDestination') }}
      </button>
    </p>

    <div v-else class="fm-dest-options" role="group" :aria-label="$t('fullmachineUploadDestLabel')">
      <label
        v-for="d in destinations"
        :key="d.id"
        class="fm-dest-option"
        :class="{ 'is-checked': fmUploadDestIds.includes(d.id) }"
      >
        <input
          v-model="fmUploadDestIds"
          type="checkbox"
          :value="d.id"
          :disabled="fmState !== 'idle'"
        />
        <span class="fm-dest-name">{{ d.name }}</span>
        <span class="kind-chip">{{ $t(kindLabelKey(d.kind)) }}</span>
      </label>
    </div>
  </fieldset>

  <button class="btn" :disabled="fmState !== 'idle' || !fmUploadSnapshotId || !fmUploadDestIds.length" @click="uploadFullMachine">
    <Icon v-if="fmState === 'uploading'" icon="mdi:refresh" class="spinning" />
    <Icon v-else icon="mdi:cloud-upload-outline" />
    {{ $t('fullmachineUpload') }}
  </button>
  <span v-if="fmNotice" class="fm-notice"><Icon icon="mdi:check-circle" /> {{ fmNotice }}</span>
</div>
```

**硬约束**：

- 状态绑定**仍是** `fmUploadDestIds: Ref<string[]>`（`FullmachineTab.vue:35`）；`uploadFullMachineSnapshot(id, [...fmUploadDestIds])`（:206）调用点不变。
- **禁止** `<select multiple>`、**禁止** 自造「chip 点击累加」这种无键盘语义的控件（checkbox 天然支持 Tab/Space，符合无障碍）。
- 禁用条件与现状一致：`fmState !== 'idle'`（上传中/创建中/还原中不可改选择）。
- 勾选顺序无关（后端 `dest_ids` 是集合语义）；**不自动全选**（默认全选会让用户误上传到不该去的网盘）。

### 3.2 样式要求（可测量；具体 token 由设计师定，数值是下限）

```css
.fm-dest-picker { border: 0; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 6px; min-width: 0; }
.fm-dest-picker .field-label { /* 与 .field > span 同字号/字重 */ display: flex; gap: 6px; align-items: center; }
.fm-dest-options { display: flex; flex-direction: column; gap: 6px; max-height: 180px; overflow-y: auto; } /* >6 个目的地时滚动，不撑破三列网格 */
.fm-dest-option {
  display: flex; align-items: center; gap: 8px;
  min-height: 36px; padding: 6px 10px;
  border: 1px solid var(--color-border); border-radius: 8px;
  cursor: pointer;
}
.fm-dest-option input[type='checkbox'] { width: 16px; height: 16px; flex: 0 0 16px; accent-color: var(--color-primary); }
.fm-dest-option.is-checked { border-color: var(--color-primary); background: color-mix(in oklch, var(--color-primary) 6%, transparent); }
.fm-dest-option:focus-within { outline: 2px solid var(--color-primary); outline-offset: 2px; } /* 键盘可见焦点 */
.fm-dest-option.is-disabled, .fm-dest-picker:disabled .fm-dest-option { cursor: not-allowed; opacity: 0.6; }
.fm-dest-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
```

**删除** `.fm-control select[multiple] { height: auto; min-height: 64px; padding: 4px 8px; }`（`:515`，它只服务被删的控件）。

> **已核实的 token 事实（2026-12-21，设计师抓出）**：`src/styles/main.css` **没有** `--color-primary-soft`，只有 `--color-primary`（:40/:76/:118 三套主题）与 `--color-primary-foreground`。选中底色一律用 `color-mix(in oklch, var(--color-primary) 6%, transparent)`（与 `.fullmachine-snapshot .dest-row.selected` 现有的 6% 同值；`:438` 的 12% 是另一种强调态，不要混用）。照抄不存在的变量会得到透明底 → 选中态只剩边框，等于把问题 1 换个样子复现。

**验收口径（对着问题 1 回溯）**：任一行选中与否，**不能只靠背景深浅区分** —— 必须有 `input[type=checkbox]` 的勾号 + `is-checked` 的边框 + 文字对比度 ≥ 4.5:1（选中与未选中两态都测）。禁止紫→粉渐变（团队 P0 规则）。

### 3.3 两个「选择备份目的地」必须改名区分（问题 1 的第二层：文案同名导致误读）

| 位置 | 原来 | 现在 | key |
|---|---|---|---|
| 整机上传复选 legend | `backupTransferSelectDestination`（选择备份目的地） | 「上传到哪些目的地」 | `fullmachineUploadDestLabel` |
| 整机还原目的地下拉 label | `backupTransferSelectDestination` | 「从哪个目的地还原」 | `fullmachineRestoreDestLabel` |
| 整机还原下拉空选项 placeholder | `backupTransferSelectDestination` | 「选择备份目的地」保持原值（仅作 placeholder） | `backupTransferSelectDestination` |
| 软件备份恢复目的地下拉 label（`BackupSyncTab.vue:99`） | `backupTransferSelectDestination` | 「从哪个目的地恢复」 | `backupTransferRestoreSourceDest` |
| 软件备份恢复下拉空选项 placeholder | `backupTransferSelectDestination` | 保持原值 | `backupTransferSelectDestination` |

> 规则：**label 说「做什么」（从哪来 / 到哪去），placeholder 才说「请选择」**。同一个 key 既当 label 又当 placeholder 是这次困惑的根因之一。

### 3.4 基线卡片脱敏字段数 chip（`FullmachineTab.vue:353-355`）

```html
<span class="kind-chip" :title="s.redacted_fields.join(', ')" :aria-label="redactedLabel(s)">
  <Icon icon="mdi:shield-lock-outline" />
  {{ s.redacted_fields.length
      ? $t('fullmachineRedactedCount', { n: s.redacted_fields.length })
      : $t('fullmachineRedactedNone') }}
</span>
```

```ts
function redactedLabel(s: FullmachineSnapshotMeta): string {
  return s.redacted_fields.length
    ? t('fullmachineRedactedCount', { n: s.redacted_fields.length })
    : t('fullmachineRedactedNone')
}
```

- `0` → 「不含密钥」（不再出现裸 `0`）。
- `n>0` → 「已移除敏感项 {n} 项」；`title` 仍列字段名（鼠标悬停看得见明细）。
- 不新增图标种类（沿用 `mdi:shield-lock-outline`）；不得用 emoji。

---

## §4 远端恢复列表与自动匹配契约

### 4.1 行渲染（点名文件：`BackupSyncTab.vue` 的「从远端恢复」列表，原 :149-171）

每行（`RemoteBackupRow`）字段 → UI 映射：

| 位置 | 内容 | 规则 |
|---|---|---|
| 主标题 `.dest-name` | `softwareLabel(row)` | `manifest` 存在：`{displayName} {source_version}`；`manifest` 为空：`row.filename`（旧备份只能靠文件名认） |
| 次标题 `.mono.filename`（仅 manifest 存在时显示） | `row.filename` | 便于和服务器目录对账 |
| chip ① | 元数据来源 | `manifest` → `backupTransferMetaSourceSidecar`；`has_manifest && !manifest` → `backupTransferMetaSourceUnreadable`；`!has_manifest` → `backupTransferMetaSourceNone` |
| chip ②（可选，manifest 且有 `name`） | `manifest.name` | 快照名，用户自取，最长 24 字省略号 |
| meta 行 ① | `snapshot_id`（mono） | 不变 |
| meta 行 ② | `timeLabel` | **有 manifest 用 `manifest.created_at`，否则 `modified_at`**（文件 mtime 会被拷贝改写，sidecar 里的创建时间才是真相）；都没有 → `—` |
| meta 行 ③ | `sizeLabel` | 不变（`size_bytes=0` → `—`） |
| 行内错误 `.test-error` | `!has_checksum` → `backupTransferChecksumMissing` | 不变 |

`displayName` 规则（纯函数 `softwareDisplayName(manifest, matchedOrAnyInstance)`）：

```ts
// 优先：已装实例里同 key 的 name（用户认得的名字）；否则用 source_key（如 "mysql" / "nginx"）
// 两者都没有 → t('backupTransferSoftwareUnknown')
function softwareDisplayName(m: RemoteManifestSummary | null, instances: InstalledSoftware[]): string {
  if (!m) return ''
  if (m.is_fullmachine) return t('fullmachineTab')          // 「整机备份」
  const same = instances.find((i) => i.key === m.source_key)
  return same?.name ?? (m.source_key || t('backupTransferSoftwareUnknown'))
}
function softwareLabel(row: RemoteBackupRow, instances: InstalledSoftware[]): string {
  const m = row.manifest
  if (!m) return row.filename
  const name = softwareDisplayName(m, instances)
  return m.source_version ? `${name} ${m.source_version}` : name
}
```

> **为什么 displayName 不来自 sidecar**：`SnapshotMeta` 里只有 `source_key` 没有软件显示名（§0.4 明确不改 sidecar schema）。已装实例有 `name`（`InstalledSoftware.name`，`models/software.ts:70`），新机器上没装就退回 `source_key` —— 用户仍能认出「mysql / redis / nginx」。**不猜、不查网、不写死中文名表**（写死就会随内置软件增减而漂移）。

**TS 模型增量**（点名文件：`src/models/backupTransfer.ts:252`）：

```ts
/** 与 Rust RemoteManifestSummary 逐字对齐（字段名=契约，不得自造）。 */
export interface RemoteManifestSummary {
  schema_version: number
  installed_id: string
  source_key: string
  source_version: string
  major_version: number | null
  created_at: string
  name: string | null
  note: string | null
  is_fullmachine: boolean
}

export interface RemoteBackupEntry {
  key: string
  snapshot_id: string
  filename: string
  kind: RemoteEntryKind
  size_bytes: number
  modified_at: string | null
  has_manifest: boolean
  has_checksum: boolean
  /** 新增：旧后端不返回该字段 → IPC 边界归一化为 null（九大校验边界之一） */
  manifest: RemoteManifestSummary | null
}

export interface RemoteBackupRow extends RemoteBackupEntry {
  sizeLabel: string
  timeLabel: string
}
```

**IPC 边界归一化（硬要求，放 `remoteRows` 投影里，不改 `api/backupTransfer.ts` 的签名）**：

```ts
const remoteRows = computed<RemoteBackupRow[]>(() => remoteEntries.value
  .filter((e) => e.kind === 'snapshot_zip')
  .filter((e) => !isFullmachineEntry(e))              // §4.2
  .map((e) => {
    const manifest = e.manifest ?? null                // 旧后端/缺字段 → null
    const at = manifest?.created_at ?? e.modified_at ?? null
    return {
      ...e,
      manifest,
      sizeLabel: e.size_bytes > 0 ? formatSize(e.size_bytes) : '—',
      timeLabel: at ? formatTime(at) : '—',
    }
  }))
```

### 4.2 整机包与软件备份的列表隔离（修 §0.2 事实 #6）

```ts
function isFullmachineEntry(e: RemoteBackupEntry): boolean {
  return e.manifest?.is_fullmachine === true || e.key.startsWith('fullmachine/')
}
```

- `BackupSyncTab.remoteRows`：**排除** `isFullmachineEntry` → 软件备份列表不再出现整机包（否则「软件名」列出现「整机备份 0.5.12」并试图匹配实例，纯噪声）。
- `FullmachineTab.fmRemoteRows`：`kind==='snapshot_zip' && isFullmachineEntry(e)`（替换现有 `key.startsWith('fullmachine/')` 单条件，旧数据双保险兼容）。
- 界面上**不新增**「该包属于整机备份」的提示行 —— 两个 tab 各自只列自己那类，不需要用户判断。

### 4.3 自动匹配（前端纯函数；不改后端签名）

```ts
/** 同 key + 同版本才算「确定是这个软件的这份快照」。
 *  多个同版本匹配：取 instances 数组顺序的第一个（列表由 list_installed_software 稳定返回）。
 *  不同版本一律不自动选 —— 跨版本恢复代价高于多点一次。 */
function pickAutoTarget(row: RemoteBackupRow | undefined, instances: InstalledSoftware[]): string | null {
  const m = row?.manifest
  if (!m || m.is_fullmachine) return null
  const sameKey = instances.filter((i) => i.key === m.source_key)
  const exact = sameKey.filter((i) => i.version === m.source_version)
  return exact.length ? exact[0].id : null
}

/** 无同版本命中、但同 key 有别的版本可装：给一句提示（不预选，不报错）。 */
function versionDiffHint(row: RemoteBackupRow | undefined, instances: InstalledSoftware[]): string {
  const m = row?.manifest
  if (!m || m.is_fullmachine) return ''
  const sameKey = instances.filter((i) => i.key === m.source_key)
  if (!sameKey.length || pickAutoTarget(row, instances)) return ''
  return t('backupTransferVersionDiffHint', { name: sameKey[0].name, version: sameKey[0].version })
}
```

呈现位置：`BackupSyncTab.vue:113-118` 的「恢复到实例」下拉下方，一行 `.section-desc`（或 `.test-error` 之外的 info 行，**不用红色错误态** —— 这不是失败）。

### 4.4 手动覆盖保护（P6：别用 `@change`，用 `watch`）

```ts
const targetTouched = ref(false)

/** 用户手动改「恢复到实例」→ 打上手动标记（仅设备交互触发；程序赋值不会触发 change） */
function onTargetChange() { targetTouched.value = true }

/** 用户换了一条远端备份行 → 新上下文：清手动标记 + 重新自动匹配 */
watch(
  () => restoreRemoteKey.value,
  async () => {
    targetTouched.value = false
    targetInstalledId.value = ''          // 换行必须清空：旧选择很可能属于另一个软件
    applyAutoMatch()
  },
)

/** 列表/实例异步到达时补算，但绝不覆盖用户手选（AC-08） */
watch(
  [() => remoteEntries.value, () => instances.value],
  () => { if (!targetTouched.value) applyAutoMatch() },
)

function applyAutoMatch() {
  const row = remoteRows.value.find((r) => r.key === restoreRemoteKey.value)
  const hit = pickAutoTarget(row, instances.value)
  if (hit) targetInstalledId.value = hit
  else if (!targetTouched.value) targetInstalledId.value = ''
}
```

**边界（逐条可测）**：

| 场景 | 期望 |
|---|---|
| 选了行，无任何匹配 | `targetInstalledId = ''`，主按钮禁用（既有条件），无提示或仅显示版本差异提示 |
| 选了行，同版本匹配 1 个 | 自动预选该 id；用户点下载，目标正确 |
| 选了行，同版本匹配 3 个 | 取 `instances` 数组第一个 |
| 用户手改后，列表刷新（重新 `loadRemoteBackups`，`restoreRemoteKey` 未变） | **不覆盖**（`targetTouched === true`） |
| 用户手改后，换行 | 清空并重新匹配（新上下文） |
| 换目的地（`onRestoreDestChange`） | 需同时 `targetTouched = false`、`targetInstalledId = ''`（现有函数已清 `restoreRemoteKey`，watch 会连带清） |
| 用户停在空选项「恢复到实例」（选回空） | `onTargetChange` 置 `targetTouched = true` → 不再被自动填空（尊重用户） |
| 旧备份（`manifest === null`） | `pickAutoTarget` 返回 null，不预选，行为与改造前一致 |

### 4.5 无 sidecar 回退（AC-09，行为必须与现有完全一致）

- `download_remote_backup` 返回 `manifest_source: 'none'` → 现有就地展开手动补录（`BackupSyncTab.vue:660-710`、`submitManual()`）。**本次不动这条链路的任何一行**（除列表行的徽标文案，§4.1）。
- 手动补录仍调 `import_remote_manifest`；`ManualSnapshotMeta` 不扩展。
- 列表里旧备份行的可识别性由文件名承担（`20261221_115844.zip`）+ 徽标「无元数据（需手动补录）」。

---

## §5 i18n key 清单（中英双份同改；`zh-CN.ts` + `en-US.ts`）

> 位置：`zh-CN.ts` 约 1368 行「备份远程传输」块、约 1560 行「整机快照」块；`en-US.ts` 对应块。值照抄，标点/大小写不要自由发挥。**不得引入 emoji；`@` 需写成 `{'\@'}`（本批无 `@`，注意即可）。**

### 5.1 新增 key（16 条，两边都加）

| key | zh-CN | en-US |
|---|---|---|
| `backupTransferRestoreSourceDest` | 从哪个目的地恢复 | Restore from destination |
| `backupTransferMetaSourceUnreadable` | 元数据无法读取 | Metadata unreadable |
| `backupTransferMetaSourceNone` | 无元数据（需手动补录） | No metadata (manual entry required) |
| `backupTransferSoftwareUnknown` | 未知软件 | Unknown software |
| `backupTransferAutoMatched` | 已按备份信息自动匹配 | Auto-matched from backup metadata |
| `backupTransferVersionDiffHint` | 已装「{name}」版本不同（{version}），请手动选择实例 | Installed {name} is a different version ({version}); choose the instance manually |
| `fullmachineUploadDestLabel` | 上传到哪些目的地 | Upload to destinations |
| `fullmachineRestoreDestLabel` | 从哪个目的地还原 | Restore from destination |
| `fullmachineDestEmptyHint` | 还没有备份目的地，先到「备份目的地」添加 | No backup destination yet — add one under Backup destinations |
| `fullmachineRedactedCount` | 已移除敏感项 {n} 项 | {n} sensitive fields removed |
| `fullmachineRedactedNone` | 不含密钥 | No secrets |
| `fullmachineScheduleSaved` | 定时整机基线已保存 | Backup schedule saved |

（上表 12 条为必需；下表 4 条为拆分/引导必需，同批加：）

| key | zh-CN | en-US |
|---|---|---|
| `backupDestinationsSaveHint` | 此页内容需点「保存」后生效，不会自动保存 | Changes on this page take effect after Save; nothing is auto-saved |
| `backupDestinationsUnsaved` | 有未保存的修改 | Unsaved changes |
| `backupDestinationsSave` | 保存 | Save |
| `backupDestinationsSaved` | 备份目的地设置已保存 | Backup destinations saved |

> 上面 4 条是**新 key**（不是改值）：`backupSyncSaveHint` 等旧 key 会变成**无消费者**，按「不留孤儿 key」原则**在同一个提交里删除**（`backupSyncSaveHint` / `backupSyncSave` / `backupSyncSaved` / `backupSyncUnsaved` 四条；`en-US.ts` 同步删）。

**删除前必须先改这两处引用（已核实，2026-12-21 设计师抓出；不改就删 = 定时块保存按钮变成空白）**：

| 文件:行 | 现状 | 改成 |
|---|---|---|
| `FullmachineTab.vue:464` | `{{ $t('backupSyncSave') }}`（定时整机基线「保存」按钮） | `{{ $t('save') }}`（**复用既有通用 key**，`zh-CN.ts:90` = '保存'） |
| `FullmachineTab.vue:269` | `toast(t('backupSyncSaved'), 'ok')`（定时保存成功提示） | `toast(t('fullmachineScheduleSaved'), 'ok')`（§5.1 新增，指代正确：这是定时配置，不是目的地） |

改完再 `grep -rn "backupSyncSave\|backupSyncSaved\|backupSyncUnsaved" src/ --include=*.vue --include=*.ts | grep -v locales` 必须为 0 行，方可删 key。

### 5.2 改值不改 key（2 条）

| key | 原值(zh) | 新值(zh) | 原值(en) | 新值(en) |
|---|---|---|---|---|
| `backupSyncTab` | 备份同步 | **软件备份** | Backup sync | **Software backup** |
| `manageDestinations` | 管理目的地（跳设置页「备份同步」tab） | **管理目的地（跳设置页「备份目的地」tab）** | Manage destinations (opens Backup sync in Settings) | **Manage destinations (opens Backup destinations in Settings)** |

### 5.3 复用不改（对照清单，防止实现时又造新 key）

`save`（通用「保存」，整机定时块复用，`zh-CN.ts:90`）、`backupTransferSelectDestination`（仅 placeholder）、`backupTransferSelectRemoteBackup`、`backupTransferSelectTargetInstance`、`backupTransferRemoteRestoreTitle`、`backupTransferRemoteRestoreDesc`、`backupTransferMetaSourceSidecar`、`backupTransferManualMetaTitle`、`backupTransferManualMetaHint`、`backupTransferDownload`、`backupTransferRetry`、`backupTransferRefresh`、`backupDestinations`、`backupDestinationsDesc`、`addDestination`、`editDestination`、`deleteDestination`、`testConnection`、`autoUpload`、`manualOnly`、`keepCount`、`noDestinations`、`backupTransferPolicy`、`fullmachineTab`、`fullmachineUpload`、`fullmachineRestore`、`fullmachineCreate`、`fullmachineRestoreHint`、`fullmachineNoSnapshot`、`fullmachineCreateHint`、`fullmachineScheduleTitle/Desc/Enabled/Interval`。

**禁止**：新增与上表同义的近义 key（同一句话两个 key = 以后一半页面还是旧话）。

---

## §6 验收用例（QA 逐条对账；证据 = 能在代码里搜到的字符串/文件:行）

| # | 用例 | 期望 | 证据（搜什么） |
|---|---|---|---|
| T-01 | 7 tab 与 URL 直达 | 设置页显示 7 个 tab；`/settings?tab=backupDestinations` 刷新后仍停在该 tab；非法 tab 值回落 `general` | `SettingsPage.vue` 搜 `'backupDestinations'`（3 处：TAB_KEYS、settingsTabs、模板 v-if）+ `mdi:folder-network-outline`；标签用既有 key `backupDestinations` |
| T-02 | 备份目的地 tab 功能完整 | 新增/编辑/删除/测试连接/自动上传开关/传输策略/保存栏全部可用，保存后持久化到 `destinations.json` | `BackupDestinationsTab.vue` 搜 `saveAll`、`runTest`、`onAutoUpload`、`openAdd`、`remove`；`DestinationWizard` 挂载在目的地 tab（不在 `BackupSyncTab.vue`） |
| T-03 | 软件备份 tab 已瘦身 | 无目的地列表、无保存栏、无传输策略；只剩「从远端恢复」 | `BackupSyncTab.vue` 搜不到 `save-bar`、`onAutoUpload`、`policy`；`grep -c openAdd BackupSyncTab.vue` = 0 |
| T-04 | 整机多选可用 | 勾 2 个目的地 → 点上传 → `uploadFullMachineSnapshot(id, [d1,d2])` | `FullmachineTab.vue` 搜 `fm-dest-options`、`type="checkbox"`；`grep 'select multiple' FullmachineTab.vue` 命中 0 条（`multiple` 也只允许出现在注释中） |
| T-05 | 多选可辨（视觉） | 勾选行有勾号 + 主色边框 + 主色浅底；未勾选行文字/背景对比度 ≥4.5:1；键盘 Tab 可聚焦、Space 可勾 | `FullmachineTab.vue` 搜 `fm-dest-option`、`is-checked`、`focus-within`；截图对比（正文对比度用工具量） |
| T-06 | 远端列表显示软件名 | 每行显示 `nginx 1.24`（或实例名）+ 文件名 + 时间 + 大小 + 「自动识别（来自备份元数据）」 | `BackupSyncTab.vue` 搜 `softwareLabel`、`backupTransferMetaSourceSidecar`；`crates/.../restore_service.rs` 搜 `enrich_manifests` |
| T-07 | 自动预选实例 | 选行后「恢复到实例」自动选中 `key+version` 一致的那个；同版本多个取数组首个 | `BackupSyncTab.vue` 搜 `pickAutoTarget`、`applyAutoMatch` |
| T-08 | 手动改不被覆盖 | 手改目标后，列表刷新/实例重载都不覆盖；换行则重置并重新匹配 | `BackupSyncTab.vue` 搜 `targetTouched`、`onTargetChange`、`watch(` 的 `restoreRemoteKey` 分支 |
| T-09 | 无匹配不预选 | 无同版本实例 → 目标保持空、下载按钮禁用；同 key 异版本 → 显示 `backupTransferVersionDiffHint` 文案 | `BackupSyncTab.vue` 搜 `versionDiffHint`、`backupTransferVersionDiffHint` |
| T-10 | 旧备份回退 | 无 sidecar 行仍显示（标题=文件名，徽标「无元数据（需手动补录）」）；下载后走手动补录，原流程不变 | `BackupSyncTab.vue` 搜 `backupTransferMetaSourceNone`；`restore_service.rs` 搜 `ManifestSource::None`（未改动） |
| T-11 | 坏 sidecar 不炸列表 | `.manifest.json` 非法 JSON / `schema_version=99` → 该行徽标「元数据无法读取」，其余行正常，命令不报错 | `restore_service.rs` 搜 `parse_manifest_sidecar` 调用点在 `enrich_manifests` 内且 `Err` 分支返回 `None`（不 `?`） |
| T-12 | 旧数据兼容 | 旧 `state.json`、旧 `destinations.json`、旧远端备份三种老数据下：无 panic、无字段缺失崩溃；TS 侧 `manifest` 可空 | `models/backupTransfer.ts` 搜 `manifest: RemoteManifestSummary | null`；`model.rs` 搜 `#[serde(default)]` 在 `manifest` 字段上 |
| T-13 | 整机/软件列表隔离 | 远端 `fullmachine/<id>.zip` 不出现在「软件备份」恢复列表；只出现在「整机备份」还原下拉 | `BackupSyncTab.vue` 搜 `isFullmachineEntry`；`FullmachineTab.vue` 搜 `isFullmachineEntry` |
| T-14 | 0 目的地引导 | 两处空态都出现「还没有备份目的地…」+ 按钮，点击跳到备份目的地 tab | `BackupSyncTab.vue` / `FullmachineTab.vue` 搜 `fullmachineDestEmptyHint`、`goBackupDestinations`（或等价跳转函数） |
| T-15 | 脱敏 chip 文案化 | `redacted_fields=0` 显示「不含密钥」；n>0 显示「已移除敏感项 n 项」+ title 列表 | `FullmachineTab.vue` 搜 `fullmachineRedactedNone`、`fullmachineRedactedCount` |
| T-16 | 深链不落空 | 快照「管理目的地」跳 `/settings?tab=backupDestinations` 且看到目的地列表 | `UploadTargetDialog.vue` 搜 `tab: 'backupDestinations'` |
| T-17 | i18n 守卫 + 无孤儿 key | `node scripts/check-i18n.mjs` 退出码 0；中英 key 数差为 0；`grep -rn "backupSyncSave\|backupSyncSaved\|backupSyncUnsaved" src/ --include=*.vue --include=*.ts\|grep -v locales` 为 0 行；整机定时块「保存」按钮仍有文字（`$t('save')`） | 命令输出 + `FullmachineTab.vue` 搜 `'save'`、`fullmachineScheduleSaved` |
| T-18 | 回归（原有远程恢复） | 删除 sidecar 后完整走一遍 04 Spec §0.6 的成功流：下载 → 校验 → `progress(phase=done)` → 快照出现在实例列表 | `04-remote-restore-spec.md` §0.6 手工回放 |

---

## §7 给上下游的硬约束（各 3 条）

**给后端（Phase 3A）**

1. **只加字段，不改命令**：`list_remote_backups` 签名/入参/通道属性一字不动；`RemoteBackupEntry` 只增 `manifest` 一个字段，其余 8 个字段的名字与类型不许动（改=破坏前端）。
2. **补读永不上抛错误**：`enrich_manifests` 只产出 `Option`；只有段 1（`list_remote`）的失败走 `Err`。超时/坏 JSON/超大文件 → `None`（AC-12、P3、P5）。
3. **9 处构造点一次改齐 + 单测**：`cargo check` 零错；新增单测覆盖「有 sidecar → Some（字段逐字断言）」「sidecar 缺失 → None」「sidecar 非法 JSON → None」「`schema_version != 1` → None」「>64KiB → None」「`has_manifest=false` 不发请求」。

**给前端（Phase 3B）**

1. **字段名照 TS 模型逐字抄**：`manifest` 的 9 个字段名一个不能改；`entry.manifest ?? null` 在投影时归一化（旧后端/缺字段不崩）。
2. **多选只许 checkbox 列表**：不许回退 `<select multiple>`、不许自造无键盘语义的 chip 多选、不许默认全选；选中态必须靠勾号 + 边框 + 底色三重可辨（T-05）。
3. **自动匹配不得猜、不得覆盖手选**：只有 `key+version` 全等才预选；手动改过（`targetTouched`）之后任何刷新都不覆盖；换行必须清空旧目标再重算。

**给设计师（Phase 2 对齐点）**

1. 多选复选行的间距/圆角/选中底色/焦点环；「不含密钥」chip 的图标与留白；「已移除敏感项 n 项」在窄列不折行（`white-space: nowrap` + 列宽 ≥ 88px）。
2. 远端列表行的信息层级：软件名+版本为**主**，文件名为**次**（mono、可截断、`title` 全量），三枚 chip 不得挤压主标题（`dest-title` 允许 `flex-wrap: wrap`）。
3. 备份目的地 tab 与软件备份 tab 的空态引导样式（复用既有 `.empty-state` / `.btn`，不新造组件）。

---

## §8 决策记录与风险

### 8.1 技术与体验决定（配「人话 + 代价」）

| 决定 | 我选了什么 | 一句话人话 | 改的代价 |
|---|---|---|---|
| 列表补读 sidecar 的通道 | 复用 `download_remote` 读小文件（不改 trait） | 备份旁边本来就放着一张「说明书」，列表时顺手读一眼就行 | 低：不动 5 个后端，可随时换实现 |
| `RemoteBackupEntry` 扩展方式 | 加 `manifest: Option<RemoteManifestSummary>`（嵌套） | 有说明书就带着，没有就空着 | 中：9 处构造点要补 `manifest: None`；前端要处理 null |
| 软件显示名来源 | 已装实例 `name` → 退回 `source_key` | 装了这个软件就显示你熟悉的名字，没装就显示它的身份证号 | 低：纯展示，不参与落盘 |
| 版本不一致时是否自动选实例 | 不选，只提示 | 版本对不上就让你自己点，别替你赌 | 低：多个「手动选一次」的动作 |
| Tab key 是否改名 | `backupSync` 保留，只改显示名 | 地址栏里的旧链接还能用 | 低；若改名则旧书签会静默跳到「常规」 |
| 新 tab 位置 | 备份组之首（第 5 位）：先配目的地，再配备份 | 目的地是两种备份的共同前置配置，排在被消费者前面 | 低：改顺序是两行 |
| 自动上传开关归属 | 跟目的地走（在目的地 tab 的卡片上） | 「自动上传」是那个目的地的脾气，不是某个软件的 | 低：跟着卡片搬家 |
| 保存栏归属 | 只在目的地 tab；软件备份/整机 tab 无保存栏 | 只有会改配置的页面才需要「保存」按钮 | 低 |
| 多选控件 | checkbox 列表（`fieldset` + `label > input`） | 勾一个算一个，看得清也点得准 | 低：仍是 `string[]`，调用点不变 |
| 整机包与软件备份列表隔离 | 双条件（`is_fullmachine` 或 `fullmachine/` 前缀） | 整机的归整机、软件的归软件，别混在一起让人选错 | 低 |

### 8.2 术语（三行：人话 / 决定 / 代价）

```
[术语] sidecar（备份说明文件）
[人话] 每次上传，在 zip 旁边放一张小纸条，写着这是哪个软件、哪个版本、什么时候做的备份
[决定] 上传时已写（服务端写入），列表时读它显示软件名；读不出/没有就不显示，不失败列表
[代价] 低：文件已存在，只是多读一次；旧备份没有纸条照常可用

[术语] 自动匹配（实例）
[人话] 选中一条备份，系统替你猜「这份备份该还给我装着的哪个软件」
[决定] 只有 key + version 完全一致才预选，多个取数组第一个；不一致不预选，只提示
[代价] 低：猜错的代价是还原到错误的实例（覆盖数据），所以宁可不猜

[术语] 复选列表（多选）
[人话] 一列打勾的小方框，点哪行勾哪行，勾了几个一眼看得出
[决定] fieldset + label > input[type=checkbox]，绑定 `fmUploadDestIds: string[]`
[代价] 低：原生控件，键盘可达，无额外依赖
```

### 8.3 风险与缓解

| 风险 | 影响 | 缓解 |
|---|---|---|
| 网盘（百度）单次请求慢，40 条补读拖满 12s 预算 | 用户等 12s 才看到列表 | 并发 4 + 预算 12s + 上限 40；超预算的行 `manifest=null` 仍可用；后续若要更快可加本地缓存（**本轮不做**，已记 out-of-scope） |
| 远端 `.manifest.json` 被外部程序改坏 | 该行没软件名 | 徽标降级「元数据无法读取」，行仍可选可下；下载时 `parse_manifest_sidecar` 会大声失败（`ManifestInvalid`），不会静默出错 |
| 用户误以为「下载并重建」= 已恢复 | 数据没恢复还撤销不了 | 既有成功态文案与 `manifestApplied` 标记保留（`04` Spec 已定）；本次不改流程，只改列表呈现 |
| `redacted_fields` 语义被误读为「敏感项个数正常」 | 用户不补填密钥 → 功能不可用 | chip 改「已移除敏感项 n 项」+ `title` 列名；还原后 `fullmachineRefillBanner` 引导补填（既有） |
| Tab 数量到 7 后窄窗口换行/溢出 | 页签被压成一团 | 设计师在 Phase 2 验证 375/834 宽度；`CategoryTabs` 已有横向滚动，不新增组件 |
| 删旧 i18n key（`backupSyncSave*`）时误删仍被引用的 key | 运行时缺失文案 | 删除前 grep 全仓引用为零；`check-i18n.mjs` + `vue-tsc` 双闸 |

### 8.4 需要回 team-lead / 用户的开放项（**不阻塞本轮实现**，有默认值）

| # | 开放项 | 我的默认取值 | 代价 |
|---|---|---|---|
| O-1 | 备份目的地 tab 的排序位置（已裁决放备份组之首，见 §2.4-A3；若用户坚持排到最末） | 第 5 位 | 改顺序 = 两行，随时可调 |
| O-2 | 同版本多实例（同一软件装了两份）自动选哪个 | `instances` 数组第一个 | 若要「最近安装优先」需引入 `install_time` 排序（1 行） |
| O-3 | 软件显示名在「未装该软件」的新机器上要不要翻译成中文名 | 用 `source_key`（如 `mysql`） | 若要做中文名映射，需要一份 key→名 的映射源（新增维护成本） |
