# 03 · UI/UX 设计 — 备份文件远程传输

> 项目：opx（Tauri 2 + Rust `opx-core` + Vue 3） · 设计师：颜好看 · 日期：2026-12-17
> 状态：设计稿（待 team-lead 一致性对齐 + 用户确认后，另起分支实现）
> 本轮范围：**只出设计，不写组件代码、不开分支**。
> 上游消费：架构师 `02-technical-spec.md`（数据模型 / 命令 / 事件契约唯一来源）、PM `01-research-and-decisions.md`（U-01 / AC-01~AC-13）。
> 铁律：本文出现的每个字段、状态值、event 名、命令名都来自上述两份文档。**前端不得自造字段**（例：`phase`/`percent` 只存在于 progress 事件，不属于 `TransferJob`，详见 §3.3 边界说明）。

---

## §0 知识库落地对账（读完必落地，逐条写明按哪条改了什么）

| 知识库 | 落地条款 | 本文的具体改动 |
|---|---|---|
| `ui-judgment.md` §二 | Toast 宿主必须比触发者活得久；失败时数据不许消失；Toast 不做进度 | §4.1 定死：入队/删除这类**瞬时结果**走全局 Toast（宿主在 body 覆盖层，不在弹层内）；删除目的地失败时**该行保留**；传输进度**不用 Toast**，落在历史行内（§3.3） |
| `ui-judgment.md` §一.6 | 一个页面只有一种加载处理 | §4.3 定死：列表类一律**骨架屏**、组件级测试连接用**按钮内 spinner**、无页面级裸 spinner 角落散落 |
| `ui-judgment.md` §二·错误文案 | 中文短提示句末省略"。"；提示不撑破布局 | §6 文案清单全部按此写；长错误串用 `overflow-wrap` + 就地浮层，不挤压行内 |
| `UE-FLOWS.md` §2 | 多步表单：进度可见 / 可回退 / 分步校验 | §3.1 目的地向导固定显示"第 N / 4 步"，上一步保留已填字段，每步只校验本步字段 |
| `UE-FLOWS.md` §4 | 破坏性操作写清具体后果 | §3.1 删除目的地确认文案写明"删后不再上传，历史记录仍可查（软删）"，不用"确定删除吗" |
| `UE-FLOWS.md` §3 | 错误提示贴近字段，不用 `window.alert` | §4.2 字段级校验信息置于字段下方；全局用现有 `confirmAsync`/`toast` |
| `design-tells.md` §三 | 每个视觉决定必须有一句理由；P0 无 emoji、无紫粉渐变 | §7.1 给主色/圆角/字重各一句理由；§7.2 签名特征自查 0 条；全文图标均为 `mdi:` 文字标识 |
| `token-standard.md` §一/四 | 四层 Token、语义色四件套、每屏强调色 ≤2 处 | §7 令牌映射表：复用 main.css 已有 token，**零新增**；info/warning/danger/success 四件套逐一列出 |
| `desktop-app.md` §二 | 进程边界、IPC 白名单、参数校验 | §2.3 与 §4.5：所有数据经架构师 §7 命令出入，渲染进程只拿 status 不拿 secret，Web 端按钮 `v-if="isDesktop"` |
| `02-technical-spec.md` §3.5（范围变更契约，先读全文再改） | 路径预设三选项落盘值逐字节对齐；8 变量只抄权威表不自造；时间基准＝快照生成时间 | §3.1 向导第 2 步新增「路径组织方式」下拉三预设 + 8 变量速查 + 只读实时预览；§4.9 预览联动与非法即时校验；§6 新增文案与 2 个错误 key 双份；§8 三项预设与时间基准标为已确认；§9 加"路径预设 UI 对齐 §3.5"对账行 |

---

## §1 设计主张与两处关键决定

### 1.1 一句话主张

> **这是一台安静、可靠的运维仪表：状态先于装饰，每个数字都有出处，每个失败都有下一步。**

- 模式判定：**Operate**（运维工具），寄存器：**Product**（设计服务产品，标杆是 Linear / Vercel / Stripe 的可信感），不是 Persuade，不写 hero、不写营销文案。
- 三轴刻度：`Variance=3`（工具界面要可预测，不做非对称花活）/ `Motion=2`（仅功能性动效，150ms 收敛）/ `Density=6`（状态列表中等偏密，用 `divide-y` 分组而非一堆卡片）。
- 对标：现有 opx 设置页（同一套紧凑行布局）+ Stripe Dashboard 的状态徽标语义。

### 1.2 两处关键决定（不是化妆式换色）

**决定一：传输的进度、失败、完成全部"就地持久化"到传输历史行，Toast 只负责瞬时结果。**
- 依据：`ui-judgment.md` §二——传输是长任务（架构师 §6.3 job budget 10min），Toast 寿命短且宿主可能随弹层卸载；消息寿命长于产生它的表面时，必须绑定到一个持久表面。
- 做法：取消/失败/完成是**历史行的状态变化**；只有"已加入上传队列""目的地已保存"这类瞬时确认才用全局 Toast。弹层关闭后进度不丢，用户可随时回来看。
- 代价：用户点完"开始上传"需知道去哪看 → 弹层关闭时 Toast 文案明确写"已加入上传队列，可在『传输历史』查看"，并附一个跳转链接式按钮。

**决定二（用户决策卡已拍板，覆盖初稿）：目的地管理放进系统设置页 `/settings` 新增的「备份同步」tab，不建独立路由。**
- 用户原话：「备份数据同步配置设置应该在系统设置中新开一个tab页来配置」。初稿的独立路由页方案已被否决，本版全部按此改写。
- 做法：`SettingsPage.vue` 的 `settingsTabs` 增一项「备份同步」（tab 值如 `backupSync`），tab-pane 内承载目的地列表 + 添加/编辑向导 + 自动上传开关；不再新增侧边栏入口、不再有 `/backup-destinations` 路由。
- **必须处理的既有冲突**：架构师 §3.1 决定目的地配置走独立 `destinations.json` + 显式命令保存，而 SettingsPage 其余分区是 400ms watch 自动保存、无保存按钮。同一页面出现**两套保存心智**，是本方案最大的落地风险——处理办法见 §3.1「两套保存心智的视觉区分」与 §4.8：该 tab 内表单独立标注「需点保存」，目的地字段**不得进全局 settings 模型、不得进 watch 依赖数组**。
- 代价：同页两套保存逻辑需前端严格隔离；用户在该 tab 需多点一次「保存」，靠文案与按钮位置消除混淆（详见 §3.1/§4.8）。

> 决定一为设计主动决定；决定二已由用户拍板。其余视觉一律复用现有系统，不另起配色。§8 已按拍板结果更新为已确认项。

---

## §2 信息架构与落点

### 2.1 导航与页面层级

```
MainLayout 侧边栏
├── /software  软件管理
│   └── [备份恢复弹窗 BackupRestoreDialog.vue]（既有，Teleport to body）
│       ├── 实例选择器（既有，顶部）
│       ├── Tab 1「快照列表」（既有）
│       │   ├── 创建快照区 / 定时备份区（既有）
│       │   └── 快照行：[恢复] [删除]（既有）+ [上传到…]（NEW, v-if="isDesktop"）
│       │        └── 点击 → [目标选择弹层]（NEW, 多层浮层，见 §3.2）
│       │             └── 确认 → upload_snapshot → Toast → 自动切到 Tab 3
│       ├── Tab 2「一键重置」（既有，不动）
│       └── Tab 3「传输历史」（NEW）—— 作用域 = 当前选中实例
│            ├── 活跃任务区（Queued/Running，行内进度 + 阶段）
│            └── 历史区（终态，分页 list_transfer_history）
└── /settings  设置（既有路由，不新增路由/侧边栏入口）
    ├── 既有各 tab（通用 / 外观 / 安全 …）：400ms watch 自动保存，无保存按钮
    └── Tab「备份同步」（NEW，追加到 settingsTabs，如 backupSync）—— 同页第二套保存心智
        ├── 页面级提示条（降级 / TLS 关闭 / 「需点保存」，条件显示）
        ├── 目的地列表（每行：名称/类型/地址/状态/凭证状态/操作）
        ├── [添加目的地]（NEW 向导弹层，4 步，按 kind 分支字段）
        ├── 每行的自动上传开关（set_auto_upload）
        ├── 传输策略（可选折叠区，get/set_transfer_policy）
        └── 分区底部 [保存] 按钮（save_backup_destination 等显式命令）—— 仅本 tab 有
```

### 2.2 落点决策说明

| 功能 | 落在哪里 | 为什么 |
|---|---|---|
| 手动上传入口 | 快照行「上传到…」按钮 | 架构师 §5.1 明确；触发对象就是该快照，上下文最近 |
| 目标选择 | 快照行上层弹层（非新页面） | 多目的地多选是短决策，弹层比跳转轻；复用全局 `.dialog-close` |
| 传输历史 | 备份弹窗第三 Tab | 架构师 §2.1 分层图已指定；且按 `installed_id` 过滤，弹窗自带实例选择器，天然对齐 `list_transfer_history(installed_id, …)` |
| 目的地管理 | 设置页 `/settings` 新增「备份同步」tab | 用户决策卡拍板（§1.2 决定二）；不新增路由/侧边栏入口 |
| 自动上传开关 | 「备份同步」tab 每行 | `auto_upload` 是 Destination 字段，配置粒度=目的地（`set_auto_upload(installed_id, dest_ids, enabled)`） |
| 与设置页其他分区的关系 | 同页、独立分区、**两套保存心智** | 该 tab 走显式保存 + `destinations.json`，字段不进全局 settings / watch；其他分区保持 400ms 自动保存。视觉区分见 §3.1/§4.8 |

### 2.3 与主理人已锁决策的对应

| 锁定决策 | UI 落点 |
|---|---|
| ① 目的地全部、分阶段 | 向导第一步列出全部 6 种 kind；未上线的 kind 显示「即将支持」且不可选（**Phase 1：`local_dir`/`sftp`/`webdav` 可选；`ftps`/`cloud_api` 置灰**，与架构师 §7 分期一致），不隐藏以免用户以为不存在 |
| ② 手动 + 自动 | 手动=§3.2 弹层；自动=§3.4 每行开关 + 阶段说明 |
| ③ 凭证 OS 库优先、降级本地加密 | §3.4 凭证状态徽标 + 降级警告 + §4.4 显式确认门 |
| ④ 本轮只出设计 | 本文不含任何组件代码改动 |
| ⑤ 配置入口放系统设置页（用户决策卡新增） | 「备份同步」tab，同页两套保存心智，见 §1.2 / §3.1 / §4.8 |

---

## §3 关键界面逐屏设计

> 每屏统一按「主角 → 字段/控件 → 状态 → 空/错/加载态」写。所有字段名严格取自架构师 §3.3 TS 模型；所有按钮绑定的命令严格取自 §7，事件取自 §5.4。

### 3.1 屏 A：设置页「备份同步」tab（原独立路由页方案已否决）

**主角**：一张"我把所有快照往哪儿送"的清单。第一眼看到的是**目的地名称 + 类型 + 是否连通 + 是否自动上传**，不是一堵表单。

**布局**：在既有 `SettingsPage.vue` 的 `CategoryTabs` 追加一项「备份同步」（tab 值如 `backupSync`）；沿用设置页现有 `PageHeader`（icon=`mdi:cog`、title=`settings`，**不新增页面级 PageHeader**），仅 tab-pane 内加一行小标题 `backupDestinations`。tab 内容沿用设置页 `max-w-2xl` 容器（见 §7.1 容器宽的取值理由）；顶部一行操作区（左侧说明，右侧主按钮「添加目的地」）；列表用 `divide-y divide-border` 分组行（Operate 模式，不用等宽卡片网格）。

**两套保存心智的视觉区分（硬性，必须落地）**：
- 同页其他 tab 是 400ms watch 自动保存、**无保存按钮**；本 tab 是显式命令保存 + 独立 `destinations.json`，**必须有保存按钮**。
- 视觉手段：① 本 tab 顶部固定一条说明行（中性底、`mdi:information-outline`，文案 `backupSyncSaveHint`）：「此页内容需点『保存』后生效，不会自动保存」；② tab 底部放一个 `.dialog-footer` 风格的分区底栏，右侧主按钮 `[保存]`（`btn primary`，文案 `backupSyncSave`），仅本 tab 出现；③ 未保存的字段改动用 `backupSyncUnsaved` 提示（「有未保存的修改」）跟在保存按钮左侧，保存成功后全局 Toast `backupSyncSaved`。
- 实现隔离（写给前端的红线）：目的地字段/向导表单模型**不得进入 SettingsPage 的全局 settings 模型、不得进任何 watch 依赖数组**；本 tab 只在点「保存」时逐个调 `save_backup_destination` 等 §7 命令。这样即使同页也不会被 400ms watch 误存或漏存。

**Phase 1 可见性**：向导第 1 步的 kind 单选中，`local_dir`/`sftp`/`webdav` 可选；`ftps`/`cloud_api` 置灰显示「即将支持」且不可提交（与架构师 §7 分期一致）。`smb` 在第一阶段同样置灰（架构师 §7 第四阶段）。

**列表每行字段映射**（全部来自 `Destination` + `get_destination_credential_status`）：

| 展示位 | 数据来源 | 呈现规则 |
|---|---|---|
| 名称 | `name` | 13px，主行；`enabled=false` 时整行降一档明度但**文字仍达 4.5:1** |
| 类型徽标 | `kind` | `local_dir→本地目录` `sftp→SFTP` `ftps→FTPS` `webdav→WebDAV` `smb→SMB` `cloud_api→网盘`；`cloud_provider` 有值时后缀显示厂商名 |
| 目标地址 | `remote_base`；`host`/`port` | 本地目录显示绝对路径；sftp/ftps 显示 `host:port · remote_base`；webdav 显示 URL。长路径截断 + `title` 全量提示 |
| 生效范围 | `installed_ids` | 空数组显示「全部实例」；否则显示「N 个实例」+ hover 展开名称 |
| 自动上传 | `auto_upload` | `SwitchBtn`，切换调 `set_auto_upload(installed_id, dest_ids, enabled)`；关闭态旁显示"仅手动" |
| 凭证状态 | `get_destination_credential_status` → `{backend, has_secret}` | `OsKeyring→系统凭据库` `LocalEncrypted→本机加密保存`（琥珀色）`!has_secret→未设置凭证`（提示色）。**永不显示 secret 本身** |
| 连通状态 | `test_backup_destination` → `TestResult{ok, latency_ms, error_code?}` | 绿点「已连通 · 128ms」/ 红点「无法连接」（点开看 `error_code` 的中文文案）；未测试显示灰点「未测试」 |
| 保留数 | `keep_count` | 行尾次要信息「远端保留 {keep_count} 份」 |
| 操作 | — | 「测试连接」（按钮内 spinner）、「编辑」（打开向导预填）、「删除」（二次确认，软删） |

**添加/编辑向导（弹层，4 步）** —— 依据 `UE-FLOWS.md` §2：顶部固定"第 N / 4 步"＋分段进度条，「上一步」「下一步」按钮，回退不丢已填内容。

| 步骤 | 字段（均来自 `Destination`） | 校验与分支 |
|---|---|---|
| 1 · 选类型 | `name`（必填）、`kind`（单选） | Phase 1 仅 `local_dir`/`sftp`/`webdav` 可选；`ftps`/`cloud_api`/`smb` 置灰 + 「即将支持」，`save_backup_destination` 只接受已上线 kind；编辑时 `kind` 锁定不可改（改类型=新建一条） |
| 2 · 连接信息 | 通用：`remote_base`（必填）、`path_template`（**不再裸填模板**，由「路径组织方式」预设决定，详见本节专节）、`keep_count`（数字，默认 5）<br>按 kind 追加：`local_dir` 无额外；`sftp`/`ftps` 加 `host`、`port`、`username`，`ftps` 再加 `tls_mode`（explicit/implicit/none）；`webdav`/`cloud_api` 的 `remote_base` 为 URL，`cloud_api` 加 `cloud_provider`；`smb` 加 `host` | 每步只校验本步字段；路径模板合法性见本节专节（未知变量/非法字符/超长 → 就地报错「路径模板不合法：含未知变量、非法字符或超长」，对齐 §8.1 两次校验）；URL 非 https 且非回环/已授权局域网 → 提示「这是内网地址」并要求勾选确认（对齐 §8.2） |
| 3 · 凭证与证书 | secret 输入框（`type="password"`，提交一次后**不回显**，编辑时显示「已设置凭证 · 如需更换请重新输入」）；`accept_invalid_certs` 勾选 | `accept_invalid_certs=true` → 常驻红条「已关闭证书校验，存在中间人风险」（§8.3）；OS 库不可用需降级时，显示显式确认块（§4.4），**不静默**。写凭证走 `set_destination_credential`，返回 `BackendKind` 回填徽标 |
| 4 · 生效与保存 | `enabled`、`auto_upload`、`installed_ids`（多选实例，空=全部）；提供「测试连接」预检 | 「测试连接」调 `test_backup_destination`（需先保存拿 id）；未测可保存但列表标「未测试」；保存调 `save_backup_destination` |

**向导第 2 步 ·「路径组织方式」字段（范围变更新增，契约源：架构师 §3.5）**

`path_template` 不再让用户输入裸模板串，改为「下拉预设 + 仅自定义时展开输入框」。三个选项的 value 即字段落盘值，逐字节抄自架构师 §3.5.2，**前端不得自行拼装默认值**（架构师 §3.3 建议在模型旁导出 `PATH_TEMPLATE_PRESETS = {labelKey, value}[]`）。

| 下拉选项（labelKey） | 下拉 value（= `path_template` 落盘值） | 渲染等价模板（仅作说明，非落盘值） | 一句人话说明 |
|---|---|---|---|
| 默认（传统）`backupTransferPathDefault` | `null`（写回 **null，不是空串 `""`**；旧配置缺字段反序列化也为 null） | `{source_key}/{installed_id}/` | 保持现在的目录结构，已有目的地和旧数据都不受影响 |
| 按年/月/日 + 软件（新）`backupTransferPathByDate` | `"{yyyy}/{MM}/{dd}/{name_version}/"`（含结尾斜杠；`yyyy`/`dd`/`name_version` 小写、`MM` 大写，逐字节锁定） | 同 value | 按备份生成那天归档，每天再按软件名+版本分一个文件夹 |
| 自定义（高级）`backupTransferPathCustom` | 展开输入框，值为用户手填模板串（可组合任一变量，仍走清洗） | 取决于模板 | 自己用变量拼目录，适合已有目录规范的高级用户 |

> **别混两个值**：选「默认」时下拉 value 是 `null`（落盘），`{source_key}/{installed_id}/` 只是旁注的"等价渲染"说明文案，不写进 `path_template`。空串 `""` 视为配置错误（§3.5.2），下拉不提供空串项、自定义输入框不允许空串提交（见 §4.9）。

**变量速查（8 个，逐字抄架构师 §3.5.1，前端不得自造变量）**：在下拉下方以常驻折叠区/小字表列出，自定义输入框获得焦点时常驻展开。

| 变量 | 含义 | 取值来源 |
|---|---|---|
| `{source_key}` | 软件内部 key | `SnapshotMeta.source_key`，机器可读 |
| `{installed_id}` | 已装实例 id | enqueue 入参，区分同一 key 的多实例 |
| `{name}` | 软件**显示名** | manager 的 `InstalledSoftware.name`，**不是**用户对快照起的备注名 |
| `{version}` | 软件版本 | manager 的 `InstalledSoftware.version` |
| `{name_version}` | 显示名+版本拼接清洗，如 `PostgreSQL-16.2` | `{name}` + `-` + `{version}` 拼接后清洗 |
| `{yyyy}` | 快照生成年（4 位） | `SnapshotMeta.created_at` 解析 |
| `{MM}` | 快照生成月（2 位补零） | 同上 |
| `{dd}` | 快照生成日（2 位补零） | 同上 |

- 时间基准：日期只认**快照生成时间** `SnapshotMeta.created_at`，不是上传时间、不是系统当前时间；同一快照重传/断点续传目录不变（用户已锁定，§3.5.3）。
- 名称口径：`{name}`/`{version}` 取 manager 里已装实例的显示值，**不是**用户给快照起的备注名（§3.5.1 关键区分）。
- 清洗口径（速查下方灰色说明行）：空格折叠为 `-`，非法字符 `< > : " / \ | ? *` 删除（§3.5.4）。

**实时路径预览（只读）**：
- 位置：紧接「路径组织方式」控件下方，一个中性底只读预览块，目录段用 `--font-mono`（见 §7.1 令牌），随下拉/输入实时更新（联动规则见 §4.9）。
- 结构：分两段展示——目录段 + 文件名段。选「按年/月/日 + 软件」时示例：
  - 目录（由模板渲染）：`2026/12/17/PostgreSQL-16.2/`
  - 文件名（固定，不可改）：`20261217_093104.zip`
  - 拼起来：`2026/12/17/PostgreSQL-16.2/20261217_093104.zip`
- 预览上方一行小字 `backupTransferPathPreviewHint`：「示例数据预览，真实路径以上传时快照为准」。
- 文件名恒为 `<snapshot_id>.zip`，**模板只决定目录、不决定文件名** → 预览里文件名段**只读、无输入框、不暗示可编辑**（§3.5.4 第 5 条；§8.1 故不引入 zip-slip 面）。
- 选「默认」预览 `postgresql/ins_8f3a…/20261217_093104.zip`；选「自定义」按已填模板渲染，模板为空/未填完时预览区显示 `backupTransferPathPreviewEmpty`「填好模板后这里显示目录预览」，不渲染空串。
- 预览不触发任何命令：纯前端用固定示例数据渲染（示例 `source_key=postgresql`、`installed_id=ins_8f3a…`、`name=PostgreSQL`、`version=16.2`、`created_at=2026-12-17T09:31:04+08:00`、`snapshot_id=20261217_093104`），不调后端、不写盘。

**状态**：
- 加载：列表用骨架屏（形状对齐真实行：徽标 + 两行文字 + 右侧开关）。
- 空态：「还没有备份目的地。添加一个，把快照存到别的机器或网盘。」＋主按钮「添加目的地」（UE-FLOWS §1：一句话 + 一个动作）。
- 错误：配置版本不兼容（`backupTransferConfigVersion`）→ tab 内居中错误态 + 「重试加载」；不静默清空列表、不影响设置页其他 tab。
- Edge：超长路径截断；`installed_ids` 引用了已删除实例 → 显示「1 个实例已不存在」提示，不崩。
- 保存态：见本节「两套保存心智的视觉区分」——未保存时 `[保存]` 可用并显示 `backupSyncUnsaved`，保存中 spinner + 禁用防连点，成功 Toast `backupSyncSaved`，失败保留表单并用 Toast 报具体原因。

### 3.2 屏 B：「上传到…」目标选择弹层

**主角**："这份快照要送到哪几个地方"。不是文件选择器，是**带健康状态的目的地多选清单**。

**触发**：快照行 `[上传到…]`（图标 `mdi:cloud-upload-outline`，`v-if="isDesktop"`，需重跑 `node scripts/gen-icons.mjs`）。弹层复用全局 `.dialog-close`。

**内容**：
- 头部一行快照上下文：`snapshot_id` / 创建时间 / `size_bytes`（复用现有 `formatBytes`/`formatTime`），让用户确认选的是哪份快照。
- 目标列表：来自 `list_backup_destinations`，仅 `enabled=true` 可选。每行一个 checkbox + 名称 + 类型徽标 + 凭证状态 + 连通状态 + **单个目标的可传状态**：
  - 「可上传」：凭证已设、连通正常 → 可选。
  - 「凭证缺失」：来自 `CredentialMissing` → checkbox 禁用，行尾提示「先去设置凭证」（可点跳 `/settings` 的「备份同步」tab）。
  - 「不可达」：`test_backup_destination` 失败 → checkbox 仍可选（允许重试传输），但显示琥珀提示「可能无法连接，上传会自动重试 3 次」。
  - 「已上传过」：对该 `(snapshot_id, dest_id)` state 为 `Succeeded/Skipped` → checkbox 默认不勾，显示「已上传，重复选择将跳过」（幂等可视化，对齐 AC-02 与架构师 §6.4）。
- 默认选择：**全选"可上传"目标**（减少点击），用户可取消勾选；无可选目标时主按钮禁用。

**状态**：
- 加载：列表骨架屏（与真实目标行同形）。
- 空态（无可用目的地）：「没有可用的目的地，先去添加一个。」＋按钮「管理目的地」→ 跳 `/settings` 并切到「备份同步」tab（路由 query 或 store 指定 tab，避免用户自己去翻）。
- 错误：`NoDestination` → 就地提示，不清空已勾选项。
- 提交：调 `upload_snapshot(installed_id, snapshot_id, dest_ids)`，立即返回 `Vec<TransferJob>`(status=`Queued`) → 关闭弹层 → 全局 Toast「已加入上传队列，可在『传输历史』查看」→ 自动切到 Tab 3。

### 3.3 屏 C：传输进度与历史（备份弹窗 Tab 3）

**主角**："正在传什么、传到哪一步、失败的为什么、下一步点哪"。**状态优先于图表**——用行内状态徽标 + 细进度条，不用大号仪表盘数字。

**两个分区**：
1. **活跃任务**（`status ∈ {Queued, Running}`）：置顶，最多渲染当前实例下全部活跃 job。
2. **历史记录**（终态）：`list_transfer_history(installed_id, page, limit)`，分页默认 20、上限 100；顶部有「刷新」按钮。

**每条 `TransferJob` 的字段映射（严格对齐 §3.2/§3.3）**：

| 展示位 | 来源字段 | 呈现 |
|---|---|---|
| 快照 | `snapshot_id` | 13px `.mono`，可复制；`source_key` 作为次要信息 |
| 目的地 | `destination_id` → 本地映射 `Destination.name` | 名称 + 类型徽标；映射不到（软删目标）显示「已删除的目的地」而非裸 id |
| 状态徽标 | `status` | `Queued→排队中`(中性) `Running→传输中`(info 蓝) `Succeeded→已完成`(success 绿) `Failed→失败`(danger 红) `Cancelled→已取消`(中性) `Skipped→已跳过`(中性)；**文字+颜色双信号**（无障碍，不靠颜色单独传达） |
| 进度 | `bytes_sent`/`bytes_total` | 细进度条 + 「128 MB / 500 MB · 26%」，数字用 `.tnum`/`.mono`；仅 Queued/Running 显示进度条，终态不显示 |
| 阶段 | `phase` | **仅来自实时 `backup-transfer-progress` 事件**，不存在于 `TransferJob`：hashing→校验本地文件 / connecting→连接远端 / uploading→传输中 / verifying→校验远端 / done→完成。历史行（来自 `list_transfer_jobs`/`list_transfer_history`）**没有 phase，不显示阶段**——前端不得把 phase 塞进 TransferJob |
| 校验值 | `sha256` | 完成后显示前 12 位 + 复制按钮（`.mono`），完整值 hover 可见；无值显示「—」 |
| 失败原因 | `error_code` | 用 `translateError` 转成中文文案（§4.2），**绝不显示裸 `i18n:` key**；重试次数由后端退避逻辑负责，前端不自行计数 |
| 时间 | `created_at`/`finished_at` | 创建时间 + 完成时间（有则显示） |
| 操作 | — | 「取消」仅 `Queued`/`Running`；「重试」仅 `Failed`/`Cancelled`（对齐 §7 命令约束）；其余状态隐藏按钮，不用禁用态制造困惑 |

**事件驱动更新（对齐 §5.4）**：
- `backup-transfer-progress {job_id, snapshot_id, destination_id, bytes_sent, bytes_total, percent, phase}` → 按 `job_id` 找到行，就地更新进度条与阶段文案（节流同后端，前端不做额外动画）。
- `backup-transfer-completed {job_id, status, destination_id, snapshot_id, error_code?}` → 更新状态徽标、显示完成时间；若 `status=Failed` 则就地显示中文原因 + 「重试」；**不弹 Toast**（长任务结果就地呈现，§1.2 决定一）。
- `backup-credential-degraded {destination_id, reason, backend}` → 更新对应行的凭证徽标为"本机加密保存"，并在「备份同步」tab 顶部提示条追加降级说明（§3.4）。

**状态**：加载=列表骨架屏；空态=「还没有上传记录。在快照列表点『上传到…』开始第一次备份。」；错误=列表加载失败保留旧数据 + 顶部「更新失败，显示的是上次内容」+「重试」（UE-FLOWS §7）；Edge=失败原因超长用 `overflow-wrap` 不撑破行。

### 3.4 屏 D：自动上传开关与凭证降级提示

**自动上传**（「备份同步」tab 每行 `auto_upload` 开关）：
- 开：调 `set_auto_upload(installed_id, dest_ids, enabled)`；开关旁文字「备份完成后自动上传」。
- 关：显示「仅手动上传」。
- 三级开关链（架构师 §11.2）：全局 feature flag → `enabled` → `auto_upload`，任一关都不传。全局 flag 无前端开关命令（§7 未提供），本轮 UI **只做只读状态提示**；该项从用户拍板清单移除，仍作为待观察项列在 §8。
- 与保存的关系：`auto_upload` 属于 Destination 字段，开关改动后同样**需点本 tab 底部 `[保存]` 才写入**（走 `save_backup_destination`），不随设置页其他分区的 400ms watch 自动落盘——这是两套保存心智最容易踩坑的点，见 §4.8。

**凭证状态标识**（`get_destination_credential_status → {backend, has_secret}`）：

| backend | 标识文案 | 颜色 | 附加说明 |
|---|---|---|---|
| `OsKeyring` | 系统凭据库 | success/中性 | —— |
| `LocalEncrypted` | 本机加密保存 | warning 琥珀 | 行尾可点「了解风险」展开说明 |
| `null` + `!has_secret` | 未设置凭证 | info | 「设置凭证」按钮 |

**降级显式警告**（对齐 AC-06 与架构师 §4.4 威胁模型）：
- 触发：收到 `backup-credential-degraded {destination_id, reason, backend}` 事件，或 `set_destination_credential` 返回 `LocalEncrypted`。
- 呈现：「备份同步」tab **顶部常驻警告条**（warning 底色 + `mdi:alert-outline`），文案见 §6「credentialDegradedBanner」；对应目的地行徽标改为"本机加密保存"。
- **不可静默**：向导第 3 步中若探测到 OS 库不可用，必须先显示确认块并勾选"我了解风险，继续用本机加密保存"，才允许保存凭证（AC-06「降级需用户显式确认」）。
- 诚实边界：文案必须包含"**不防同账号下其他程序读取**"，不得简化为"已安全加密"。

---

## §4 交互细节与状态机

### 4.1 反馈形态速查（按消息寿命选形态，ui-judgment §二）

| 场景 | 形态 | 宿主/位置 | 失败时 |
|---|---|---|---|
| 「已加入上传队列」「目的地已保存」「凭证已更新」 | 全局 Toast | body 覆盖层（比弹层活得久） | Toast 报失败 + 保留表单/列表数据 |
| 删除目的地 | 全局 Toast（瞬时结果） | 同上 | **该行保留**，不清空表示出错 |
| 测试连接结果 | 就地提示（绑定该行） | 按钮下方文字，绿/红 + 中文 | 就地显示 `error_code` 中文，可再点重试 |
| 字段校验（路径/URL/名称） | 就地提示（绑定字段） | 字段下方，不堆顶部 | 保留其他已填字段 |
| 传输进度/失败/完成 | 就地持久化（历史行） | Tab 3 行内 | 行内显示原因 + 「重试」 |
| 凭证降级 / TLS 关闭 | 就地常驻警告条 | 「备份同步」tab 顶部 | 不关闭直到状态解除 |
| 「备份同步」tab 点保存 | 全局 Toast（`backupSyncSaved`，瞬时结果） | body 覆盖层 | Toast 报失败 + 保留表单改动 |
| 未保存改动离开 tab | 就地提示（不静默丢弃） | tab 内提示条 `backupSyncUnsaved` | 保留改动；离开前提示"有未保存的修改" |

**纪律**：Toast 只报"已完成"和"失败"，不报"还在进行中"，不放进度条；中文短提示句末不加"。"。

### 4.2 错误文案显示规则

- 所有 `error_code` / 命令错误串含 `i18n:key` → 前端用 `@/utils/ipc` 的 `invoke`（自动转译）或 `@/utils/i18nError` 的 `translateError(raw, t, te)`（事件 payload 用）转译。**界面永不出现裸 key**。
- 架构师 §8.6 首批 12 个 key（原 10 个 + 路径模板新增 2 个）的中文文案见 §6.2，`en-US.ts`/`zh-CN.ts` **双份补齐**。
- 错误提示只说"发生了什么 + 怎么办"：例「无法连接远端，已重试 3 次。请检查地址与服务是否运行」，不说"操作失败/系统异常/Error 500"。

### 4.3 加载态速查（一个页面一种加载处理）

| 表面 | 加载形态 |
|---|---|
| 目的地列表 / 目标选择列表 / 传输历史列表 | 各自骨架屏，形状对齐真实行 |
| 测试连接按钮 | 按钮内 spinner（`mdi` 图标旋转用全局 `.spinning`），按钮禁用防连点 |
| 保存/入队命令 | 主按钮 loading + 禁用（命令本身毫秒级返回，通常不闪） |
| 页面级 | 本功能无独立页面级裸 spinner；配置版本错误直接进错误态 |

### 4.4 手动触发状态机

```
快照行 [上传到…]
   → 目标选择弹层（多选，状态见 §3.2）
   → upload_snapshot(installed_id, snapshot_id, dest_ids)   [命令立即返回 Queued jobs]
   → 关弹层 + Toast「已加入上传队列」+ 切到 Tab 3
   → 事件 backup-transfer-progress  → 行内进度/阶段更新
   → 事件 backup-transfer-completed → 终态徽标
       ├─ Succeeded → 显示 sha256；无「取消/重试」
       ├─ Failed    → 显示中文原因 + 「重试」
       ├─ Cancelled → 显示「已取消」+ 「重试」
       └─ Skipped   → 显示「已跳过（此前已成功上传）」
```

### 4.5 自动触发状态机

```
定时备份完成（scheduler hook）
   → 遍历 enabled && auto_upload && installed_ids 匹配的目的地
   → (snapshot_id, dest_id) 已在 state 中 Succeeded/Skipped → 跳过（记录 Skipped）
   → 否则 enqueue → 与手动同一事件流（§4.4）
   → 失败且退避耗尽 → Failed + error_code
       → 行内显示原因；Toast 通知一次「有 1 个自动上传失败」（AC-04 通知可见）
       → 不影响本地快照与其他目的地
```

### 4.6 取消/重试按钮可用矩阵（硬约束）

| `status` | 「取消」`cancel_transfer_job` | 「重试」`retry_transfer_job` |
|---|:---:|:---:|
| Queued | 可用 | 隐藏 |
| Running | 可用 | 隐藏 |
| Succeeded | 隐藏 | 隐藏 |
| Failed | 隐藏 | 可用 |
| Cancelled | 隐藏 | 可用 |
| Skipped | 隐藏 | 隐藏 |

> 补充：`IntegrityMismatch` 不自动重试，但**允许用户手动重试**（用户修好远端/重新录入凭证后）；凭证错误修复后再重试。取消后状态 `Cancelled`，下次启动不自动续传，须用户显式 retry（架构师 §5.3）。弱网重复提交：入队按钮 loading + 禁用，靠幂等键 `(snapshot_id, dest_id)` 兜底（AC-13）。

### 4.7 空态/错误态/加载态文案见 §6

### 4.8 同一设置页的两套保存心智（本方案的核心风险点）

设置页现在有两种保存机制共存于同一页面，必须用下面这张表把行为钉死，前端不得混用：

| 维度 | 设置页其他分区（通用 / 外观 / 安全 …） | 「备份同步」tab（本功能） |
|---|---|---|
| 保存方式 | 400ms watch 自动保存 | 点底部 `[保存]` 显式提交 |
| 保存按钮 | 无 | **有**（分区底部 `btn primary`） |
| 数据归属 | 全局 settings 模型 | 独立 `destinations.json` |
| 字段是否进 watch 依赖数组 | 是 | **否（硬性禁止）** |
| 提交命令 | 现有 settings 命令 | `save_backup_destination` / `set_destination_credential` / `set_auto_upload` 等 §7 命令 |
| 用户可见提示 | 无（自动） | 顶部 `backupSyncSaveHint` + 未保存态 `backupSyncUnsaved` + 成功 Toast `backupSyncSaved` |

**状态流（tab 内）**：
```
进入 tab → 读 list_backup_destinations + get_destination_credential_status（只读，不触发保存）
   → 用户改动（新增/编辑/开关/策略）
   → tab 顶部出现 backupSyncUnsaved「有未保存的修改」
   → 点 [保存] → 逐项调 §7 显式命令 + 写凭证（set_destination_credential）
       ├─ 全部成功 → Toast backupSyncSaved + 清除未保存态
       └─ 部分失败 → Toast 报具体原因（translateError）+ 保留未保存项与其表单内容，不静默回滚
   → 切换 tab / 离开页面且仍有未保存改动 → 就地提示未保存，不静默丢弃
```
> 纪律：绝不把目的地字段塞进 `SettingsPage.vue` 现有的 `watch(settings, …, {deep:true})` 之类依赖——否则要么被误存进全局设置文件、要么 400ms 后把用户的半填表单写坏。这条是 §3.1 视觉区分的实现侧对应，二者必须同时满足。

### 4.9 路径预设切换 / 预览联动 / 非法即时校验（范围变更新增）

**切换预设时预览随之更新**（纯前端，不调命令）：
```
选「默认」        → path_template=null，预览 postgresql/ins_8f3a…/20261217_093104.zip
选「按日期+软件」 → path_template="{yyyy}/{MM}/{dd}/{name_version}/"，预览 2026/12/17/PostgreSQL-16.2/20261217_093104.zip
选「自定义」      → 展开模板输入框，预览随输入实时重渲染（示例数据固定，见 §3.1）
```

**自定义模板输入校验（就地提示，对齐架构师 §8.1 的"保存时 + 渲染时"两次校验）**：

| 条件 | 前端即时反馈 | 保存按钮 |
|---|---|---|
| 模板含未知变量（如 `{foo}`） | 输入框下方就地报错 `backupTransferInvalidTemplate`「路径模板不合法：含未知变量 `{foo}`」 | **禁用** |
| 模板含非法字符 / 超长（渲染后整条 >1024 字节或单段 >255 字节） | 同上就地报错，点名原因（非法字符/超长） | **禁用** |
| 模板为空串 `""` | 就地报错（空串视为配置错误，§3.5.2；不写回 null，写 null 请选「默认」） | **禁用** |
| 变量合法、长度合规 | 预览区正常渲染，无报错 | 可用 |
| 保存时后端仍返回 `backupTransferInvalidTemplate` | 用 `translateError` 就地显示在输入框下方（不清空表单、不堆叠顶部 Toast），以服务端校验为最终裁决 | 保持可用以便改后重试 |

- 提示落点：字段下方就地提示（§4.1「字段校验」行），**不用 `window.alert`、不堆顶部**；文案文字 + 颜色双信号，不靠颜色单独传达错误。
- 预览数据一律是示例值（§3.1），界面顶部小字固定标注「示例数据预览，真实路径以上传时快照为准」；软件名/版本用 manager 显示名而非备注名（§3.5.1）。
- `backupTransferSoftwareNotFound`（manager 查不到实例）是 enqueue 阶段错误，不在向导里预报；命中时在传输历史行按 §4.2 用 `translateError` 就地显示中文原因（§3.3 失败原因行），不弹裸 key。
- 选预设只改 `path_template` 字段值，落盘仍走既有 `save_backup_destination(dest)`（架构师 §7：**无新增 Tauri 命令、命令表 14 条不变**）；前端不传 name/version/created_at，也**不在向导里手填这三项**。

---

## §5 可访问性与响应式

### 5.1 键盘与焦点

- Tab 顺序：设置页 `CategoryTabs` → 选中「备份同步」后 = 顶部「添加目的地」→ 列表各行操作按钮 → 每行开关 → 底部 `[保存]`；`CategoryTabs` 与保存按钮之间仍是原生 Tab 顺序，不设键盘陷阱。弹层打开时焦点移入弹层首控件，`Esc` 可关闭（复用全局浮层约定），关闭后焦点回到触发按钮。
- 焦点环用全局 `:focus-visible`（main.css 已定义 `outline: 2px solid var(--color-ring)`），**不移除**。
- 所有纯图标按钮（测试连接刷新、复制 sha256）必须有 `aria-label` 或 Tooltip（`ui-judgment.md` §六）。
- 多选 checkbox 用原生 `<input type="checkbox">`，保留原生键盘语义。

### 5.2 对比度与双主题

- 全部颜色走 main.css 令牌，light / `.dark` / `.warm` 三套主题均已定义 `--color-*`，**每个文字/背景组合在三套下都要可读**（正文 ≥4.5:1）。
- 状态徽标用**文字 + 颜色双信号**，不靠颜色单独传达（`Skipped` vs `Succeeded` 在色觉障碍下靠文字区分）。
- `dimmed`/`muted-foreground` 色已按主题分别定义，**不自行压暗文本**（ui-judgment §一.2）。
- 不使用渐变、发光、emoji 图标；字重沿用系统 ≤600 现状（本设计不新增 600/700 强调，层级靠字号 + 色深）。

### 5.3 触控与窄窗口

- 桌面应用以鼠标为主，沿用现有 `.btn` 32px 高度规格；但**可点击行、checkbox 热区按 ≥44px**处理（行内 `padding` 撑开），多显示器/触屏设备也能用。
- 最小窗口按 **1024×768** 设计（已确认，见 §8）：沿用设置页 `max-w-2xl` 容器；窄于 900px 时 tab 内列表改为单列堆叠（类型/地址折到第二行），操作按钮换行；弹层沿用现有 `.dialog.wide` 720px / `max-width:96vw`。
- macOS 顶部净空：本功能**不新增页面级头部元素**（复用设置页既有 `PageHeader` 与 `CategoryTabs`）；如需额外内缩，按 `[data-platform='darwin']` 做本 tab 作用域覆盖，**不改全局 `--frame-top-clearance`**（ui-judgment §四）。

### 5.4 Web 非安全上下文降级

- 快照行「上传到…」按钮、「备份同步」tab 内所有写操作（添加/编辑/删除/测试/凭证录入/开关/保存）：`v-if="isDesktop"`（`@/utils/transport`）。Web 端该 tab 只渲染只读列表 + `backupTransferDesktopOnly` 说明，不渲染 `[保存]` 按钮，避免误导。
- Web 端可见：传输历史与状态（只读）、目的地列表只读展示；按钮替换为一行说明 `$t('backupTransferDesktopOnly')` 的文案。
- 生成 id 一律后端 `utils::id::newId()`（uuid v4），前端不调用 `crypto.randomUUID`；不依赖 `navigator.clipboard`/`crypto.subtle`。
- 命令走 `@/utils/ipc` 唯一入口，事件走 `@/utils/transport` 的 `listen`（双通道），不在组件里直接 `invoke`/`listen`。

---

## §6 文案规范与 i18n key 清单

### 6.1 关键中文文案（真实中文，无占位符）

| key（camelCase） | zh-CN | en-US |
|---|---|---|
| `backupSyncTab` | 备份同步 | Backup sync |
| `backupSyncSaveHint` | 此页内容需点「保存」后生效，不会自动保存 | Changes here apply only after you click Save; nothing is saved automatically |
| `backupSyncSave` | 保存 | Save |
| `backupSyncSaved` | 备份同步设置已保存 | Backup sync settings saved |
| `backupSyncUnsaved` | 有未保存的修改 | Unsaved changes |
| `backupDestinations` | 备份目的地 | Backup destinations |
| `backupDestinationsDesc` | 把快照自动或手动送到这里配置的位置 | Where snapshots are sent, automatically or on demand |
| `addDestination` | 添加目的地 | Add destination |
| `editDestination` | 编辑目的地 | Edit destination |
| `deleteDestination` | 删除目的地 | Delete destination |
| `deleteDestinationConfirm` | 删除后该目的地不再上传，已上传的记录仍可查。确定删除「{name}」？ | After deletion this destination stops receiving uploads; past records remain. Delete "{name}"? |
| `testConnection` | 测试连接 | Test connection |
| `connected` | 已连通 · {ms} 毫秒 | Connected · {ms} ms |
| `notTested` | 未测试 | Not tested |
| `uploadTo` | 上传到… | Upload to… |
| `selectTargets` | 选择要上传到的目的地 | Choose destinations to upload to |
| `uploadQueued` | 已加入上传队列，可在「传输历史」查看 | Added to the upload queue — see Transfer history |
| `transferHistory` | 传输历史 | Transfer history |
| `noDestinations` | 还没有备份目的地。添加一个，把快照存到别的机器或网盘。 | No backup destinations yet. Add one to store snapshots elsewhere. |
| `noDestinationsAvailable` | 没有可用的目的地，先去添加一个。 | No available destinations. Add one first. |
| `noTransferRecords` | 还没有上传记录。在快照列表点「上传到…」开始第一次备份。 | No upload records yet. Use "Upload to…" on a snapshot to start. |
| `manageDestinations` | 管理目的地（跳设置页「备份同步」tab） | Manage destinations (opens Backup sync in Settings) |
| `credentialOsKeyring` | 系统凭据库 | System keyring |
| `credentialLocalEncrypted` | 本机加密保存 | Encrypted on this device |
| `credentialMissing` | 未设置凭证 | No credential set |
| `setCredential` | 设置凭证 | Set credential |
| `replaceCredential` | 已设置凭证 · 如需更换请重新输入 | Credential set · enter a new one to replace |
| `credentialDegradedBanner` | 系统凭据库不可用，凭证已加密保存在本机。这种加密能防止配置文件被拷走后泄露，但不防同账号下其他程序读取。 | The system keyring is unavailable, so the credential is encrypted on this device. This protects against copied config files, but not against other programs running as the same user. |
| `degradationAck` | 我了解风险，继续用本机加密保存 | I understand the risk; keep using local encryption |
| `tlsWarning` | 已关闭证书校验，存在中间人风险 | Certificate verification is off — man-in-the-middle risk |
| `internalAddressConfirm` | 这是内网地址，确认是你自己的设备后继续 | This is a private-network address — continue only if it's your own device |
| `autoUpload` | 备份完成后自动上传 | Upload automatically after each backup |
| `manualOnly` | 仅手动上传 | Manual uploads only |
| `keepCount` | 远端保留 {n} 份 | Keep {n} copies remotely |
| `allInstances` | 全部实例 | All instances |
| `skippedHint` | 已上传，重复选择将跳过 | Already uploaded — selecting again will skip it |
| `pathEscapeError` | 路径不能跳出目标目录 | The path cannot escape the target directory |
| `backupTransferPathOrganization` | 路径组织方式 | Path organization |
| `backupTransferPathDefault` | 默认（传统） | Default (classic) |
| `backupTransferPathDefaultDesc` | 保持现在的目录结构，已有目的地和旧数据都不受影响 | Keep the current layout — existing destinations and data are unaffected |
| `backupTransferPathByDate` | 按年/月/日 + 软件（新） | By year/month/day + software (new) |
| `backupTransferPathByDateDesc` | 按备份生成那天归档，每天再按软件名+版本分一个文件夹 | Archive by the day the backup was created, then one folder per software name and version |
| `backupTransferPathCustom` | 自定义（高级） | Custom (advanced) |
| `backupTransferPathCustomDesc` | 自己用变量拼目录，适合已有目录规范的高级用户 | Build the layout from variables yourself, for advanced users with an existing convention |
| `backupTransferPathTemplateInput` | 模板串（只决定目录，文件名固定） | Template (directories only — the filename is fixed) |
| `backupTransferPathVarsTitle` | 可用变量 | Available variables |
| `backupTransferPathDirLabel` | 目录（由模板渲染） | Directory (rendered from the template) |
| `backupTransferPathFileLabel` | 文件名（固定，不可改） | Filename (fixed, not editable) |
| `backupTransferPathPreviewHint` | 示例数据预览，真实路径以上传时快照为准 | Preview uses sample data — the real path follows the snapshot at upload time |
| `backupTransferPathPreviewEmpty` | 填好模板后这里显示目录预览 | Directory preview appears here once the template is valid |
| `backupTransferPathTimeBase` | 日期按备份生成那天归档，重传不变 | Dates use the day the backup was created — retries keep the same folder |
| `backupTransferPathNameSource` | 软件名+版本取自已安装软件，人可读 | Software name and version come from the installed app, human-readable |
| `backupTransferPathCleanRule` | 空格折叠为 -，非法字符删除，见设置说明 | Spaces collapse to -, illegal characters are removed |
| `backupTransferVarSourceKey` | 软件内部 key（机器可读） | Software internal key (machine-readable) |
| `backupTransferVarInstalledId` | 已装实例 id（区分同一软件多实例） | Installed instance id (distinguishes multiple instances of one app) |
| `backupTransferVarName` | 软件显示名（取自已装实例，不是快照备注名） | Software display name (from the installed instance, not the snapshot note) |
| `backupTransferVarVersion` | 软件版本 | Software version |
| `backupTransferVarNameVersion` | 显示名-版本拼接，如 PostgreSQL-16.2 | Display name and version joined, e.g. PostgreSQL-16.2 |
| `backupTransferVarYyyy` | 快照生成年（4 位） | Snapshot creation year (4 digits) |
| `backupTransferVarMm` | 快照生成月（2 位补零） | Snapshot creation month (2 digits, zero-padded) |
| `backupTransferVarDd` | 快照生成日（2 位补零） | Snapshot creation day (2 digits, zero-padded) |
| `phaseHashing` / `phaseConnecting` / `phaseUploading` / `phaseVerifying` / `phaseDone` | 校验本地文件 / 连接远端 / 传输中 / 校验远端 / 完成 | Hashing locally / Connecting / Uploading / Verifying / Done |
| `staleHistory` | 更新失败，显示的是上次内容 | Couldn't refresh — showing the last known state |

> 全部 key 需在 `src/locales/en-US.ts` 与 `src/locales/zh-CN.ts` **双份补齐**，命名沿用现有 camelCase 风格（与 `backupModeStop` 等一致）。新增的 24 个 `backupTransferPath*`/`backupTransferVar*` key 沿用 `backupTransfer*` 前缀纪律。
>
> **变量 token 的显示纪律**：`{source_key}` 等 8 个 token 是字面量示例，**不得**作为插值占位符传给 i18n/ICU（会被当参数吞掉或报错）。变量列用 `<code>` 静态渲染 token 原文，含义列取上表 `backupTransferVar*` 译文；错误提示如「含未知变量 `{foo}`」里的 `{foo}` 同样按字面量拼接，不进插值。

### 6.2 后端错误码文案（架构师 §8.6 首批 12 个：原 10 个 + 路径模板新增 2 个，双份）

| key（保留架构师命名） | zh-CN | en-US |
|---|---|---|
| `backupTransferUnreachable` | 无法连接远端，已重试 3 次 | Couldn't reach the remote after 3 retries |
| `backupTransferCredentialMissing` | 未配置凭证 | No credential configured |
| `backupTransferCredentialCorrupt` | 本地凭证已损坏，请重新录入 | Local credential is corrupt — please re-enter it |
| `backupTransferIntegrityMismatch` | 校验失败：远端文件与本地不一致 | Verification failed: remote file differs from local |
| `backupTransferInvalidPath` | 远端路径不合法 | Invalid remote path |
| `backupTransferUnknownKind` | 不支持的目标类型 | Unsupported destination type |
| `backupTransferConfigVersion` | 配置版本不兼容，请升级 | Incompatible config version — please upgrade |
| `backupTransferRetentionFailed` | 上传成功，但清理旧远端文件失败 | Uploaded, but failed to clean up old remote files |
| `backupTransferDesktopOnly` | 该操作请在桌面端完成 | Please do this in the desktop app |
| `backupTransferInvalidPolicy` | 传输参数超出允许范围 | Transfer settings are out of range |
| `backupTransferInvalidTemplate` | 路径模板不合法：含未知变量、非法字符或超长 | Path template is invalid: unknown variable, illegal character, or too long |
| `backupTransferSoftwareNotFound` | 找不到该快照对应的已装实例，无法确定软件名称/版本 | Can't find the installed instance for this snapshot — can't determine software name/version |

### 6.3 文案纪律

- 不出现 "Welcome to" / "Lorem ipsum" / "功能一功能二" 占位；中文短提示句末无"。"；说人话不说术语（"已加入上传队列"而非"任务入队成功"）。
- 破坏性操作写清后果（§3.1 删除确认）；降级提示诚实写边界（§3.4）。

---

## §7 设计令牌映射（复用优先，零新增）

### 7.1 复用清单（全部来自 `src/styles/main.css`，不另起配色）

| 类别 | 复用的令牌/组件 | 用途 |
|---|---|---|
| 主色 | `var(--color-primary)`（浅色 oklch(0.52 0.19 255) 蓝宝石） | 主按钮、选中 Tab、进度条填充、链接；每屏 ≤2 处可见强调 |
| 中性 | `--color-background` / `--color-card` / `--color-muted` / `--color-border` / `--color-foreground` / `--color-muted-foreground` | 页面底、行表面、分组底、发丝描边、主/次文字 |
| 语义四件套 | `--color-info` / `--color-warning` / `--color-success` / `--color-destructive`（各带 `-foreground`） | info=传输中/提示；warning=降级/内网/不可达；success=已连通/已完成；danger=失败/删除/TLS 关闭 |
| 圆角 | `--radius-sm/md/lg/xl`（0.375/0.5/0.75/1rem） | 徽标 sm、按钮/输入 md、行面板 lg、弹层 xl |
| 阴影 | `--shadow-card/elevated/popover` | 行/面板用 card，浮层用 popover；**浮起表面用阴影则不叠 1px 描边**（`ui-judgment` 高度二选一） |
| 字体 | `--font-sans` / `--font-mono` | 正文/界面 + 快照 id、字节数、sha256、错误码等数字与标识 |
| 数字 | `.tnum` / `.mono` | 字节数、百分比、时间对齐 |
| 组件 | `.btn` / `.btn.primary` / `.btn.danger` / `.btn.ghost` / `.tab-btn` / `SwitchBtn` / `PageHeader` / `CategoryTabs` / `.dialog-close` / `.error-banner` / `.confirm-box` / `.icon-chip[data-category]` / `.spinning` / `.animate-fade-in` | 全量复用，不造副本（scoped 副本会带 `[data-v-*]` 覆盖全局，见 main.css 注释） |
| 交互 | 全局 `:focus-visible`、全局 `@media (prefers-reduced-motion: reduce)` | 焦点可见、动效降级，均已有 |
| 图标 | `@iconify-json/mdi` 离线子集 | 新增 `mdi:cloud-upload-outline` 等须跑 `node scripts/gen-icons.mjs`（脚本已扫 `crates/`）；**禁用 emoji** |

**四组刻度（写死，前端无需再问 px）**：

| 组 | 值 | 说明 |
|---|---|---|
| 间距 | `4 / 8 / 12 / 16 / 20 / 24 / 32` | padding/margin/gap 只用这些；沿用现有 `px-5`(20) / `py-3`(12) / `gap-4`(16) |
| 字号 | `11 / 12 / 13 / 15 / 20`（≤5 档） | 11=徽标/元信息，12=次要说明，13=正文基准，15=弹层/区块标题，20=页面标题（PageHeader） |
| 圆角 | `sm(6) / md(8) / lg(12) / xl(16)` | 按 §7.1 角色表取，不出现 10/14/18/24 等孤立值（现状代码里的 6px/10px 逐步收敛到令牌，本设计不新增裸值） |
| 容器宽 | 全站沿用设置页既有 `max-w-2xl(672px)` 主容器，「备份同步」tab 不另开宽容器；弹层 `720px(.dialog.wide)` / `640px(.dialog)` | **理由**：目的地管理现为设置页内的一个 tab，必须与相邻 tab 共享同一左沿与宽度，切换时才不跳变；列表用 `divide-y` 两段式行足够容纳字段，无需放宽到 `max-w-4xl`。例外：传输弹窗是覆盖层，不适用主容器 |

**语义色四件套（背景 8–12% 透明 + 文字深一档，全部用 `color-mix` 从令牌派生，不写死 hex）**：

| 语义 | 背景 | 文字 | 场景 |
|---|---|---|---|
| info | `color-mix(in oklch, var(--color-info) 10%, transparent)` | `var(--color-info)` | 传输中、提示 |
| warning | `color-mix(in oklch, var(--color-warning) 12%, transparent)` | `var(--color-warning)` | 凭证降级、内网、不可达 |
| danger | `color-mix(in oklch, var(--color-destructive) 10%, transparent)` | `var(--color-destructive)` | 失败、删除、TLS 关闭 |
| success | `color-mix(in oklch, var(--color-success) 10%, transparent)` | `var(--color-success)` | 已连通、已完成、系统凭据库 |

**关键视觉决定的理由**（`design-tells.md` §三·规则二）：
- 主色用蓝宝石：`--color-primary` 是 opx 现有品牌 token，不是默认 tailwind blue；不引入第二强调色，因此不用渐变。
- 圆角按角色取 sm/md/lg/xl：沿用 main.css 已成体系的四档，不搞"全部 16px"。
- 字重不新增 600/700：层级靠 13/15/20 字号 + `foreground`/`muted-foreground` 色深，保持与设置页一致。

### 7.2 新增 token 提案

**无。** 本功能完全复用现有令牌；降级/连通/失败等状态全部用现有 semantic 令牌的 `color-mix` 派生。若实现期发现确有缺口，须先回本文登记理由再改 main.css，禁止在组件里写裸 hex。

---

## §8 决策状态（用户已拍板项 + 待观察项）

**用户决策卡已拍板（本版已按此改写，不再是待确认项）**：

| # | 决策项 | 结论 | 落地章节 |
|---|---|---|---|
| 1 | 目的地管理落点 | **设置页 `/settings` 新增「备份同步」tab**，否决初稿的独立路由页方案；不新增侧边栏入口/路由 | §1.2 / §2.1 / §3.1 |
| 2 | 传输历史位置 | 备份弹窗第三 Tab（按架构师 §2.1），按默认执行 | §2.1 / §3.3 |
| 3 | 目标默认勾选 | 默认全选"可上传"的目标，按默认执行 | §3.2 |
| 5 | 最小窗口宽度 | 1024×768，按默认执行 | §5.3 |
| 6 | 未上线 kind 展示 | 列出并置灰「即将支持」；Phase 1 = `local_dir`/`sftp`/`webdav`，`ftps`/`cloud_api`/`smb` 置灰 | §2.3 / §3.1 |
| 7 | 降级确认方式 | 向导内显式勾选块（非系统弹窗），按默认执行 | §3.4 |
| 8 | 远端路径组织方式（范围变更，用户已锁定） | **三项预设**：默认（落盘 `null`）/ 按年/月/日 + 软件（落盘 `"{yyyy}/{MM}/{dd}/{name_version}/"`）/ 自定义；时间基准＝**快照生成时间 `SnapshotMeta.created_at`**，非上传时间；文件名恒 `<snapshot_id>.zip`，模板只决定目录 | §3.1 路径组织方式专节 / §4.9 / §6.1 |

**仍待观察（不阻塞本轮，需后续跟进）**：

| # | 项 | 现状处理 | 观察点 / 归属 |
|---|---|---|---|
| 4 | 全局 feature flag 的前端开关 | §7 无对应命令，UI 只做只读状态提示，**不画开关** | 若将来要让用户自助开关灰度，须由架构师补 `set_transfer_enabled` 命令契约后再加，设计师不自造命令 |

> 除第 4 项外均已确认（原 6 项 + 第 8 项路径预设 = 7 项），设计可进入实现。第 4 项是契约层缺口，交 team-lead 与架构师在后续迭代跟进，不在本轮 UI 设计范围。

---

## §9 交付对账（本设计对齐的上游条目）

| 上游条目 | 本设计的对应 |
|---|---|
| PM `U-01`（统一 SVG 图标、无 emoji、无紫粉渐变、无占位文案） | §7.1 图标 + §7.2 零新增 + §6 文案 |
| PM `AC-01/02`（手动上传、幂等显示） | §3.2 目标选择 + §3.3 `Skipped` 行 |
| PM `AC-03/04`（自动上传、失败不影响其他） | §3.4 开关 + §4.5 自动状态机 |
| PM `AC-05/06`（凭证存系统库、降级显式确认并标注风险） | §3.4 凭证状态 + 降级警告 + 确认块 |
| PM `AC-10`（进度/阶段/失败原因） | §3.3 字段映射 + §4.2 错误转译 |
| PM `AC-11/12/13`（取消不脏远端、文件不存在、去重） | §4.6 按钮矩阵 + §4.4 幂等提示 |
| 架构师 §3 数据模型 | 全文字段名零自造，§3.1/3.3 逐字段映射 |
| 架构师 §5.4 事件契约 | §3.3 事件驱动更新，`phase`/`percent` 边界明确 |
| 架构师 §7 命令契约 | 全文按钮只调 §7 命令，无自造命令 |
| 架构师 §8.6 i18n key | §6.2 首批 12 key（原 10 + 路径模板 2）双份文案 |
| 架构师 §3.5 路径预设 UI 对齐（范围变更） | §3.1 第 2 步三下拉 value 逐字节抄 §3.5.2（`null` / `"{yyyy}/{MM}/{dd}/{name_version}/"` / 自定义）+ 8 变量速查逐字抄 §3.5.1 + 只读实时预览；§4.9 切换联动/非法即时校验/保存禁用；时间基准＝快照生成时间；文件名恒 `<snapshot_id>.zip`；**无新增命令**，仍走 `save_backup_destination` |
| 架构师 §7 分期（Phase 1 含 WebDAV） | §2.3 / §3.1 向导第 1 步：`local_dir`/`sftp`/`webdav` 可选，`ftps`/`cloud_api`/`smb` 置灰 |
| 用户决策卡（落点 = 设置页新 tab） | §1.2 / §2.1 / §3.1 / §4.8：改「备份同步」tab，显式保存与自动保存分区视觉隔离 |
| 架构师 §3.1（独立 destinations.json + 显式命令） | §3.1 / §4.8：字段不进全局 settings 与 watch，仅点保存时调 §7 命令 |

---

> **交付状态**：本文为设计交付物（已按用户决策卡修订，落点改为设置页「备份同步」tab；已按范围变更同步 §3.5 远端路径预设 UI）。供前端按 §7 令牌与 §3/§4 字段状态实现、QA 按 §4.6 矩阵、§4.8 两套保存心智与 §4.9 路径预设校验验收。§8 中 7 项已拍板（含第 8 项路径预设）、仅第 4 项（feature flag 开关命令）待架构师后续跟进。用户确认本版后再开分支进入实现。
