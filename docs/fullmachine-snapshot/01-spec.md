# 01 · 整机快照与灾难还原 — 增量技术契约

> 项目：opx（Tauri 2 + Rust `opx-core` + Vue 3，Windows 11 / Linux）
> 作者：高见远（首席架构师） · 日期：2026-12-21 · 状态：契约稿（待 team-lead 一致性对齐）
> 本轮范围：**只出增量契约，不写实现代码、不动既有源码**。上游消费 team-lead 转达的用户六项决策；下游：前端 / 后端 / 设计师。
> 本文是独立增量契约：与既有备份链路（`software_manager/backup.rs`）和远端恢复链路（`docs/backup-transfer/04-remote-restore-spec.md`，下称「04 Spec」）并存。凡本文与二者冲突处，**整机快照范围以本文为准**；凡本文未提及处，沿用 02/04 Spec。

---

## §0 规格契约（spec-as-contract 落地）

### 0.1 用户已拍板决策（不可改，本文据此设计）

| # | 决策 | 对契约的约束 |
|---|---|---|
| D1 | **快照范围**：全量 `app_root`，排除 `cache/`，包含 opx 自身配置（`settings.json`、`config/`） | §1 逐目录定义包含/排除；`cache/` 硬排除 |
| D2 | **密钥处理**：打包时脱敏，原 `settings.json` 不改；还原后敏感项需新机重填，web token 用新的 | §2 字段清单 + 临时脱敏副本 + `needs_refill` 数据结构 |
| D3 | **还原策略**：仅允许空目录还原，避免覆盖 | §4.3 精确定义"空"（运行本体白名单 vs 必须为空的资产根） |
| D4 | **上传通道**：复用现有 5 目的地 + 8MiB 分片断点续传 + sha256 | §5 复用 `TransferBackend` / runner，仅加 `package_kind` 分支 |
| D5 | **触发**：手动为主，定时可选（先手动，定时作配置项实现） | §6 独立配置 `fullmachine_schedule.json`，默认关闭 |
| D6 | **备份模式**：一次性全量基线包 + 后续增量（现有 data_dirs 快照） | §3 基线/增量双轨、manifest、还原顺序 |

### 0.2 事实核对与纠正（实现前必读，避免按错误前提编码）

> 以下为架构侧读源码后的核实结果，其中两条与 team-lead 事实清单不一致，**以源码为准**。

| # | 事项 | 核实结论 | 影响 |
|---|---|---|---|
| F1 | `settings.json` 的 web token | `AppSettings`（`models/settings.rs:19-140`）**无 `web_token` 字段**。web token 是独立文件 `<app_root>/config/web-token`（`opx-http/src/token.rs:22,61`） | §2.1 脱敏清单不含 web_token；§2.4 以"排除 `config/web-token` + 还原后 `load_or_generate()` 自动生成新 token"落实用户 D2 |
| F2 | 百度分片大小 | 百度后端 `SLICE = 4 * 1024 * 1024`（`backends/baidu.rs:39`）；runner 层 `chunk_size` 默认 8MiB（`model.rs:280`） | 两层分片：runner 8MiB 喂 `upload_chunk`，百度内部按 4MiB 拼单文件；§5.3 说明与 4GiB 单文件上限的关系 |
| F3 | `app_root` 权威来源 | `paths::app_root()`：`OPX_APP_ROOT` > exe 父目录 > cwd（`paths.rs:10-75`） | §4.3 还原目标恒取当前 `app_root()`，**不接受前端传路径** |
| F4 | 现有快照落点 | 实例快照 `data/backups/<installed_id>/<sid>.zip` + manifest（`backup.rs:35-56`）；整机包另立 `data/fullmachine/` | §3.1 隔离命名空间 |
| F5 | 敏感字段明文清单 | 10 个字段，见 §2.1（源于 `settings.rs:72-113`） | §2.1 逐字段脱敏表 |
| F6 | zip 能力 | `zip = 0.6`（`default-features=false, features=["deflate","bzip2","time"]`，`Cargo.toml:26`）；`backup.rs:173` 已用 `opts.large_file(len >= u32::MAX)` | §1.3 大包沿用 `large_file` + 流式写；零新增依赖 |

### 0.3 目标与成功标准（EARS，可验收）

- [ ] 用户在设置页点「创建整机基线」→ 生成脱敏全量 zip 落 `data/fullmachine/<id>.zip`，原 `settings.json` 逐字节未变（证据：`create_fullmachine_snapshot` + `FullMachineSnapshotMeta` + settings 文件 hash 前后一致）
- [ ] 基线包含 apps/、data/（按 §1.2 子规则）、config/、脱敏 settings.json；排除 cache/、tmp/、logs/、凭证密文、web-token（证据：解包后条目清单断言，AC-01/AC-02）
- [ ] 基线经 5 后端任一上传 → 分片 + sha256 校验通过（证据：既有 `transfer-job-progress` + 04 Spec 链路，AC-08~AC-12）
- [ ] 新机器装同版 OPX（apps/data/config 为空）→ 下载整机包 → sha256 校验 → 空目录校验 → 解压 → 资产就位，`needs_refill` 返回待填清单（证据：`fullmachine-completed(status=Succeeded, operation=Restore)` 终态信号 + 命令返回 `FullMachineRestoreResult` 业务数据，AC-03）
- [ ] 目标资产根非空 → 拒绝还原，零文件写入（证据：`i18n:fullmachineTargetNotEmpty`，AC-05）
- [ ] 还原包含 `../` 条目或 CRC 破坏 → 拒绝，目标保持空态（证据：`i18n:fullmachineZipInvalid`，AC-06/AC-04）
- [ ] 还原后：软件本体/jar/html/非敏感配置开箱即用；DDNS/SMTP/webhook 空、web token 为新生成（证据：`needs_refill` 清单 + `config/web-token` 内容变化，AC-07）
- [ ] 一次全量基线 + 后续 data_dirs 增量 → 还原顺序：先基线再增量（证据：`FullMachineRestoreResult.applied_incrementals`，AC-16）

### 0.4 本次不做（out-of-scope）—— 杜绝镀金

- **不改 `create_snapshot` / `restore_snapshot` / `delete_snapshot` / `upsert_snapshot_meta` 任何行为**：增量恢复完全复用既有实现（04 Spec §4.1 继续成立）。
- **不改 `TransferBackend` trait 方法签名**：5 后端上传/下载实现零改动；整机复用靠 `TransferJob.package_kind` 字段 + local_path 解析分支（§5.1）。
- **不新建独立页面/路由**：入口只在 `BackupSyncTab.vue` 内新增一个区（§7.3）。
- **不做整机包下载断点续传、不做取消命令**：沿用 04 Spec ADR-010/011 口径（失败从 0 重下、仅应用关停触发 cancel）；若业务方坚持弱网续传，另发决策卡。
- **不打包凭证密文/主密钥、不迁移百度 OAuth token**：新机器重新录入目的地凭证（与 04 Spec D3 一致，§1.2）。
- **不自动应用增量快照**：MVP 基线还原后仅返回"可应用的增量列表"，由用户在既有备份/恢复对话框手动应用（§3.3，ADR-F06）。
- **不接受前端传入还原目标路径**：目标恒为当前 `paths::app_root()`（F3）。
- **不新增 Cargo 依赖**：zip/walkdir/tempfile/sha2/serde_json/chrono/regex/tokio 均为已锁版本（§0.5）。
- **不引入 emoji 图标 / 紫粉渐变**：图标锁定 `@iconify-json/mdi` 离线子集；文案不用空洞占位（团队 P0）。

### 0.5 版本锚定（沿用 02/04 Spec，抓取日 2026-12-21）

| 依赖 | 版本 | 本契约用到的 API |
|---|---|---|
| `zip` | 0.6（`default-features=false`，`deflate`） | `ZipWriter` + `FileOptions::large_file` + `CompressionMethod::Deflated`（`backup.rs:145-190` 同款） |
| `walkdir` | 2.0 | 递归遍历 `app_root`，`follow_links(false)` |
| `tempfile` | 3 | `NamedTempFile` + `persist_keeping_readonly`（Windows 只读位坑）；脱敏临时副本 |
| `sha2` | 0.10 | `integrity::sha256_file` / `sha256_reader` 流式（整包不进内存） |
| `serde_json` | 1 | `Value` 内存脱敏 + manifest 序列化 |
| `chrono` | 0.4 | 时间戳 `Local::now().format("%Y%m%d_%H%M%S")` / RFC3339 |
| `regex` | 已锁 | 复用 `validate_remote_key`（`model.rs:490-495`），整机 id 同格式 |
| `tokio` | 1.x（已锁） | 长任务调度、CancellationToken |
| Tauri / Vue | 2 / 3 | 桌面命令 + `v-if="isDesktop"` |

> **零新增依赖**：整机打包是既有 zip/walkdir/sha2 的新组合，不需要新 crate。

### 0.6 内嵌已知坑（硬约束，实现时必须事前规避）

1. **"空目录"≠整个 app_root 空**：还原命令运行在 OPX 自己的 `app_root` 内，exe 与 resources 必然存在。判定只针对"必须为空的资产根"，并设"运行本体白名单"（§4.3）。按"完全空"实现会导致自己的程序无法还原。
2. **web token 不在 settings.json**（F1）：脱敏清单不得含 `web_token` 字段；落实到排除 `config/web-token` + 自动生成。按错误清单编码会清空一个不存在的字段、遗漏真正敏感的文件。
3. **settings.json 脱敏在内存副本做**：绝不写回 `paths::settings_path()`。先读原始字节 → `Value` 清空字段 → 写 tempfile → 打包器读 tempfile。直接改原文件会破坏用户线上配置。
4. **整机包 id 必须匹配 `validate_remote_key` 正则** `^\d{8}_\d{6}(-\d+)?$`（`model.rs:487`）。用 `fm_` 等前缀会让远端上传/下载链路全部拒绝。命名空间隔离走远端目录（`fullmachine/`），不走 id 前缀（§5.2）。
5. **百度单文件上限 4GiB**（team-lead 给定）：分片拼成单个远端文件，不突破单文件上限。超限时上传前大声失败 `PackageTooLarge`，不静默失败（§5.3）。
6. **Windows 只读位坑**：manifest、脱敏 settings 副本写盘走 `paths::write_file_restricted` / `persist_keeping_readonly`（`paths.rs:318,370`）；禁止先 `write` 再单独 `restrict`。
7. **整包不进内存**：sha256 与上传均流式（`File::open` + 分片 read，`runner.rs:155-168`）；禁止 `fs::read` 整个 2.2GB zip。
8. **zip slip**：解压逐 entry 校验，拒绝 `..`/绝对路径/符号链接，归一化后必须在目标资产根内（§8.1）。
9. **secret 不进日志/错误/事件**：脱敏"字段名"可记录，"值"不可；错误串只带 `i18n:fullmachine<Xxx>` + snapshot_id（§8.2）。
10. **i18n 产生端与词条表同改**：新增错误码/阶段码/UI 文案必须 `zh-CN.ts` 与 `en-US.ts` 双份补齐（§4.7）。
11. **前端 invoke 唯一入口**：所有新命令从 `@/utils/ipc` 导入；进度事件从 `@/utils/transport` 的 `listen` 订阅。
12. **校验只放边界**：命令层 + core 边界校验路径/参数；内部函数调用直接信任类型，不加防御性兜底（runtime-defensive §二）。

### 0.7 端到端验证步骤（收尾即验收，Phase 实现完成后跑）

```bash
# 1. 后端基线（并行连跑 ≥3 次全绿）
cargo test --lib && cargo test --lib && cargo test --lib
# 2. 前端类型
npx vue-tsc --noEmit
# 3. 端到端核心成功流（Tauri 桌面，LocalDir 目的地）
#    a. 机器 A：记录 settings.json 的 sha256 → 设置页创建整机基线 → 解包断言：
#       apps/ data/ config/ 脱敏 settings.json 在；cache/ tmp/ logs/ 凭证密文 web-token 不在
#    b. 断言原 settings.json 的 sha256 未变（脱敏只在副本）
#    c. 上传到「本地目录」目的地 → 复制该目录到机器 B（模拟新系统）
#    d. 机器 B：装同版 OPX（apps/data/config 为空）→ 设置页「整机还原」→ 下载
#    e. 断言 fullmachine-progress 依次发 listing/downloading/verifying_target/extracting/landing，
#       fullmachine-completed(status=Succeeded, operation=Restore) 到终态；sha256 一致、资产就位
#    f. 断言【命令返回值 FullMachineRestoreResult】needs_refill 含 DDNS/SMTP/webhook 项、
#       web_token_regenerated=true、applied_incrementals；config/web-token 为新的 10 位 token
#       （注意：这三个字段只从命令返回取，不从 completed 事件取——见 §4.5 口径）
#    g. 断言软件可启动（本体/jar/html/非敏感配置开箱即用）
# 4. 关键错误流
#    h. 机器 B 的 apps/ 放入一个文件 → 还原 → 断言 i18n:fullmachineTargetNotEmpty、零写入
#    i. 篡改包一字节 / 构造含 ../ 的 zip → 断言 i18n:fullmachineZipInvalid 或 IntegrityMismatch、目标保持空态
#    j. 包 >4GiB → 选百度目的地上传 → 断言 i18n:fullmachinePackageTooLarge（上传前失败）
#    k. HTTP 通道调四条新命令 → 断言 409 desktop_only
```

---

## §1 打包范围清单（D1 落地）

### 1.1 顶层目录包含/排除总表

| `app_root` 顶层项 | 处置 | 理由 |
|---|---|---|
| `apps/` | **包含** | 已装软件解压后的完整目录（约 2.2GB），灾难还原的核心资产（D1） |
| `data/` | **包含（按 §1.2 子规则）** | jar / html / 实例数据在此；子项需排除快照与凭证 |
| `config/` | **包含（按 §1.2 子规则）** | installed.json / catalog-cache.json / dns-accounts.json 等（D1）；排除 web-token |
| `settings.json` | **包含（脱敏副本）** | 非敏感配置开箱即用；敏感字段清空（§2） |
| `cache/` | **排除** | 用户 D1 明确排除；软件下载包可重新下载，且体积大 |
| `tmp/` | **排除** | 临时目录，无还原价值；还原 staging 也在此但不打包 |
| `logs/` | **排除** | 运行日志，无还原价值 |
| `fullmachine/` | **排除** | 整机包自身落点，排除避免套娃 |
| 其他顶层条目（exe / resources / dll / portable.mode / uninstall.exe） | **排除** | OPX 运行本体由安装包提供，新机器装同版即得；不属于用户资产 |

### 1.2 `data/` 与 `config/` 子项细表

| 路径 | 处置 | 理由 |
|---|---|---|
| `data/springboot/` | **包含** | jar 本体（`data/springboot/<name>/app.jar`，`springboot_manager/mod.rs:104-114`） |
| `data/sites-data/` | **包含** | 网站 html（`website_manager`） |
| `data/backups/` | **排除** | 现有实例快照 zip + manifest；与整机基线重复且会套娃；增量单独走上传通道（D6） |
| `data/backup_transfer/destinations.json` | **包含** | 目的地配置就位，新机器免重录 5 个目的地（架构决策，见下） |
| `data/backup_transfer/policy.json` | **包含** | 传输策略（chunk_size / 超时 / keep_count），与目的地配套 |
| `data/backup_transfer/master.key` | **排除** | 本地加密主密钥；跨机器无意义且属 secret，泄漏等于凭证明文 |
| `data/backup_transfer/credentials.enc.json` | **排除** | 凭证密文；新机 keyring/主密钥不同，无法解密，须重录（§0.4） |
| `data/backup_transfer/state.json` / `history.jsonl` / `inbox/` | **排除** | job 运行状态 / 传输历史 / 下载 staging，均无还原价值 |
| `config/installed.json` | **包含** | 已装实例清单（key/version/install_path/config） |
| `config/catalog-cache.json` | **包含** | 软件目录缓存，免重新拉取 |
| `config/dns-accounts.json` | **包含（条件脱敏）** | 若含 token/secret 字段，按 §2.1 同口径清空；实现前核对该文件结构 |
| `config/web-token` | **排除** | 还原后 `load_or_generate()` 生成新 token（F1 / §2.4） |

> **架构决策 `data/backup_transfer` 部分包含**：team-lead 提问"是否包含"并建议包含以便目的地配置就位。结论是**拆开**：配置元数据（destinations.json / policy.json）包含，凭证密文 + 主密钥 + 运行态排除。代价：新机器仍需重录凭证（与 04 Spec D3 一致），但省去重录 5 个目的地配置。若业务方要求凭证也随包迁移，需另发决策卡并解决跨机解密与安全面问题。

### 1.3 流式打包实现要点（点名文件：`crates/opx-core/src/services/fullmachine/pack.rs`）

- 用 `walkdir::WalkDir::new(app_root).follow_links(false)` 遍历，按 §1.1/§1.2 规则过滤；路径 `strip_prefix(app_root)` 后以 `/` 分隔写入 zip（沿用 `backup.rs:161-165` 口径）。
- 每个文件：校验非空后 `zip.start_file(rel, opts.large_file(len >= u32::MAX))` + `std::io::copy(&mut File, &mut zip)`（流式，不整包进内存）；目录 `zip.add_directory`。
- `settings.json` 条目写入的是**脱敏临时副本**（§2.2），不是原文件字节。
- 打包落点：`tempfile::NamedTempFile::new_in(fullmachine_dir)` → `persist_keeping_readonly`（Windows 只读位坑）为 `data/fullmachine/<id>.zip`；写 manifest 走 `write_file_restricted`。
- 空快照守卫：若 apps/data/config/settings.json 全部缺失或空 → 拒绝生成（与 `backup.rs:192` `has_files` 同款），避免产出无法还原的空包。

---

## §2 settings 脱敏契约（D2 落地）

### 2.1 脱敏字段清单（源于 `models/settings.rs:72-113`，逐字段精确）

| 字段 | 处置 | 来源行 | 说明 |
|---|---|---|---|
| `alert_webhook_url` | **清空** | L72 | team-lead 裁决：URL 可能内嵌 query token，一并脱敏（闭合 §2.1 原 advisory）；对应 `WebhookUrl` 待填项 |
| `alert_webhook_secret` | **清空** | L78 | 钉钉加签 secret |
| `smtp_user` | **清空** | L84 | team-lead 指定；SMTP 账号 |
| `smtp_pass` | **清空** | L87 | SMTP 授权码（明文存储） |
| `ddns_cloudflare_token` | **清空** | L101 | Cloudflare token |
| `ddns_aliyun_access_key_id` | **清空** | L103 | team-lead 指定（id 也视为敏感） |
| `ddns_aliyun_access_key_secret` | **清空** | L105 | 阿里云 secret |
| `ddns_dnspod_secret_id` | **清空** | L107 | team-lead 指定 |
| `ddns_dnspod_secret_key` | **清空** | L109 | DNSPod key |
| `ddns_huawei_access_key` | **清空** | L111 | 华为 access key |
| `ddns_huawei_secret_key` | **清空** | L113 | 华为 secret key |
| `web_token` | **不适用** | — | F1：`AppSettings` 无此字段；改由排除 `config/web-token` + 自动生成落实（§2.4） |

**保留字段**（不清空，保证开箱即用）：`alert_webhook_format`、`smtp_host`、`smtp_port`、`smtp_to`、`smtp_enabled`、`ddns_enabled`、`ddns_provider`、`ddns_domains`、`ddns_enable_ipv6` 及所有非通知/DDNS 设置。

> Advisory 已闭合：初稿曾把 `alert_webhook_url` 列为保留字段并提示其 query token 泄漏风险。team-lead 裁决清空该字段（新增 `WebhookUrl` 待填项），本修订已落实；Webhook 的 URL 与加签 secret 现均需在新机器重填。

### 2.2 脱敏时机与实现（点名文件：`crates/opx-core/src/services/fullmachine/redact.rs`）

```
读取 paths::settings_path() 原始字节
  → serde_json::from_slice::<Value>()
  → 对 §2.1 每个字段：if 存在则赋 Value::String(String::new())
  → serde_json::to_vec_pretty()
  → NamedTempFile::new_in(tmp_dir())（私有目录 0700 + 随机名）
  → 打包器读该 tempfile 写入 zip 的 "settings.json" 条目
  → 打包完成后删除 tempfile
```

- **不变量**：原 `settings.json` 逐字节不变（AC-02 用 sha256 前后比对）。
- 临时副本落 `tmp_dir()` 私有目录，用完即删；base 为 secret 的临时文件不落进 `app_root` 的资产根。
- 脱敏字段名常量集中在 `redact.rs::SENSITIVE_KEYS`（**11 项**，含 `alert_webhook_url`），与包内元数据 `redacted_fields` / `needs_refill` 一一对应，避免两处漂移（contract-prose 事实单一家）。

### 2.3 `needs_refill` 数据结构与 UI 呈现

Rust（`fullmachine/model.rs`）——**形状以 team-lead 裁决为准，覆盖初稿的 group/field/settings_tab 设计**（前端已按此实现，不再回退）：

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefillItem {
    pub kind: RefillKind,        // 待填类别，决定 UI 文案与跳转
    pub label_i18n: String,      // i18n:fullmachineRefill*，UI 展示名
    pub provider: Option<String>,// 仅 Ddns 有值：cloudflare|aliyun|dnspod|huawei
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum RefillKind { Webhook, WebhookUrl, Smtp, Ddns }
```

- `kind` 语义：`Webhook`=加签 secret（`alert_webhook_secret`）；`WebhookUrl`=webhook URL（`alert_webhook_url`，team-lead 裁决新增）；`Smtp`=SMTP 账号+授权码；`Ddns`=某厂商密钥（用 `provider` 区分）。
- 生成规则：`SENSITIVE_KEYS` 中**原值非空**的字段才进 `needs_refill`（原本就空的不提示用户重填）。包内 settings.json 已脱敏，**无法从包反推原值是否非空**——打包时须把"哪些字段原值非空"写入包内元数据 `fullmachine.meta.json`（§3.1），还原侧读它生成 `needs_refill`。导出包名不含字段值。
- UI：还原完成后设置页顶部显示横幅「整机还原完成，以下 N 项需重新填写」，每条按 `kind`（+ `provider`）映射文案与跳转锚点。失败时横幅就地保留，不用 Toast 承载需持续操作的信息（contract-prose §三）。

### 2.4 web token 还原后自动生成（F1 落地）

- 整机包**不打包** `config/web-token`（§1.2）；还原解压也不会写入该文件。
- **架构边界（依赖方向，不可违反）**：`opx-http → opx-core` 单向（`opx-http/Cargo.toml:14-17`），**core 不得反向依赖 opx-http**。故 `restore.rs` 不直接调 `token::load_or_generate()`。web token 重生由 **`src-tauri` 命令层**在 core 还原返回后调用 `opx_http::token::load_or_generate()`（`token.rs:95`，文件不存在即生成 10 位 Crockford token），写盘走 `write_file_restricted`；单一事实源在 opx-http。
- 调用时序：§4.4 步骤 5 core 完成资产落地（含覆盖旧 web-token）→ 步骤 6 命令层生成新 token → 置 `FullMachineRestoreResult.web_token_regenerated = true` → 返回前端。UI 提示"Web 访问令牌已更新，请用新令牌访问"。
- 用户 D2 "web token 用新的" 由此落实，无需新增命令。

---

## §3 基线 + 增量模型（D6 落地）

### 3.1 存储布局与命名

| 产物 | 落点 | manifest | id 格式 |
|---|---|---|---|
| **整机基线包**（全量） | `data/fullmachine/<id>.zip` | `data/fullmachine/manifest.json` | `\d{8}_\d{6}(-\d+)?`（同 snapshot_id，满足 `validate_remote_key`；序号避重用 `resolve_snapshot_id` 同款逻辑） |
| **实例增量快照**（既有） | `data/backups/<installed_id>/<sid>.zip` | `data/backups/<installed_id>/manifest.json` | 同上，命名空间由目录隔离 |

- 两者目录分离，`create_snapshot` / `list_snapshots` 等既有 API 完全不感知整机包。
- 整机 manifest 独立结构（不复用 `SnapshotMeta`，因其字段不足以描述整机包）：

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullMachineSnapshotMeta {
    pub id: String,
    pub created_at: String,          // RFC3339
    pub opx_version: String,         // 生成端 OPX 版本，供跨版本提示
    pub size_bytes: u64,
    pub sha256_hex: String,          // 生成端流式计算的完整包 hash
    pub included_roots: Vec<String>, // 实际打包的顶层路径，如 ["apps","data","config","settings.json"]
    pub redacted_fields: Vec<String>,// SENSITIVE_KEYS 中被清空的字段名
    pub name: Option<String>,
    pub note: Option<String>,
}
```

### 3.2 manifest 读写（点名文件：`crates/opx-core/src/services/fullmachine/manifest.rs`）

- `list_fullmachine_snapshots()` 读 `data/fullmachine/manifest.json`；文件缺失/损坏返回空列表并记录告警（沿用 `backup.rs:58-68` `read_manifest` 口径，但坏文件不静默当空——记录 warn）。
- 写 manifest 走 `tempfile` + `fsync` + `persist_keeping_readonly` 原子写（沿用 `backup.rs:74-97`）。
- 滚动保留 `keep_count`（默认 5，取 `AppSettings.snapshot_keep`）；删除旧基线 zip 与 manifest 条目顺序：先删 zip 再写 manifest（沿用 `backup.rs:414-435` 防孤立）。

### 3.3 还原顺序（先基线后增量）

```
download_and_restore_fullmachine(dest_id, remote_key)
  ├─ 1. 下载 + sha256 校验（§4.4）
  ├─ 2. 空目录校验（§4.3）
  ├─ 3. 解压 + zip slip / CRC 校验到 staging
  ├─ 4. 原子替换资产根（apps → data → config → settings.json）
  ├─ 5. 触发 token 自动生成（§2.4）
  └─ 6. 扫描 data/backups/<installed_id>/ 中晚于基线 created_at 的增量快照
       → FullMachineRestoreResult.applied_incrementals: Vec<String>（仅列出 id，不自动恢复）
```

- **顺序不变量**：基线必先于增量。增量快照的 `created_at > 基线 created_at` 才列入（基线已包含当时数据，更早的增量会被基线覆盖）。
- **不自动应用**（ADR-F06）：返回增量 id 列表，用户在既有「备份/恢复」对话框对恢复出的实例手动 `restore_snapshot(force=false)`；跨大版本沿用既有 force 流程（04 Spec §4.3）。
- 基线恢复后 `config/installed.json` 回归，实例 id 与增量快照对应；若用户新机重装生成了不同 id，增量列表按 `source_key` 提示用户核对（advisory）。

---

## §4 备份与还原命令契约（API 由架构师签发）

> **归属约定**：本节即命令契约（参数 / 返回 / 错误 / 桌面独占）。后端可追加「实现注记」小节说明实现细节，**不得改契约字段**；要改必须先回到本节修订并经 team-lead 同步前后端。

### 4.1 命令表（4 条，返回类型在 `fullmachine/model.rs`）

错误语义统一：命令返回 `Result<T, String>`，错误串 `i18n:fullmachine<Xxx>`；全部 `pub async fn`，薄壳只做参数校验 + 调 core + 错误转 key。

| 命令名 | 入参 | 返回 | 错误语义 | 长任务? | 桌面独占? |
|---|---|---|---|---|:---:|
| `create_fullmachine_snapshot` | `name?: Option<String>`, `note?: Option<String>` | `FullMachineSnapshotMeta` | 空快照→`EmptySnapshot`；打包 IO→`PackFailed` | **是**（打包，进度走事件；命令 await 完成） | **是（409）** |
| `list_fullmachine_snapshots` | — | `Vec<FullMachineSnapshotMeta>` | manifest 损坏→空列表 + warn（非错误） | 否 | **是（409）** |
| `upload_fullmachine_snapshot` | `snapshot_id: String`, `dest_ids: Vec<String>` | `Vec<TransferJob>` | 快照不存在→`SnapshotNotFound`；目的地不存在→`NoDestination`；超 4GiB→`PackageTooLarge` | 否（入队即返回） | **是（409）** |
| `download_and_restore_fullmachine` | `dest_id: String`, `remote_key: String` | `FullMachineRestoreResult` | 非法 key→`InvalidPath`；sha 不符→`IntegrityMismatch`；目标非空→`TargetNotEmpty`；坏包→`ZipInvalid`；超版本→`VersionMismatch` | **是**（后台执行，进度走事件；命令 await 完成） | **是（409）** |

> `download_and_restore_fullmachine` 为什么**不接 target_app_root 参数**：还原目标恒为当前 `paths::app_root()`（F3）。前端传路径会引入路径逃逸面（§8.1），且语义错误（OPX 无法把自身还原到另一个正在运行的目录）。

`FullMachineRestoreResult`：

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullMachineRestoreResult {
    pub snapshot_id: String,
    pub opx_version: String,          // 基线生成端版本
    pub restored_roots: Vec<String>,  // 实际落地的资产根
    pub needs_refill: Vec<RefillItem>,
    pub web_token_regenerated: bool,
    pub applied_incrementals: Vec<String>, // 可应用的增量 id（不自动恢复，§3.3）
    pub error_code: Option<String>,  // 成功态恒 None
}
```

### 4.2 命令层校验边界（点名文件：`src-tauri/src/commands/fullmachine.rs`）

- `remote_key` 复用 `validate_remote_key`（`model.rs:499`）：匹配 `^[\w\-./]+\.(zip|...)$`、无 `..` 段、无反斜杠/绝对路径、id 段匹配 `\d{8}_\d{6}(-\d+)?`；整机包远端 key 形如 `fullmachine/<id>.zip`（§5.2）。
- `dest_ids` 非空且每个能在 `Destination` 表查到（`deleted_at.is_none()`）；否则 `NoDestination`。
- `snapshot_id` 匹配 snapshot_id 正则且能在整机 manifest 找到；否则 `SnapshotNotFound`。
- 参数校验只在命令层 + core 边界做；内部函数调用信任类型（§0.6 #12）。

### 4.3 空目录校验规则（D3 落地，核心防覆盖）

**三组路径集合**（点名文件：`crates/opx-core/src/services/fullmachine/target.rs`）：

- `REQUIRED_EMPTY`（必须为空的资产根，还原覆盖目标）：`<app_root>/apps`、`<app_root>/data`。`<app_root>/config` 按"仅允许 web-token"特例判定（见下）。
- `SEED_OVERWRITE`（**运行时种子文件，放行但覆盖**）：`<app_root>/settings.json`、`<app_root>/config/web-token`。理由：二者均由 OPX 启动时无条件建档且默认内容必然非空（`settings.rs:66-71,243-287` 的 `AppSettings::default()` 填满 theme/language/mirror_url；`web_server.rs:114` 无条件 `load_or_generate()`），目标机运行中必然存在；它们属"整机替换"语义下的可再生/可覆盖文件，不是用户数据，放行不违反 D3"避免覆盖"。
- `ALLOW_EXIST`（运行本体白名单，允许存在且不参与"空"判定）：`opx.exe` / `opx`、`resources/`、`*.dll` / `*.so` / `*.dylib`、`portable.mode`、`uninstall.exe`、`fullmachine/`（整机包自身落点）、`cache/`、`tmp/`、`logs/`（打包已排除，还原不覆盖）。

**判定算法**（`check_target_empty(app_root) -> Result<(), TargetNotEmpty>`）：

1. 遍历 `app_root` 顶层条目（`read_dir`，`follow_links(false)`）。
2. `apps` / `data`：目录含任意条目（含隐藏文件）→ **拒绝**。
3. `settings.json`：**放行**（不论存在与否、非空与否均不拒）；它属 `SEED_OVERWRITE`，落地时走覆盖/替换（§4.4）。
4. `config` 特例：**仅允许 `config/` 下单独存在 `web-token` 一个文件**（`SEED_OVERWRITE`，运行时可再生、打包已排除、还原末步重新生成）；出现除 `web-token` 外任何条目（含子目录、其它文件、隐藏文件）→ **拒绝**。
5. 条目属于 `ALLOW_EXIST`：跳过。
6. 其他未知条目：**拒绝**（保守，防止覆盖未知用户数据）。
7. 任一条命中 → `i18n:fullmachineTargetNotEmpty`，零文件写入。

**落地方式差异**（关键，影响事务与回滚，见 §4.4）：

- `apps` / `data`：目标已确认空 → 同盘 `rename` 原子落地，失败回滚=删回空态。
- `config/`：包内不含 `web-token`，**不是整目录 rename**，而是把包内 config 条目逐个搬入既有 `config/`（对已存在的 `web-token` 走覆盖，末步命令层重新生成新 token）。
- `settings.json`：目标可能非空 → **原地覆盖**，用 `persist_keeping_readonly`（同目录临时文件 + rename，保留只读位语义）；覆盖前先把目标现存文件备份进 staging，失败回滚时恢复（§4.4）。

> 该规则同时满足 D3"避免覆盖"、F3"exe 必然存在"与"新装 opx 后还原"核心场景：只严格校验 `apps` / `data` / `config`(除 web-token) 的真实用户数据；运行本体与两个运行时种子文件（`settings.json` / `web-token`）不干扰判定，但落地时一律被整机包内容替换。

### 4.4 还原流程与原子性/失败回滚（点名文件：`crates/opx-core/src/services/fullmachine/restore.rs`）

```
download_and_restore_fullmachine(dest_id, remote_key)
  │
  ├─ 0. 命令层校验 remote_key → 解析 id；按 dest_id 取 Destination + cred
  ├─ 1. [先 sidecar] staging = tmp_dir()/fullmachine-restore/<restore_id>/
  │      download_remote(<id>.zip.sha256) → 读 expected hex（trim，大小写不敏感）
  │      缺 sidecar → ChecksumMissing（复用 04 Spec 错误码）
  ├─ 2. [下载+校验] download_remote(<id>.zip) → staging/<id>.zip.part，流式算 hash
  │      computed != expected → 删 staging → IntegrityMismatch（不可重试）
  ├─ 3. [空目录校验] check_target_empty(app_root)（§4.3）→ 不通过则删 staging，零写入
  ├─ 4. [解压到 staging] extract_fullmachine_zip(staging/<id>.zip → staging/expand/)
  │      逐 entry：zip slip / 绝对路径 / 符号链接 / CRC 校验（§8.1）
  │      settings.json 条目已是脱敏副本，原样落地
  ├─ 5. [原子替换] 按顺序把 expand/ 下的 apps → data → config → settings.json 落地：
  │      - apps/data：目标已确认空 → 同盘 rename；失败回滚 = 删回空态
  │      - config：包内条目逐个搬入既有 config/（不含 web-token）；失败回滚 = 删回搬入项
  │      - settings.json：SEED_OVERWRITE，目标可能非空 → 先把目标现存文件复制进
  │        staging/seed-backup/settings.json，再用 persist_keeping_readonly 原地覆盖
  │        （脱敏副本）；失败回滚 = 从 seed-backup 恢复原文件
  │      任一步失败 → 逆序回滚已落地项（含 settings.json 恢复）→ ZipInvalid / Io
  ├─ 6. [token·命令层] core 返回后由 src-tauri 命令层调 opx_http::token::load_or_generate()
  │      生成新 token（write_file_restricted）→ web_token_regenerated=true（§2.4，core 不依赖 opx-http）
  └─ 7. [增量扫描] 列出晚于基线 created_at 的增量 id（§3.3）→ 返回结果
```

- **事务边界**（E04）：步骤 5 的多资产根搬移是一个事务，失败逆序回滚到空态。回滚失败时记录告警，不把"部分成功"伪装成"完全成功"（runtime-defensive §一：正交结果独立上报）。
- 进度事件：步骤 1→`listing`，2→`downloading`，3→`verifying_target`，4→`extracting`，5→`landing`，完成→`done`（§4.5）。
- `restore_id` 用 `config::new_id()`（uuid v4）；staging 目录权限收紧；成功/失败都清理（清理前 `symlink_metadata` 判符号链接，是则只 `unlink`，runtime-defensive 一·6）。

### 4.5 事件契约（经 `EventSink` → 前端；点名文件：`event_degrade.rs`）

| 事件名 | payload | 时机 |
|---|---|---|
| `fullmachine-progress` | `FullMachineProgress { phase, bytes_done, bytes_total, percent, snapshot_id? }` | 打包/上传/下载/解压各阶段，每 256KiB 或 1% 节流 |
| `fullmachine-completed` | `FullMachineCompleted { status: Succeeded\|Failed, operation: Create\|Restore, snapshot_id?, error_code? }` | 命令终态 |

- **`phase` 取值**：`packing | uploading | listing | downloading | verifying_target | extracting | landing | done`（新增阶段码，§4.7）。
- **数据源口径（契约裁决，前后端必须遵守）**：`fullmachine-completed` **只作终态信号**，不承载业务数据。以下三个字段的**唯一数据源是命令返回值 `FullMachineRestoreResult`**，不得从事件取：`needs_refill`、`web_token_regenerated`、`applied_incrementals`。理由：命令是 `await` 完成的（§4.1），返回即完整结果；payload 再带一份会导致事实两处、易漂移（contract-prose §二「事实单一家」）。前端正确写法：`const result = await downloadAndRestoreFullmachine(...)` → 用 `result.needs_refill` 渲染横幅；`fullmachine-completed` 仅用于把四态从 `restoring` 切回 `idle`（若与命令返回竞态，以命令返回为准）。
- 事件 payload 不经过 `ipc.ts` 转译；错误串前端用 `translateError` 兜底（04 Spec §3.4 同款）。
- 常量追加到 `event_degrade.rs`：`EV_FULLMACHINE_PROGRESS` / `EV_FULLMACHINE_COMPLETED`。

### 4.6 桌面独占注册（点名文件：`src-tauri/src/commands/http_registry.rs`）

四条命令在 `http_registry.rs` 注册但 handler 返回 `desktop_only` 信封（409），与既有凭证命令一致：

```rust
reg.register("create_fullmachine_snapshot", |_ctx, _args| {
    Box::pin(async move { Err(ApiError::desktop_only("create_fullmachine_snapshot")) })
});
// list_fullmachine_snapshots / upload_fullmachine_snapshot / download_and_restore_fullmachine 同款
```

理由：整机命令读写本地 `app_root` 资产根 + 依赖桌面凭证库；Web 通道无宿主凭证能力且不应能覆盖服务端目录。前端整机区整体 `v-if="isDesktop"`。

### 4.7 新增 i18n key（**产生端 + `zh-CN.ts` / `en-US.ts` 双份同改**）

| key | 中文文案（示例） | 用途 |
|---|---|---|
| `fullmachineSectionTitle` | 整机快照与灾难还原 | UI 区标题 |
| `fullmachineSectionDesc` | 打包软件、数据、配置为一键还原的整机基线 | 区说明 |
| `fullmachineCreate` | 创建整机基线 | 主按钮 |
| `fullmachineCreateHint` | 打包当前软件、数据与配置；密钥会自动移除 | 说明 |
| `fullmachineUpload` | 上传到备份目的地 | 按钮 |
| `fullmachineRestore` | 下载并还原整机 | 按钮 |
| `fullmachineRestoreHint` | 仅在全新的软件、数据、配置目录上还原，避免覆盖 | 说明 |
| `fullmachineNoSnapshot` | 暂无整机基线 | 空状态 |
| `fullmachineTargetNotEmpty` | 目标目录非空，无法还原；请在全新环境操作 | `TargetNotEmpty` |
| `fullmachineZipInvalid` | 整机包损坏或包含非法路径，无法还原 | `ZipInvalid` |
| `fullmachinePackageTooLarge` | 整机包超过该网盘单文件上限，请改用其他目的地 | `PackageTooLarge` |
| `fullmachineEmptySnapshot` | 未找到可打包的软件或数据，未创建基线 | `EmptySnapshot` |
| `fullmachineVersionMismatch` | 基线来自不同版本的 OPX，还原可能不兼容 | `VersionMismatch` |
| `fullmachineSnapshotNotFound` | 找不到该整机基线 | `SnapshotNotFound` |
| `fullmachineRefillBanner` | 整机还原完成，以下 N 项需重新填写 | 完成横幅 |
| `fullmachineRefillWebhook` | Webhook 加签密钥 | 待填项（kind=Webhook，alert_webhook_secret） |
| `fullmachineRefillWebhookUrl` | Webhook 地址（含令牌） | 待填项（kind=WebhookUrl，alert_webhook_url，team-lead 追加脱敏项） |
| `fullmachineRefillSmtp` | SMTP 账号与授权码 | 待填项 |
| `fullmachineRefillDdns` | DDNS 密钥（{provider}） | 待填项 |
| `fullmachineTokenUpdated` | Web 访问令牌已更新，请用新令牌访问 | token 提示 |
| `fullmachineIncrementalsHint` | 另检测到 {count} 个增量备份，需在「备份/恢复」中手动还原 | 增量提示（ADR-F06） |
| `fullmachineScheduleTitle` | 定时生成整机基线（可选） | 定时配置区标题 |
| `fullmachineScheduleDesc` | 默认关闭，仅手动创建；开启后按间隔自动生成 | 定时配置说明 |
| `fullmachineScheduleEnabled` | 启用定时生成 | 开关标签 |
| `fullmachineScheduleInterval` | 每 {hours} 小时生成一次 | 间隔标签 |
| `fullmachinePhasePacking` | 打包中 | 阶段码 |
| `fullmachinePhaseUploading` | 上传中 | 阶段码 |
| `fullmachinePhaseListing` | 读取远端列表 | 阶段码 |
| `fullmachinePhaseDownloading` | 下载中 | 阶段码 |
| `fullmachinePhaseVerifyingTarget` | 校验目标目录 | 阶段码（语义=校验本机目标是否空，非校验远端） |
| `fullmachinePhaseExtracting` | 解压中 | 阶段码 |
| `fullmachinePhaseLanding` | 写入本机 | 阶段码 |
| `fullmachinePhaseDone` | 完成 | 阶段码 |

> **phase key 齐全性**：8 个 phase（`packing | uploading | listing | downloading | verifying_target | extracting | landing | done`）一一对应，前端**不复用** `phaseUploading` / `backupTransferPhaseListing` / `phaseVerifying` / `phaseDone` 等既有 key——`verifying_target` 语义是"校验本机目标目录"，与备份传输的"校验远端"不同，混用会造成误导文案。

> 新增错误码须同步补进 `fullmachine/error.rs::i18n_name()` / `detail()` / `is_retryable()`；沿用 04 Spec 重试矩阵：`IntegrityMismatch` / `ZipInvalid` / `TargetNotEmpty` / `PackageTooLarge` / `InvalidPath` 不可重试，`Unreachable` / `Timeout` 可重试（指数退避 ≤3 次）。

---

## §5 上传通道复用（D4 落地）

### 5.1 `TransferJob.package_kind` 分支（点名文件：`backup_transfer/model.rs` / `runner.rs`）

- `TransferJob` 增加字段（既有 job 反序列化缺字段按 `Instance` 兼容，零迁移）：

```rust
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    #[default]
    Instance,     // 既有实例 data_dirs 快照
    FullMachine,  // 整机基线包
}
// TransferJob 内：#[serde(default)] pub package_kind: PackageKind,
```

- `runner::attempt_upload`（`runner.rs:116`）的 local_path 解析改为按 `package_kind` 分支：

```rust
let local = match job.package_kind {
    PackageKind::Instance => snapshot_zip_path(&job.installed_id, &job.snapshot_id),
    PackageKind::FullMachine => fullmachine_zip_path(&job.snapshot_id), // data/fullmachine/<id>.zip
};
```

- 整机 job 的 `installed_id` 用哨兵 `__fullmachine__`（无实例归属）；`source_key` = `fullmachine`，`software_name` = `整机基线`。state.json / history 据此可区分。
- **不改 trait、不改 5 后端**：8MiB 分片（`chunk_size`）、断点续传（`remote_size` + `bytes_sent`）、sha256（hashing 阶段）、sidecar 写入（finalize）全部原样复用。

### 5.2 大包喂分片（不整包进内存）

- `runner.rs:155-168` 已是 `File::open` + `seek` + `read(&mut buf[chunk_size])` 流式分片；整机包只需替换路径来源（§5.1），天然不整包读内存。
- sha256：`integrity::sha256_file`（hashing 阶段，流式）；远端 key 走 `fullmachine/` 目录命名空间：`path_template` 渲染时整机 job 用固定 dir = `fullmachine/`，文件名 `<id>.zip`（符合 `validate_remote_key` 正则，§0.6 #4）。
- `list_remote_backups`（04 Spec）会同时列出实例快照和整机包；前端按 key 是否以 `fullmachine/` 开头区分（TS 侧过滤），不新增列举命令。

### 5.3 百度 4GiB 单文件上限与分片可行性说明

- 事实：百度后端 `SLICE = 4MiB`（`baidu.rs:39`）把大文件切成片通过 xpan 分片接口上传，最终**拼成单个远端文件**；分片解决的是单次请求体大小与断点续传，**不突破网盘对单个远端文件的大小上限**。
- team-lead 给定：百度网盘单文件上限 4GiB。当前整机包（apps 2.2GB + data）zip 后预计 2–3GiB，通常在限内；但 apps 增长后可能超限。
- **契约约束**：`upload_fullmachine_snapshot` 入队前检查 `FullMachineSnapshotMeta.size_bytes`；对 `DestinationKind::CloudApi`（百度）且 `> 4 * 1024^3` → 立即失败 `i18n:fullmachinePackageTooLarge`，提示改用 LocalDir / SFTP / WebDAV / FTPS。不静默失败、不上传半截。
- 实现注记建议（不改契约）：4GiB 阈值取 `const FULLMACHINE_BAIDU_MAX: u64 = 4 * 1024 * 1024 * 1024`，集中放 `fullmachine/policy.rs`；其他 4 后端不受此限。

---

## §6 定时触发（D5 落地）

### 6.1 配置格式（点名文件：`crates/opx-core/src/services/fullmachine/schedule.rs`）

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullMachineSchedule {
    pub version: u32,             // = 1；未知大声失败
    pub enabled: bool,            // 默认 false（手动为主，D5）
    pub interval_hours: u64,      // 1..=720；0 视为关闭
    pub keep_count: usize,        // 默认 5
    pub dest_ids: Vec<String>,    // 生成后自动上传的目的地；空=不自动上传
}
```

- 落点 `<data_dir>/fullmachine_schedule.json`；缺省文件 = `enabled:false`（`serde(default)`，配置缺失不报错但显式默认）。
- 取值越界（interval_hours=0 且 enabled=true、keep_count=0）→ 加载时大声失败 `InvalidPolicy`（runtime-defensive：配置错启动即炸，不静默兜底）。

### 6.2 与 `backup_scheduler` 的关系（复用 tick，配置独立）

- **不复用** `data/backup_schedules.json`（那是 per-installed_id 的 data_dirs 增量定时）；整机是全量、全局、非实例级，独立配置 `fullmachine_schedule.json`。
- **复用** `run_scheduler` 的 60s tick 循环（`backup_scheduler.rs:89-162`）：在其 per-instance 循环之外加一个整机检查分支（共享同一 `tokio::time::interval`，不新起 task）。
- 到期判断：读整机 manifest 最新 `created_at`，`now - latest >= interval_hours` → 触发 `create_fullmachine_snapshot`；无基线则立即触发（沿用 `should_backup` 思路，`backup_scheduler.rs:67-83`）。

### 6.3 最小实现建议

- Phase 1 先实现配置项 + 命令 `get_fullmachine_schedule` / `set_fullmachine_schedule`（2 条辅助命令，桌面独占，非本次 4 条主命令列）。
- 定时触发本体（在 `run_scheduler` 加分支）随基线命令完成后接上；`dest_ids` 非空时生成后调 `upload_fullmachine_snapshot` 自动入队（复用既有自动上传 hook 模式，`backup_scheduler.rs:138-146`）。
- 默认 `enabled=false`：用户不配置则完全手动，符合 D5"先做手动"。

---

## §7 前端模型 + API 签名 + UI 分区

### 7.1 TS 模型（点名文件：`src/models/fullmachine.ts`）

```ts
export type FullMachinePhase =
  | 'packing' | 'uploading' | 'listing' | 'downloading'
  | 'verifying_target' | 'extracting' | 'landing' | 'done'

export type RefillKind = 'Webhook' | 'WebhookUrl' | 'Smtp' | 'Ddns'

// 形状以 team-lead 裁决为准（后端已实现、前端已同步），替换初稿 group/field/settings_tab
export interface RefillItem {
  kind: RefillKind          // PascalCase，与 Rust enum serde 名一致
  label_i18n: string
  provider?: string         // 仅 Ddns 有值：cloudflare|aliyun|dnspod|huawei
}

export interface FullMachineSnapshotMeta {
  id: string
  created_at: string
  opx_version: string
  size_bytes: number
  sha256_hex: string
  included_roots: string[]
  redacted_fields: string[]
  name: string | null
  note: string | null
}

export interface FullMachineRestoreResult {
  snapshot_id: string
  opx_version: string
  restored_roots: string[]
  needs_refill: RefillItem[]
  web_token_regenerated: boolean
  applied_incrementals: string[]
  error_code: string | null
}

export interface FullMachineProgress {
  phase: FullMachinePhase
  bytes_done: number
  bytes_total: number
  percent: number
  snapshot_id?: string
}
export interface FullMachineCompleted {
  status: 'Succeeded' | 'Failed'
  operation: 'Create' | 'Restore'
  snapshot_id?: string
  error_code?: string | null
  // 注意：本事件只作终态信号，不承载 needs_refill / web_token_regenerated /
  // applied_incrementals。这三个字段的唯一数据源是命令返回 FullMachineRestoreResult（§4.5 口径）。
}

export interface FullMachineSchedule {
  version: number
  enabled: boolean
  interval_hours: number
  keep_count: number
  dest_ids: string[]
}
```

> 对齐纪律：Rust struct 字段与 TS interface 字段名、`serde(rename_all="snake_case")` 一致。实现阶段用 serde roundtrip 单测 + `vue-tsc` 双保险（04 Spec §5.1 同款）。

### 7.2 API（点名文件：`src/api/fullmachine.ts`）

```ts
import { invoke } from '@/utils/ipc'
import type {
  FullMachineSnapshotMeta, FullMachineRestoreResult, FullMachineSchedule,
} from '@/models/fullmachine'

export function createFullmachineSnapshot(name?: string, note?: string): Promise<FullMachineSnapshotMeta> {
  return invoke<FullMachineSnapshotMeta>('create_fullmachine_snapshot', { name: name ?? null, note: note ?? null })
}
export function listFullmachineSnapshots(): Promise<FullMachineSnapshotMeta[]> {
  return invoke<FullMachineSnapshotMeta[]>('list_fullmachine_snapshots')
}
export function uploadFullmachineSnapshot(snapshotId: string, destIds: string[]): Promise<unknown[]> {
  return invoke('upload_fullmachine_snapshot', { snapshotId, destIds })
}
export function downloadAndRestoreFullmachine(destId: string, remoteKey: string): Promise<FullMachineRestoreResult> {
  return invoke<FullMachineRestoreResult>('download_and_restore_fullmachine', { destId, remoteKey })
}
export function getFullmachineSchedule(): Promise<FullMachineSchedule> {
  return invoke<FullMachineSchedule>('get_fullmachine_schedule')
}
export function setFullmachineSchedule(schedule: FullMachineSchedule): Promise<FullMachineSchedule> {
  return invoke<FullMachineSchedule>('set_fullmachine_schedule', { schedule })
}
```

- 参数命名遵循 Tauri 约定：Rust `snake_case` → JS `camelCase`（`snapshotId` / `destIds`）。
- 进度订阅：`@/utils/transport` 的 `listen('fullmachine-progress', cb)` / `listen('fullmachine-completed', cb)`；错误串用 `translateError` 兜底。
- 所有函数 UI 层用 `v-if="isDesktop"` 门控（§4.6）。

### 7.3 UI 分区位置与四态（点名文件：`src/modules/settings/components/BackupSyncTab.vue`）

- 落点：在既有「从远端恢复」区（`BackupSyncTab.vue:89` 后）、`save-bar`（`:270`）之前，新增 `<section v-if="isDesktop" class="fullmachine-snapshot">`：区标题 `fullmachineSectionTitle` + 说明；整机基线列表；三个操作（创建 / 上传 / 还原）；完成横幅。
- 整机基线列表：`listFullmachineSnapshots()`；空态 `fullmachineNoSnapshot`；上传下拉复用既有目的地列表。
- 还原区：目的地下拉 + 整机包下拉（从 `listRemoteBackups` 结果按 `fullmachine/` 前缀过滤，§5.2）+ 还原按钮。
- **四态**（操作状态机）：

| 态 | 触发 | UI 表现 |
|---|---|---|
| `idle` | 初始 / 操作完成 | 基线列表 + 创建/上传/还原按钮可用 |
| `creating` | 点创建 | 进度条（`packing` 阶段），禁用操作按钮 |
| `uploading` | 点上传 | 进度条（`uploading` 阶段，复用 job 进度），禁用按钮 |
| `restoring` | 点还原 | 进度条（`listing`→`downloading`→`verifying_target`→`extracting`→`landing`），禁用按钮 |
| （终态） | 命令 `await` 返回 + `fullmachine-completed` 信号 | 成功：用**命令返回值**渲染 `needs_refill` 横幅 + token 提示 + 增量提示，回 `idle`；失败：就地错误提示，保留已填内容，回 `idle`。信号只驱动状态切换，不供数据（§4.5） |

- 完成横幅挂在比该面板活得久的宿主上（contract-prose §三：面板关闭时 Toast 会随之卸载，用户看不到）。
- **还原成功后的三项展示数据**（`needs_refill` / `web_token_regenerated` / `applied_incrementals`）只从 `await downloadAndRestoreFullmachine()` 的返回值读取；`fullmachine-completed` 事件到达时若命令尚未返回，先等命令返回再渲染横幅（竞态时以命令返回为准）。
- 图标：复用已锁 `@iconify-json/mdi` 离线子集；**禁止 emoji 作功能图标**；禁止紫粉渐变。

---

## §8 安全与边界

### 8.1 路径逃逸 / zip slip 防护

- **还原目标不经前端路径**：恒为 `paths::app_root()`（§4.1）；命令层 + core 边界对 `remote_key` 复用 `validate_remote_key`（§4.2）。
- **解压逐 entry 校验**（点名文件：`fullmachine/restore.rs::extract_fullmachine_zip`）：
  - 拒绝含 `..` 段、绝对路径（`/` 开头或 Windows 盘符）、控制字符的 entry 名。
  - `symlink_metadata` 判断 entry 是否为符号链接，是则拒绝（整机包不应含符号链接）。
  - 归一化后 `entry_path.starts_with(target_root)` 必须为 true；`strip_prefix` 后落在允许落地集合内（`apps` / `data` / `config` / `settings.json`，见 §4.3；`settings.json` 为 `SEED_OVERWRITE` 原地覆盖，其余按各自规则）。
  - 任一违规 → `i18n:fullmachineZipInvalid`，删 staging，目标保持空态。
- 清理 staging 目录前 `symlink_metadata` 判符号链接，是则只 `unlink` 不递归删除（runtime-defensive 一·6）。

### 8.2 脱敏 secret 不进日志 / 错误 / 事件

- 脱敏**字段名**可进 manifest / `needs_refill` / 日志；**字段值**在任何路径都不出现（§2.2）。
- 错误串只带 `i18n:fullmachine<Xxx>` + snapshot_id / dest_id / 冲突路径名（不含文件内容）；错误 `detail()` 沿用 `TransferError::detail()` 脱敏风格（`error.rs:113-145`）。
- 百度请求错误经 `without_url()` 去 query（04 Spec §6.4）。
- 临时脱敏副本落私有目录（0700 + 随机名），用完删除（§2.2）。

### 8.3 大文件写盘约定（Windows 只读位坑）

- manifest / 脱敏 settings 副本写盘：`write_file_restricted` / `persist_keeping_readonly`（`paths.rs:318,370`）。
- 整机 zip 落点：`NamedTempFile` + `persist_keeping_readonly`（沿用 `backup.rs:144,193` 与 04 Spec §6.2）。
- **禁止**先 `std::fs::write` 再单独 `restrict_file_permissions`。

### 8.4 result 分类与重试边界

- 命令成功 → 结果 DTO（`FullMachineRestoreResult` 成功态 `error_code=None`）；失败 → 命令返回 `Err(i18n:key)`，不返回半截对象。
- 部分成功（资产落地但增量扫描失败）→ 结果带 `error_code` + 已落地根，前端提示"基线已还原，增量需手动核对"，不清空已落地资产（contract-prose：失败数据不消失）。
- 不可重试：`TargetNotEmpty` / `ZipInvalid` / `PackageTooLarge` / `IntegrityMismatch` / `InvalidPath` / `VersionMismatch`。可重试：`Unreachable` / `Timeout`（指数退避 + 抖动，≤3 次）。

### 8.5 取消 / 中断处理

- 长任务（create / restore）的 `cancel` 由 `CancellationToken` 承载，仅应用关停触发；MVP 不暴露 cancel 命令（§0.4，ADR-F07）。
- 关停中断后 staging 残留由下次启动清理（`tmp_dir()/fullmachine-restore/` 扫描删除，清理前判符号链接）。
- 传输阶段取消沿用既有 `cancel_transfer_job`（04 Spec 之外，02 Spec 已有）；整机 job 同样受 `job_budget_secs` 守护。

### 8.6 门禁对账（Phase 3 落地，本文签发要求）

| 门禁 | 本文落地要求 | 对应 |
|---|---|---|
| G01 emoji / G08 图标混用 | mdi 单库，禁 emoji 功能图标 | §0.4 / §7.3 |
| G12 孤儿文件 | 4 条命令 + 6 条事件均有真实消费者（§9 能力三角） | §9 |
| E09 越权（IDOR） | 单机工具，无用户/租户维度，N/A；但 `remote_key` 仍校验防逃逸 | §8.1 |
| E16 日志泄敏 | 脱敏值不进日志/错误/事件 | §8.2 |
| E21/E22 上传限大小/文件名 | `PackageTooLarge` 前置检查；远端文件名固定 `<id>.zip` | §5.3 / §5.2 |
| E19 破坏性迁移无回滚 | 资产根替换有逆序回滚 + 备份提示 | §4.4 |
| i18n 双份 | 新增 key 中英双份同改 | §4.7 |
| 备份可恢复门禁 | 端到端验证覆盖核心成功流 + 关键错误流 | §0.7 |

> Phase 3 开工前由前后端把 `templates/gates/*` 复制进项目并跑 `python3 scripts/gates/verify.py --phase 3` 出首次基线；本文只签发要求，不在契约阶段建脚本。

---

## §9 能力缝三角闭合表

| 能力 | 定义 | 实现 | 消费者 | 默认值 | 失败语义 |
|---|---|---|---|---|---|
| 整机打包 | `create_fullmachine_snapshot` | `fullmachine/pack.rs` + `redact.rs` | 命令 `create_fullmachine_snapshot` | 无默认，空快照拒生成 | `EmptySnapshot` / `PackFailed` |
| 脱敏副本 | `redact::SENSITIVE_KEYS` | 内存 `Value` + tempfile | `pack.rs` | 11 字段固定清空 | 原 settings 不变（不变量） |
| 目标校验 | `check_target_empty` | `fullmachine/target.rs` | `restore.rs` 步骤 3 | 白名单固定 | `TargetNotEmpty`，零写入 |
| 整机上传 | `TransferJob.package_kind=FullMachine` | `runner.rs` 路径分支 + 既有 5 后端 | 命令 `upload_fullmachine_snapshot` | `Instance`（兼容旧 job） | `PackageTooLarge` / `NoDestination` |
| 整机还原 | `download_and_restore_fullmachine` | `restore.rs`（下载→校验→解压→回滚） | 命令 + UI restoring 态 | 无默认 | `IntegrityMismatch` / `ZipInvalid` / `TargetNotEmpty` |
| token 重生 | `opx_http::token::load_or_generate` | 既有（F1） | `restore.rs` 步骤 6 | 文件缺失即生成 | 生成失败→命令失败，显式暴露 |
| 定时触发 | `FullMachineSchedule` | `fullmachine/schedule.rs` + `run_scheduler` 分支 | 定时检查器 + 命令 get/set | `enabled=false` | 越界配置加载即失败 |
| 进度/完成事件 | `fullmachine-progress` / `-completed` | `event_degrade.rs` | 前端 `fullmachine` 区四态 | 无 | 事件失败不影响命令结果 |

> **孤儿能力检查**：八项均有真实消费者；`get/set_fullmachine_schedule` 有 UI + 定时器双消费者。不预留"未来扩展"空接口。

---

## §10 验收用例清单（≥10，含边界 / 5 后端 / 顺序）

| # | 用例 | 断言 |
|---|---|---|
| AC-01 | **2.2GB 大包**：apps/ 约 2.2GB → `create_fullmachine_snapshot` | 生成成功；包内 apps/ 完整；sha256 与清单一致；内存峰值平稳（流式，无整包读）；耗时可接受 |
| AC-02 | **脱敏不落原文件**：创建前后比对 `settings.json` sha256 | 前后一致（原文件未改）；包内 settings.json 的 11 字段（含 alert_webhook_url）为空；`needs_refill` 只含原值非空的字段 |
| AC-03 | **打包范围**：apps/data/config 有内容，cache/tmp/logs 有内容 | 解包清单：apps/data/config/脱敏 settings.json 在；cache/tmp/logs/凭证密文/web-token/backups/ 不在 |
| AC-04 | **CRC 破坏**：篡改包中一个字节 → 还原 | `i18n:fullmachineZipInvalid` 或 `IntegrityMismatch`；staging 已删；目标资产根保持空态 |
| AC-05 | **空目录拒绝覆盖**：目标 `apps/` 放入一个文件 → 还原 | `i18n:fullmachineTargetNotEmpty`；零文件写入；冲突路径名进日志（不含内容） |
| AC-05b | **config/web-token 白名单**：(a) 目标 `config/` 仅含运行时生成的 `web-token` → 还原；(b) `config/` 含 `web-token` + 任一其它文件 → 还原 | (a) **允许**，config 原地合入、末步命令层生成新 token，还原成功；(b) `i18n:fullmachineTargetNotEmpty`、零写入。覆盖"新装 opx 后还原"核心场景（§4.3 特例） |
| AC-05c | **settings.json 种子放行 + 覆盖**：(a) 目标 `settings.json` 为默认种子或用户改过（非空）→ 还原；(b) 同时 `apps/` 有真实数据 → 还原 | (a) **允许**，不因非空拒绝；落地时先备份原文件入 staging，再用 `persist_keeping_readonly` 原地覆盖为包内脱敏副本；断言覆盖后敏感字段为空、非敏感项来自包；失败时从 seed-backup 恢复原文件（§4.4）；(b) `i18n:fullmachineTargetNotEmpty`、零写入（settings 放行不等于 apps/data/config 放行） |
| AC-06 | **zip slip**：构造含 `../escape.txt` / 绝对路径 / 符号链接的 zip → 还原 | `i18n:fullmachineZipInvalid`；上级目录无 `escape.txt`；目标保持空态 |
| AC-07 | **脱敏字段还原后缺失**：源机配置 DDNS/SMTP/webhook（含 URL）→ 还原到新机 | `needs_refill` 含对应 kind（`Webhook`/`WebhookUrl`/`Smtp`/`Ddns`+provider）；设置页横幅列出待填项；web-token 为新的 10 位 token；非敏感配置（host/port/域名）保留 |
| AC-08 | **LocalDir** 后端上传整机包 + 下载还原 | 分片 + sha256 一致；还原后资产就位 |
| AC-09 | **SFTP** 后端（atmoz/sftp 测试机）上传 + 还原 | 8MiB 分片续传；hash 一致；`spawn_blocking` 不阻塞 |
| AC-10 | **WebDAV** 后端（Nginx/WebDAV）上传 + 还原 | PUT/GET 流式；hash 一致；size=0 时进度不崩 |
| AC-11 | **FTPS** 后端（显式 TLS）上传 + 还原 | 分片上传 + hash 一致；证书校验两态 |
| AC-12 | **百度（CloudApi）** 后端（sandbox）上传 + 还原 | 4MiB slice 拼单文件；hash 一致；token 失效刷新一次；日志无 access_token |
| AC-13 | **百度超限**：构造包 `size_bytes > 4GiB` → 选百度目的地上传 | 上传前失败 `i18n:fullmachinePackageTooLarge`；无分片产生；提示改用其他目的地 |
| AC-14 | **一次全量 + 增量顺序**：基线后创建两条 data_dirs 增量（一条早于基线、一条晚于）→ 还原 | `applied_incrementals` 只含晚于基线的一条；基线先于增量；用户在既有对话框手动应用增量成功 |
| AC-15 | **桌面独占**：HTTP 通道调四条主命令 + get/set schedule | 全部 409 `desktop_only`；前端非桌面隐藏整机区 |
| AC-16 | **Windows 只读位 + 回滚**：目标文件带只读位 → 还原；模拟步骤 5 中途失败 | `persist_keeping_readonly` 成功；失败时已搬资产逆序回滚到空态，不留半截 |
| AC-17 | **i18n 双份**：新增全部 key | `zh-CN.ts` / `en-US.ts` 均含 §4.7 key；错误显示中文文案而非裸 key |
| AC-18 | **定时触发**：设 `enabled=true, interval_hours=1` → 推进时间 | 到点自动生成基线并（dest_ids 非空时）入队上传；无基线时立即生成；越界配置启动即失败 |

---

## §11 ADR（每条五段：状态 / 背景 / 决定 / 后果 / 关联决策）

> 沿用 04 Spec §8 内嵌风格；实现阶段可拆为独立 `docs/decisions/ADR-F0xx.md`。

### ADR-F01 整机包独立落点 `data/fullmachine/`，与实例快照隔离
- **状态**：提议
- **背景**：整机基线是全量、全局产物；实例快照是 per-installed_id 的 data_dirs 产物。混放会导致 manifest 结构冲突、`list_snapshots` 语义污染、打包时套娃。
- **决定**：整机包 + manifest 落 `data/fullmachine/`；不复用 `SnapshotMeta`，新建 `FullMachineSnapshotMeta`。
- **后果**：正——既有备份 API 零改动、命名空间清晰；负——新增一套 manifest 读写（复用 `read_manifest`/`write_manifest` 模式，但不复制逻辑）。
- **关联决策**：D6；04 Spec §4.1（`upsert_snapshot_meta` 继续只服务实例快照）。

### ADR-F02 `data/backup_transfer` 拆开：配置包含、密文/主密钥排除
- **状态**：提议
- **背景**：team-lead 建议包含以便目的地配置就位；但目录含 `master.key` + `credentials.enc.json`（密文 + 主密钥）与运行态。跨机器密文不可解密，且密文+密钥同包=可解密，安全面大。
- **决定**：包含 `destinations.json` + `policy.json`；排除 `master.key` / `credentials.enc.json` / `state.json` / `history.jsonl` / `inbox/`。
- **后果**：正——新机免重录目的地、凭证面不扩大；负——凭证仍需重录（与 04 Spec D3 一致）。若要求凭证迁移需另发决策卡。
- **关联决策**：D2；04 Spec D3。

### ADR-F03 "空目录"精确定义：真实数据必须空 + 种子文件放行 + 运行本体白名单
- **状态**：提议
- **背景**：还原命令运行在 OPX 自己的 `app_root`，exe/resources 必然存在；且 `settings.json` / `config/web-token` 由 OPX 启动时无条件建档、内容必然非空。按"整个目录完全空"或"所有资产根必须空"实现会 100% 自锁。
- **决定**：三组集合——`REQUIRED_EMPTY`（`apps` / `data` / `config` 除 web-token）严格必须空；`SEED_OVERWRITE`（`settings.json` / `config/web-token`）放行但落地时覆盖、失败回滚恢复；`ALLOW_EXIST`（运行本体）放行不判定；未知条目保守拒绝。
- **后果**：正——覆盖"新装 opx 后还原"核心场景且不误伤真实数据；负——种子文件走原地覆盖+备份回滚（比纯 rename 复杂），白名单需随 OPX 运行文件清单维护。
- **关联决策**：D3；F3；team-lead 两项运行时种子放行裁决（web-token、settings.json）。

### ADR-F04 脱敏在内存副本做 + web token 靠排除重生
- **状态**：提议
- **背景**：需要打包脱敏配置又不破坏线上 `settings.json`；`AppSettings` 无 web_token 字段（F1）。
- **决定**：读原文件→内存 `Value` 清空 11 字段（含 `alert_webhook_url`）→tempfile→打包；排除 `config/web-token`，还原后由 src-tauri 命令层调 `load_or_generate()` 生成新 token（core 不依赖 opx-http）。
- **后果**：正——原配置不变、敏感值不落资产根；负——tempfile 生命周期需严格管理（用完即删）。
- **关联决策**：D2；F1。

### ADR-F05 复用 `TransferJob.package_kind` 而非新增 backend trait 方法
- **状态**：提议
- **背景**：整机包与实例快照走同一套 5 后端上传/下载/分片/sha256/凭证；另立通道会重复注册表与 5 套实现（04 Spec ADR-008 同款理由）。
- **决定**：`TransferJob` 加 `package_kind`（default=Instance 兼容旧数据），runner 按类型选 local_path；id 用同格式 + 远端 `fullmachine/` 目录隔离。
- **后果**：正——trait/后端零改动、断点续传与校验全复用；负——`model.rs`/`runner.rs` 有小额机械改动，state.json 加字段。
- **关联决策**：D4；04 Spec ADR-008。

### ADR-F06 MVP 不自动应用增量，基线后列增量 id 由用户手动恢复
- **状态**：提议
- **背景**：增量恢复是 per-instance 的 data_dirs 操作，既有 `restore_snapshot(force)` 已完备；自动串联需处理实例 id 变化、跨大版本 force、部分成功等分支。
- **决定**：基线还原后扫描晚于基线的增量 id 返回，用户在既有对话框手动应用；顺序不变量"基线先于增量"写进契约。
- **后果**：正——零重复实现、复用既有 force/校验 UI；负——用户需多步操作。若要求一键串联，走独立决策卡。
- **关联决策**：D6；04 Spec §4.3。

### ADR-F07 整机长任务不做 cancel 命令、不做下载续传（MVP）
- **状态**：提议
- **背景**：create/restore 是一次性操作而非后台同步；续传需新增整机 staging 状态持久化与各协议 offset 对照（≈上传侧全套复杂度）。
- **决定**：失败从 0 重来，`cancel` 由应用关停触发，不暴露命令；沿用 04 Spec ADR-010/011。
- **后果**：正——交付面小、无新状态文件；负——弱网大包体验差。v2 若要补，走"staging 状态 + Range/resume offset"独立决策。
- **关联决策**：04 Spec ADR-010/011。

---

## §12 知识库落地对账（读完必落地，逐条写明按哪条改了什么）

| 知识库 | 落地条款 | 本文对应改动 |
|---|---|---|
| `spec-as-contract.md` | 自包含：点名文件/接口 + out-of-scope + 版本锚定 + 内嵌坑 + 端到端验证 | §0.2–§0.7 全具备；§0.4 明确不做续传/取消/自动增量/改既有 API；§0.5 钉版本；§0.6 十二条坑；§0.7 端到端命令 |
| `contract-prose.md` | 写够契约就停；事实单一家；失败数据不消失 | §2.1 脱敏字段只在 `redact.rs::SENSITIVE_KEYS` 定义；§8.4 部分成功保留已落地资产；§4.7 只给 key 不贴实现 |
| `runtime-defensive.md` | 校验只放边界、配置大声失败、能力三角闭合、清理到达静止、正交结果独立上报 | §4.2 边界校验；§6.1 越界配置加载即失败；§9 八能力闭合；§4.4 回滚失败记告警不伪装成功；§4.4 staging 清理判符号链接 |
| `mechanical-gates.md` | 每条规则可执行；P0 零命中；CI 门禁 | §8.6 门禁对账表；§10 AC-17 i18n 双份可自动验、AC-15 桌面独占可验 |
| `data-modeling.md`（经 02/04 Spec 基线） | 软删、版本字段、expand→migrate→contract | §6.1 `version=1` + 未知大声失败；§5.1 `package_kind` default=Instance 兼容旧 job（expand 兼容） |
| `security-baseline.md`（经 02/04 Spec §8 基线） | 路径归一化、secret 不进日志、TLS 强校验 | §8.1 zip slip / 路径归一化；§8.2 脱敏值不进日志；§5.3 百度 `without_url()` |
| `backup-recovery.md`（经 ROUTER 阶段 5） | RPO/RTO 先定、六类资产、演练脚本 | §0.7 端到端演练脚本；§1 资产清单；**RPO/RTO 需业务方确认**（见下） |

---

> **交付状态**：本文为增量契约交付物，未动源码、未开分支。请 team-lead 做一致性对齐：与 PM 的调研/决策文档、designer 的 UI 文档对齐字段与文案（§4.7 / §7）；与既有 `docs/backup-transfer/` 系列措辞同步。实现阶段若发现契约与现实冲突，**先改本文再改代码**（活规格）。
>
> **需 team-lead 知悉 / 升级的事项**：
> 1. **两处事实纠正**：`settings.json` 无 web_token 字段（F1，web token 是独立文件）；百度后端 SLICE 是 4MiB 而非 8MiB（F2，8MiB 是 runner 层）。本文已按源码修正，请同步给 PM / 前后端。
> 2. **RPO / RTO 未定**：整机快照是备份能力，需业务方明确"能丢多少（RPO）/ 能停多久（RTO）"才能定保留策略与演练频率。本文 §3.2 暂按既有 `snapshot_keep=5`。建议 team-lead 发决策卡向用户确认（手动为主时 RPO ≈ 上次手动基线时间；定时启用后 RPO ≤ interval_hours）。
> 3. **三项 deferred（架构侧已定方向，非用户决策）**：不做整机下载续传 / 取消命令（ADR-F07）、不自动应用增量（ADR-F06）、百度超限即失败而非拆分（§5.3）。若业务方坚持，需另发决策卡升级范围。
