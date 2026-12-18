# opx 备份文件远程传输 · 设计总览

> 状态：**Phase 1 已实现**（`feature/backup-transfer` 分支：本地目录 / SFTP / WebDAV + 路径分层），待用户实机验证与合并。
> 本目录文档为设计产物（2026-12-17 定稿）；实现进度与验证结论见 `PROJECT_STATE.md`。
> 日期：2026-12-17（设计）/ 2026-12-18（实现）

---

## 1. 一句话主张

把已有的本地快照能力，**向后接一条统一的、可分阶段扩展的上传链路**：一次设计定死抽象与契约，后端按目的地逐批落地，前端一次成型。

---

## 2. 四个已锁定决策（用户拍板，不可推翻）

| # | 决策 | 取值 |
|---|------|------|
| 1 | 目的地范围 | 全部（本地/挂载目录、SFTP、FTPS、WebDAV、SMB、主流网盘），分阶段交付 |
| 2 | 触发方式 | 手动 + 自动都要 |
| 3 | 凭证存储 | 优先 OS 凭据库，降级本地加密配置文件 |
| 4 | 本轮产出 | 只出设计文档，不开分支、不写实现 |

---

## 3. 设计文档索引

| 文档 | 作者 | 内容 | 规模 |
|------|------|------|------|
| `01-research-and-decisions.md` | 许清楚（PM） | 目的地能力矩阵、需求边界、13 条验收标准、10 条风险台账、分阶段建议、16 条来源 | 193 行 |
| `02-technical-spec.md` | 高见远（架构师） | 分层架构、数据模型、凭证方案、触发链路、可靠性、14 条 Tauri 命令契约、安全、迭代计划、测试、8 条 ADR | 750 行 |
| `03-ui-ux-design.md` | 颜好看（设计师） | 设计主张、信息架构、4 屏逐屏设计、手动/自动状态机、按钮可用矩阵、文案与 i18n 双份、令牌映射、7 项假设 | 465 行 |
| `PROJECT_STATE.md` | 交付总监 | 决策台账、分工进度、事实核对、下一步 | — |

---

## 4. 架构摘要（从 Spec 提炼，细节见 02）

### 4.1 分层与数据流

```
备份产出                 传输核心（crates/opx-core/services/backup_transfer/）
backup.rs ──SnapshotMeta──> service ──enqueue()──> queue ──> backend[LocalDir|Sftp|...]
backup_scheduler.rs ─hook─┘              │              │
   (Ok(meta) 分支加一个 enqueue)          ├─ state（断点续传/幂等）
                                         ├─ credential（OS 库/降级）
                                         └─ integrity（sha256 sidecar）
                                                    │
壳层 src-tauri/commands/backup_transfer.rs（薄命令）──进度事件──> EventSinkExt::emit_ser
                                                    │
前端 src/utils/ipc.ts（错误转译） + src/utils/transport.ts（listen / isDesktop）
```

- **解耦方式**：传输层消费 `SnapshotMeta` 并推导 zip 路径，不反向依赖 `backup`。
- **唯一收口**：手动与自动都汇入 `enqueue()`，去重 / 并发 / 幂等只有一处实现。
- **自动触发**：在 `backup_scheduler.rs` 的 `Ok(meta)` 分支加 enqueue hook（`run_scheduler` 建议扩成四参）。

### 4.2 关键设计取舍

| 主题 | 取值 |
|------|------|
| 配置持久化 | 独立 `destinations.json`，**不塞 settings.json**（避开 400ms watch 自动保存链路） |
| 数据模型 | 枚举 `DestinationKind`（serde 字符串）+ 注册表并用；未知 kind 反序列化直接报错（大声失败）；软删 `deleted_at` + version + 审计 |
| 凭证 Windows | **禁用 keyring**，复用 `lock_screen_win.rs` 已验证的 Win32 Credential Manager + `CRED_PERSIST_LOCAL_MACHINE`，target=`opx.backup.<dest_id>`，写入后同进程回读校验 |
| 凭证 Linux | keyring 3.6.3（Secret Service）；headless 无 D-Bus 触发降级 |
| 凭证降级 | aes-gcm 0.11.1 AES-256-GCM + `write_file_restricted` 保护 master.key；emit `backup-credential-degraded`，**不静默**；安全边界：不防同账号恶意进程 |
| 可靠性 | 8MiB 分片 + state 原子写断点续传、sha256 sidecar、幂等键 `(snapshot_id, dest_id)`、`.part→.zip` rename、有界退避带抖动、逐层超时、远端滚动保留 5 |
| OAuth | 授权码 + PKCE(S256) + 校验 `state`；token 不进日志 / 前端 / 仓库 |

### 4.3 已核实的事实（team-lead 2026-12-17 核对）

| 事实 | 结论 |
|------|------|
| `rustc 1.100.1` | 高于 suppaftp MSRV 1.88 与 remotefs-ssh MSRV 1.98 —— 两份文档"工具链可能不够"的风险**降级为已满足** |
| `keyring 3.6.3` 已锁（`crates/opx-core/Cargo.toml:118` = "3"，cfg(not(windows))） | 架构师"保持 3.x 不升 4.x"判断正确 |
| `tokio-util` 不在任何 manifest | 实现阶段需新增（CancellationToken） |
| `src/utils/ipc.ts` / `src/utils/transport.ts` / `EventSinkExt::emit_ser` | 均真实存在，接口引用可靠；emit_ser 有 JSON 形状回归测试 |
| 现有备份链路 | `backup.rs` 产出 zip + manifest；`backup_scheduler.rs` 60s tick 定时 Hot 备份 |

---

## 5. 一致性对齐（team-lead 裁决）

成员产出整体对齐良好（设计师逐字段核对架构师 §3.3、§5.4、§7、§8.6，零自造字段）。以下两处分歧已识别并给出裁决：

### 5.1 分期方案分歧 —— 已由用户拍板：采纳 PM 方案

| 来源 | 原本第一阶段 | 理由 |
|------|--------------|------|
| PM | 本地目录 + SFTP + **WebDAV** | WebDAV 复用已有 reqwest，零新依赖；覆盖 NAS 场景 |
| 架构师 | 本地目录 + SFTP（WebDAV 在 Phase 2） | WebDAV 服务端 PROPFIND 差异大（R-09 需实机验证），会污染首期"链路可用"的可证伪信号 |

**用户裁决**：环境含 NAS/WebDAV，**首期采纳 PM 方案（含 WebDAV）**。因此 Phase 1 验证点必须增加 WebDAV 实机兼容性测试（Nginx/WebDAV 服务 + 2 款常见 NAS 的 PROPFIND 差异记录），以消化架构师提出的风险 R-09。

### 5.2 feature flag 契约缺口 —— 已由用户拍板：配置文件灰度

架构师 Spec §5.2 / §11 定义了全局开关 `backup_transfer_enabled`（默认关闭，用于灰度与回滚），但 **§7 的 14 条命令契约里没有对应的前端开关命令**。设计师据此按"UI 只读提示、不做开关"处理，并诚实标注为契约缺口（§8 假设 4）。

**用户裁决**：保持配置文件灰度，**不加 UI 命令**。§7 契约维持 14 条不变，不以任何方式新增 `set_transfer_enabled`；回滚靠改 `destinations.json` 顶层 flag。契约缺口关闭。

### 5.3 无冲突项

- 凭证方案：PM 提 keyring 4.2.0 为最新版本，架构师决定保持已锁的 3.6.3 —— 非分歧，以已锁版本为准。
- suppaftp 续传 API：PM 标 `[MISSING]`，架构师已读 docs.rs 确认为 `resume_transfer(offset)` —— 缺口已补齐。
- 分期之外的阶段划分（Phase 2 FTPS/Dropbox、Phase 3 Google/OneDrive、Phase 4 SMB/百度、不排期夸克/个人阿里云盘）两份文档一致。

### 5.4 范围变更：远端目录按「年/月/日 + 软件」分层（用户新需求）

用户追加需求：远端备份文件可按「年/月/日」建文件夹，每天再按软件分。经弹卡澄清，**六个关键点已拍板**：

| # | 决策 | 取值 |
|---|------|------|
| 1 | 改哪一侧 | **只改远端目录**；本地备份目录零改动、旧数据零风险 |
| 2 | 软件粒度 | 日期下用「安装软件名称 + 版本」（人可读，如 `PostgreSQL-16.2`） |
| 3 | 旧数据 | 保留可读，不迁移、不动旧文件 |
| 4 | 配置方式 | 新增可配置预设；默认仍是 `<source_key>/<installed_id>/`，不破坏已有配置 |
| 5 | 时间基准 | 日期取**快照生成时间**（`SnapshotMeta.created_at`），重试/补传不漂移 |
| 6 | 本轮处理 | 现在补进设计稿，定稿后一起开分支实现 |

**落点**：全部收敛在已有的 `Destination.path_template` 机制（Spec §3.5 新增章节），不涉及 `backups_root` / manifest / 恢复 / 删除：
- 三预设：`null`（默认，旧配置零影响）／`"{yyyy}/{MM}/{dd}/{name_version}/"`（新需求）／自定义串
- 8 个模板变量：`{source_key}` `{installed_id}` `{name}` `{version}` `{name_version}` `{yyyy}` `{MM}` `{dd}`
- 关键区分：`{name}` 取 manager 的已装实例**显示名**，不是 `SnapshotMeta.name`（用户备注名）
- 文件名恒 `<snapshot_id>.zip`，模板只决定目录 → 不引入 zip-slip 面
- **无新增 Tauri 命令**，命令表维持 14 条；仅新增 2 个错误 key（`backupTransferSoftwareNotFound` / `backupTransferInvalidTemplate`）
- ADV：软件名含空格按路径安全清洗为连字符（用户示例「PostgreSQL 16.2」最终落盘为 `PostgreSQL-16.2`）；同 key 同版本多实例会共目录，但靠 snapshot_id 唯一不覆盖

---

## 6. 用户决策（2026-12-17 已拍板，设计稿据此修订）

| # | 决策点 | 用户选择 | 对设计稿的影响 |
|---|--------|----------|----------------|
| 1 | 第一阶段起步组合 | **本地目录 + SFTP + WebDAV**（采纳 PM 方案，用户环境含 NAS/WebDAV） | WebdavBackend 从 Phase 2 提到 Phase 1；Phase 2 改仅 FTPS |
| 2 | 网盘优先接哪家 | **先不接网盘，后续再扩展** | Phase 3 删掉具体网盘 adapter 落地承诺，保留注册表/cloud_provider 字段与 OAuth 设计预留 |
| 3 | 全局开关是否加 UI 命令 | **配置文件灰度**（不加 UI 命令） | §7 契约维持 14 条，不新增 `set_transfer_enabled`；UI 只读显示状态 |
| 4 | 界面落点 | **系统设置页新开一个 tab 配置**（否决独立路由页） | 目的地管理从 `/backup-destinations` 独立页改为 `/settings` 新 tab；**必须保留显式保存/测试连接按钮，目的地字段不进 AppSettings 与 400ms watch 依赖数组** |

> 决策 4 的技术背景：现有 `SettingsPage.vue` 无保存按钮（400ms watch 自动存）。目的地配置走独立 `destinations.json` + 显式命令，两者必须在同一页面里做出视觉区分，否则用户会混淆「改了自动存」与「需点保存」。

以下按默认处理、已在文档中固化，如不符合预期请在确认时说明：

- **远端"只传不删"**（PM §4.2 out-of-scope）：本期不做远端自动删除/保留策略，理由是远端删除不可逆、误删后果大于磁盘占用。
- **RPO ≤ 60min / RTO ≤ 30min**（架构师草案）：作为备份异地留存的默认目标，非硬性 SLA。
- **不接无官方 API 的网盘**（夸克、个人阿里云盘）：私有接口不稳定且可能违反服务条款。
- **不做端到端加密**：传输层已有 TLS，加密作为可插拔环节预留接口、不实现。

---

## 7. 设计定稿状态（2026-12-17）

- 三份文档已含范围变更并复核一致：Spec 969 行（§3.5 全章 + ADR-007）、UI 613 行（路径预设专节 + 24 UI key + 2 错误 key）、调研 193 行。
- 一致性复核：UI 下拉 value 与契约逐字节一致（默认 `null` / 按日期+软件 `"{yyyy}/{MM}/{dd}/{name_version}/"` / 自定义）、8 变量全覆盖、i18n 中英双份齐全、命令表仍 14 条。
- git：仍在 `dev`，只新增 `docs/backup-transfer/`，**未改源码、未开分支**。

## 8. 现状与下一步

1. Phase 1（本地目录 + SFTP + WebDAV + 路径分层）已按本设计实现，停在 `feature/backup-transfer` 分支（`cargo test --lib` 并行连跑 3 次全绿 + `npx vue-tsc --noEmit` 零错误）。
2. 实机项（真实 SFTP / WebDAV 靶机、Windows 凭据管理器、headless 降级）需在用户环境按 §0.5 手工验证。
3. 后续阶段：Phase 2 FTPS、Phase 3 SMB / 网盘预留；用户说「合并到 dev」才 merge 并即删分支（本地+双远程），按项目既有工作流。
