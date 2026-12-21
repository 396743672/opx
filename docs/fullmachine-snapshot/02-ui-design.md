# 02 · UI/UX 设计 — 整机快照与灾难还原（设置页增量区）

> 项目：opx（Tauri 2 + Rust `opx-core` + Vue 3） · 设计师：颜好看 · 日期：2026-12-21
> 状态：设计**定稿**（架构师 3 项契约修订已闭环，2026-12-21；Phase 3B 可据此实现）
> 本轮范围：**只写整机快照区，不重写其它文档、不改组件代码、不改 locales 文件**。
> 上游消费：架构师 `01-spec.md`（§4 命令契约 / §4.5 事件 / §4.7 i18n / §7 前端模型与 UI 分区 / §8 安全边界 / §2.3 + §3.3 needs_refill 与增量）；同项目既有 `docs/backup-transfer/03-ui-ux-design.md` 屏 E（本区的设计母版，风格与语义类完全继承）。
> 铁律：本文出现的每个字段、状态值、event 名、命令名都来自 `01-spec.md`。**前端不得自造字段**——`phase`/`percent` 只存在于 `fullmachine-progress` 事件，不属于 `FullMachineSnapshotMeta` 或 `FullMachineRestoreResult`；`needs_refill` 只存在于命令返回与 `fullmachine-completed` 事件。

---

## §0 知识库落地对账（读完必落地，逐条写明按哪条改了什么）

| 知识库 / 上游 | 落地条款 | 本文的具体改动 |
|---|---|---|
| `ui-judgment.md` §二 | 消息按"寿命"选形态；长寿命状态绑定比它活得久的宿主；失败时数据不消失；Toast 不做进度 | §3.5 完成横幅（needs_refill）挂 SettingsPage 根宿主（比 `v-if` 的 `BackupSyncTab` 活得久），不用 Toast；§4.2 失败保留已选目的地/包；§4.3 进度只用进度条 |
| `ui-judgment.md` §一.6 | 一个页面只有一种加载处理 | §4.3：列表一律 `.skeleton-list` 骨架，长任务用唯一进度条，无页面级裸 spinner |
| `ui-judgment.md` §一.1 / §六 | 先复用再新增；图标只从既有那一套取 | §7.1 全部复用 `BackupSyncTab.vue` 已有语义类与 `@iconify-json/mdi` 已生成图标，零新增 token、零新增组件 |
| `ui-judgment.md` §三 | 浮层三验（可关闭 / 视口内 / 不被裁） | §3.3/§3.4 目的地与整机包下拉沿用原生 `<select>`，无新增浮层，无 portal / 翻转问题 |
| `ui-acceptance.md` §三 | 每页 6 态（加载/空/错误/权限/超长/极值） | §3 逐屏给出 4 态 + needs_refill 完成态，§5.2 给出窄窗口/超长文案/极值（0 字节）处理 |
| `token-standard.md` §一/四 | 四层 Token、语义色四件套、每屏强调色 ≤2 处 | §7.1 复用 main.css 已有 token；info/warning/danger/success 四件套逐一列出；本区主按钮为唯一新增强调点 |
| `design-tells.md` §二/§三 | 单页 ≤2 签名特征、每个视觉决定一句理由、无 emoji / 无紫粉渐变 | §7.2 签名特征自查 0 条；全文图标均 `mdi:` 标识；主色/圆角/字重各给理由 |
| `01-spec.md` §7.3 / §4.5（修订后） | 落点在 `BackupSyncTab.vue` 的 `save-bar` 前；进度/完成事件驱动四态；事件=终态信号、命令返回=唯一业务数据源 | §2 落点；§3.1 区结构；§3.4 进度条；§4.1 状态机；§8.2 数据源口径 |
| `01-spec.md` §2.3 / §3.3 / §8.4 | needs_refill 就地长寿命横幅；增量 id 不自动恢复；部分成功不清空 | §3.5 完成横幅；§3.6 增量提示；§4.2 失败数据保留 |
| `03-ui-ux-design.md` 屏 E | 备份同步 tab 内新增区的母版：`.section-head`/`.dest-row`/`.kind-chip`/`.status-line`/骨架/进度条 | §3.1—§3.6 全量继承屏 E 的行结构与语气，整机区作为同 tab 内并列的一个 `<section>`，不新起视觉语言 |

---

## §1 设计主张与一处关键决定

### 1.1 一句话主张

> **这台机器的"最后一次完整样子"，以及把它取回来之后还差哪几把钥匙——一眼看清，一步到位。**

- 模式判定：**Operate**（运维工具），寄存器：**Product**（设计服务产品，标杆 Linear / Vercel / Stripe 的可信感），不是 Persuade，不写 hero、不写营销文案。
- 三轴刻度：`Variance=3`（工具界面可预测，不做非对称花活）/ `Motion=2`（仅功能性动效，150ms 收敛）/ `Density=6`（清单中等偏密，`divide-y` 分组而非一堆卡片）。
- 对标：屏 E「从远端恢复」区（同一 tab 的近邻，必须长得像一家人）+ 设置页紧凑行布局。

### 1.2 关键决定：完成横幅必须与 `BackupSyncTab` 解绑（不是化妆式换色）

- 依据：`SettingsPage.vue:623` 用 `v-if="activeTab === 'backupSync'"` 挂载 `BackupSyncTab`——**切到别的 tab 时整块组件卸载**。needs_refill 是"用户必须跳去 monitor/dns 填字段"的长寿命状态，若横幅画在 `BackupSyncTab` 内部，用户一跳转就再也看不到（ui-judgment §二·细节 1，`01-spec.md` §7.3 同款警告）。
- 做法：横幅状态用模块级单例 composable（照搬本仓库 `useConfirm` / `useToast` 的单例写法），宿主渲染在 **SettingsPage 根节点、`<CategoryTabs>` 之上**（该容器在设置页打开期间始终 mounted，比 `BackupSyncTab` 活得久）。横幅项点击时由 SettingsPage 把 `activeTab` 设为目标 tab（§3.5 映射）。
- 代价：需要在 SettingsPage 加一处宿主 + 一个 tab 跳转回调，横幅状态不随整机区列表刷新而清空。若要求"离开设置页仍可见"，把宿主换成 body `<Teleport>`（与 `ToastHost.vue` 同款），但本 MVP 不必——填字段的目标都在设置页内。

---

## §2 信息架构与落点

### 2.1 位置（不新建页面、不新建路由）

- 设置页 `/settings` →「备份同步」tab（`BackupSyncTab.vue`）。
- 在既有「从远端恢复」区（`BackupSyncTab.vue:89` 起的 `<section v-if="isDesktop" class="remote-restore">`）之后、`save-bar`（`:270`）之前，新增一个平级区：

```html
<section v-if="isDesktop" class="fullmachine-snapshot"> … </section>   <!-- 新增 -->
<div v-if="isDesktop" class="save-bar"> … </div>                        <!-- 既有，保持最后 -->
```

- 整区 `v-if="isDesktop"`（§4.6 桌面独占：四条命令在 Web 通道返回 409 `desktop_only`）；Web 用户不看到本区，不留一个点不动的死按钮。
- **不**加侧边栏入口、**不**加独立路由、**不**加独立对话框。与屏 E 一样，是 tab 内并列的一节。

### 2.2 区内结构（自上而下）

```
fullmachine-snapshot
├─ 区标题 + 说明                  fullmachineSectionTitle / SectionDesc
├─ 基线清单                       listFullmachineSnapshots()
│   ├─ 加载：.skeleton-list
│   ├─ 空：.empty-state             fullmachineNoSnapshot
│   └─ 行：.dest-row（id / 时间 / 大小 / 版本 / 根目录 / 脱敏字段数）
├─ 操作行（.status-line 风格的行内按钮组）
│   ├─ 创建整机基线  [主按钮]       fullmachineCreate / CreateHint
│   ├─ 上传到备份目的地            fullmachineUpload（选快照 + 多目的地）
│   └─ 下载并还原整机              fullmachineRestore / RestoreHint（常驻空目录说明）
├─ 进度条（仅长任务期间出现）      fullmachine-progress 事件
├─ 定时（可选，默认关闭）          get/setFullmachineSchedule
└─ 完成横幅（宿主在 SettingsPage 根，不在此 section 内）  §3.5
```

> 与 `save-bar` 的关系：整机区的"创建/上传/还原"是**立即执行命令**，不是设置字段，**不进 `dirtyIds`、不依赖全局 settings watch、不受 save-bar 的"未保存"心智影响**。这是本 tab 的第二套心智（命令 vs 配置），必须在按钮旁用 `fullmachineCreateHint` / `fullmachineRestoreHint` 的即时性文案说清，避免用户以为要再点"保存"。

---

## §3 关键界面逐区设计

### 3.1 区标题与基线清单

**区标题**：复用 `.section-head` / `.section-title`（15px / 500）/ `.section-desc`（12px），文案 `fullmachineSectionTitle` + `fullmachineSectionDesc`。**不加 eyebrow / 编号 / 彩色侧条**（design-tells 硬禁）。

**基线清单**（`listFullmachineSnapshots()` → `FullMachineSnapshotMeta[]`，字段严格取自 `01-spec.md` §7.1，不自造）：

| 展示位 | 来源字段 | 呈现（复用既有语义类） |
|---|---|---|
| 基线名称 / id | `name` ?? `id`；`id` 用 `.mono` 11px 作副行 | `.dest-title`：名称 13px `.tnum` 对齐；id 11px `.mono`，`title` 显示全量 |
| 创建时间 | `created_at` | `formatTime`；11px `.dest-meta`；无值显示「—」，不编造 |
| 大小 | `size_bytes` | `formatBytes`；`0` 显示「—」不谎报 0 B（对齐屏 E 纪律） |
| 版本 | `opx_version` | `.kind-chip` 标「OPX {version}」 |
| 包含根目录 | `included_roots` | `.dest-meta` 灰字列出 `apps / data / config / settings.json`（可读名，映射见 §6.3） |
| 脱敏字段数 | `redacted_fields` | `.kind-chip` 标「已移除 N 项密钥」——**只显示字段名数量，不显示字段值**（01-spec §8.2） |

- 空态：`.empty-state` + `fullmachineNoSnapshot`，附一句下一步（"点『创建整机基线』打包当前软件、数据与配置"）。
- 加载：`.skeleton-list` / `.skeleton-row`，形状对齐 `.dest-row`（徽标 + 两行文字），一个页面一种加载处理。
- 不展示 `sha256_hex`（用户无感，且属内部标识）——如需核对由远端恢复区承担。

### 3.2 上传：选快照 + 多目的地

- 入口：基线行内「上传到备份目的地」按钮（`fullmachineUpload`），或操作行统一按钮 + 快照下拉；两种都可，推荐**行内按钮**（上下文明确，少一次选择）。
- 交互：点后复用既有目的地列表（`destinations`，来自 `list_backup_destinations`）做**多选**（`dest_ids: Vec<String>`），沿用 `.dest-row` 行结构；`uploadFullmachineSnapshot(snapshotId, destIds)` 入队即返回 `Vec<TransferJob>`。
- 超 4GiB 且目的地为百度：`fullmachinePackageTooLarge` 就地提示（上传前失败，不静默、不半截，§5.3）； disabling 该目的地选项并在 `.kind-chip` 标提示色更清晰。
- 反馈：入队成功走全局 Toast（宿主 body，"已加入上传队列，可在『传输历史』查看"）——**瞬时结果**；进度不进 Toast（屏 E 决定一）。
- 上传 job 同时出现在既有传输历史（屏 C，`package_kind='fullmachine'`，`software_name='整机基线'`），用户可离开本区查看——不重复造进度 UI。

### 3.3 还原：原生下拉 + 二次确认

- 目的地下拉 + 整机包下拉：`listRemoteBackups` 结果按 `fullmachine/` 前缀过滤（§5.2）；`remote_key` 对前端不透明，仅作命令入参回传。沿用原生 `<select>`（`.field`），三选一并行排布，窄窗口折叠单列（§5.3）。
- **空目录常驻说明**：还原按钮旁常驻 `fullmachineRestoreHint`（"仅在全新的软件、数据、配置目录上还原，避免覆盖"），用 `.warn-banner`（warning 语义色，文字+图标双信号）常驻，不藏在 tooltip 里。
- **二次确认**：点还原先走 `confirmAsync(fullmachineRestoreHint, { danger: true })`（复用既有单例确认框，见 `useConfirm.ts`），确认后才调 `downloadAndRestoreFullmachine(destId, remoteKey)`。文案用 `fullmachineRestoreHint` 作对话框正文，不新造 key；`okText` 用既有 `confirm`。目的：把"避免覆盖"的后果在不可逆动作前再钉一次（§4.3 零写入是后端兜底，UI 是认知兜底）。

### 3.4 进度条：唯一进度形态

- 组件：复用 `BackupSyncTab.vue` 已有的 `.download-progress` / `.progress-line` / `.progress-track` / `.progress-fill`（4px 高、圆角 999、`--color-primary` 填充、150ms `width` 过渡），**零新增样式**。`role="progressbar"` + `aria-valuenow/min/max` 保留。
- 订阅：`listen('fullmachine-progress', cb)` / `listen('fullmachine-completed', cb)`（`@/utils/transport`）；错误串 `translateError` 兜底。事件名权威口径为 §4.5 / §7.2（§0.3/§0.7 旧名已由架构师修订，见 §8.1）。
- 阶段文案映射（`phase` → 专用 key，8 phase 一一对应，**不复用**备份传输的 `phaseUploading`/`backupTransferPhaseListing`/`phaseVerifying`/`phaseDone`——§4.7 硬约束）：

| phase | 文案 key | 中文 |
|---|---|---|
| `packing` | `fullmachinePhasePacking` | 打包中 |
| `uploading` | `fullmachinePhaseUploading` | 上传中 |
| `listing` | `fullmachinePhaseListing` | 读取远端列表 |
| `downloading` | `fullmachinePhaseDownloading` | 下载中 |
| `verifying_target` | `fullmachinePhaseVerifyingTarget` | 校验目标目录（语义＝校验本机目标是否空，非校验远端） |
| `extracting` | `fullmachinePhaseExtracting` | 解压中 |
| `landing` | `fullmachinePhaseLanding` | 写入本机 |
| `done` | `fullmachinePhaseDone` | 完成 |

- **进度宽度算法**（`bytes_total=0` 不谎报完成，team-lead 硬要求）：
  - `percent > 0 && bytes_total > 0` → 直接用 `percent`。
  - `bytes_total === 0`（打包/列举阶段总量未知）→ 按已处理字节对数推进：`min(95, f(bytes_done))`，例如 `f = 95 * log10(1 + bytes_done) / log10(1 + 4GiB)`；**封顶 95%**，绝不因总量 0 跳 100% 或除零。
  - 只有 `phase === 'done'` 或收到 `fullmachine-completed(Succeeded)` 终态信号才置 100%，随后进度条收起、回到 idle（数据渲染仍等命令返回，见 §3.5）。
- 进度条出现期间：三个操作按钮 `loading + 禁用`防连点；**不额外弹 Toast、不画取消按钮**（MVP 无 cancel 命令，§8.5 / ADR-F07）。
- 数字：`.progress-text` + `.tnum` + `formatBytes(bytes_done)`/`formatBytes(bytes_total)`，总量为 0 时只显示已处理量，不显示 "0 B 总量"。

### 3.5 完成横幅：needs_refill（本区最重要的非 happy path）

**宿主**：SettingsPage 根节点、`<CategoryTabs>` 之上（§1.2）。单例状态 `useFullmachineBanner`，由 `await downloadAndRestoreFullmachine()` 的命令返回 `FullMachineRestoreResult` 写入。**数据源口径（契约裁决 §4.5／本文 §8.2）**：`needs_refill` / `web_token_regenerated` / `applied_incrementals` 三字段的**唯一来源是命令返回值**；`fullmachine-completed` payload 已删除 `needs_refill?`，只作终态信号（status/operation/snapshot_id?/error_code?），不供数据。前端写法：`const result = await downloadAndRestoreFullmachine(...)` → 用 `result` 渲染横幅；若 completed 事件先到而命令未返回，先等命令返回再渲染（竞态以命令返回为准）。

**形态**：`.warn-banner` 语义的常驻横幅（warning 背景 12% + warning 文字，左侧 `mdi:alert-circle-outline`），不是 Toast、不自动消失、不随列表刷新清空。用户可手动关闭（右上角 `mdi:close`），但再次还原会重新出现。

**内容结构**：

```
[图标] 整机还原完成，以下 N 项需重新填写          ← fullmachineRefillBanner（{count}）
       • Webhook 加签密钥               [去填写]     ← kind=Webhook, item.label_i18n
       • Webhook 地址（含令牌）         [去填写]     ← kind=WebhookUrl（team-lead 追加脱敏项）
       • SMTP 账号与授权码             [去填写]     ← kind=Smtp
       • DDNS 密钥（阿里云）           [去填写]     ← kind=Ddns + item.provider=aliyun
       Web 访问令牌已更新，请用新令牌访问          ← fullmachineTokenUpdated（web_token_regenerated=true 时）
```

- 逐条渲染 `result.needs_refill: RefillItem[]`；形状以 team-lead 裁决为准（01-spec §2.3/§7.1，覆盖初稿 group/field/settings_tab）：`{ kind, label_i18n, provider? }`，`kind = Webhook | WebhookUrl | Smtp | Ddns`。**待填项必须醒目标注**——每条用 `.kind-chip` 提示色 + `mdi:alert-outline` 图标 + "去填写"按钮，避免用户以为"全好了"结果 DDNS/SMTP/webhook 静默失效（team-lead 明确要求）。
- 标签：用 `item.label_i18n` 直接 `$t(去掉 'i18n:' 前缀)`，**前端不硬编码 kind→文案映射**（文案由后端给的 label_i18n 决定）。`fullmachineRefillDdns` 含 `{provider}` 占位，`{provider}` 填 `item.provider`（cloudflare|aliyun|dnspod|huawei 的展示名映射见 §6.3），仅 `kind=Ddns` 有值。
- 跳转：**按 `item.kind` 直接映射到真实 tab**（无 `settings_tab` 字段，见 §6.3 映射表），点击设 `activeTab` 并滚到对应字段；横幅保留可见，便于边填边看。
- token 提示：`result.web_token_regenerated === true` 时显示 `fullmachineTokenUpdated`（§2.4）；不显示具体 token 值（01-spec §8.2 安全边界）。数据来自命令返回，不从事件取。
- **失败/部分成功也留痕**：`error_code` 非空时（如"基线已还原，增量需手动核对"，01-spec §8.4）横幅就地保留已落地信息，不用 Toast 承载；错误按 §4.2 分类。

### 3.6 增量提示（还原后）

- `result.applied_incrementals: Vec<String>`（§3.3，来自命令返回）：**不自动恢复**。在完成横幅内加一行 advisory（info 语义），文案 `fullmachineIncrementalsHint`（"另检测到 {count} 个增量备份，需在『备份/恢复』中手动还原"，架构师已补入 §4.7）；`{count}` 填 `applied_incrementals.length`，ID 用 `.mono` 列出（超 3 个折叠为"等 N 个"）。
- `applied_incrementals` 为空时不显示该行（无增量不制造噪音）。

### 3.7 定时（可选，默认关闭）

- 区内一个折叠/展开块，标题 `fullmachineScheduleTitle`、说明 `fullmachineScheduleDesc`（"默认关闭，仅手动创建；开启后按间隔自动生成"）——文案即"手动为主、可选定时"的口径，不复用通用 `scheduledBackup`。绑定 `getFullmachineSchedule()` / `setFullmachineSchedule()`（`FullMachineSchedule`，§6.1）。
- **UI 只暴露 2 个字段**（架构师危险点提醒：勿让文案 key 数量倒推 UI 字段）：`enabled`（`SwitchBtn`，标签 `fullmachineScheduleEnabled`，默认 false）、`interval_hours`（标签 `fullmachineScheduleInterval`，1..=720 输入，仅 enabled=true 时可编辑）。`keep_count`（默认 5）与 `dest_ids`（空=不自动上传）**本轮不露出**——前端读写时原样透传后端返回值，不置空、不改写；需要时再放高级折叠。**绝不因为新增了 4 个 schedule key 就给 UI 加 4 个字段**。
- 配置保存：与其他 schedule 类似显式保存（本区自身一个「保存定时设置」按钮），**不进全局 settings watch**；保存走 `setFullmachineSchedule`（完整 DTO 回传，含未露出的 `keep_count`/`dest_ids`）。
- 文案 key：`fullmachineScheduleTitle` / `Desc` / `Enabled` / `Interval`（架构师已补入 §4.7），中英双份由后端统一加，前端不写死中文。

---

## §4 交互细节与状态机

### 4.1 四态操作状态机（对齐 §7.3）

```
idle ──点创建──▶ creating ──fullmachine-completed(Create)──▶ idle
 │                  │  fullmachine-progress(phase=packing)
 │                  └──────────── 进度条（packing）
 ├──点上传──▶ uploading ──入队返回 TransferJob[]──▶ idle（Toast 瞬时确认）
 │                  │  fullmachine-progress(phase=uploading)
 │                  └──────────── 进度条 + 传输历史行
 └──点还原──▶ restoring ──await 命令返回 + completed 信号──▶ idle + 完成横幅
                    │  fullmachine-progress(phase=listing→downloading→verifying_target→extracting→landing→done)
                    └──────────── 唯一进度条
```

> **终态口径（§4.5 裁决）**：`await downloadAndRestoreFullmachine()` 的命令返回是唯一业务数据源，`fullmachine-completed` 只把状态从 `restoring` 切回 `idle`。竞态时以命令返回为准：先 await 拿 `result` 渲染横幅，再切 idle；不得从事件读 `needs_refill`（事件 payload 已无该字段）。

| 态 | 触发 | UI 表现 |
|---|---|---|
| `idle` | 初始 / 命令完成 | 基线列表 + 创建/上传/还原按钮可用；完成横幅（若有）在 SettingsPage 根保留 |
| `creating` | 点创建 | 进度条（`packing`，总量 0 时对数推进封顶 95%），三按钮禁用 |
| `uploading` | 点上传 | 进度条（`uploading`）+ 传输历史行，三按钮禁用；入队返回后进 idle |
| `restoring` | 确认还原 | 进度条（六阶段），三按钮禁用；结束后显示完成横幅 |
| 终态（成功） | 命令 `await` 返回 `FullMachineRestoreResult` + `fullmachine-completed(Succeeded)` 信号 | 用**命令返回值**写 needs_refill / token / 增量到单例横幅；completed 信号只切回 idle；竞态以命令返回为准；进度条置 100% 后收起 |
| 终态（失败） | 命令 `Err` 或 `fullmachine-completed(Failed)` 信号 | 就地错误提示（§4.2），保留已选目的地/包，回 idle |

### 4.2 错误文案显示规则（就地 + 保留数据）

- 命令错误串 `i18n:fullmachine<Xxx>` → `translateError` 转中文，就地 `.error-state` 显示；**不清空已选目的地/整机包/已填定时值**。
- 错误 key 映射见 §6.1；按重试边界（01-spec §8.4）决定是否显示「重试」：`Unreachable`/`Timeout` 给重试（指数退避 ≤3 次由业务层），`TargetNotEmpty`/`ZipInvalid`/`PackageTooLarge`/`IntegrityMismatch`/`InvalidPath`/`VersionMismatch` 不给重试，并给可操作下一步（如 TargetNotEmpty → "请在全新环境操作"）。
- 中文短提示（≤2 句）句末省略"。"；长错误串 `overflow-wrap: anywhere`，不撑破行。

### 4.3 加载形态（一个页面一种加载处理）

| 场景 | 形态 |
|---|---|
| 基线列表加载 | `.skeleton-list` / `.skeleton-row`，形状对齐 `.dest-row` |
| 远端整机包下拉加载 | 选目的地后 `.skeleton-list` 骨架（复用屏 E） |
| 创建/上传/还原长任务 | 进度条为**唯一**进度形态，主按钮 loading + 禁用防连点；不额外 Toast、不画取消 |
| 页面级 | 无裸 spinner |

### 4.4 反馈形态速查（按消息寿命，ui-judgment §二）

| 动作 | 形态 | 宿主 |
|---|---|---|
| 创建完成 / 还原完成 | 完成横幅（长寿命） | SettingsPage 根单例（§1.2） |
| 上传入队 | 全局 Toast（瞬时） | body 覆盖层（ToastHost） |
| 保存定时设置 | 全局 Toast（瞬时） | body 覆盖层 |
| 进度 | 就地进度条 | 本区，不进 Toast |
| 失败原因 | 就地 `.error-state` + 保留数据 | 本区 / 完成横幅（部分成功） |

---

## §5 可访问性与响应式

### 5.1 键盘与焦点

- Tab 顺序：区标题 → 基线列表（行内按钮）→ 创建 → 上传 → 还原 → 定时。原生 `<select>` / `<button>` 天然可达。
- `:focus-visible` 用全局 2px ring（既有，不新增）；完成横幅项「去填写」为真实 `<button>`，键盘可达，点击后焦点移到目标 tab 的首个字段。
- 进度条 `role="progressbar"` + `aria-valuenow`；阶段文案文本同步更新，屏幕阅读器可读。
- 二次确认走 `ConfirmDialog`（已有 `Teleport to=body` + 焦点管理），不破坏焦点链。

### 5.2 对比度与双主题

- 全部文字/背景组合走既有 token，light/dark 双主题由 main.css 保证；warning 语义文字 `var(--color-warning)` 在两主题下均 ≥4.5:1。
- `.kind-chip` 用 `color-mix(in oklch, ... 12%, transparent)` 派生，不写死 hex；dimmed 色只用于装饰，不用于文字（ui-judgment §一.2）。
- 超长文案：基线名称/根目录列表 `overflow-wrap: anywhere` + `.dest-meta` 换行；窄窗口操作区左对齐（屏 E 已有的 `@container` 规则）。

### 5.3 触控与窄窗口

- 按钮沿用 `.btn` 既有尺寸（≥44px 命中区由全局保证）；下拉 `<select>` 高 32px（既有 `.field`，与屏 E 一致，桌面工具非移动端）。
- 三下拉 `.restore-selects` 已在屏 E 的 `@container (max-width: 760px)` 下折叠为单列，整机区复用同容器规则，无横向滚动。
- 整机区 `v-if="isDesktop"`，移动端不渲染，无移动端专项（本功能桌面独占）。验收宽度以 1024 / 1280 / 1440 为主，窄窗口 760 断点验证折叠。

---

## §6 文案规范与 i18n key 清单

> 本节只**登记 key 与使用场景**，中英双份由后端统一加（§4.7：`zh-CN.ts` / `en-US.ts` 双份同改）；本文**不改 locales 文件**。§4.7 修订后共 **33 个 key**（原 23 + 架构师补齐 9：4 phase + 1 增量 + 4 定时 + team-lead 追加 1 个 WebhookUrl 待填项），逐一确认用途如下。

### 6.1 §4.7 全部 33 key 的使用场景确认

| key | 中文文案（示例） | 使用场景（本文位置） | 确认 |
|---|---|---|---|
| `fullmachineSectionTitle` | 整机快照与灾难还原 | §3.1 区标题 | 是 |
| `fullmachineSectionDesc` | 打包软件、数据、配置为一键还原的整机基线 | §3.1 区说明 | 是 |
| `fullmachineCreate` | 创建整机基线 | §3.1/§3.2 主按钮 | 是 |
| `fullmachineCreateHint` | 打包当前软件、数据与配置；密钥会自动移除 | 创建按钮旁说明 | 是 |
| `fullmachineUpload` | 上传到备份目的地 | §3.2 上传按钮 | 是 |
| `fullmachineRestore` | 下载并还原整机 | §3.3 还原按钮 | 是 |
| `fullmachineRestoreHint` | 仅在全新的软件、数据、配置目录上还原，避免覆盖 | §3.3 常驻说明 + 二次确认正文 | 是 |
| `fullmachineNoSnapshot` | 暂无整机基线 | §3.1 空态 | 是 |
| `fullmachineTargetNotEmpty` | 目标目录非空，无法还原；请在全新环境操作 | §4.2 `TargetNotEmpty` 错误 | 是 |
| `fullmachineZipInvalid` | 整机包损坏或包含非法路径，无法还原 | §4.2 `ZipInvalid` 错误 | 是 |
| `fullmachinePackageTooLarge` | 整机包超过该网盘单文件上限，请改用其他目的地 | §3.2 百度超 4GiB | 是 |
| `fullmachineEmptySnapshot` | 未找到可打包的软件或数据，未创建基线 | §4.2 `EmptySnapshot` 错误 | 是 |
| `fullmachineVersionMismatch` | 基线来自不同版本的 OPX，还原可能不兼容 | §4.2 `VersionMismatch` 错误 | 是 |
| `fullmachineSnapshotNotFound` | 找不到该整机基线 | §4.2 `SnapshotNotFound` 错误 | 是 |
| `fullmachineRefillBanner` | 整机还原完成，以下 {count} 项需重新填写 | §3.5 完成横幅标题 | 是 |
| `fullmachineRefillWebhook` | Webhook 加签密钥 | §3.5 `label_i18n` 项（kind=Webhook，alert_webhook_secret） | 是 |
| `fullmachineRefillWebhookUrl` | Webhook 地址（含令牌） | §3.5 `label_i18n` 项（kind=WebhookUrl，alert_webhook_url，team-lead 追加） | 是 |
| `fullmachineRefillSmtp` | SMTP 账号与授权码 | §3.5 `label_i18n` 项 | 是 |
| `fullmachineRefillDdns` | DDNS 密钥（{provider}） | §3.5 `label_i18n` 项（4 种 provider） | 是 |
| `fullmachineTokenUpdated` | Web 访问令牌已更新，请用新令牌访问 | §3.5 `web_token_regenerated` 提示 | 是 |
| `fullmachineIncrementalsHint` | 另检测到 {count} 个增量备份，需在「备份/恢复」中手动还原 | §3.6 `applied_incrementals` 提示（架构师补齐） | 是 |
| `fullmachineScheduleTitle` | 定时生成整机基线（可选） | §3.7 定时块标题（架构师补齐） | 是 |
| `fullmachineScheduleDesc` | 默认关闭，仅手动创建；开启后按间隔自动生成 | §3.7 定时块说明（架构师补齐） | 是 |
| `fullmachineScheduleEnabled` | 启用定时生成 | §3.7 `enabled` 开关标签（架构师补齐） | 是 |
| `fullmachineScheduleInterval` | 每 {hours} 小时生成一次 | §3.7 `interval_hours` 标签（架构师补齐） | 是 |
| `fullmachinePhasePacking` | 打包中 | §3.4 `packing` 阶段 | 是 |
| `fullmachinePhaseUploading` | 上传中 | §3.4 `uploading` 阶段（架构师补齐） | 是 |
| `fullmachinePhaseListing` | 读取远端列表 | §3.4 `listing` 阶段（架构师补齐） | 是 |
| `fullmachinePhaseDownloading` | 下载中 | §3.4 `downloading` 阶段 | 是 |
| `fullmachinePhaseVerifyingTarget` | 校验目标目录 | §3.4 `verifying_target` 阶段（架构师补齐；语义＝校验本机目标是否空） | 是 |
| `fullmachinePhaseExtracting` | 解压中 | §3.4 `extracting` 阶段 | 是 |
| `fullmachinePhaseLanding` | 写入本机 | §3.4 `landing` 阶段 | 是 |
| `fullmachinePhaseDone` | 完成 | §3.4 `done` 阶段（架构师补齐） | 是 |

### 6.2 阶段文案映射（8 phase ↔ 8 专用 key，零复用）

- §4.7 硬约束：8 个 phase 一一对应 `fullmachinePhase*` 专用 key，**前端不复用** `phaseUploading` / `backupTransferPhaseListing` / `phaseVerifying` / `phaseDone`。
- 理由：`verifying_target` 语义是"校验本机目标目录"，与备份传输的"校验远端"不同，混用会误导文案。8 个 key 架构师已全部补齐，映射表见 §3.4。

### 6.3 `kind` → tab 跳转 / provider 映射（关键，防跳错 tab）

- `RefillItem` 形状以 team-lead 裁决为准（01-spec §2.3/§7.1，覆盖初稿 group/field/settings_tab）：只有 `{ kind, label_i18n, provider? }`，**没有 `settings_tab` 字段**。跳转改为按 `item.kind` 直接映射。实际 `SettingsPage` 的 tab key 是 `general | monitor | dns | security | backupSync`（`SettingsPage.vue:655`）：

| `item.kind` | 实际 tab key | 对应字段 / 依据 |
|---|---|---|
| `Webhook` | `monitor` | 加签 secret `alert_webhook_secret`，在 `monitor` tab 的"告警通知"区（`SettingsPage.vue:239-268`） |
| `WebhookUrl` | `monitor` | webhook 地址 `alert_webhook_url`（team-lead 追加脱敏项，URL 内嵌 query token），同在"告警通知"区 |
| `Smtp` | `monitor` | SMTP 账号+授权码，在 `monitor` tab 的"告警通知"区（`SettingsPage.vue:273-321`） |
| `Ddns` | `dns` | 某厂商密钥，在 `dns` tab 的 DDNS 区（`SettingsPage.vue:336-353`） |

- 点击"去填写"：设 `activeTab` 为上表 tab key 并滚到对应字段；横幅保留可见，便于边填边看。**前端不硬编码 kind→文案映射**（文案由 `label_i18n` 决定），但 kind→tab 是 UI 侧固定映射（上表）。
- `fullmachineRefillDdns` 的 `{provider}` 填 `item.provider` 展示名：`cloudflare`→Cloudflare、`aliyun`→阿里云、`dnspod`→DNSPod、`huawei`→华为云；仅 `kind=Ddns` 时 provider 有值。若既有 DDNS provider 文案 key 存在则复用，不写死中文。
- `included_roots` 展示名映射：`apps`→软件、`data`→数据、`config`→配置、`settings.json`→全局设置（仅展示友好名，不参与命令）。

### 6.4 文案纪律

- 真实中文、无占位符；界面文案不出现术语（"打包"可，"流式分片"不可）；句末短提示无"。"；数字用 `.tnum`/`.mono`。

---

## §7 设计令牌映射（复用优先，零新增）

### 7.1 复用清单（全部来自 `BackupSyncTab.vue` scoped 样式 + `src/styles/main.css`）

| 类别 | 复用的令牌/组件 | 用途 |
|---|---|---|
| 主色 | `var(--color-primary)`（蓝宝石） | 主按钮、进度条填充；本区仅创建按钮 1 处强调 |
| 中性 | `--color-background` / `--color-card` / `--color-muted` / `--color-border` / `--color-foreground` / `--color-muted-foreground` | 页面底、区面、进度轨、发丝描边、主/次文字 |
| 语义四件套 | `--color-info` / `--color-warning` / `--color-success` / `--color-destructive`（各带 `-foreground`） | warning=空目录说明/needs_refill 横幅；info=增量提示；success=完成；danger=失败 |
| 圆角 | `--radius-sm/md/lg/xl`（0.375/0.5/0.75/1rem） | 徽标 sm、按钮/输入 md、行面板 lg、弹层 xl |
| 阴影 | `--shadow-card` / `--shadow-elevated` / `--shadow-popover` | 行/面板用 card，浮层用 popover；浮起用阴影则不叠 1px 描边（ui-judgment 高度二选一） |
| 字体 | `--font-sans` / `--font-mono` | 正文 + 快照 id、字节数、版本等标识 |
| 数字 | `.tnum` / `.mono` | 字节数、百分比、时间对齐 |
| 组件 | `.btn` / `.btn.primary` / `.btn-sm` / `.section-head` / `.section-title` / `.section-desc` / `.dest-row` / `.dest-title` / `.dest-meta` / `.kind-chip` / `.status-line` / `.warn-banner` / `.error-state` / `.empty-state` / `.skeleton-list` / `.skeleton-row` / `.download-progress` / `.progress-line` / `.progress-track` / `.progress-fill` / `SwitchBtn` / `Icon` | 全量复用，零新增 scoped 副本（scoped 副本会带 `[data-v-*]` 覆盖全局，见 main.css 注释） |
| 交互 | 全局 `:focus-visible`、全局 `@media (prefers-reduced-motion: reduce)` | 焦点可见、动效降级，均已有 |
| 图标 | `@iconify-json/mdi` 已生成子集：`mdi:alert-circle-outline` / `mdi:alert-outline` / `mdi:close` / `mdi:cloud-upload-outline` / `mdi:backup-restore` / `mdi:download` / `mdi:refresh` / `mdi:check-circle` | 只用已生成图标；新增须跑 `node scripts/gen-icons.mjs`；**禁 emoji**。16px 行内 / 20px 按钮内 |

**四组刻度（写死，前端无需再问 px，与屏 E 完全一致）**：

| 组 | 值 | 说明 |
|---|---|---|
| 间距 | `4 / 8 / 12 / 16 / 20 / 24 / 32` | padding/margin/gap 只用这些；沿用 `px-5`(20)/`py-3`(12)/`gap-4`(16) |
| 字号 | `11 / 12 / 13 / 15 / 20`（≤5 档） | 11=徽标/元信息，12=次要说明，13=正文基准，15=区块标题，20=页面标题 |
| 圆角 | `sm(6) / md(8) / lg(12) / xl(16)` | 按 §7.1 角色表取，不出现 10/14/18/24 孤立值 |
| 容器宽 | 全站设置页 `max-w-2xl(672px)`，本区不另开宽容器 | 与相邻 tab/区共享左沿，切换不跳变；例外：完成横幅在 SettingsPage 根，宽度同容器 |

**语义色四件套（背景 8–12% 透明 + 文字深一档，`color-mix` 派生，不写死 hex）**：

| 语义 | 背景 | 文字 | 场景 |
|---|---|---|---|
| info | `color-mix(in oklch, var(--color-info) 10%, transparent)` | `var(--color-info)` | 增量提示 |
| warning | `color-mix(in oklch, var(--color-warning) 12%, transparent)` | `var(--color-warning)` | 空目录说明、needs_refill 横幅 |
| danger | `color-mix(in oklch, var(--color-destructive) 10%, transparent)` | `var(--color-destructive)` | 失败、二次确认 |
| success | `color-mix(in oklch, var(--color-success) 10%, transparent)` | `var(--color-success)` | 完成 |

**关键视觉决定的理由（design-tells §三·规则二）**：
- 主色用蓝宝石：`--color-primary` 是 opx 既有品牌 token，不是默认 tailwind blue；不引入第二强调色，故不用渐变。
- 进度条复用既有细条：与屏 E 下载进度同形，用户无需学第二套进度语言。
- 字重不新增 600/700：层级靠 13/15/20 字号 + `foreground`/`muted-foreground` 色深，与设置页一致。

### 7.2 新增 token 提案

**无。** 完全复用既有令牌。若实现期发现缺口，先回本文登记理由再改 main.css，禁止组件内写裸 hex。

**签名特征自查（design-tells §二，≤2）**：命中 **0** 条——无 emoji 图标、无紫粉渐变、无渐变文字、无居中 hero+三卡、无 rounded-2xl、无 eyebrow 标签、无编号 section、无静止阴影/发光；全部图标为 `mdi:` 文本标识。

---

## §8 决策状态与契约不一致登记

### 8.1 契约不一致登记（3 项，均已由架构师修订闭环）

> 本节保留登记记录（供追溯）。初稿发现 3 项契约不一致 + 后续 1 项 team-lead 形状裁决，均已核实并修订 `01-spec.md`（现 805 行），本文已按修订后口径定稿。

| # | 初稿问题 | 裁决 / 修订 | 本文落地 |
|---|---|---|---|
| 1 | §0.3/§0.7 写 `fullmachine-restore-progress`，权威 §4.5/§7.2 是 `fullmachine-progress` | 架构师确认笔误，全文更正为 `fullmachine-progress` + `fullmachine-completed`，全文 0 残留 | §3.4 订阅统一用权威名 |
| 2 | `fullmachine-completed` payload 带 `needs_refill?`，与命令返回形成两个事实源 | 架构师裁决 payload **删掉 `needs_refill?`**，只含 {status, operation, snapshot_id?, error_code?}；"事件=终态信号，命令返回=唯一业务数据源" | §3.5/§4.1 以命令返回为唯一数据源 |
| 3 | §4.7 仅 4 phase key、无定时/增量 key | 架构师补齐至 33 key（8 phase 专用 + 4 定时 + 1 增量 + 1 WebhookUrl），硬约束不复用旧 key | §6.1 33 key 全登记、§6.2 零复用 |
| 4 | 初稿 `RefillItem` 为 group/field/settings_tab，且 `alert_webhook_url` 曾列为保留字段 | team-lead 裁决：形状改为 `{ kind, label_i18n, provider? }`（kind=Webhook/WebhookUrl/Smtp/Ddns），webhook URL 一并脱敏；`settings_tab` 字段取消，跳转改按 kind 映射 | §3.5 横幅按 kind 渲染；§6.3 改为 kind→tab 映射；无 settings_tab |

### 8.2 数据源口径（契约定稿，前后端必须遵守）

- **唯一业务数据源**：`needs_refill` / `web_token_regenerated` / `applied_incrementals` 三字段只从 `await downloadAndRestoreFullmachine()` 的返回值 `FullMachineRestoreResult` 读取，**不得从 `fullmachine-completed` 事件取**（payload 已无这些字段）。
- **事件职责**：`fullmachine-completed` 只把四态从 `restoring` 切回 `idle`（状态信号），不供数据。
- **竞态处理**：completed 事件先到而命令未返回时，先等命令返回再渲染横幅；二者不一致以命令返回为准（§4.5 裁决）。
- 理由：命令是 `await` 完成的，返回即完整结果；payload 再带一份违反 contract-prose「事实单一家」、易漂移。

### 8.3 定稿确认项（无需再等二次确认）

- 架构师已明确"按上述口径定稿即可"，本文即为定稿：以 §4.5 为准、33 key 全专用、命令返回为唯一数据源、定时 UI 只露 2 字段。
- 危险点已纳入：定时块**只有 `enabled` + `interval_hours` 露出**，`keep_count`/`dest_ids` 原样透传不露出，不让文案 key 数量倒推 UI 字段（§3.7）。

### 8.4 已确认项（用户拍板 / 契约硬约束）

- 全量 app_root 打包（排除缓存、含配置）、密钥脱敏、仅空目录还原、复用 5 目的地分片上传、手动为主 + 定时可选、一次全量基线 + 后续增量不自动恢复——均按 `01-spec.md` §0.1 落地，UI 不做范围外功能。
- 桌面独占（`v-if="isDesktop"`）、无 cancel 按钮、无下载续传、脱敏值不进任何 UI（只显示字段名数量）。

---

## §9 交付对账（本设计对齐的上游条目）

| 上游条目 | 本文落地 |
|---|---|
| `01-spec.md` §7.3 落点 + 四态 | §2 落点（`save-bar` 前新增 section）；§4.1 四态状态机 |
| `01-spec.md` §4.5 事件契约 | §3.4 进度条订阅 `fullmachine-progress` / `fullmachine-completed`；§8.1 名字不一致已闭环 |
| `01-spec.md` §4.7 i18n 33 key（修订后） | §6.1 逐 key 确认使用场景；§6.2 零复用；§8.1 缺口已闭环 |
| `01-spec.md` §2.3 needs_refill | §3.5 长寿命完成横幅 + 醒目标注 + tab 跳转映射（§6.3） |
| `01-spec.md` §2.4 web token | §3.5 `fullmachineTokenUpdated` 提示，不显示 token 值 |
| `01-spec.md` §3.3 增量不自动恢复 | §3.6 advisory 行 + 手动核对引导 |
| `01-spec.md` §4.3 空目录校验 | §3.3 常驻说明 + 二次确认（UI 认知兜底，后端零写入为硬兜底） |
| `01-spec.md` §5 上传复用 | §3.2 多目的地 + 传输历史复用 + 百度 4GiB 前置提示 |
| `01-spec.md` §6 定时 | §3.7 可选定时块（默认关闭） |
| `01-spec.md` §8 安全边界 | §3.1 只显示脱敏字段数不显示值；§4.2 错误脱敏；§8.4 无取消/无续传 |
| `03-ui-ux-design.md` 屏 E 风格 | §0/§3/§7 全量继承：语义类、四组刻度、语义色四件套、反馈形态速查、零新增 token |

> 交接：本文 + `01-spec.md` 交前端（Phase 3B）。前端实现时若发现需要新语义类/新 key，先回本文登记，不得在组件内自造 scoped 副本或写死中文。
