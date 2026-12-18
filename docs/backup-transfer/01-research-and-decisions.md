# 备份远程传输：目的地能力调研与需求边界

> 抓取日期 2026-12-17。研究问题（§1）在检索**之前**固定。每条结论带 `[FACT]` / `[INFER]` / `[MISSING]` 标签；来源见 §8。
> 本文是"crate 版本 + 云盘 API 现状"事实的唯一存放处；架构师 spec 引用编号，不复述句子。

---

## 0. 知识库落地说明

读了 5 篇必读知识库，按以下条目改了本文档的写法：

| 来源 | 规则 | 本文的具体改动 |
|------|------|--------------|
| `competitive-research.md` | RQ ≤3 且在搜索前写死 | §1 先固定 RQ1–RQ3 再检索；§3 做反证检索 |
| `competitive-research.md` | `[MISSING]` 必须显式写 | 阿里云盘个人版 API、SMB Windows 兼容性、suppaftp 续传方法名都写 `[MISSING]`，不填"应该差不多" |
| `contract-prose.md` | 每条事实只说一次 | crate 版本/日期只在 §2 出现；§5 验收标准用 `AC-xx` 编号引用，不重列功能 |
| `contract-prose.md` | 不用 emoji 当图标 | 全文图标一律文字描述（如"目录图标"），并发给设计师 |
| `third-party-integration.md` | 出站 API：超时 + 有界退避 + 尊重 `Retry-After`；只重试幂等；token 加密存储；公开客户端 PKCE | 写进 `AC-08`、`AC-09` 与风险台账 `R-07`、`R-08` |
| `opportunity-validation.md` | 反证判据先定 | §3 写明"什么证据出现就放弃该结论" |
| `enterprise.md` | 权限四维 + 不用 emoji | 见 §4.2 与给设计师的约束项 `U-01` |

---

## 1. 研究问题（检索前固定）

- **RQ1**：Rust + Tauri 生态里，5 类传输协议各有哪些可用 crate？版本、认证、断点续传、Win+Linux 兼容、成熟度如何？
- **RQ2**：各网盘是否有**官方开放 API**可供第三方桌面应用上传？限制是什么？
- **RQ3**：系统凭据库在 Windows / Linux 的后端现状，以及"降级本地加密配置文件"的必要性？

---

## 2. 目的地能力矩阵

判读约定：**续传**指中断后从已传字节继续，而非重传整包；**Win/Linux** 指无二次编译或外部系统库即可用。

### 2.1 协议类

| 目的地 | 可实现路径 | 依赖 crate（版本/更新日，来源 §8） | 认证方式 | 续传 / 大文件 | Win + Linux | 成熟度与风险 |
|--------|-----------|-----------------------------------|----------|--------------|-------------|-------------|
| 本地 / 挂载目录（含网络磁盘已挂载为盘符或 mount） | `std::fs` 复制 + 临时文件 + 原子 rename，复用 `tempfile 3`（项目已有，§8 S-01） | 无新增 | OS 文件权限 | 文件级：可比对已存在文件大小后续写；[INFER] 大文件成本低 | 原生支持 | 最稳；但"网络磁盘"是否以挂载形式存在取决于用户环境，非挂载的 SMB/NFS 走下方协议 |
| SFTP | 两条路：① `ssh2 0.9.7`（libssh2 C 绑定，vendored-openssl 可静态链接）；② 纯 Rust `russh-sftp 4.0.0` / `remotefs-ssh 1.2.1`（统一 RemoteFs trait，SFTP+SCP） | `ssh2 0.9.7`（2026-11-10）；`russh-sftp 4.0.0`（2026-11-21）；`remotefs-ssh 1.2.1`（2026-11-23，MSRV 1.98） | 密码 / 私钥 / ssh-agent | 协议层支持 seek 偏移续传；`remotefs-ssh` 的 SFTP `open` 支持 seek/range，SCP 不支持（来源 S-04） | 两者均支持；`ssh2` 走 C 库需处理链接，`russh` 系列纯 Rust 更干净 | 高成熟度（`ssh2` 946 万下载）；风险：`remotefs-ssh` MSRV 1.98 可能高于项目当前 toolchain，[MISSING] 需核对 rust-toolchain |
| FTPS / FTP | `suppaftp 13.1.0`，features 选 `tokio` + `rustls-aws-lc-rs` 或 `native-tls-vendored` | `suppaftp 13.1.0`（2026-11-28，602 万下载，来源 S-03） | 用户名/密码；TLS 客户端证书可选 | FTP 协议层有 REST 命令可续传；[MISSING] `suppaftp` 的具体续传方法名需架构师读 docs.rs 确认（crates.io features 里无名为 `resume` 的项） | 纯 Rust + rustls 时双平台干净；native-tls 在 Linux 需 OpenSSL 头文件（用 vendored 规避） | 中高成熟度；明文 FTP 无加密应默认禁用，只允许 FTPS |
| WebDAV | 项目已有 `reqwest 0.13` 直接发标准方法（`PROPFIND` / `MKCOL` / `PUT`），不引入新依赖 | 无新增（复用 reqwest 0.13，来源 S-01）；`webdav 0.1.0` 只是类型库非客户端（2025-10-15，来源 S-05） | Basic / Digest / Bearer（取决于服务端） | HTTP Range / Content-Range 可做分片与续传；[FACT] WebDAV 基于 HTTP，方法为标准 HTTP 扩展（来源 S-05） | 双平台（reqwest 已跨端） | 高成熟度且零新依赖；风险在服务端实现差异（部分 NAS 的 PROPFIND 行为不一），需实机验证 |
| SMB | `pavao 0.3.1`（SMB 1/2/3 客户端，基于 libsmbclient）；备选：调用系统挂载命令后按"本地目录"处理 | `pavao 0.3.1`（2026-09-02，来源 S-06） | 用户名/密码（NTLM 域/工作组） | [MISSING] libsmbclient 层是否暴露偏移续传，未见明确文档；可退化为整包重传 + 分片 | Linux 需 `libsmbclient-dev`；Windows 兼容性是风险（同作者 termscp 在 Linux 依赖列 `libdbus-1`/`libsmbclient`，来源 S-07） | 中低成熟度、原生依赖重；**Windows 双平台承诺需架构师给出选型与降级方案**，否则建议先走"系统挂载 → 本地目录"路径 |

### 2.2 网盘类（区分官方开放 API 与无开放 API）

| 网盘 | 有官方开放 API？ | 接入路径 | 认证 | 续传 / 大文件 | 关键限制 | 标签 |
|------|------------------|----------|------|--------------|----------|------|
| Dropbox | **有**（API v2，来源 S-08） | `upload_session/start` → `append_v2` → `finish`，单块 ≤150MiB，append 长度须为 4MiB(2^22) 整数倍，session 有效 7 天 | OAuth2；公共客户端=授权码 + PKCE(S256)；离线需 `token_access_type=offline` 取 refresh token | 原生分片续传，单文件上限 2^41−2^22 字节 | 需开发者注册应用；Business 团队有 data transport 调用次数上限 | `[FACT]` |
| Google Drive | **有**（Drive API v3，来源 S-09） | `files.create` + `uploadType=resumable`，初始请求拿 `Location` 会话 URI（1 周有效），后续 PUT 分片 | OAuth2；scopes：`drive` / `drive.appdata` / `drive.file`，部分 scope 需安全评估 | 原生续传；单文件上限 5120GB；简单/分段上传仅 ≤5MB | 桌面应用需过 OAuth 同意 screen；受限 scope 需 Google 审核 | `[FACT]` |
| OneDrive | **有**（Microsoft Graph，来源 S-10） | `createUploadSession` → 对 `uploadUrl` 发 PUT 分片；切片须为 320KiB 倍数、单次 <60MiB；简单 PUT <4MB | OAuth2 / MSAL（公共客户端） | 原生续传；会话有 `expirationDateTime`，每片上传后续期 | 切片大小约束严格，非 320KiB 倍数会提交失败 | `[FACT]` |
| 百度网盘 | **有**（开放平台，来源 S-11、S-12） | OAuth 授权码 / 简化 / 设备码三种模式，创建应用取 AppKey/SecretKey，`access_token` 30 天可刷新 | OAuth 体系（百度账号实名认证） | 支持上传/下载/管理接口；[MISSING] 具体分片大小上限需查接口文档 | 个人开发者最多建 2 个应用、**分享能力需企业认证 + 付费**；一份来源称"个人用户限时体验"，与另一份"个人开发者可立即审核"口径不完全一致 | `[FACT]`（能力），`[MISSING]`（口径差异，需官方页再核） |
| 阿里云盘（个人版） | **无**面向个人的官方写入 API（来源 S-13；[MISSING] 需官方声明确认） | 民间方案多为逆向客户端私有接口，不作为产品依赖 | — | — | 合规与稳定性风险高 | `[MISSING]` |
| 阿里云「网盘与相册服务 PDS」 | **有**，但是独立 B 端产品（来源 S-13） | `GetUploadUrl` + `CompleteFile`，需 `domain_id` / `drive_id`；分片保留 10 天 | 阿里云 OpenAPI 签名 | 原生分片（含 SHA1/CRC64 校验参数） | 不是个人网盘，用户需自行开通 PDS 实例；不适合"连我的阿里云盘"场景 | `[FACT]` |
| 夸克网盘 | **无公开官方 API**（来源 S-14，二手社区） | 网上流传的是逆向 `drive-pc.quark.cn` 私有接口 | — | — | 私有接口随时变更，且可能违反服务条款；不纳入产品 | `[FACT]`（无公开 API），`[INFER]`（不宜接入，依据：仅二手社区代码佐证） |
| 中国移动云盘 | **有**开放平台（来源 S-14，二手社区） | 官方开放平台上传接口 | OAuth 类 | [MISSING] 分片上限未核实 | 单一二手来源，接口完整度与政策需官方页复核 | `[MISSING]` |

---

## 3. 反证检索（每条主结论回答"什么证据能推翻它"）

| 主结论 | 什么证据出现就放弃它 | 反证检索结果 |
|--------|---------------------|-------------|
| WebDAV 用已有 reqwest 手写即可，不需新 crate | 出现维护活跃、被生产项目采用的独立 WebDAV **客户端** crate | 检索到 `webdav 0.1.0` 仅 206 行代码、定位 "Types for WebDAV"，非客户端；`termscp` 的 WebDAV 支持也未见独立通用客户端 crate（S-05、S-07）→ 结论成立 |
| 国际三家网盘可对桌面应用用 PKCE，无需服务端 | 某家要求 `client_secret` 参与桌面端换取 token | Dropbox 官方文档明确"公共客户端应授权码 + PKCE(S256)"；Google/Microsoft 均支持公共客户端流（S-08/09/10）→ 结论成立 |
| Linux 需要"降级本地加密配置文件"作为凭据兜底 | Linux 桌面会话普遍有可用 Secret Service 且无失败报告 | 检索到 2025 年多起 headless/无 DBus 会话下 Secret Service 不可用的真实报告（S-15、S-16），其中 Goose 官方建议改用环境变量；→ 降级路径必要 |
| 第一阶段不接 SMB | SMB 纯 Rust 方案成熟且双平台零原生依赖 | `pavao` 基于 libsmbclient，Linux 需系统库，Windows 兼容未证实（S-06、S-07）→ 结论成立；但 `remotefs` 系列未来若提供纯 Rust SMB，需重新评估 |

---

## 4. 需求边界

### 4.1 In-scope（本需求要做的）

- 把 `<app_data>/backups/<installed_id>/<时间戳>.zip` 上传到用户配置的一个或多个目的地，文件命名保留快照 id。
- 触发方式：手动（对单个快照） + 自动（定时/备份完成后），自动开关按目的地粒度配置。
- 凭证：优先 OS 凭据库；不可用时降级本地加密配置文件（用户已锁定决策）。
- 传输过程可见：进度、成功/失败、失败原因、重试次数。
- 上传记录可被查询：哪个快照、传到哪个目的地、何时、结果。

### 4.2 Out-of-scope（明确不做，每条给理由）

| 不做的事 | 理由 |
|----------|------|
| 远端快照的自动删除 / 保留策略 | 本地已有滚动保留 `snapshot_keep`；远端删除不可逆，误删后果大于磁盘占用。留到确认用户对远端留存有明确策略后再做 |
| 从远端一键恢复到运行中的实例 | 恢复受"先停服 + 跨大版本 force 确认"约束（现状源码 §8 S-01），跨机恢复会引入权限与版本兼容新面；本期只做"上传"，恢复仍走本地 zip |
| 上传前对 zip 做端到端加密 | zip 本身不含加密；传输层已有 TLS，先不引入密钥管理第二套体系。加密作为后续可插拔环节预留接口，不实现 |
| 上传后校验和比对（content hash） | 平台能力不一（Dropbox/阿里云 PDS 有 hash，SMB 无）；先以"远端文件大小 == 本地 size_bytes"做基本校验，强校验待后端契约统一 |
| 双向同步 / 增量同步 | 需求是备份快照的单向异地留存，不是文件夹同步；反向同步会与本地滚动保留冲突 |
| 网盘分享链接生成 | 百度等需企业认证付费，且分享会扩大数据暴露面；不在本期 |
| 接入无官方 API 的网盘（夸克、个人阿里云盘） | 私有接口不稳定且可能违反服务条款（§2.2） |
| 目的地之间的负载均衡 / 多活 | 用户只要"能传到多个地方"，不需要自动择路；多目的地 = 多次独立上传 |

**给设计师的约束项 `U-01`**：以上流程与状态涉及的功能图标一律用统一 SVG 图标库（具体库由架构师按项目选型锁定），不用 emoji，不用紫→粉渐变；文案不出现 "Welcome to" / "Lorem ipsum"。

---

## 5. 验收标准（Given / When / Then）

> 只写契约，不重列功能清单；`AC-xx` 供后续测试与 spec 引用。

**手动上传**
- `AC-01` Given 存在一个已完成快照 zip 与一个已配置且连通的目的地，When 用户在快照列表对该快照点"上传到…"并选定目的地，Then 系统创建一条上传记录、展示进度，完成后记录状态为 success 并写入远端文件名（含快照 id）。
- `AC-02` Given 同一快照已成功上传到同一目的地，When 用户再次触发上传，Then 系统是覆盖/跳过/生成副本中的**一个可配置且被明确显示**的行为，不产生静默重复文件。[INFER] 依据：Dropbox `finish` 的 mode、Google `conflictBehavior`、Graph `@microsoft.graph.conflictBehavior` 均要求显式策略（S-08/09/10）。

**自动上传**
- `AC-03` Given 某目的地开启自动上传且备份调度器生成了新快照，When 新快照写入 manifest 完成，Then 系统在可配置延迟内为该快照创建上传记录，不阻塞下一次备份。
- `AC-04` Given 自动上传失败，When 重试耗尽，Then 保留失败记录与原因，通知可见，且**不影响本地快照与其他目的地的自动上传**。

**凭证**
- `AC-05` Given OS 凭据库可用，When 用户保存目的地凭证，Then 密码/token 写入系统凭据库（Windows Credential Manager / Linux Secret Service / macOS Keychain），配置文件中不出现明文凭证。
- `AC-06` Given OS 凭据库不可用（如 Linux 无 DBus 会话，见 S-15），When 用户选择降级保存，Then 凭证以加密形式写入本地配置，界面明确标注"本机加密保存"及其风险；降级需用户显式确认，不静默发生。
- `AC-07` Given OAuth 类网盘授权，When 发起授权，Then 使用授权码 + PKCE(S256) 并校验 `state`（遵循 third-party-integration.md 一、二节）；token 不进日志、不进前端、不写仓库。

**失败重试与进度**
- `AC-08` Given 上传中网络中断，When 协议支持续传（SFTP/FTPS/WebDAV/三家网盘 API），Then 从已传字节继续，不重传整包；不支持续传的目的地（如 SMB 未实装时）明确提示"将重新上传整个文件"。
- `AC-09` Given 远端返回 429 或 5xx，When 系统重试，Then 采用有界次数 + 指数退避并尊重 `Retry-After`；只重试幂等操作，创建类请求带幂等键/会话 id，不产生重复文件（third-party-integration.md 四节）。
- `AC-10` Given 任意上传进行中，When 用户查看进度，Then 显示已传/总字节、当前阶段（读取本地/传输/校验/完成）、失败时的具体原因码；进度更新不阻塞 UI。
- `AC-11` Given 用户在传输中取消，When 取消生效，Then 本地 zip 与 manifest 不受影响，远端不留下不完整的"已提交"文件（未完成的分片会话按协议放弃或显式清理）。

**边界条件**
- `AC-12` Given 本地 zip 在上传前被删除或改名为不存在，When 上传任务启动，Then 失败并给出"本地文件不存在"原因码，不创建空远端文件。
- `AC-13` Given 同一快照对同一目的地并发触发两次上传，When 第二个任务启动，Then 系统去重或排队，不产生两个并发写同一远端路径的任务。

---

## 6. 风险台账

| ID | 风险 | 标签 | 影响 | MISSING 需验证什么 / 缓解 |
|----|------|------|------|--------------------------|
| R-01 | SMB 在 Windows 依赖 libsmbclient 兼容性未证实 | `[FACT]` pavao 基于 libsmbclient + Linux 需系统库（S-06/07）；`[MISSING]` Windows 支持 | 高：可能只能单平台 | 架构师实测 Win11 编译与上传；否则第一阶段走"系统挂载→本地目录"降级 |
| R-02 | `remotefs-ssh` MSRV 1.98 高于项目 toolchain | `[FACT]` S-04；`[MISSING]` 项目当前 rust-toolchain 版本 | 中：编译失败 | 核对 toolchain；若不满足改用 `ssh2 0.9.7` 或 `russh-sftp 4.0.0` |
| R-03 | suppaftp 续传方法名未确认 | `[MISSING]` crates.io features 无名为 `resume` 的项 | 中：实现返工 | 架构师读 docs.rs/suppaftp/13.1.0 API 确认 append/resume 调用 |
| R-04 | 国内网盘 API 政策与资质门槛 | `[FACT]` 百度个人开发者受限、分享需企业（S-11/12）；`[MISSING]` 各家最新政策口径 | 高：功能做出来却用不了 | 开发前由用户确认是否具备开发者账号与企业资质；否则只做国际三家 + 协议类 |
| R-05 | 夸克/个人阿里云盘无官方 API，民间接口不稳定 | `[FACT]` S-14；`[INFER]` 不宜接入 | 高：封号/失效 | 不纳入产品；如用户坚持需单独决策卡确认风险承担 |
| R-06 | Linux headless 下 Secret Service 不可用 | `[FACT]` 2025 年多起真实报告（S-15/16） | 中：凭证无法保存 | 已用 `AC-06` 降级路径覆盖；需设计师给出降级提示文案 |
| R-07 | OAuth token 泄露（日志/前端/仓库） | `[FACT]` 第三方集成规范明确要求（§0） | 高：账号被接管 | `AC-07`；架构师 spec 需定义 token 存储加密与刷新加锁 |
| R-08 | 重试导致重复创建远端文件或无限重试 | `[INFER]` 依据各家 API 均要求显式冲突策略（S-08/09/10） | 中：数据重复/限流封禁 | `AC-02`、`AC-09`；有界重试 + 幂等键 |
| R-09 | WebDAV 各 NAS 服务端 PROPFIND 实现差异 | `[MISSING]` 未做实机测试 | 中：部分设备不可用 | 架构师选 2 款常见 NAS 做兼容性验证；失败时保留 PUT 直传降级 |
| R-10 | 快照 zip 可能很大（16 个 provider 数据目录打包） | `[FACT]` backup.rs 按 data_dirs 全量打包；`[MISSING]` 实测最大体积 | 中：内存/超时 | 流式分块上传，不整包读入内存；具体块大小由架构师定 |

---

## 7. 分阶段建议（用户已选"全部、分阶段"，这里给排序）

排序依据：**准入门槛（新依赖数）→ 平台风险 → 外部流程依赖（开发者注册/审核）**。低门槛、可当日验证的先做，能最快形成"上传可用"的可证伪信号（opportunity-validation.md 的"先做能证伪的那一步"）。

| 阶段 | 目的地 | 理由 | 依赖门槛 |
|------|--------|------|----------|
| **第一阶段（最小可用）** | ① 本地/挂载目录 ② SFTP ③ WebDAV | ①零新依赖、零平台风险，覆盖"网络磁盘已挂载"这一最常见诉求；②运维最常用、crate 成熟（ssh2 946 万下载）、续传清晰；③复用已有 reqwest，零新依赖，覆盖 NAS 场景。三者合计只需 1 个新依赖决策（SSH 后端），且不依赖外部账号审核 | 低 |
| **第二阶段** | ④ FTPS（默认禁明文 FTP） ⑤ Dropbox | ④`suppaftp` 成熟但需确认续传 API；⑤国际网盘里对桌面最友好（PKCE + 现成分片会话），可作为"网盘能力"的第一个端到端验证，验证 OAuth 链路后再复制到 Google/OneDrive | 中 |
| **第三阶段** | ⑥ Google Drive ⑦ OneDrive | OAuth 流程与 Dropbox 同构，复制成本低；需处理 scope 审核与切片约束（320KiB 倍数） | 中（外部审核） |
| **第四阶段** | ⑧ SMB（pavao 或系统挂载降级） ⑨ 百度网盘（需开发者资质） | ⑧跨平台原生依赖风险最高，需前几阶段的传输抽象稳定后再接；⑨需用户实名/开发者账号，属外部流程依赖，不应阻塞前面交付 | 高 |
| **不在排期** | 夸克、个人阿里云盘 | 无官方 API（§2.2） | 不可控 |

**需要主理人发决策卡确认的点（我不替用户定）**：
1. 百度网盘需要实名认证的开发者账号，且分享需企业认证付费——用户是否具备资质、是否接受这个门槛？（§2.2、R-04）
2. 远端保留策略与删除权限——本期我按 out-of-scope 处理（§4.2），用户是否确认"只传不删"？
3. 第一阶段排序是否认可以"本地目录 + SFTP + WebDAV"起步（§7）——若用户所在环境主要是 SMB 网络磁盘，应把 SMB 提前并接受原生依赖风险。

---

## 8. 来源表

| 编号 | 类型 | 链接 | 抓取日期 |
|------|------|------|----------|
| S-01 | 一手（源码） | `D:/object/opx/crates/opx-core/src/services/software_manager/backup.rs`、`Cargo.toml`、`models/software.rs:227` | 2026-12-17 |
| S-02 | 一手 | `https://crates.io/api/v1/crates/keyring`（4.2.0，2026-08-29） | 2026-12-17 |
| S-03 | 一手 | `https://crates.io/api/v1/crates/suppaftp`（13.1.0，2026-11-28） | 2026-12-17 |
| S-04 | 一手 | `https://crates.io/crates/remotefs-ssh`（1.2.1，2026-11-23）；`https://crates.io/crates/russh-sftp`（4.0.0，2026-11-21） | 2026-12-17 |
| S-05 | 一手 | `https://crates.io/api/v1/crates/webdav`（0.1.0，2025-10-15，仅 types） | 2026-12-17 |
| S-06 | 一手 | `https://crates.io/api/v1/crates/pavao`（0.3.1，2026-09-02） | 2026-12-17 |
| S-07 | 一手 | `https://crates.io/crates/termscp/0.17.0`（SMB/WebDAV/FTP 支持与 Linux 依赖） | 2026-12-17 |
| S-08 | 一手 | `https://docs.dropboxapi.com/dropbox-api/api-reference/user-endpoints/files/upload-session-start` | 2026-12-17 |
| S-09 | 一手 | `https://developers.google.com/drive/api/guides/manage-uploads`、`https://developers.google.com/drive/v3/reference/files/create` | 2026-12-17 |
| S-10 | 一手 | `https://learn.microsoft.com/zh-cn/graph/api/driveitem-createuploadsession`、`https://learn.microsoft.com/zh-cn/Graph/sdks/large-file-upload` | 2026-12-17 |
| S-11 | 一手/百科 | `https://baike.baidu.com/item/百度网盘开放平台/63279023`（开发者权限与 OAuth 模式） | 2026-12-17 |
| S-12 | 二手 | `https://www.yingdao.com/community/detaildiscuss?id=943338174958026752`（个人开发者上传实操、分享需企业） | 2026-12-17 |
| S-13 | 一手 | `https://intl.aliyun.com/help/zh/doc-detail/440396.htm`、`.../440393.htm`（PDS GetUploadUrl/CompleteFile） | 2026-12-17 |
| S-14 | 二手（社区） | `https://blog.csdn.net/wangpankantan/article/details/163758348`、`https://cloud.tencent.com.cn/developer/article/2643818`（夸克无公开 API、移动云盘开放平台） | 2026-12-17 |
| S-15 | 行为证据 | `https://github.com/jaraco/keyring/issues/710`（2025-03，无 Secret Service） | 2026-12-17 |
| S-16 | 行为证据 | `https://github.com/block/goose/issues/879`（2025-01，DBus 无 org.freedesktop.secrets） | 2026-12-17 |

> 时效：本批来源均为当日抓取，无 >90 天陈旧项；价格/政策类（网盘资质、限额）按 30 天窗口，后续实现前需复核 S-11/S-12/S-14。

---

## 9. 三条决策（调研产出）

1. **做**：本地/挂载目录 + SFTP + WebDAV 作为第一阶段；传输抽象一次到位，后端分批接入（用户已锁定"全部分阶段"）。
2. **不做**：无官方 API 的网盘（夸克、个人阿里云盘）、远端删除/保留策略、端到端加密、双向同步（§4.2）。
3. **待验证**：百度网盘开发者资质与政策口径（R-04）、SMB 在 Win11 的可用性（R-01）、suppaftp 续传 API（R-03）——三者确认后再进入对应阶段；其中资质一项需用户拍板（§7 决策卡）。
