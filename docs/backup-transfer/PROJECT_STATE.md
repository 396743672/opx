# PROJECT_STATE — opx 备份文件远程传输扩展

> 阶段：**Phase 1 已实现**（`feature/backup-transfer` 分支，2026-12-18）｜设计稿 2026-12-17 定稿。
> 停在分支等用户实机验证与「合并到 dev」指令。

## 目标与范围
把每个已装实例的备份 zip（`<app_data>/backups/<installed_id>/<ts>.zip`）传输到远端。

## 已锁定决策（Phase 0，用户已拍板）
- 目的地：全部，分阶段交付（本地/挂载目录、SFTP、FTPS、WebDAV、SMB、网盘 API）
- 触发：手动 + 自动都要
- 凭证：优先 OS 凭据库，降级本地加密配置文件
- 本轮产出：仅设计文档

## 分工与进度
- [完成] pm → `01-research-and-decisions.md`：目的地能力矩阵 / 需求边界 / 验收标准 / 风险台账 / 分阶段建议
- [完成] architect → `02-technical-spec.md`：传输抽象 / 数据模型 / 凭证 / 触发链路 / 可靠性 / 命令契约 / 安全 / 迭代计划 / 测试
- [完成] designer → `03-ui-ux-design.md`：目的地管理 / 添加向导 / 手动上传 / 自动配置 / 传输状态与历史（依赖架构师数据模型）
- [完成] team-lead → `README.md` 设计总览 + 一致性对齐 + 交付确认

## 现状事实（已核实源码）
- `crates/opx-core/src/services/software_manager/backup.rs`：`create_snapshot()` 产出 zip + `manifest.json`（`SnapshotMeta`），原子写、滚动保留 `snapshot_keep` 个
- `backup_scheduler.rs`：定时 Hot 备份，`backup_schedules.json`，60s tick
- 前端 `BackupRestoreDialog.vue`：Tab 结构（快照列表 / 一键重置），快照行已有恢复/删除按钮
- 设计系统：Tailwind v4 `@theme` 令牌，蓝宝石主色 oklch，明暗双主题（`src/styles/main.css`）

## team-lead 事实核对（2026-12-17）
- `rustc 1.100.1`：suppaftp MSRV 1.88 与 remotefs-ssh MSRV 1.98 **均满足**（两份文档的"工具链可能不够"风险降级为已核实）
- `keyring 3.6.3` 已锁（`crates/opx-core/Cargo.toml:118` = "3"，cfg(not(windows))）；架构师"不升 4.x"判断正确
- `tokio-util` 不在任何 manifest → 实现阶段需新增（CancellationToken）
- **待对齐分歧**：分期方案 PM（WebDAV 在第一阶段）vs 架构师（WebDAV 在第二阶段）；汇编时给统一推荐

## 用户决策（2026-12-17 拍板）+ 修订状态
1. 首期范围＝**本地目录 + SFTP + WebDAV**（采纳 PM 方案，环境含 NAS/WebDAV）→ architect 已将 WebdavBackend 提前到 Phase 1，Phase 2 改仅 FTPS
2. 网盘＝**先不接，后续扩展** → Phase 3 网盘降级为能力预留（注册表 + cloud_provider 字段 + OAuth 设计说明，不写 adapter）
3. 全局开关＝**配置文件灰度**，不加 UI 命令 → §7 契约维持 14 条，无 set_transfer_enabled
4. UI 落点＝**系统设置页新开「备份同步」tab**（否决独立路由页）→ designer 已改；硬约束：目的地字段不进 AppSettings、不进 400ms watch 依赖数组，走显式命令保存，同页两套保存心智需视觉区分

## 一致性复核（team-lead）
- 三份文档分期完全一致：Phase 1 本地+SFTP+WebDAV / Phase 2 FTPS / Phase 3 SMB(网盘预留)
- 设置页 tab 约束 architect §3.1 与 designer §1.2/§3.1/§4.8 对齐
- 修订后行数：spec 769 / ui 518；designer 已正式回传，architect 文件已改完待回传

## 范围变更（2026-12-17 追加，用户「加个需求」）
远端备份文件按「年/月/日 + 软件名-版本」分层。**六项已弹卡锁定**：①只改远端目录、本地零改动 ②软件层=安装软件名称+版本 ③旧数据保留不迁移 ④新增可配置预设（默认仍 `<source_key>/<installed_id>/`）⑤日期取快照生成时间（created_at，不取上传时间）⑥现在补进设计稿。
- 落点：`Destination.path_template`（Spec §3.5 新增），三预设 `null` / `{yyyy}/{MM}/{dd}/{name_version}/` / 自定义；8 变量；`{name}`取 manager 显示名非 SnapshotMeta.name；文件名恒 snapshot_id.zip；无新增命令；ADV 空格清洗为连字符、同 key 同版本多实例共目录靠 snapshot_id 防覆盖。
- architect 已修订 02（969 行，§3.5 全章 + ADR-007），无新命令仅加 2 个 i18n key；designer 修订 03 中（待回传）。

## 实现阶段（2026-12-18，用户「可以，开分支」）
- 已开分支 `feature/backup-transfer`（从 dev），工作区原有未提交设计文档随分支带入
- 档位：全团档 Phase 3，前后端以 §7 命令契约 + §3.3 TS 模型为冻结边界**并行实现**
- [完成] backend → opx-core `backup_transfer/` 全部模块 + 15 条命令（与 §7 契约表逐条一致）+ 注册 + scheduler hook（新增依赖 ssh2 0.9.7 / aes-gcm 0.11.1 / tokio-util / async-trait；keyring 保持 3.x）
- [完成] frontend → `backupTransfer.ts` + SettingsPage「备份同步」tab + BackupRestoreDialog 上传/历史 + i18n 双份 + 图标子集
- [完成] 验证门槛：`cargo test --lib` 并行连跑 3 次全绿（opx-core 544 + opx 35 + opx-http 14 passed）+ `cargo build` + `npx vue-tsc --noEmit` 零错误 + `node scripts/gen-icons.mjs` + 双语 README 同步
- 已提交：`fix(开发环境)`（dev 监听地址）+ `feat(备份传输)`（功能代码与设计文档）+ `docs(备份传输)`（双语文档与状态）

## Phase 2 / Phase 3 追加（2026-12-18，用户「现在实现 ftps 百度网盘」）
- FTPS：`FtpsBackend`（suppaftp 13.1.0，tokio + native-tls）；显式 TLS（21）/ 隐式 TLS（990）；明文 FTP 拒绝；STOR/APPE 续传；`.part→.zip` + `.sha256`。
- 百度网盘：`BaiduBackend`（CloudApi / cloud_provider=baidu）；设备码 OAuth（`baidu_auth_start` / `baidu_auth_poll` 两条新命令）；token 自动刷新并写回凭据库；precreate → 4 MiB 分片 → create（秒传 return_type=2）；`remote_base` 固定 `/apps/<应用名>`；远端递归保留策略。
- 前端：向导放开 FTPS 与百度网盘（应用名映射 `/apps/<应用名>`、AppKey/SecretKey + 授权按钮 + 用户码展示与轮询、TLS 模式去掉 none）；中英词条同步。
- 说明：原设计「网盘先不接」被本次用户指令覆盖；百度 token 按官方要求放 query（错误经 without_url 脱敏）。

## 下一步（≤3 条）
1. 用户在自己终端 `npm run tauri dev` 实机验证（真实 SFTP / WebDAV 靶机、Windows 凭据管理器、headless 降级）
2. 验证通过后用户说「合并到 dev」→ merge 并即删分支（本地+双远程）
3. 后续阶段按设计推进：Phase 2 FTPS、Phase 3 SMB / 网盘预留
