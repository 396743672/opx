# 04 · 信息架构与 UI 修复设计 — 备份目的地独立 tab + 整机多选 + 远端恢复可读性

> 项目：opx（Tauri 2 + Rust `opx-core` + Vue 3） · 设计师：颜好看 · 日期：2026-12-21
> 状态：**设计定稿 · 已与架构师 `03-ia-fix-spec.md`（§2.4 四条裁决，2026-12-21）逐字对齐**，Phase 3B 可据此实现。
> 范围：**只写信息架构与界面契约，不改组件代码、不改 locales 文件、不改后端**。
> 上游消费：用户 4 个原话问题 + 3 项拍板决策（§0.1）；`03-ia-fix-spec.md`（字段形状 / tab key / 组件名 / i18n key 清单 / 多选 DOM 结构——**契约以 03 为准**）；既有 `02-ui-design.md`（整机区母版）、`docs/backup-transfer/03-ui-ux-design.md` 屏 E（远端恢复母版）。
> 下游：前端（Phase 3B 重构 `SettingsPage.vue` / 新建 `BackupDestinationsTab.vue` / 瘦身 `BackupSyncTab.vue` / 修 `FullmachineTab.vue`）。
> 铁律：**零新增设计令牌、零新增设计语言**。所有颜色/间距/圆角/字号/语义类来自既有 `main.css` token 与既有语义类（§10）；不新起配色、不新增图标库、禁 emoji。**本文与 03 冲突时以 03 为准**（03 钉字段名 / key 名 / DOM 结构；本文钉视觉值 / 交互提示 / 四态）。

---

## §0 问题 → 设计动作对账

### 0.1 用户 4 个问题与 3 项拍板决策的落点

| # | 用户原话 | 根因（已核实现状） | 本设计的落点 |
|---|---|---|---|
| 1 | 「这个显示有问题」 | `FullmachineTab.vue:380` 用原生 `<select multiple size="2">`：窄列（3 列网格 ~200px）里选中项深灰、无复选标记、挤成一团，看不出选了什么 | §5：换成 **checkbox 列表**（整行可点、勾号 + 主色边框 + 主色浅底三重可辨），空态指向「备份目的地」tab，任务中禁用 |
| 2 | 「备份目标设置在这里我觉得有问题」 | 目的地管理（增删改/凭证/测试/自动上传/传输策略/save-bar）全在 `BackupSyncTab.vue`，但整机备份也用同一套目的地 | §2 + §3：抽出第 7 个 tab「**备份目的地**」，目的地管理整体迁入；「备份同步」改名「**软件备份**」 |
| 3 | 「备份恢复看不出是哪个软件备份，就无法选择恢复到哪个实例」 | ① 远端行主行只有 `filename`；②「选择远端备份」下拉与下方列表重复且只给文件名；③「恢复到实例」下拉与选中行无关联，全手选 | §4 + §6：行主行改为「**软件显示名 版本**」+ 三态来源徽标；去掉重复的中间下拉；选中行**自动匹配**已装实例（同 `source_key` + 同版本），版本不同给提示 |
| 4 | 「备份目的地是整机备份、软件备份同时都用的，是否可以提取公共设置」 | 目的地数据/UI 与两个备份入口耦合在同一 tab | §2.2 职责边界表 + §3 数据归属：目的地配置单一归属「备份目的地」tab；「软件备份」「整机备份」只**只读引用** `listDestinations()`，不再各自带保存心智 |

### 0.2 用户拍板 3 项（不可改，本设计照此落地）

1. **独立「备份目的地」tab**（设置页 tab 数 6→7）：目的地列表 / 凭证 / 测试连接 / 编辑删除 / 传输策略 / 自动上传开关 / 保存栏全部集中在此。
2. **「从远端恢复」留在「软件备份」tab**（原「备份同步」改名）；「整机备份」tab 独立只做整机快照。
3. **远端备份列表读 sidecar 显示软件信息 + 自动匹配已装实例**（旧备份无 sidecar 走手动补录）。

### 0.3 知识库落地对账

| 知识库 / 上游 | 落地条款 | 本文的具体改动 |
|---|---|---|
| `03-ia-fix-spec.md` §2.4（裁决 A1–A4） | 字段形状 / tab key / 样式清理口径 | §2.1 key=`backupDestinations`；§3 组件 `BackupDestinationsTab.vue`；§6 `manifest` 嵌套 + `softwareLabel()`；§10.3 不抽全局 css、只抽 `destinationKind.ts` |
| `03-ia-fix-spec.md` §3.1/§3.2 | 多选 DOM 结构与类名、数值下限 | §5.1 逐字采用 `fieldset.fm-dest-picker > legend.field-label + div.fm-dest-options > label.fm-dest-option`；数值按四组刻度落定（§5.1 样式表） |
| `03-ia-fix-spec.md` §4.1–§4.5 | 行渲染、列表隔离、自动匹配、`watch` 保护 | §6 全节按 03 重写；`@change` 方案作废，改 `watch(() => restoreRemoteKey)` |
| `03-ia-fix-spec.md` §5 | i18n 清单（16 新 + 2 改值 + 复用表） | §9 逐条对齐；本文不另造 key |
| `ui-judgment.md` §一.1 / §六 | 先复用再新增；图标只从既有那一套取 | §10 全部复用既有 token 与语义类；新图标只有 1 个 `mdi:folder-network-outline`（同一套 mdi，跑 `gen-icons.mjs`） |
| `ui-judgment.md` §二 | 消息按寿命选形态；失败时数据不消失；Toast 不做进度 | §3.4 / §7：目的地保存成功走 Toast（瞬时），凭证降级走常驻 `warn-banner`（长寿命）；保存失败保留未保存项；进度只在进度条 |
| `ui-judgment.md` §一.6 | 一个页面只有一种加载处理 | §3.3 / §4.4 / §6.4：列表一律 `.skeleton-list` 骨架，无页面级裸 spinner |
| `ui-judgment.md` §三 | 浮层三验（可关闭 / 视口内 / 不被裁） | §7 浮层清单：本轮**零新增浮层**（checkbox 列表、提示行都在文档流内，无 portal / 翻转问题） |
| `ui-acceptance.md` §三 | 每页 6 态（加载/空/错误/权限/超长/极值） | §3.3、§4.4、§6.4 逐 tab 给四态 + 成功态；§8.3 给超长名/大量目的地/极值 |
| `token-standard.md` §一/四 | 四层 Token、语义色四件套、每屏强调色 ≤2 处 | §10 四组刻度 + 语义色四件套写死；每 tab 主按钮唯一 |
| `design-tells.md` §二/§三 | 单页 ≤2 签名特征、每个视觉决定一句理由、无 emoji / 无紫粉渐变 | §11 签名特征自查 0 条；三个视觉决定各一句理由（§11.2） |
| `02-ui-design.md` §3 / §7 | 整机区母版：`.dest-row`/`.kind-chip`/`.skeleton-list`/`progress-*` 与四组刻度 | §5 在母版上只改「多选控件 + 两处 label + 脱敏 chip 文案」，其余原样 |
| `03-ui-ux-design.md` 屏 E / §4.8 | 远端恢复区母版 + 「同一设置页两套保存心智」硬约束 | §4 保留屏 E 的行结构与四态；§3.2 把保存心智**收拢到目的地 tab 一处** |

---

## §1 设计主张与三轴刻度

### 1.1 一句话主张

> **先有存放的地方，再有软件备份和整机备份——三件事各占一个 tab，谁也别替谁保存。**

- 模式：**Operate**（运维工具）；寄存器：**Product**（设计服务产品，标杆 Linear / Vercel / Stripe 的可信感）。不写 hero、不写营销文案。
- 三轴刻度：`Variance=3`（设置页可预测）/ `Motion=2`（仅功能性 150ms）/ `Density=6`（清单中等偏密，`divide-y` 分组）。
- 对标：本设置页既有 `backupSync` tab 与 `02-ui-design.md` 整机区——**同一页面的三个兄弟 tab 必须长得像一家人**。

### 1.2 一处关键决定：目的地配置只有一个家

- 现状：目的地列表 + 凭证 + 测试 + 策略 + 保存栏都在 `BackupSyncTab.vue`，整机 tab 自己再 `listDestinations()` 一份。同一份 `destinations.json` 有两个入口、两套保存心智。
- 做法：**目的地配置（写）只存在于「备份目的地」tab**；「软件备份」「整机备份」只做**只读消费**（下拉/多选引用 `listDestinations()` 的结果）。
- 代价：在目的地 tab 改完后，另两 tab 要切过去才刷新——可接受：三个 tab 都是 `v-if` 挂载（`SettingsPage.vue:626-628`），切 tab 即重新 `onMounted` 拉取，**不引入全局 store**（与 03 §2.5 一致）。

---

## §2 七个 tab 的信息架构

### 2.1 tab 清单（顺序即阅读顺序，与 `03-ia-fix-spec.md` §2.1 逐字一致）

| # | tab key（URL `?tab=`） | 标签 key | 中文 | 英文 | icon | 组件 |
|---|---|---|---|---|---|---|
| 1 | `general` | `settingsTabGeneral` | 通用 | General | `mdi:tune` | `SettingsPage.vue` 内联 |
| 2 | `monitor` | `settingsTabMonitor` | 监控与告警 | Monitor & alerts | `mdi:bell-outline` | 内联 |
| 3 | `dns` | `settingsTabDdns` | 动态域名 | Dynamic DNS | `mdi:dns-outline` | 内联 |
| 4 | `security` | `settingsTabSecurity` | 安全 | Security | `mdi:shield-lock-outline` | 内联 |
| 5 | **`backupDestinations`** | `backupDestinations`（复用既有 key） | **备份目的地** | **Backup destinations** | `mdi:folder-network-outline` | **`BackupDestinationsTab.vue`（新建）** |
| 6 | `backupSync` | `backupSyncTab`（改值） | **软件备份** | **Software backup** | `mdi:cloud-upload-outline` | `BackupSyncTab.vue`（瘦身） |
| 7 | `fullmachine` | `fullmachineTab` | 整机备份 | Full backup | `mdi:backup-restore` | `FullmachineTab.vue`（修复） |

- **key 用 `backupDestinations`（不用 `destinations`）**：与同组 `backupSync` / `fullmachine` 同前缀，与 i18n key `backupDestinations`、组件名 `BackupDestinationsTab` 同词；`?tab=destinations` 脱离上下文语义不明（03 §2.4 A3 裁决）。
- **位置第 5（备份组之首）**：从左到右 = 「存到哪（目的地）→ 备份软件 → 备份整机」，与依赖关系一致。
- **图标 `mdi:folder-network-outline`**：与同排 `mdi:bell-outline` / `mdi:dns-outline` 同为 outline 风格，视觉重量一致；且区别于相邻的 `mdi:cloud-upload-outline`（软件备份），14px 下不会同形。该图标已核验在 `@iconify-json/mdi` 中存在，但**尚未进子集**，Phase 3B 加完引用后必须跑 `node scripts/gen-icons.mjs`。
- **标签复用**：第 5 个 tab 直接用既有 i18n key `backupDestinations`（值已是「备份目的地」/「Backup destinations」），**不新增 `backupDestinationsTab`**（03 已从清单删掉）。
- **需要改的 4 处**（03 §2.4 A3 点名）：`TAB_KEYS`（`SettingsPage.vue:662`）→ `['general','monitor','dns','security','backupDestinations','backupSync','fullmachine']`；`settingsTabs[]` 追加 `{ key: 'backupDestinations', label: t('backupDestinations'), icon: 'mdi:folder-network-outline' }`（`SettingsPage.vue:691` 附近）；模板 `<BackupDestinationsTab v-if="activeTab === 'backupDestinations'" />`；`UploadTargetDialog.vue:145` 的 `query.tab`。
- **URL 兼容**：`?tab=backupSync` 不变（现在落在「软件备份」，用户书签与既有外链不断）；`?tab=backupDestinations` 为新增值；非法值仍回落 `general`（`SettingsPage.vue:663-665` 既有逻辑）。
- **tab 条宽度**：`CategoryTabs` 是 `flex-wrap: wrap`（`CategoryTabs.vue:41`），不改组件。中文 7 个 tab 在 `max-w-2xl`（672px）下约 656px 仍单行；英文标签较长会自然折成两行——可接受，**不缩字号**（12px 已是下限）。

### 2.2 三个备份 tab 的职责边界（谁管什么、不管什么）

| tab | 管什么（写） | 不管什么（只读引用 / 不涉及） | 保存心智 |
|---|---|---|---|
| **备份目的地** | `destinations.json` 全部字段：目的地列表、凭证状态、测试连接、添加/编辑（向导）/删除、传输策略、自动上传开关 | 不发起任何上传/下载/恢复；不列任何快照 | 显式保存：顶部 `save-hint` + 底部 `save-bar`（原 `backupSync` 的整套保存逻辑**原样搬入**） |
| **软件备份** | 「从远端恢复」：选目的地 → 远端备份列表（软件名/版本）→ 恢复到实例 → 下载重建；旧备份就地手动补录 | 不管目的地增删改/凭证/策略/自动上传；**无 save-bar、无 save-hint** | 即时动作：点按钮即执行，不进 `dirtyIds`、无「保存」概念 |
| **整机备份** | 整机基线创建/列表、上传到目的地（多选）、从目的地还原整机、定时块（自带保存按钮） | 不管目的地增删改；无 save-bar | 即时动作（创建/上传/还原）+ 定时块局部保存 |

### 2.3 跨 tab 引导与深链（按 03 §2.3 契约）

- 整机 tab / 软件备份 tab 在「没有任何目的地」时的空态：显示 `fullmachineDestEmptyHint`（「还没有备份目的地，先到「备份目的地」添加」）+ 按钮 **`addDestination`**（复用既有 key，不新造「去…添加」key）。
- 点击执行（03 指定实现方式，前端照此写）：
  ```ts
  // SettingsPage.vue: provide('settingsSetTab', (k: TabKey) => { activeTab.value = k })
  // 两个子 tab: const setTab = inject<((k: string) => void) | null>('settingsSetTab', null)
  //   有 → setTab('backupDestinations')；无 → router.push({ path: '/settings', query: { ...route.query, tab: 'backupDestinations' } })
  ```
- **不用** `emit('navigate')`（初稿方案作废，按 03 §2.3 用 `inject` + `router.push` 降级）；**不用** `router.replace`（`watch(activeTab)` 反向驱动不可靠，03 已说明）。
- **既有入口同步改**：`UploadTargetDialog.vue:145` 的 `router.push({ path: '/settings', query: { tab: 'backupSync' } })` → `query: { tab: 'backupDestinations' }`，其按钮文案 `manageDestinations` 值改「管理目的地（跳设置页「备份目的地」tab）」（§9.2）。**这是本轮唯一一处既有 tab 重定向调用点，漏改会把用户带到「软件备份」tab。**

---

## §3 「备份目的地」tab（新建 `BackupDestinationsTab.vue`）

### 3.1 页面结构（自上而下，全部从 `BackupSyncTab.vue` 原样搬运）

```
.backup-destinations-tab（padding 12px 20px 20px；gap 12px；container-type: inline-size）
├─ .save-hint                       mdi:information-outline + backupDestinationsSaveHint
├─ .warn-banner（条件：degraded）    mdi:alert-outline + credentialDegradedBanner
├─ .section-head                    标题 backupDestinations（15px/500）+ 描述 backupDestinationsDesc（12px）
│                                   + 右侧 [添加目的地 btn primary，带 mdi:plus]（isDesktop；Web 端显示 backupTransferDesktopOnly）
├─ 目的地列表（四态，§3.3）
│   └─ .dest-list > .dest-row        原样：dest-title[d.name + kind-chip(类型) + kind-chip(云厂商)]
│                                    dest-meta[address(mono) + instances + keepCount]
│                                    dest-side[status-line(凭证 dot+文案 · 测试 dot+文案) + test-error
│                                              + row-actions(自动上传 SwitchBtn + 测试连接 + 编辑 + 删除)]
├─ details.policy                    传输策略折叠（summary backupTransferPolicy + policy-grid）原样
└─ .save-bar                         未保存提示 backupDestinationsUnsaved（有 dirtyIds 时）+ spacer
                                    + [保存 btn primary]（backupDestinationsSave；dirtyIds 为空或 saving 时禁用）
DestinationWizard（v-if wizardVisible，原样，@saved/@persisted/@degraded 三个回调一并搬入）
```

- **不需要新增任何视觉元素**：这一 tab 就是现有 `BackupSyncTab.vue:1-87` + `:270-292` 的搬运，只去掉 `remote-restore` 区（03 §2.2 归属表）。
- **数据归属**（搬到 `BackupDestinationsTab.vue` 的 script）：`destinations` / `credStatus` / `originalAutoUpload` / `testResults` / `testing` / `dirtyIds` / `loading` / `loadError` / `saving` / `degraded` / `wizardVisible` / `editingDest` / `policy` / `instances`（仅给向导关联实例用）+ 函数 `markDirty` / `load` / `openAdd` / `openEdit` / `onWizardSaved` / `onWizardPersisted` / `onCredentialDegraded` / `onAutoUpload` / `runTest` / `remove` / `saveAll` + `backup-credential-degraded` 事件监听。
- **`BackupSyncTab.vue` 瘦身后删除**：上述全部 + `.save-hint` + `.save-bar` + `DestinationWizard` 引用 + `policy` 折叠 + `SwitchBtn` 引用；**保留** `destinations` 的只读加载（恢复目的地下拉要用）、`instances` 加载（恢复到实例 + 补录表单要用）。
- **共享纯函数**：`kindLabelKey` 从 `BackupSyncTab.vue` 抽到 `src/modules/settings/components/destinationKind.ts`（两处消费者：`BackupDestinationsTab.vue` 目的地行、`FullmachineTab.vue` 复选行 kind chip；03 §2.2 P9）。
- **规模提醒**：若 `BackupDestinationsTab.vue` 超 300 行，按 03 §2.2 把目的地卡片拆成 `DestinationRow.vue`（纯展示，props `d` / `credStatus` / `testResult`，emits `edit/delete/test/auto-upload`），视觉不变。

### 3.2 保存栏归属（唯一一处）

- 保存栏**只在「备份目的地」tab**，位于 tab 内容最底（`.save-bar` 现有样式，`border-top` + `btn primary`）。
- 「软件备份」「整机备份」**不得出现** `save-bar` / `save-hint` / `*Unsaved`（它们没有待保存字段；整机定时块的局部保存按钮不算 save-bar，保留原位）。
- 保存相关 key 全部换新（03 §5.1）：`backupDestinationsSaveHint` / `backupDestinationsUnsaved` / `backupDestinationsSave` / `backupDestinationsSaved`；旧 `backupSyncSaveHint` / `backupSyncUnsaved` / `backupSyncSave` / `backupSyncSaved` 在同一提交删掉（删除前 grep 零引用，见 §12 #2 的漏网点）。
- 硬约束（沿用 `03-ui-ux-design.md` §4.8）：目的地字段**绝不进** `SettingsPage.vue` 的全局 `watch(settings, …, {deep})`；提交只走 `saveDestination` / `setAutoUpload` 等显式命令。

### 3.3 四态 + 成功态

| 态 | 触发 | UI 表现 | 关键约束 |
|---|---|---|---|
| **加载** | `load()` 进行中 | `.skeleton-list` 3 行 `.skeleton-row`（`.sk-badge` + `.sk-lines` + `.sk-switch`，形状对齐 `.dest-row`） | `aria-hidden="true"`；一个页面一种加载处理，无裸 spinner |
| **空** | `destinations.length === 0` 且无错误 | `.empty-state`：`noDestinations` + `[添加目的地 btn primary]` | 不显示裸空列表；空态按钮与标题右侧按钮同一动作 |
| **错误** | `load()` 抛错 | `.error-state`：`mdi:alert-circle-outline` + `translateError` 中文 + `[刷新 btn]`（`backupTransferRefresh`） | 失败保留旧列表不清空（错误条与旧数据并存） |
| **有数据** | 正常 | `.dest-list.divide-y` + `.dest-row` 原样（含 `.dimmed` 表示 `!d.enabled`） | 行内操作、测试结果、凭证降级全部沿用 |
| **成功（保存）** | `saveAll()` 全成功 | 全局 Toast `backupDestinationsSaved`；`dirtyIds` 清空；保存按钮转禁用 | Toast 宿主 body（`ToastHost`），不随 tab 卸载 |
| **部分失败（保存）** | `saveAll()` 有失败项 | 全局 Toast 报具体原因（`translateError`，多项用 ` · ` 连接）；**保留未保存项与表单内容，不静默回滚** | 沿用现有 `failed.push(...)` 逻辑 |
| **凭证降级** | `LocalEncrypted` 或 `backup-credential-degraded` 事件 | 顶部常驻 `.warn-banner`（`credentialDegradedBanner`，warning 12% 底 + warning 文字 + 图标） | 长寿命状态，不自动消失 |

### 3.4 三项交互决策（目的地 tab）

- **反馈形态**：保存/删除/新增目的地成功 → 全局 Toast（瞬时，宿主 body）；凭证降级 → 顶部常驻 `warn-banner`（长寿命，绑定本 tab）；测试连接结果 → 行内 `status-line`（绑定行，最贴身）；保存失败 → Toast + 保留 dirty 行（数据不消失）。
- **加载形态**：列表首次加载 `.skeleton-list`；测试连接 / 保存按钮自身 `spinning` 图标（既有）。无页面级裸 spinner。
- **浮层清单**：`DestinationWizard`（既有对话框，自带 Teleport，不改）；无新增菜单/气泡/下拉浮层；传输策略是原生 `<details>`（文档流内，不裁剪）。

---

## §4 「软件备份」tab（`BackupSyncTab.vue` 瘦身）

### 4.1 页面结构（只留「从远端恢复」一个区）

```
.backup-sync-tab（padding 12px 20px 20px；gap 12px；container-type: inline-size）
└─ section.remote-restore（去掉原 border-top / padding-top：它现在是 tab 首块，不再是并列第二节）
   ├─ .section-head            backupTransferRemoteRestoreTitle「从远端恢复」+ backupTransferRemoteRestoreDesc
   ├─ 目的地区（.restore-field，max-width 360px）
   │   ├─ label.field「从哪个目的地恢复」(backupTransferRestoreSourceDest)
   │   │   + <select>（空 option placeholder 保持 backupTransferSelectDestination「选择备份目的地」）
   │   └─ 空态（destinations.length === 0 时替代下拉）：fullmachineDestEmptyHint + [addDestination btn-sm]
   ├─ 列表四态（§4.4）
   │   ├─ .skeleton-list（remoteLoading）
   │   ├─ .error-state + 可重试时 [重试]（remoteError / remoteRetryable）
   │   ├─ .empty-state（!restoreDestId → 提示先选目的地；或 remoteRows.length === 0 → backupTransferRemoteNoBackup + [刷新]）
   │   └─ .dest-list > label.dest-row.remote-row（§6.1 行结构）
   ├─ .restore-target          label.field「恢复到实例」(backupTransferSelectTargetInstance) + <select>
   │                           + .match-hint（§6.3 匹配提示行，role="status"）
   ├─ .restore-actions         [下载并重建 btn primary]（backupTransferDownload，mdi:download）
   ├─ .download-progress       （下载中 / 完成瞬间；唯一进度形态，沿用既有）
   ├─ .error-state             （restoreError + 可重试时 [重试]）
   ├─ .dest-row.restore-result （manifestApplied 结果行，沿用既有）
   └─ .manual-meta             （manifest_source === 'none' 时就地展开的手动补录表单，沿用既有，一行不改）
```

### 4.2 一处结构修正：去掉重复的「选择远端备份」下拉

- 现状：`.restore-selects` 三列里第 2 个 `<select>`（`backupTransferSelectRemoteBackup`）与下方 radio 列表**绑同一个 `restoreRemoteKey`**，同一件事两个控件；且下拉只显示 `filename`——问题 3 的另一半。
- 本设计：**删除中间下拉**。选远端备份的唯一控件 = 列表行（radio）。链路收敛为一条：**选目的地 → 在列表里选一条（软件名 版本 + 来源徽标）→ 确认实例（自动匹配）→ 下载并重建**。
- `.restore-selects`（3 列 grid）改为两个独立的 `.restore-field`（单列、`max-width: 360px`），分别位于列表的上方（目的地）与下方（实例）——**目的地在列表之上（决定列表内容），实例在列表之下（承接选中行）**。
- `backupTransferSelectRemoteBackup` key 不删：整机 tab 的「远端整机包」下拉仍用它（`FullmachineTab.vue:402/404`）。

### 4.3 无 save-bar 后的 tab 首屏

- 瘦身后 tab 只剩一个区，首屏即「从远端恢复」标题 + 目的地下拉。**不加占位 hero、不加说明性空块**。
- 不显示 `save-hint`（本 tab 无保存动作）；不显示凭证降级横幅（那是目的地 tab 的状态）。

### 4.4 四态 + 成功态

| 态 | 触发 | UI 表现 |
|---|---|---|
| **加载** | `remoteLoading` | `.skeleton-list` 3 行；下载中进度条为唯一进度形态 |
| **空** | 未选目的地 / 无目的地 / 目的地无备份 | 未选目的地：`.empty-state` 文案 `backupTransferSelectDestination`（不谎报「无备份」）；无目的地：`fullmachineDestEmptyHint` + `[addDestination]`（§2.3）；无备份：`backupTransferRemoteNoBackup` + `[刷新]`，主按钮禁用 |
| **错误** | `remoteError` / `restoreError` | 就地 `.error-state` + `translateError` 中文；`Unreachable`/`Timeout` 给「重试」，其余不给；**保留已选目的地/行/实例** |
| **成功** | 下载完成 `manifest_source !== 'none'` | 就地 `.restore-result` 行（来源徽标 + `snapshot_id`）+ 全局 Toast `backupTransferStatusSucceeded` |
| **需补录** | `manifest_source === 'none'` | 就地展开 `.manual-meta` 表单 + Toast `backupTransferManualMetaHint`；提交成功就地显示 `backupTransferMetaSourceManual` 徽标（链路一行不改） |

---

## §5 「整机备份」tab 修复（`FullmachineTab.vue`）

### 5.1 多选修复：原生 `<select multiple>` → checkbox 列表

**替换对象**：`FullmachineTab.vue:377-390` 的 `fm-control` 内 `<label class="field">…<select multiple>`。
**为什么是 checkbox 列表而不是 chip 多选**：① 原生 checkbox 自带键盘（Tab / Space）与读屏「已勾选/未勾选」语义；② 目的地在窄列里通常 1–5 条，纵向排列不折行；③ 选中态与既有 `.dest-row.selected` 的 6% 主色底同语言，不新造视觉。

**DOM 结构**（类名与层级按 `03-ia-fix-spec.md` §3.1 逐字采用）：

```html
<div class="fm-control">
  <fieldset class="fm-dest-picker" :disabled="fmState !== 'idle'">
    <legend class="field-label">
      {{ $t('fullmachineUploadDestLabel') }}
      <span v-if="fmUploadDestIds.length" class="kind-chip tnum">{{ fmUploadDestIds.length }}</span>
    </legend>

    <p v-if="destinations.length === 0" class="section-desc fm-dest-empty">
      {{ $t('fullmachineDestEmptyHint') }}
      <button class="btn btn-sm" type="button" @click="goBackupDestinations">{{ $t('addDestination') }}</button>
    </p>

    <div v-else class="fm-dest-options" role="group" :aria-label="$t('fullmachineUploadDestLabel')">
      <label
        v-for="d in destinations"
        :key="d.id"
        class="fm-dest-option"
        :class="{ 'is-checked': fmUploadDestIds.includes(d.id) }"
      >
        <input v-model="fmUploadDestIds" type="checkbox" :value="d.id" :disabled="fmState !== 'idle'" />
        <span class="fm-dest-name" :title="d.name">{{ d.name }}</span>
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

- 状态绑定**仍是** `fmUploadDestIds: Ref<string[]>`；`uploadFullMachineSnapshot(id, [...fmUploadDestIds])` 调用点不变；**不自动全选**（默认全选会让用户误上传到不该去的网盘）。
- `goBackupDestinations()`：`inject('settingsSetTab')` → `setTab('backupDestinations')`，降级 `router.push`（§2.3）。
- legend 里的选中计数用既有 `.kind-chip.tnum`（`tnum` 是全局类，`main.css:221`），**不新增 i18n key**。

**样式表（数值按四组刻度落定；03 §3.2 的 6px/10px 是下限示意，设计师定值）**：

| 选择器 | 值 | 说明 |
|---|---|---|
| `.fm-dest-picker` | `border: 0; padding: 0; margin: 0; min-width: 0; display: flex; flex-direction: column; gap: 8px;` | 清掉 fieldset 默认边框/内边距，纵向节奏对齐 `.field` |
| `.fm-dest-picker .field-label` | `display: flex; align-items: center; gap: 8px; padding: 0; font-size: 12px; color: var(--color-muted-foreground);` | 对齐 `.field > span`（12px 灰标签） |
| `.fm-dest-options` | `display: flex; flex-direction: column; gap: 4px; max-height: 180px; overflow-y: auto; padding-right: 2px;` | >6 个目的地时滚动，不撑破三列网格 |
| `.fm-dest-option` | `display: flex; align-items: center; gap: 8px; min-height: 36px; padding: 8px; border: 1px solid var(--color-border); border-radius: var(--radius-md); background: var(--color-card); font-size: 13px; color: var(--color-foreground); cursor: pointer;` | 平面表面 → 1px 发丝描边，**不叠阴影**（高度二选一） |
| `.fm-dest-option:hover` | `border-color: color-mix(in oklch, var(--color-primary) 40%, var(--color-border));` | 与 `CategoryTabs` hover 同款主色 40% 混边 |
| `.fm-dest-option.is-checked` | `border-color: var(--color-primary); background: color-mix(in oklch, var(--color-primary) 6%, transparent);` | 与 `.dest-row.selected` / `.remote-row.selected` 同值（6% 主色底）。`--color-primary-soft` 该变量在 `main.css` 不存在（03 P12）；03 §3.2 与本文 §5.1 均为 `color-mix(...)` 6%（§12 #1） |
| `.fm-dest-option input[type='checkbox']` | `flex: 0 0 16px; width: 16px; height: 16px; margin: 0; accent-color: var(--color-primary);` | 与既有 radio 同规格（16px + accent-color） |
| `.fm-dest-option:has(input:focus-visible)` | `outline: 2px solid var(--color-primary); outline-offset: 2px;` | 键盘焦点整行可见；**用 `:has(input:focus-visible)` 而非 `:focus-within`**（后者鼠标点击也亮环）；如需回退再补 `:focus-within` |
| `.fm-dest-picker:disabled .fm-dest-option` | `cursor: not-allowed; opacity: 0.6;` | 任务进行中禁用（`fieldset[disabled]` 原生禁用内层 input） |
| `.fm-dest-name` | `flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;` | 长目的地名省略号 + `title` 全量 |
| `.fm-dest-empty` | `display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin: 0;` | 空态提示 + `[添加目的地]` 按钮同一行，折行不溢出 |
| `.kind-chip`（整机 tab scoped 自带一份） | 既有值：`font-size: 11px; padding: 2px 8px; border-radius: var(--radius-sm); background: color-mix(in oklch, var(--color-primary) 12%, transparent); color: var(--color-primary); white-space: nowrap;` | 03 §2.4 A4：本轮不抽全局 css，三个 tab 各自 `scoped` 自带 |

- **删除** `.fm-control select[multiple] { height: auto; min-height: 64px; padding: 4px 8px; }`（`FullmachineTab.vue:515`，只服务被删的控件）。
- **验收口径**：任一行选中与否，**不能只靠背景深浅区分**——必须有 ① 原生 checkbox 的勾号 + ② `is-checked` 的主色边框 + ③ 主色浅底；文字对比度 ≥4.5:1（选中与未选中两态都测）。

**四种状态**：

| 态 | 表现 |
|---|---|
| 默认 | 全部目的地未勾选；上传按钮禁用（`!fmUploadSnapshotId || !fmUploadDestIds.length` 既有条件） |
| 选中 | 勾号（原生 checkbox）+ 主色边框 + 6% 主色底（**三重可辨**）；legend 计数 chip 显示已选数量 |
| 空（无目的地） | 不渲染空 checkbox 列表，显示 `fullmachineDestEmptyHint` + `[添加目的地]`（跳 tab，§2.3） |
| 禁用（`fmState !== 'idle'`） | `fieldset[disabled]` + 每 input `:disabled`，行 `opacity .6`、`cursor: not-allowed`；上传按钮同时禁用（防连点） |

- **列表来源**：`destinations`（`listDestinations()` 只读，`onMounted` 加载，既有）。**不**显示凭证/测试状态（那是目的地 tab 的事）。

### 5.2 两个「选择备份目的地」的文案区分（03 §3.3 规则：label 说做什么，placeholder 才说请选择）

| 位置 | 现状 | 改为 | key |
|---|---|---|---|
| 整机上传复选 legend | `backupTransferSelectDestination`「选择备份目的地」 | **「上传到哪些目的地」** | `fullmachineUploadDestLabel`（新增） |
| 整机还原目的地下拉 label | `backupTransferSelectDestination` | **「从哪个目的地还原」** | `fullmachineRestoreDestLabel`（新增） |
| 整机还原下拉空 option（placeholder） | `backupTransferSelectDestination` | **保持原值**「选择备份目的地」 | `backupTransferSelectDestination`（不改） |
| 软件备份恢复目的地下拉 label（`BackupSyncTab.vue:99`） | `backupTransferSelectDestination` | **「从哪个目的地恢复」** | `backupTransferRestoreSourceDest`（新增） |
| 软件备份恢复下拉空 option（placeholder） | `backupTransferSelectDestination` | **保持原值** | `backupTransferSelectDestination`（不改） |

- 上传按钮 `fullmachineUpload`（「上传到备份目的地」）与还原按钮 `fullmachineRestore`（「下载并还原整机」）保持不变。

### 5.3 基线卡片脱敏字段数 chip（03 §3.4）

- 现状（`FullmachineTab.vue:353-355`）：`<span class="kind-chip" :title="…"><Icon icon="mdi:shield-lock-outline" /> {{ s.redacted_fields.length }}</span>`——孤零零一个「0」，用户不知道 0 是什么。
- 改为（**不再出现裸 0**）：

```html
<span class="kind-chip" :title="s.redacted_fields.join(', ') || undefined" :aria-label="redactedLabel(s)">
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

- `0` → 「不含密钥」（`fullmachineRedactedNone`）；`n>0` → 「已移除敏感项 {n} 项」（`fullmachineRedactedCount`）；`title` 仍列字段名（悬停可见明细）；**仍只显示字段数量，不显示字段值**（`02-ui-design.md` §8.4 安全边界）。不新增图标种类（沿用 `mdi:shield-lock-outline`）。

### 5.4 整机 tab 不变的部分

- 基线列表（radio 选择 + `.dest-row.selected`）、创建/上传/还原三按钮布局（`.fm-controls` 3 列 → `@container (max-width: 760px)` 折单列）、进度条与 8 个 phase 文案、错误态与重试、还原二次确认（`confirmAsync`）、定时折叠块、`fullmachine-progress` / `fullmachine-completed` 订阅——**全部不动**。
- 唯一数据侧改动：`fmRemoteRows` 过滤改为 `kind === 'snapshot_zip' && isFullmachineEntry(e)`（`isFullmachineEntry = e.manifest?.is_fullmachine === true || e.key.startsWith('fullmachine/')`，03 §4.2），旧数据双保险兼容。
- 上传列因多了 checkbox 列表会比另两列高：`.fm-controls` 已是 `align-items: start`，各列独立高度，无需改网格。

---

## §6 「从远端恢复」列表行与自动匹配（按 03 §4 重写）

### 6.1 列表行结构（软件备份 tab，`BackupSyncTab.vue:149-171` 原位置）

```html
<label
  v-for="r in remoteRows"
  :key="r.key"
  class="dest-row remote-row"
  :class="{ selected: r.key === restoreRemoteKey }"
>
  <input
    v-model="restoreRemoteKey"
    type="radio"
    name="remote-backup"
    :value="r.key"
    :disabled="downloading"
  />
  <div class="dest-main">
    <div class="dest-title">
      <!-- 主标题：有 manifest → 显示名 + 版本；无 manifest → 退回文件名 -->
      <span v-if="r.manifest" class="dest-name">{{ softwareLabel(r, instances) }}</span>
      <span v-else class="mono filename" :title="r.key">{{ r.filename }}</span>

      <!-- 来源徽标（三态，互斥） -->
      <span class="kind-chip" :class="{ 'chip-warn': !r.manifest }">
        {{ r.manifest
            ? $t('backupTransferMetaSourceSidecar')
            : r.has_manifest
              ? $t('backupTransferMetaSourceUnreadable')
              : $t('backupTransferMetaSourceNone') }}
      </span>

      <!-- 可选 chip：用户自取的快照名（manifest.name 非空才有） -->
      <span v-if="r.manifest?.name" class="kind-chip" :title="r.manifest.name">{{ shortName(r.manifest.name) }}</span>
    </div>

    <div class="dest-meta">
      <span v-if="r.manifest" class="mono" :title="r.key">{{ r.filename }}</span>
      <span class="mono">{{ r.snapshot_id }}</span>
      <span class="tnum">{{ r.timeLabel }}</span>
      <span class="tnum">{{ r.sizeLabel }}</span>
    </div>
    <div v-if="!r.has_checksum" class="test-error">{{ $t('backupTransferChecksumMissing') }}</div>
  </div>
</label>
```

| 展示位 | 来源 | 呈现 | 规则 |
|---|---|---|---|
| 主标题 `.dest-name` | `softwareLabel(r, instances)` | 13px 正文色 | `manifest` 存在：`{displayName} {source_version}`；`manifest` 为空：`row.filename`（`.mono` 13px + `title=key`） |
| 显示名 `displayName` | `softwareDisplayName(manifest, instances)` | — | 已装实例同 `source_key` 的 `name` → 退回 `source_key` → `t('backupTransferSoftwareUnknown')`；`manifest.is_fullmachine` → `t('fullmachineTab')`；**不猜、不写死中文名表** |
| 来源徽标 ①（三态） | `manifest` / `has_manifest` | `.kind-chip`；无 manifest 时加 `.chip-warn`（warning 12% 底 + warning 文字） | `manifest` → `backupTransferMetaSourceSidecar`「自动识别（来自备份元数据）」；`has_manifest && !manifest` → `backupTransferMetaSourceUnreadable`「元数据无法读取」；`!has_manifest` → `backupTransferMetaSourceNone`「无元数据（需手动补录）」。**「无法读取」≠「无元数据」，两个徽标分开** |
| 快照名 chip ②（可选） | `manifest.name` | `.kind-chip`，最长 24 字省略号（`shortName()`），`title` 全量 | 用户自取的快照名，有才显示 |
| 文件名（副行） | `filename` | `.dest-meta` 内 `.mono` 11px + `title=key` | **仅 `manifest` 存在时显示**（无 manifest 时它已是主标题，不重复） |
| 快照 id | `snapshot_id` | `.mono` 11px | 不变 |
| 时间 | `manifest.created_at ?? modified_at` | `.tnum` 11px；都无 → 「—」 | **有 manifest 用 sidecar 创建时间**（文件 mtime 会被拷贝改写）；投影时算好进 `timeLabel`（03 §4.1） |
| 大小 | `size_bytes` | `.tnum`；`0` → 「—」不谎报 0 B | 不变 |
| 缺校验 | `!has_checksum` | `.test-error` 行内 `backupTransferChecksumMissing` | 不变 |

- **`.kind-chip.chip-warn`**（`BackupSyncTab.vue` scoped 内新增 1 条，零新增 token）：`background: color-mix(in oklch, var(--color-warning) 12%, transparent); color: var(--color-warning);`。文字 + 颜色双信号；不新增图标种类。
- **列表隔离**（03 §4.2）：`remoteRows` 投影里 `filter(e => e.kind === 'snapshot_zip' && !isFullmachineEntry(e))` —— 整机包不出现在「软件备份」的恢复列表里；反之整机 tab 的 `fmRemoteRows` 只列整机包。**界面上不新增「该包属于整机备份」的提示行**。
- **IPC 归一化**：`const manifest = e.manifest ?? null`（旧后端不返回该字段时归一化为 `null`，不崩）；`timeLabel` 用 `manifest?.created_at ?? e.modified_at ?? null` 算（03 §4.1 投影代码，前端照抄）。

### 6.2 自动匹配规则（`03-ia-fix-spec.md` §4.3 / §4.4）

**匹配口径**（前端纯函数，不改后端签名）：

```ts
/** 同 source_key + 同 source_version 才算「确定是这个软件的这份快照」。
 *  多个同版本匹配：取 instances 数组第一个（list_installed_software 稳定返回）。
 *  不同版本一律不自动选 —— 跨版本恢复代价高于多点一次。 */
function pickAutoTarget(row: RemoteBackupRow | undefined, instances: InstalledSoftware[]): string | null {
  const m = row?.manifest
  if (!m || m.is_fullmachine) return null
  const exact = instances.filter((i) => i.key === m.source_key && i.version === m.source_version)
  return exact.length ? exact[0].id : null
}

/** 同 key 有别的版本可装、但没有同版本 → 给一句版本差异提示（不预选，不报错）。 */
function versionDiffHint(row: RemoteBackupRow | undefined, instances: InstalledSoftware[]): string {
  const m = row?.manifest
  if (!m || m.is_fullmachine) return ''
  const sameKey = instances.filter((i) => i.key === m.source_key)
  if (!sameKey.length || pickAutoTarget(row, instances)) return ''
  return t('backupTransferVersionDiffHint', { name: sameKey[0].name, version: sameKey[0].version })
}
```

**手动覆盖保护（用 `watch`，不用 `@change`）**：

```ts
const targetTouched = ref(false)
function onTargetChange() { targetTouched.value = true }        // @change 只挂标记，不做自动匹配

watch(() => restoreRemoteKey.value, () => {                     // 换行 = 新上下文
  targetTouched.value = false
  targetInstalledId.value = ''                                  // 旧选择很可能属于另一个软件
  applyAutoMatch()
})
watch([() => remoteEntries.value, () => instances.value], () => {
  if (!targetTouched.value) applyAutoMatch()                    // 列表/实例异步到达时补算，绝不覆盖用户手选
})
function applyAutoMatch() {
  const row = remoteRows.value.find((r) => r.key === restoreRemoteKey.value)
  const hit = pickAutoTarget(row, instances.value)
  if (hit) targetInstalledId.value = hit
  else if (!targetTouched.value) targetInstalledId.value = ''
}
```

**行为矩阵（逐条可测，与 03 §4.4 边界表一一对应）**：

| 场景 | 行为 | 提示（§6.3） |
|---|---|---|
| 选中一行，同版本匹配恰好 1 个 | 自动预选该实例 | `ok`：`backupTransferAutoMatched`「已按备份信息自动匹配」 |
| 选中一行，同版本匹配多个 | 自动选 `instances` 数组第一个；用户可改 | 同 `ok`（不显示数量，避免多造 key） |
| 选中一行，同 `key` 有别的版本、无同版本 | **不预选**（`targetInstalledId = ''`），主按钮禁用（既有条件） | `warn`：`backupTransferVersionDiffHint`「已装「{name}」版本不同（{version}），请手动选择实例」 |
| 选中一行，`key` 在已装实例里完全没有 | 不预选；主按钮禁用 | 无提示（按钮禁用已表达「还差一步」，不用红色错误态） |
| 旧备份（`manifest === null`） | 不预选，行为与改造前完全一致 | 无提示（行徽标已写「无元数据（需手动补录）」） |
| 用户手改实例（`targetTouched = true`），列表刷新（`restoreRemoteKey` 未变） | **不覆盖**用户选择 | 保持当前提示不变（`ok` 只在自动匹配命中时出现；手改后不重复出现） |
| 用户手改后，换到另一行 | 清 `targetTouched`、清空实例、重新自动匹配（新上下文，03 §4.4） | 按新行重算 |
| 用户选回空选项「恢复到实例」 | `targetTouched = true` → 不再被自动填空（尊重用户） | 无 |
| 换目的地（`onRestoreDestChange`） | 现有函数清 `restoreRemoteKey` → `watch` 连带清实例与标记 | 无提示（未选行） |
| 下载完成 / 报错 | 保留已选行与实例（失败数据不消失） | 保持 |

### 6.3 匹配提示行（`.match-hint`）

```html
<p v-if="matchHint" class="match-hint" :class="matchHint.tone" role="status">
  <Icon :icon="matchHint.icon" />
  <span>{{ matchHint.text }}</span>
</p>
```

| tone | 图标 | 颜色（复用 token） | 文案 key |
|---|---|---|---|
| `ok` | `mdi:link-variant`（已有） | `color: var(--color-success)` | `backupTransferAutoMatched` |
| `warn` | `mdi:alert-outline`（已有） | `color: var(--color-warning)` | `backupTransferVersionDiffHint` |

- 样式（`BackupSyncTab.vue` scoped，零新增 token）：`display: flex; align-items: flex-start; gap: 6px; margin: 0; font-size: 11px; line-height: 1.5; overflow-wrap: anywhere;`，`svg { width: 14px; height: 14px; flex: none; margin-top: 1px; }`。
- **不用红色错误态**（03 §4.3：这不是失败）。
- `role="status"` → 自动匹配发生时屏幕阅读器播报（aria-live polite），不打断操作。
- 位置：`.restore-target { display: flex; flex-direction: column; gap: 6px; max-width: 360px; }`——提示在「恢复到实例」下拉**正下方**（贴近触发它的控件，不放页面顶部）。
- 提示行由 `matchHint` computed 决定：`pickAutoTarget` 命中 → `ok`；否则 `versionDiffHint` 非空 → `warn`；否则 `null`（不渲染）。

### 6.4 四态保持（软件备份 tab 远端恢复区）

| 态 | 表现 | 与现状差异 |
|---|---|---|
| 加载 | `.skeleton-list` 3 行 | 不变 |
| 空 | 未选目的地 / 无目的地 / 无备份 三种空态 | 新增「无目的地 → `fullmachineDestEmptyHint` + `addDestination`」分支（§4.4） |
| 错误 | `.error-state` + 可重试给重试 + 保留已选 | 不变（补读 manifest 不得把「连接失败」吞成空列表，03 §0.7 h–j） |
| 成功 | `.restore-result` + Toast；`manifest_source=none` 走就地补录 | 不变 |

### 6.5 已对齐的字段契约（`03-ia-fix-spec.md` §1.2 / §4.1，前端照抄）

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
  // …既有字段不变
  /** 新增：旧后端不返回 → IPC 边界归一化为 null */
  manifest: RemoteManifestSummary | null
}
```

- 初稿提出的扁平 `software_name` / `software_version` / `source_key` **作废**（03 §2.4 A1 裁决）：后端给不出 `software_name`（sidecar 里只有 `source_key`，不改 sidecar schema），显示名由前端 `softwareDisplayName()` 从已装实例解析。
- 绑定改名：`row.source_key → row.manifest?.source_key`、`row.software_version → row.manifest?.source_version`。
- `manifest` 非空时 `source_key` / `source_version` **必有值**（sidecar 强字段），匹配绝不按名字做（03 §2.4 A2）。

---

## §7 三项交互决策汇总（三 tab 必答）

| tab | 反馈形态 | 加载形态 | 浮层清单 |
|---|---|---|---|
| 备份目的地 | 保存/删除/新增成功 → 全局 Toast；凭证降级 → 顶部常驻 `warn-banner`；测试结果 → 行内 `status-line`；保存失败 → Toast + 保留 dirty 行 | 列表 `.skeleton-list`；测试/保存按钮自身 `spinning` | `DestinationWizard`（既有，Teleport body）；`details.policy` 原生折叠；无新增浮层 |
| 软件备份 | 下载完成/失败 → 就地结果行/错误行 + 全局 Toast（瞬时）；自动匹配提示 → 就地 `.match-hint`（`role="status"`）；进度不进 Toast | 远端列表 `.skeleton-list`；下载中唯一进度条 | 无新增浮层（两个原生 `<select>` + radio 列表 + 就地补录表单） |
| 整机备份 | 创建/还原完成 → SettingsPage 根完成横幅（既有，长寿命）；上传入队/定时保存 → 全局 Toast；失败 → 就地 `.error-state`；进度不进 Toast | 基线列表 `.skeleton-list`；长任务唯一进度条 | 无新增浮层（checkbox 列表是文档流内元素；还原二次确认走既有 `ConfirmDialog`） |

**浮层三验**：本轮新增的控件（checkbox 列表、`.match-hint`、`.chip-warn`）全部在文档流内，**不产生任何需要 portal / 翻转的浮层**，不存在被 `overflow` 裁剪或贴边溢出的风险。唯一可滚动容器是 `.fm-dest-options`（`max-height: 180px; overflow-y: auto`），滚动条在容器内，不裁剪兄弟元素。

---

## §8 可访问性与响应式

### 8.1 键盘与焦点顺序

- **目的地 tab**：Tab 顺序 = 标题「添加目的地」→ 列表行内（自动上传开关 → 测试连接 → 编辑 → 删除）→ 传输策略 summary → 保存。沿用现有 DOM 顺序，无改动。
- **软件备份 tab**：Tab 顺序 = 目的地 select → 远端列表 radio 组（同组内上下箭头切换，原生 radio 语义）→ 恢复到实例 select → 下载并重建。`role="status"` 的 `.match-hint` 在自动匹配时播报。
- **整机备份 tab**：Tab 顺序 = 基线 radio 组 → 创建 → **目的地 checkbox 组（每个 checkbox 独立 Tab 停靠）** → 上传 → 还原目的地 select → 远端整机包 select → 还原 → 定时 summary/字段。
- `:focus-visible`：全局 2px ring（既有）；checkbox 行用 `:has(input:focus-visible)` 整行 2px 主色 outline（§5.1），键盘用户看得见焦点落在哪一行。
- `fieldset` + `legend` 给 checkbox 组一个可读组名（读屏进入组时播报「上传到哪些目的地」）；内层 `div[role="group"][aria-label]` 作冗余（部分读屏对 fieldset 支持弱）。

### 8.2 错误与必填的表达

- 不只靠颜色：来源徽标 = 文字 + 颜色（warning 变体）；选中态 = 勾号 + 主色边框 + 主色浅底（三重）；匹配提示 = 图标 + 文案。
- 错误/提示位置：字段下方（`.match-hint` 在实例下拉正下方；`.test-error` 在行内；`.error-state` 在区底部），不遮内容、不弹顶部。
- 禁用即说明：下载按钮在「未选行 或 未选实例」时禁用（既有条件）；版本不同时 `.match-hint.warn` 说明为什么没自动选；完全没有同 key 实例时按钮禁用即「还差一步」。

### 8.3 超长 / 极值 / 窄窗口

| 场景 | 处理 |
|---|---|
| 目的地名超长 | `.fm-dest-name` 省略号 + `title` 全量；`.address` / `.instances` 已有省略号 + title |
| 目的地很多（>6） | `.fm-dest-options` `max-height: 180px` 纵向滚动，列高不失控 |
| 软件显示名 / 版本超长 | `.dest-name` 允许换行（`.dest-title` 是 `flex-wrap: wrap`），`overflow-wrap: anywhere` |
| 快照名超长 | `shortName()` 截 24 字 + 省略号 + `title` 全量（03 §4.1） |
| 文件名超长 | `.mono` + `title=key`；`.dest-meta` 已有 `flex-wrap: wrap` + `min-width: 0` |
| 0 个目的地 | 整机 tab 空态指路；软件备份 tab 空态指路；目的地 tab 空态 + 添加按钮 |
| 0 字节 / 无时间 | 显示「—」，不谎报 0 B（沿用） |
| 容器 ≤760px | `.fm-controls` / `.fm-schedule-grid` / `.restore-selects` / `.manual-fields` 已有 `@container (max-width: 760px)` 折单列；`.restore-field` / `.restore-target` 本来单列 |
| 中文/英文切换 | 所有新增文案中英双份（§9）；`.match-hint` / `.fm-dest-empty` 允许换行，不裁切 |

### 8.4 动效降级

- 本轮零新增动效；既有 `pulse` 骨架与 `progress-fill` 的 `transition` 已有 `@media (prefers-reduced-motion: reduce)` 关闭规则（`FullmachineTab.vue:526-529`）。checkbox 选中态无过渡动画（瞬时变色）。

### 8.5 触控

- 整机 tab 与远端恢复区 `v-if="isDesktop"`（桌面独占），不涉及移动端触控目标；checkbox 行 `min-height: 36px`（对齐设置页 32px 控件密度 + 4px 间隙），列表行 `.dest-row` 已有 `min-height: 44px`。按钮沿用 `.btn` / `.btn-sm` 既有尺寸。

---

## §9 i18n key 清单（与 `03-ia-fix-spec.md` §5 逐字一致，中英双份同改）

> 本节只登记 key 与文案，**不改 locales 文件**（Phase 3B 由前端写入 `zh-CN.ts` / `en-US.ts`，双份同改）。值照抄 03 §5，标点/大小写不自由发挥；**不得引入 emoji**。

### 9.1 新增 key（16 条，两边都加）

| key | zh-CN | en-US | 本文使用位置 |
|---|---|---|---|
| `backupTransferRestoreSourceDest` | 从哪个目的地恢复 | Restore from destination | 软件备份 tab 目的地下拉 label（§4.1、§5.2） |
| `backupTransferMetaSourceUnreadable` | 元数据无法读取 | Metadata unreadable | 远端行徽标（`has_manifest && !manifest`，§6.1） |
| `backupTransferMetaSourceNone` | 无元数据（需手动补录） | No metadata (manual entry required) | 远端行徽标（`!has_manifest`，§6.1） |
| `backupTransferSoftwareUnknown` | 未知软件 | Unknown software | `softwareDisplayName()` 兜底（§6.1） |
| `backupTransferAutoMatched` | 已按备份信息自动匹配 | Auto-matched from backup metadata | `.match-hint.ok`（§6.2、§6.3） |
| `backupTransferVersionDiffHint` | 已装「{name}」版本不同（{version}），请手动选择实例 | Installed {name} is a different version ({version}); choose the instance manually | `.match-hint.warn`（§6.2、§6.3） |
| `fullmachineUploadDestLabel` | 上传到哪些目的地 | Upload to destinations | 整机上传 checkbox legend / aria-label（§5.1、§5.2） |
| `fullmachineRestoreDestLabel` | 从哪个目的地还原 | Restore from destination | 整机还原目的地 select label（§5.2） |
| `fullmachineDestEmptyHint` | 还没有备份目的地，先到「备份目的地」添加 | No backup destination yet — add one under Backup destinations | 整机 tab 空目的地提示 + 软件备份 tab 空目的地提示（§2.3、§5.1、§4.1） |
| `fullmachineRedactedCount` | 已移除敏感项 {n} 项 | {n} sensitive fields removed | 基线行脱敏 chip（n>0，§5.3） |
| `fullmachineRedactedNone` | 不含密钥 | No secrets | 基线行脱敏 chip（n=0，§5.3） |
| `backupDestinationsSaveHint` | 此页内容需点「保存」后生效，不会自动保存 | Changes on this page take effect after Save; nothing is auto-saved | 目的地 tab 顶部 save-hint（§3.1） |
| `backupDestinationsUnsaved` | 有未保存的修改 | Unsaved changes | 目的地 tab save-bar 未保存提示（§3.1） |
| `backupDestinationsSave` | 保存 | Save | 目的地 tab save-bar 按钮（§3.1） |
| `backupDestinationsSaved` | 备份目的地设置已保存 | Backup destinations saved | 目的地 tab 保存成功 Toast（§3.3） |
| `fullmachineScheduleSaved` | 定时整机基线已保存 | Backup schedule saved | 整机 tab 定时块保存成功 Toast（`FullmachineTab.vue:269` 改引用，§9.3） |

### 9.2 改值不改 key（2 条）

| key | 原值(zh) | 新值(zh) | 原值(en) | 新值(en) | 原因 |
|---|---|---|---|---|---|
| `backupSyncTab` | 备份同步 | **软件备份** | Backup sync | **Software backup** | tab 改名（key 不变，旧链接/书签不断） |
| `manageDestinations` | 管理目的地（跳设置页「备份同步」tab） | **管理目的地（跳设置页「备份目的地」tab）** | Manage destinations (opens Backup sync in Settings) | **Manage destinations (opens Backup destinations in Settings)** | `UploadTargetDialog` 跳转目标改为 `backupDestinations`（§2.3） |

### 9.3 旧 key 删除（4 条，同一提交内删，删前 grep 零引用）

`backupSyncSaveHint` / `backupSyncUnsaved` / `backupSyncSave` / `backupSyncSaved`（`en-US.ts` 同步删）。

> **删前必改的两行引用（03 §5.2，本文核查发现，已收进 03 P11）**：
> - `FullmachineTab.vue:464`（定时块「保存」按钮）：`$t('backupSyncSave')` → **`$t('save')`**（复用既有通用 key，`zh-CN.ts:90` = 「保存」；定时块保存的不是目的地，挂 `backupDestinationsSave` 语义会歪）。
> - `FullmachineTab.vue:269`（定时保存成功 Toast）：`t('backupSyncSaved')` → **`t('fullmachineScheduleSaved')`**（§9.1 新增第 16 个 key，指代正确：这是定时配置，不是目的地）。
>
> 改完这两行再 `grep -rn "backupSyncSave\|backupSyncSaved\|backupSyncUnsaved" src/ --include=*.vue --include=*.ts | grep -v locales` 确认为 0 行，才删 4 个旧 key。另：`backupSyncSaveHint` 仅被 `BackupSyncTab.vue:6` 引用，删它无连坐（03 已确认）。

### 9.4 复用不改（关键项；完整表见 03 §5.3）

| 用途 | key |
|---|---|
| 目的地 tab 名 + 区内标题 | `backupDestinations`（「备份目的地」）、`backupDestinationsDesc` |
| 目的地 tab 列表/操作 | `addDestination`、`editDestination`、`deleteDestination`、`testConnection`、`autoUpload`、`manualOnly`、`keepCount`、`noDestinations`、`backupTransferPolicy`、`backupTransferRefresh`、`credential*`、`credentialDegradedBanner`、`backupTransferDesktopOnly`、`backupTransferKind*`、`deleteDestinationConfirm` |
| 软件备份 tab | `backupTransferRemoteRestoreTitle`、`backupTransferRemoteRestoreDesc`、`backupTransferSelectDestination`（仅 placeholder）、`backupTransferSelectTargetInstance`、`backupTransferMetaSourceSidecar`（原值保留）、`backupTransferRemoteNoBackup`、`backupTransferDownload`、`backupTransferRetry`、`backupTransferMetaSourceManual`、`backupTransferManualMetaTitle`、`backupTransferManualMetaHint`、`backupTransferFieldSourceKey`、`backupTransferFieldSourceVersion`、`backupTransferFieldCreatedAt`、`backupTransferChecksumMissing`、`backupTransferPhase*`、`backupTransferProgressText`、`backupTransferStatusSucceeded` |
| 整机 tab | `fullmachine*` 全部既有 key（创建/上传/还原/8 phase/定时/错误码/横幅） + `backupTransferSelectRemoteBackup`（整机远端整机包下拉仍用） |
| 通用 | `save`（定时块保存按钮复用）、`confirm`、`snapshotSize`、`snapshotVersion`、`snapshotNamePlaceholder`、`snapshotNotePlaceholder`、`configRequiredMissing` |

### 9.5 文案纪律

- 真实中文、无占位符；界面文案不出现术语（「脱敏」是既有用词，保留；不写「sidecar」给用户看）。
- 短提示句末不加「。」；数字用 `.tnum` / `.mono`。
- `backupTransferMetaSourceSidecar` 的既有值「自动识别（来自备份元数据）」**不缩短**（03 §5.3 复用不改）：chip 允许换行，若在窄行顶掉主标题，`.dest-title` 的 `flex-wrap: wrap` 会把它折到下一行，不裁切。

---

## §10 设计令牌与语义类（零新增）

### 10.1 四组刻度（写死，与 `02-ui-design.md` §7.1 完全一致，前端不再问 px）

| 组 | 值 | 用法 |
|---|---|---|
| 间距 | `4 / 8 / 12 / 16 / 20 / 24 / 32` | padding / margin / gap 只用这些（`.fm-dest-options` gap 4、`.fm-dest-option` padding 8 / gap 8、`.fm-dest-picker` gap 8）；沿用 `px-5`(20) / `py-3`(12) / `gap-4`(16) |
| 字号 | `11 / 12 / 13 / 15 / 20`（≤5 档） | 11=徽标/元信息/匹配提示，12=次要说明/字段标签，13=正文基准/行主标题，15=区块标题，20=页面标题 |
| 圆角 | `sm(6) / md(8) / lg(12) / xl(16)` | chip→sm；checkbox 行 / 按钮 / 输入 / 面板→md；行面板→lg；弹层→xl。**不出现 10/14/18/24 孤立值** |
| 容器宽 | 全站设置页 `max-w-2xl(672px)`，三个备份 tab 共用同一左沿 | 不另开宽容器；表单字段（目的地 select / 实例 select）`max-width: 360px` 防止长条拉伸；`.fm-controls` 3 列网格沿用既有 |

### 10.2 语义色四件套（背景 8–12% 透明 + 文字用深一档，`color-mix` 派生，不写 hex）

| 语义 | 背景 | 文字 | 本设计用到的地方 |
|---|---|---|---|
| info | `color-mix(in oklch, var(--color-info) 10%, transparent)` | `var(--color-info)` | （沿用）信息提示 |
| warning | `color-mix(in oklch, var(--color-warning) 12%, transparent)` | `var(--color-warning)` | 凭证降级横幅（既有）、整机空目录说明（既有）、**`.kind-chip.chip-warn`（新，无元数据徽标）**、`.match-hint.warn`（文字色） |
| danger | `color-mix(in oklch, var(--color-destructive) 10%, transparent)` | `var(--color-destructive)` | `.error-state` / `.test-error` / 删除确认（既有） |
| success | `color-mix(in oklch, var(--color-success) 10%, transparent)` | `var(--color-success)` | `.dot.good` / `.fm-notice`（既有）、**`.match-hint.ok`（文字色）** |

- 强调色（`--color-primary`）每屏可见处 ≤2：目的地 tab = 「添加目的地」+「保存」；软件备份 tab = 「下载并重建」1 处；整机 tab = 「创建整机基线」1 处。
- 字重只用 400 / 500（既有 `.section-title` 500），不新增 600/700；`.category-tab.active` 的 600 是既有组件，不改。

### 10.3 语义类归属（按 03 §2.4 A4 裁决）

- **本轮不抽全局 css**（`src/styles/backup-shared.css` 方案被否决：`.dest-row/.dest-main/.dest-title/.dest-meta/.kind-chip/.skeleton-list/.field-error` 已被 4+ 个文件各自 `scoped` 重复定义，全局化会改层叠与优先级，无视觉回归基线时风险 > 收益；记入技术债，v2 再做）。
- **规则**：三个 tab 各自 `<style scoped>` 自带所需规则（照抄既有值，不改值）；公共 **TS** 只抽 `src/modules/settings/components/destinationKind.ts`（`kindLabelKey`，两处消费者：`BackupDestinationsTab.vue` 目的地行、`FullmachineTab.vue` 复选行 kind chip）。
- **必须删的残留（03 §2.4 A4）**：`FullmachineTab.vue:472-475` 的重复 `<style scoped>` 开标签 + 从 `BackupSyncTab.vue` 误粘的 `.backup-sync-tab` 整块（含只服务被删控件的 `.fm-control select[multiple]`）。删完后 `FullmachineTab.vue` 的 scoped 样式只保留它自己用到的类（其中 `.kind-chip` / `.section-head` / `.section-title` / `.section-desc` / `.empty-state` / `.dest-row` / `.dest-title` / `.dest-meta` 需在 `FullmachineTab.vue` 自己 scoped 内保留一份——**必须核对模板里每个语义类都有对应 scoped 规则**，否则删掉误粘块后整机 tab 会掉样式；这是本轮最容易被漏掉的回归点，见 §12 #3）。
- **各 tab 新增的 scoped 类**：
  - `BackupDestinationsTab.vue`：无新增（纯搬运）。
  - `BackupSyncTab.vue`：`.chip-warn`（`.kind-chip` 变体）、`.match-hint`（+ `.ok` / `.warn`）、`.restore-field`、`.restore-target`。
  - `FullmachineTab.vue`：`.fm-dest-picker` / `.field-label` / `.fm-dest-options` / `.fm-dest-option`（+ `.is-checked` / `:disabled` / `:has(input:focus-visible)`）/ `.fm-dest-name` / `.fm-dest-empty`。

### 10.4 图标（mdi 子集，禁 emoji）

| 图标 | 状态 | 用处 |
|---|---|---|
| `mdi:folder-network-outline` | **新增引用**（须跑 `node scripts/gen-icons.mjs`） | 「备份目的地」tab 图标 |
| `mdi:link-variant` | 已有（测试连接在用） | `.match-hint.ok` 自动匹配成功 |
| `mdi:alert-outline` / `mdi:alert-circle-outline` | 已有 | `.match-hint.warn` / 错误态 / 降级横幅 |
| `mdi:information-outline` | 已有 | `save-hint` |
| `mdi:shield-lock-outline` | 已有 | 脱敏 chip（既有） |
| `mdi:plus` / `mdi:pencil` / `mdi:delete-outline` / `mdi:refresh` / `mdi:cloud-upload-outline` / `mdi:backup-restore` / `mdi:download` / `mdi:circle-outline` | 已有 | 沿用 |

- 尺寸沿用既有：16px 行内 / 20px 按钮内 / 12px 在 chip 内（既有 `.kind-chip svg`）。全部是 `mdi:` 文本标识，**零 emoji**。

---

## §11 P0 自检与签名特征

### 11.1 P0 / 红线自查

| 项 | 结论 |
|---|---|
| 禁 emoji 作功能图标 | 通过：全文图标均为 `mdi:*` 文本标识；无 emoji 字符 |
| 禁紫→粉渐变 / 渐变文字 | 通过：无渐变，强调色只有既有 `--color-primary` 纯色 |
| 禁 AI 模板味（Lorem / Welcome to / 空洞占位） | 通过：全部文案为真实中文功能文案 |
| 禁硬编码色值 | 通过：新增样式只用 `var(--color-*)` 与 `color-mix(in oklch, …)` 派生；零 hex |
| 禁默认系统字体直出 | 通过：沿用既有 `--font-sans` / `--font-mono` |
| 禁「数字编号 section」/ eyebrow 标签 / 彩色侧条 | 通过：无 01/02 编号、无小标签、无侧条 |
| 零新增设计令牌 | 通过：§10.1 四组刻度与 §10.2 语义四件套全部沿用既有；新增的只有 scoped 布局规则与 `.chip-warn` / `.match-hint` 两个语义变体，无新 token |
| 组件状态矩阵 | 多选控件覆盖默认/选中/空/禁用/任务中禁用；列表覆盖加载/空/错误/有数据/成功；匹配提示覆盖 ok / warn / 无 |
| 焦点可见 + 键盘可达 + reduced-motion | 通过：全局 `:focus-visible` + `:has(input:focus-visible)`；原生 checkbox/radio/select；无新增动效 |
| 对比度 | 通过：全部文字/背景组合沿用既有 token（light/dark 由 main.css 保证）；选中态与未选中态文字对比度均 ≥4.5:1；warning 文字配图标双信号 |

### 11.2 三个视觉决定各一句理由（design-tells §三·规则二）

- **checkbox 列表（而非 chip 多选 / 原生 multiple）**：原生 checkbox 自带键盘与读屏语义，窄列里纵向排列不折行，选中态用「勾号 + 主色边框 + 6% 主色底」三重可辨，与既有 `.dest-row.selected` 同语言。
- **远端行主标题用「显示名 版本」而非文件名**：用户的问题是「看不出是哪个软件的备份」；文件名是机器标识，软件名+版本才是人的判断依据，文件名降到副行仍可核对。
- **匹配提示用 `.match-hint` 独立一行而非 tooltip**：自动匹配的结果决定「下载到哪个实例」这个不可逆动作的落点，必须常驻可见、可被读屏播报（`role="status"`），不能藏在 hover 里。

### 11.3 签名特征自查（≤2）

命中 **0** 条：无 shadcn 默认皮、无 AI 紫渐变、无渐变标题字、无霓虹发光、无 emoji 图标、无居中 hero + 三卡、无 `rounded-2xl` 一把梭、无 italic serif hero、无等距大留白、无无意义微动效、无库存插画、无默认三档定价表。

**遮住 logo 还认得出吗**：认得出——设置页的 `max-w-2xl` 容器、`.dest-row` 行结构、`.kind-chip` 徽标、`save-bar` 显式保存心智是 opx 设置页已有的识别度；本设计只是把同一套语言拆成三个各司其职的 tab，不引入第二套视觉。

---

## §12 对齐结果与实现注意事项

### 12.1 与架构师 `03-ia-fix-spec.md` 的对齐结果（§2.4 A1–A4，已闭环）

| # | 初稿（本文 v1） | 03 裁决 | 本文 v2 落地 |
|---|---|---|---|
| A1 | 远端行扁平三字段 `software_name/software_version/source_key` | 否。改 `manifest: RemoteManifestSummary \| null` 嵌套；显示名走 `softwareDisplayName()`；时间优先 `manifest.created_at`；徽标三态分开 | §6.1 / §6.5 重写；`backupTransferMatch*` 系列 key 全部删除 |
| A2 | 自动匹配 `key + version` 全等 | 采纳；多候选取第一个；同 key 异版本 → 不预选 + `backupTransferVersionDiffHint`；保护用 `watch` 不用 `@change` | §6.2 重写（`pickAutoTarget` / `versionDiffHint` / `watch(restoreRemoteKey)`） |
| A3 | tab key `destinations`、组件 `DestinationTab.vue` | 部分采纳：key 改 `backupDestinations`、组件 `BackupDestinationsTab.vue`；位置第 5 + icon + 复用 `backupDestinations` 标签采纳 | §2.1 / §3 全文改名；`TAB_KEYS` 4 处改动点列清 |
| A4 | 抽 `src/styles/backup-shared.css` | 清残留：做；抽全局 css：不做（本轮 out-of-scope） | §10.3 改为「各自 scoped 自带 + 只抽 `destinationKind.ts`」，并补删残留后的回归核对点（#3） |

### 12.2 实现注意事项（给前端 / QA，均为本文核查发现）

| # | 事项 | 说明 |
|---|---|---|
| 1 | `--color-primary-soft` 该变量在 `main.css` 不存在（03 P12） | `main.css` 只有 `--color-primary`（三套主题各一份）与 `--color-primary-foreground`，没有 `--color-primary-soft`；照抄会得到透明底、选中态只剩边框。03 §3.2 与本文 §5.1 均已定为 `color-mix(in oklch, var(--color-primary) 6%, transparent)`（与 `.dest-row.selected` 同值；不要与 `.kind-chip` 的 12% 混用） |
| 2 | 删旧 save key 前要改 `FullmachineTab.vue` 两处引用（03 P11 / §5.2） | `:464`（定时块「保存」按钮）`$t('backupSyncSave')` → `$t('save')`（复用通用 key）；`:269` `toast(t('backupSyncSaved'))` → `t('fullmachineScheduleSaved')`（新增第 16 key）。改完再 grep 零引用才删 4 个旧 key；漏改 = 按钮文字空白 |
| 3 | 删 `FullmachineTab.vue` 误粘样式块后要核对语义类 | 删掉 `:472-475` 的重复 `<style scoped>` + `.backup-sync-tab` 整块后，`.kind-chip` / `.section-head` / `.section-title` / `.section-desc` / `.empty-state` / `.dest-row` / `.dest-title` / `.dest-meta` 必须确认在 `FullmachineTab.vue` 自己的 scoped 里仍有定义（或只保留本 tab 模板用到的那些），否则整机 tab 掉样式 |
| 4 | `mdi:folder-network-outline` 要进子集 | 加完 tab icon 引用后跑 `node scripts/gen-icons.mjs`，否则离线渲染空白 |
| 5 | `UploadTargetDialog.vue:145` 跳转 tab 改 `backupDestinations` | 漏改会把「管理目的地」带到「软件备份」tab |
| 6 | 本文 v1 的 `goBackupDestinations` / `backupTransferMatch*` / `backupTransferMetaSourceMissing` / `fullmachineUploadDestCount` 等 key **作废** | 按 §9 清单为准，不要按 v1 记忆实现 |
| 7 | `02-ui-design.md` §2.1 仍写「整机区在 `BackupSyncTab` 内、`save-bar` 前」 | 历史文档留档不改；以本文 + 03 为最新 IA 口径 |

---

## §13 交付对账

| 上游条目 | 本文落地 |
|---|---|
| 用户问题 1（多选看不清） | §5.1 checkbox 列表（DOM + 样式 + 四态 + 三重选中态）+ §5.2 文案区分 |
| 用户问题 2（目的地设置位置不对） | §2 七 tab 信息架构 + §3 备份目的地 tab（搬运清单 + 保存栏归属 + 四态） |
| 用户问题 3（看不出软件 / 无法选实例） | §4.2 去重复下拉 + §6.1 行结构（显示名 版本 + 三态徽标）+ §6.2 自动匹配 + §6.3 提示行 |
| 用户问题 4（提取公共设置） | §2.2 职责边界 + §3.1 数据归属（写只在目的地 tab，另两 tab 只读引用） |
| 拍板决策 1（独立第 7 tab） | §2.1 tab 5 = `backupDestinations` + §3 全节 |
| 拍板决策 2（软件备份 / 整机备份 边界） | §2.2 边界表 + §4 软件备份 tab 结构 + §5.4 整机 tab 不变部分 |
| 拍板决策 3（sidecar 软件名 + 自动匹配 + 旧备份补录） | §6.1 / §6.2 / §6.5 + §4.4 需补录态 |
| `03-ia-fix-spec.md` §2.4 A1–A4 | §12.1 四条裁决逐条落地（字段嵌套 / 自动匹配 / tab key / 样式清理） |
| `03-ia-fix-spec.md` §3.1–§3.4 | §5.1 DOM 与类名逐字采用；§5.2 文案表；§5.3 脱敏 chip |
| `03-ia-fix-spec.md` §4.1–§4.5 | §6 全节（行渲染 / 列表隔离 / 自动匹配 / `watch` 保护 / 无 sidecar 回退） |
| `03-ia-fix-spec.md` §5 | §9 逐条对齐（16 新 + 2 改值 + 4 删除 + 复用表） |
| `02-ui-design.md` §7 四组刻度 / 语义四件套 | §10.1 / §10.2 原值复述，零新增 token |
| `03-ui-ux-design.md` 屏 E / §4.8 | §4 保留屏 E 行结构与四态；§3.2 保存心智收拢到目的地 tab 一处 |
| `ui-judgment.md` / `ui-acceptance.md` / `design-tells.md` | §0.3 逐条落地；§7 三项交互决策；§8 可访问性；§11 自检 |

> 交接：本文 + `03-ia-fix-spec.md` 交前端（Phase 3B）。前端实现时若需新增语义类 / 新 key / 新图标，先回本文登记，不得在组件内写死 hex、中文或 emoji。
