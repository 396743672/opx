# OPX — 本地开发环境管理桌面工具

> `README.md`（英文）与 `README_zh.md`（本文件，中文）为官方使用文档；新增或变更功能时，两份须同步更新。

OPX 是一个 Windows 桌面应用，用于管理本地开发环境中的基础设施软件和服务。提供 MySQL、PostgreSQL、MongoDB、Redis、Nginx、MinIO、Kafka、Elasticsearch、InfluxDB、Nacos 等中间件的安装、启动、停止、配置管理与日志查看，Java SpringBoot 应用与 Node.js 应用的全生命周期管理，以及静态网站托管和服务组（Stack）编排功能。

## 功能概览

| 模块 | 功能 | 状态 |
|------|------|------|
| **软件仓库** | 按分类浏览、在线/离线安装、版本选择、镜像切换、批量安装、升级检测与一键升级/回滚 | ✅ |
| **软件管理** | 启动/停止/重启、配置编辑（表单/源码）、健康检查、启动设置、备份/恢复、日志查看（归档续接/搜索/导出）、卸载 | ✅ |
| **备份远程传输** | 把快照 zip 传到本地目录 / SFTP / FTPS / WebDAV / 百度网盘 目的地（手动或自动），分片断点续传 + SHA-256 校验、系统凭据库存储（可降级本机加密）、远端滚动保留、按年/月/日 + 软件分层 | ✅ |
| **应用管理（SpringBoot）** | 应用注册、JVM 参数调优（推荐参数生成）、环境变量（全局/分组/应用三级）、分级别日志（debug/info/warn/error + 归档）、日志检测启动、本机 IP 钉死 | ✅ |
| **Node 应用管理** | JS/TS 服务注册（入口文件+启动参数+环境变量+自启顺序）、Node.js 运行时选择、一键启停、日志尾部查看 | ✅ |
| **服务组（Stack）** | 编排/成员管理、一键启停整组、启动报告、成员端口/日志快捷入口 | ✅ |
| **网站管理** | 站点增删改查、nginx 配置表单/源码编辑、静态文件上传、启用/停用、ACME 证书自动化 | ✅ |
| **证书自动化（ACME）** | Let's Encrypt DNS-01 一键签发、自动续期、多 DNS 服务商、staging 开关 | ✅ |
| **动态域名（DDNS）** | Cloudflare/阿里云/DNSPod(腾讯)/华为云、多源公网 IP 检测、5 分钟调度 + 立即同步 | ✅ |
| **DNS 账号** | 集中管理各服务商凭证、站点绑定账号、旧配置迁移、引用保护 | ✅ |
| **操作记录（审计）** | 可视化页面 + 结果态、CSV 导出、保留 7 天 | ✅ |
| **监控与告警** | 指标历史持久化、阈值告警、webhook/SMTP 通知渠道、监控中心页 | ✅ |
| **崩溃自愈（看门狗）** | 软件/SpringBoot/Node 意外退出延迟 2s 自动拉起（连续 3 次放弃）、主动停止不误拉起 | ✅ |
| **系统监控** | CPU/内存/磁盘/网络使用率、实时趋势图（Chart.js）、系统信息 | ✅ |
| **锁屏** | 基于系统凭据库的 UI 锁（Argon2id verifier，密钥不落盘）；开关式——仅设密码后才锁定；闲置 5 分钟自动锁 + 手动锁；清空即关闭 | ✅ |
| **自定义软件** | 自定义启动命令、配置文件路径、健康检查规则 | ✅ |

## 系统架构

后端为 Cargo workspace 双 crate 结构：**`opx`**（Tauri 壳层 —— Tauri 命令层、系统集成与生命周期编排）与 **`opx-core`**（平台无关业务逻辑 —— 全部业务服务、数据模型与工具，零 Tauri 依赖，可经 `cargo check -p opx-core` 独立构建）。

```
┌─────────────────────────────────────────────┐
│                 前端 (Vue 3 + TypeScript)     │
│  Dashboard │ Software │ NodeApps │ Stack     │
│  Websites  │ SpringBoot │ …                  │
├─────────────────────────────────────────────┤
│             Tauri IPC (invoke)              │
├─────────────────────────────────────────────┤
│         opx（Tauri 壳层，src-tauri/）         │
│  ├─ commands/    — Tauri 命令层              │
│  ├─ event_sink.rs — EventSink 实现           │
│  └─ services/    — 壳层侧编排                 │
│  │   (stack_manager / watchdog / system_monitor /
│  │    startup_bootstrap / autostart / lock_screen …)
├─────────────────────────────────────────────┤
│      opx-core（crates/opx-core/，零 Tauri）   │
│  ├─ services/    — 业务逻辑层                 │
│  │  ├─ software_manager/  — 软件生命周期      │
│  │  ├─ springboot_manager/ — SpringBoot 管理  │
│  │  ├─ node_app_manager/  — Node 应用管理     │
│  │  └─ website_manager/   — 网站管理           │
│  ├─ models/      — 数据模型                  │
│  ├─ utils/       — 工具函数                  │
│  └─ event.rs     — EventSink trait           │
├─────────────────────────────────────────────┤
│          本地存储 (JSON 文件)                 │
│  apps.json │ node-apps.json │ installed.json │
│  stack*.json │ settings                        │
└─────────────────────────────────────────────┘
```

## 支持管理的软件

按分类划分（软件仓库页以分类 Tab 区分展示）：

| 分类 | 软件 | 版本管理 | 配置编辑 |
|------|------|---------|---------|
| 数据库 | MySQL、PostgreSQL、MongoDB | ✅ 在线 | ✅ 表单+源码 |
| 缓存 | Redis | ✅ 在线 | ✅ 表单+源码 |
| Web 服务器 | Nginx | ✅ 内置 | ✅ 表单+源码 |
| 对象存储 | MinIO、RustFS | ✅ 在线 | ✅ 表单+源码 |
| 运行时 | JDK、JRE、Node.js | ✅ 在线 | ❌ |
| 注册中心 | Nacos | ✅ 在线 | ✅ 表单+源码 |
| 消息队列 | Kafka（KRaft 模式） | ✅ 在线 | ✅ 表单+源码 |
| 搜索 | Elasticsearch | ✅ 在线 | ✅ 表单+源码 |
| 时序数据库 | InfluxDB、InfluxDB 3 | ✅ 在线 | ✅ 表单+源码 |
| 自定义软件 | 用户上传 | ✅ 用户上传 | ✅ 自定义 |

软件仓库支持批量安装、升级检测与一键升级（替换式：停旧 → 备份 → 装新 → 迁移数据 → 合并记录）、升级后可一键回滚。

## 技术栈

- **前端**: Vue 3 + TypeScript + Vite + Pinia + Chart.js + Tailwind CSS
- **后端**: Rust + Tauri v2 + reqwest + tokio + serde + sysinfo
- **数据库**: 本地 JSON 文件存储（app.json、installed.json、settings.json）
- **日志**: tracing + tracing-appender（每日分割，保留 7 天，操作日志记录所有关键操作）
- **代理**: GitHub 加速代理（ghfast.top）+ 全局 HTTP 代理配置
- **主题**: 三套主题（浅色/深色/暖色）+ 窗口自定义标题栏

## 快速开始

```bash
# 安装依赖
npm install

# 开发模式运行
npm run tauri:dev

# 生产构建
npm run tauri:build
```

## 功能详情

### 软件管理
- 内置软件仓库，支持在线获取版本列表和镜像切换、批量安装
- 升级检测与一键升级（替换式：停旧 → 备份 `.bak` → 装新 → 迁移数据 → 合并记录），升级后可一键回滚
- 备份/恢复：数据快照备份、历史快照恢复、一键重置；升级备份为 zip 压缩包
- 启动/停止/重启，支持首次初始化（如 MySQL 自动执行 --initialize-insecure）
- 配置编辑（表单模式 + 源码模式），保存后自动生效并 reload
- 健康检查（TCP 端口探测 / HTTP 状态码 / 进程存活）
- 日志查看器：实时刷新、自动滚动、关键字/正则/级别过滤、时间范围筛选、历史归档无缝续接（自动跨档跨 gzip 续读）、合并导出归档、下载、全局跨软件日志搜索
- 运行时类软件（JDK/JRE/Node.js）仅提供卸载

### 备份远程传输
- 把每个已装实例的本地快照 zip（`<数据目录>/backups/<installed_id>/<时间戳>.zip`）传到远端目的地；本地备份链路零改动，只读取其产出。
- **目的地类型**：本地 / 挂载目录、SFTP、FTPS、WebDAV、百度网盘；SMB 与其它网盘 API 已保留模型但未实现（界面标「即将支持」）。
- **FTPS**：支持显式 TLS（默认，21 端口）与隐式 TLS（990 端口）；明确拒绝明文 FTP，不能关闭 TLS；沿用「忽略证书校验」开关。
- **百度网盘**：需在百度网盘开放平台创建应用获取 AppKey / SecretKey。向导里只填应用名，文件存到网盘 `/apps/<应用名>/` 下（个人开发者应用只能写该目录）。授权走设备码模式：点「授权百度网盘」→ 打开验证链接输入用户码（或扫码）→ 后端自动保存并刷新 access/refresh token（与 AppKey/SecretKey 一并存入系统凭据库）。上传走 precreate → 4 MiB 分片上传 → create 流程（支持秒传）；失败重试会整文件重传。
- **配置入口**：设置页 → **备份同步** Tab（仅桌面端可编辑）。与其它设置 Tab 不同，本页**不自动保存**，改完需点「保存」生效。每个目的地可配：名称、类型与地址（SFTP 填主机/端口/用户名，WebDAV 填 URL）、凭证、适用实例（全部或指定）、备份完成后自动上传开关、远端保留份数（默认 5）。
- **凭证存储**：优先系统凭据库（Windows 凭据管理器 / Linux Secret Service）；不可用时降级为 AES-256-GCM 本机加密文件，界面会显示警告横幅并要求显式确认——可防配置文件被拷走后泄露，但不防同账号下其它程序读取。凭证明文不进日志、不下发前端。
- **手动上传**：软件管理 → 备份/恢复对话框 → 快照行「上传到…」→ 勾选目的地 → 任务入队，在「传输历史」Tab 查看（进行中任务可取消、失败可重试、历史分页）。已上传过的目的地会标注并在重复选择时跳过。
- **自动上传**：目的地的「备份完成后自动上传」开启后，定时备份/手动生成的快照会自动入队到覆盖该实例的目的地；按 `(snapshot_id, 目的地)` 幂等去重。
- **远端目录分层**（每个目的地可选「路径组织方式」）：
  - 默认（传统）：`<source_key>/<installed_id>/`，与旧配置完全一致；
  - 按年/月/日 + 软件：`{yyyy}/{MM}/{dd}/{name_version}/`，如 `2026/12/17/PostgreSQL-16.2/`——日期取快照**生成时间**（重传/重试不漂移），软件名+版本取已装实例显示名（人可读，空格折叠为 `-`）；
  - 自定义：用 8 个变量自由拼目录——`{source_key}` `{installed_id}` `{name}` `{version}` `{name_version}` `{yyyy}` `{MM}` `{dd}`；模板只决定目录，文件名恒为 `<snapshot_id>.zip`。
- **可靠性**：8 MiB 分片断点续传（状态原子写）、SHA-256 校验 + `.sha256` sidecar、有界退避重试、`.part → .zip` 原子改名、远端滚动保留（上传成功后清理超出份数的旧文件；本地快照永不动）。
- **灰度开关**：`<数据目录>/backup_transfer/destinations.json` 顶层 `backup_transfer_enabled` 默认 `false`，为 `false` 时自动上传被跳过、手动上传返回「未启用」错误；该开关在启动时读取——需在 opx 关闭时把字段改为 `true` 再启动（运行中改文件会被内存里的旧配置覆盖）。

### 网站管理
- 基于 nginx 的静态站点和反向代理站点管理
- 表单编辑路由规则，支持静态目录和代理两种模式
- 源码模式直接编辑 .conf 文件
- 站点启用/停用即 reload nginx

### 应用管理（SpringBoot）
- SpringBoot JAR 应用注册和全生命周期管理
- JVM 参数推荐生成（基于 Xmx 自动计算 G1 调优参数）
- 三级环境变量覆盖（全局 → 分组 → 应用）
- UTF-8 字符集勾选、全局/分组环境变量配置
- 日志检测启动状态（每 5s 检测 console.log 的 "Started " 标记，不等固定超时）
- 分级别日志查看：debug/info/warn/error 多来源标签页，支持 `logs/<日期目录>/<类型>.日期.序号.log.gz` 归档历史、关键字/正则/级别/仅错误过滤、实时与自动滚动、时间范围筛选
- **本机 IP 钉死**：表单「本机 IP」字段可钉死广播 IP；留空时后端自动探测真实网卡 IP 并剔除虚拟网卡（VMware / VirtualBox / Hyper-V / Docker / VPN），修复 Nacos / Spring Boot 误取虚拟网卡 IP（如 `192.168.200.1`）的常见问题

### Node 应用管理
- 注册 JS / TS 服务：入口文件 + 启动参数 + 环境变量 + 自启顺序
- 选择已装 Node.js 运行时作为执行引擎（或自动选择）
- 一键启停、运行状态、日志尾部查看
- 应用启动时按自启顺序自动拉起勾选应用
- 运行中的应用禁止编辑/删除，操作带忙态防抖

### 服务组（Stack）
- 编排/成员管理，一键启动/停止整组服务
- 启动报告：最近一次启动展示整组耗时与每个成员的启动耗时/结果（运行/失败及原因），持久化保存
- 成员卡片提供端口一键打开浏览器、日志查看快捷入口

### 系统监控
- 实时 CPU、内存、磁盘、网络使用率
- 60 秒历史趋势图，每秒刷新
- 已安装软件、运行中服务、运行应用概览卡片

### 证书自动化（ACME，DNS-01）
- **一键签发 Let's Encrypt 证书**：站点对话框新增「证书来源」选择（自签 / Let's Encrypt），走 DNS-01 验证，保存站点即完成签发，全程弹窗展示 ACME 阶段进度（10/35/65/90/100%）。
- **自动续期**：每小时检查一次，距到期不足 30 天自动续期；续期按实际结果记审计（reload 失败记为失败，不再无条件记成功）。
- **多 DNS 服务商**（v1 支持 Cloudflare，trait 已预留扩展）：签发与续期按站点绑定的 DNS 账号取凭证。
- **staging 开关**：设置页「域名」Tab 可切换 Let's Encrypt staging 环境（警示态 UI，签发结果明确标注证书不被信任），用于调试避免触发生产速率限制。
- 证书路径统一存相对路径（`sites-data/certs/<域名>.{crt,key}`），nginx 重装后不再失效。

### 动态域名（DDNS）
- **四家服务商**：Cloudflare、阿里云、DNSPod（腾讯云）、华为云，各自的 provider 选择与凭证配置**与网站证书完全解耦**（证书可以是其他家的）。
- **多源公网 IP 检测**：IPv4 / IPv6 分家族专用端点，逐个尝试并汇总全部失败原因。
- **5 分钟调度器** + 设置页「立即同步」按钮；`sync_once` 串行化，避免调度器与手动同步并发创建重复记录。
- 设置页 DDNS 区块：四家凭证切换 + 域名列表 + 手动同步。

### DNS 账号独立管理
- **新增「DNS 账号」页面**：集中管理各家 DNS 服务商凭证（名称 / 服务商 / 凭证 / zone 缓存 / 测试时间），支持「测试连通」真实拉取 zone 列表。
- **站点绑定账号**：站点 SSL 配置改为下拉选择 DNS 账号，不同站点可用不同服务商；站点域名支持从账号缓存的 zone 辅助填充。
- **旧配置自动迁移**：启动时检测旧全局 Cloudflare Token，自动生成「默认 Cloudflare」账号并绑定已勾 ACME 的站点（幂等，重启不重复迁移）。
- **引用保护**：删除被站点引用的账号会被拦截并提示站点名。
- 设置页移除全局 DNS 凭证区块（signature 层零改动，仅 `DnsProvider` trait 抽象重组）。

### 操作记录（审计日志）
- **可视化页面**：侧边栏新增「操作记录」，支持概览（今日 / 总数 / 按操作计数 / 最近时间）、按天 / 操作类型 / 关键字过滤、表格展示、CSV 导出（含 BOM 与转义）。
- **存储**：`oplog!` 宏落点由 tracing 改为独立 JSONL（`logs/audit-YYYY-MM-DD.jsonl`，保留 7 天）。
- **操作结果（二期）**：每条记录带结果态（进行中 / 成功 / 失败）与失败原因，页面新增结果列与失败红标过滤；`install` / `upgrade` / `start` 等后台任务记录进行中与完成结果。覆盖 26 处同步命令 + 服务组拉起的成员启动。
- **分页**：每页 20/50/100/200 可选 + 总数与上下页。
- 启停 / 重启记录补充 detail（版本 + 实例 id）。

### 系统监控与告警
- **指标历史持久化**：新增 30s 常驻采样器（整机 + 运行中软件 / SpringBoot），落盘保留 7 天（此前该文件有读无写、曲线只在内存保留 2 分钟）；保留天数可在设置页配置（1–90 天，默认 7）。
- **趋势曲线改读后端持久化序列**，移除前端历史累积与硬编码阈值。
- **告警规则**：4 个阈值（默认 90，可配）入设置；触发 / 恢复记审计 + 全局 toast 提示；顺带修掉「告警只在监控页打开时才生效」。
- **告警通知渠道**：webhook（支持 json / 钉钉加签 / 企业微信 / 飞书四种格式）+ SMTP 邮件；设置页提供「测试」按钮走真实发送。
- **监控中心页**（`/monitor`）：KPI×3 + 进程资源列表 + 搜索；与首页共用 `useRunningSoftware()` composable。
- **首页瘦身**：只保留整机监控，「运行中服务与应用」改为末尾折叠块。
- **进程资源监控**：静态缓存 `System` 跨调用计算 CPU%；修正 mysqld 等 fork 型服务统计（累加后代进程）；落盘采样用独立实例取 30s 平均 CPU。

### 崩溃自愈（看门狗）
- **软件 / SpringBoot / Node 三实体**进程意外退出后延迟 2s 自动拉起；连续失败 3 次放弃（Error + toast + 审计）。
- 失败计数规则：观察到意外退出即 +1，健康即清零。
- 主动停止不再被误拉起（Node 停止先置 Stopping）；未开自动重启的进程被外部结束时统一「状态转 Error + 提示」，且状态监听提升到 `App.vue` 全局注册，切页不再丢失事件。
- 软件与 Node 的启动设置支持开启自动重启。

### 服务组与编排（增强）
- **统一启动编排**：依赖就绪后再启动依赖方（`wait_dependency_ready`）。
- **软件级依赖拓扑**可视化；**进程端口图谱**（netstat 采集运行中软件的监听端口 + 冲突诊断，卡片嵌入）。

### Nacos 集群模式
- 单节点加入外部集群（填 `cluster_nodes` 多行 `ip:port`，OPX 写 `conf/cluster.conf`，cluster 时强校验 `storage=mysql`）；配置表单新增 `Textarea` 字段类型。
- Nacos 控制台链接按版本区分（3.x 不带 `/nacos`）；数据库字段按 storage 实时显示。

### 设置与界面
- **设置页 Tab 分区**：通用 / 监控与告警 / 域名与 DNS / 安全 / 备份同步 五个 Tab，选中态记入 URL（`?tab=`，刷新与直达均保持，非法值回退「通用」）。
- **开机自启**：设置页可开启，OPX 随**用户登录**自动启动。三平台均为**用户级、无需管理员权限**——Windows 写注册表 `HKCU\...\Run`；macOS 写 LaunchAgent（`~/Library/LaunchAgents/com.opx.app.plist`）；Linux 写 XDG autostart（`~/.config/autostart/opx.desktop`）。
- 配置面板官方文档外链。
- 站点对话框改为头部固定、仅表单区滚动。

### 锁屏
- **开关式**：设置密码即开启锁；清空即关闭——空锁永不自动锁定。
- 后端仅把 Argon2id verifier 存入 **系统凭据库**（Windows 凭据管理器 / macOS 钥匙串 / Linux Secret Service）。macOS/Linux 经 `keyring` crate；Windows 端改用 `windows-sys` 直连并以 `CRED_PERSIST_LOCAL_MACHINE` 持久化（keyring 默认的 `CRED_PERSIST_ENTERPRISE` 在非域单机上「写成功、新进程读不回」，重启后无法验证）。派生密钥在解锁时现场算出、**绝不落盘**；不写入应用明文 `config_dir`。
- **仅在有锁时锁定**：闲置（默认 5 分钟）自动锁与标题栏手动锁按钮，仅在已设密码时生效；空锁不锁定。
- **仅 UI 层面**：锁只守护前端界面，被管进程继续运行。忘记密码 = 清空凭据条目并重设，无数据损失。
- **迁移说明**：verifier 存于系统凭据库而非应用数据，换电脑后锁为关闭态（需在新机重设）；被拷走的数据在别的机器上无需密码即可使用（对 UI 锁属可接受设计）。

### 自定义标题栏
- 原生窗口装饰禁用，自定义标题栏
- 支持拖拽、双击最大化/还原、最小化/最大化/关闭按钮
- 随主题切换自动更新样式

### 端口与防火墙
- **一个页面看清所有对外端口**：opx 自身 Web 入口、内置软件、JAR 应用、站点、手动添加，五类来源汇总成一张清单，逐个显示「已放行 / 未放行」，可一键开关。
- **只维护端口规则，绝不启停防火墙服务**。opx 不会 `ufw enable`、不会 `systemctl start firewalld`——机器该不该开防火墙由你决定，opx 只保证需要的端口是放行状态。规则写入持久配置层，日后启用防火墙时自动生效。
- **自动判断用哪个防火墙后端**：优先选**正在生效**的那个——ufw 处于 `Status: active` → ufw；firewalld 正在运行 → firewalld；两者都没启用时才退回「装了谁」（ufw 优先），最后才是裸 nftables。这条顺序是必要的：Debian 上常见 `ufw` 已装但 `inactive`，此时往 ufw 写规则等于什么都没做，用户看到「已放行」却连不上。已安装但未启用时页面会标「未启用」并说明规则要等启用后才生效。
- **支持 ufw（Debian/Ubuntu 系）、firewalld（RHEL/Fedora/SUSE/openEuler 系）、nftables（Debian 13+ 默认只装这个）与 Windows 防火墙**。nftables 只在系统规则集为空或没有任何 `drop`/`reject` 时接管——此时 opx 新建**独立表 `inet opx`**（`policy accept` + 纯 accept 规则），是纯加法，删掉它也不影响系统；一旦已有拦截规则就只给人工指引，**绝不改 iptables 裸规则、不往别人的链里插规则**——插错位置可能"看着放行了实际仍被 drop"，甚至把 SSH 一起挡掉、机器失联。nftables 规则不写入 `/etc/nftables.conf`，改由 opx 启动时全量重建。
- **安装即放行**：Linux 上装完软件立刻按 provider 声明的端口放行；启动时再按实际配置校正一次（覆盖你改过端口的情况）。JAR 启动、站点保存/启用同样自动放行。放行失败只记日志，绝不让安装或启动失败。
- **页面顶部直接回答「防火墙到底有没有在生效」**：除了显示后端类型，还给出规则是否真的在拦截——`拦截中`（只有放行的端口可达）、`未拦截`（装了没启用，或只有 opx 的登记表）、`系统拦截中`（拦截规则不是 opx 建的）。**这一点很关键**：Debian 13 的默认规则集是空的，opx 建的独立表是 `policy accept`，此时所有端口本来就对外可达，开关只记录「建议放行」，不会改变能否连上——页面会用醒目横幅说清楚，而不是让你以为开关失效。
- **监听地址取真实套接字**：直接读 `/proc/net/tcp`、`/proc/net/tcp6`（Windows 用 `netstat`），而不是猜配置文件。服务没在跑时才回退到配置或 provider 默认值，并在文案上区分「仅监听（实际）」与「配置为（启动后仍只监听本机）」。**这**是「防火墙放行了却连不上」的真正原因——包括 MySQL 把 `bind-address=127.0.0.1` 写在 `my.cnf` 里这种配置里根本看不到的情况。
- **第二道门可一键处理**：标「仅监听 127.0.0.1」时会提供「改为 0.0.0.0」，改完会**同时写入配置文件**（如 MySQL 的 `my.cnf`，写入前自动备份）并提示重启该软件；监听地址写死在程序里、opx 无法代改的软件只给提示，不放一个点了没用的按钮。MySQL 的绑定地址也已作为可配置项出现在配置编辑里。
- **对外访问地址收进系统配置**：设置页「对外访问 → 服务默认监听地址」会列出本机所有网卡地址（Docker / VPN / 双网卡都能看清），由你指定要对外的那块；新装服务的默认监听地址就用它，不再写死 `127.0.0.1`。留「自动」时按「地址能不能用 → 网卡是不是真的」排序：**有线以太网优先于 Wi-Fi，真实网卡优先于虚拟网卡**（VMware / VirtualBox / Hyper-V / WSL / Docker / VPN 隧道一律降级），IPv4 优先于 IPv6，`169.254.*` 自分配地址让位给可用地址——多网卡机器上不会再默认选到 VMnet / vEthernet 这类外部连不通的地址。MySQL 的 `bind-address` 与 Redis 的 `bind` 也在各自配置页里可视化编辑（输入框 + 本机地址快捷选项 + 「仅本机 / 所有网卡 / 指定网卡」的可达性提示）。
- **绑定到具体网卡不再被误判启动失败**：健康检查与优雅停止改为跟随实际监听地址（`0.0.0.0`/`::` 才回落 `127.0.0.1`）。此前 MySQL/Redis 绑 `192.168.200.128` 时进程明明已起来，健康检查却探回环超时，界面报「启动失败」。
- **应用层的第二道门也一并处理**：MySQL 只允许 `root@localhost` 时，外部客户端会拿到 `1130 Host ... is not allowed`——配置页会给出提示，并提供「允许 root 远程登录」（用已保存的初始化密码在实例内创建/更新 `root@'%'`，需用户手动确认）。Redis 的 `protected-mode` 只认「默认用户有没有密码」，与 bind 无关：无密码 + 对外监听时必须关（安装时自动按此规则写入，配置页也会提示并可一键切换），否则外部连接一律 `DENIED … protected mode`。
- **源码编译阶段可见**：Redis / nginx / PostgreSQL 在 *nix 上需要现场编译，界面会显示「编译中」（不确定进度条）而不是停在「解压中 99%」让人以为卡死。
- **按来源 IP 放行端口**：清单里**每一个端口**（被管软件 / JAR 应用 / 站点 / opx 自身 / 手动添加）都可用行内「来源限定」按钮配置来源 IP / 网段（CIDR，可多个）：填了来源则只放行这些地址（行内以芯片展示），保存为整组覆盖；「添加端口」同样支持。「已放行」开关按组同步（撤销时全网规则与来源规则一起撤）。ufw / firewalld（富规则）/ nftables（拼接集合）/ Windows（remoteip）四种后端均支持。
- **自身端口随包放行**：deb/rpm 的 `postinst` 会自动放行 17580/tcp（可用 `OPX_WEB_PORT` 覆盖），引导页也会显示当前端口的真实放行状态。
- 数据库类高危端口（3306/5432/6379/27017 等）带风险提示；手动添加的端口支持 TCP/UDP 选择，可随时移除并撤销规则。
- **多网卡机器填来源 IP 要按实际出口网卡**：来源限定匹配的是**连接方到达服务器时的源地址**。例如管理机同时有以太网 `192.168.0.7` 和 VMware 虚拟网卡 `192.168.200.1`，访问 `192.168.200.128` 走的是虚拟网卡，此时来源必须填 `192.168.200.1`；填以太网地址会一直被拒（源 IP 不匹配＝DROP，和端口是否「已放行」无关）。
- **MySQL 生成配置消除启动警告**：新装实例的 `my.cnf` 里 `sql_mode` 同时包含 `STRICT_TRANS_TABLES` 与三个废弃模式（`NO_ZERO_DATE` / `NO_ZERO_IN_DATE` / `ERROR_FOR_DIVISION_BY_ZERO`）。MySQL 8.0+ 要求这三者与 strict 模式同开或同关，只开 strict 会在启动时打印 MY-010915 警告；9.x 仍接受该组合。存量实例可在配置里补上这三项并重启消除警告。

### 无头模式与 Linux 服务
- `opx --headless` 无窗口运行——浏览器即唯一入口（Web 管理界面，默认端口 17580）。适合无桌面环境的服务器。
- 浏览器里同样能注册 Spring Boot 应用：无头/Web 模式把「浏览」换成上传按钮，JAR 直接传到服务器 `data/uploads/`（上限 200 MB），无需先通过 shell 把文件放到服务器上。
- 另外两处上传同理：站点的静态包（站点路由里选「上传」）与 Node 应用入口文件，在 Web 模式下都由浏览器直接选文件上传——站点 zip 暂存到 `<nginx>/sites-data/.pending/`、保存站点时解压；Node 入口落到 `data/uploads/node/`、保存时复制进 `node-apps/<应用名>/`，与桌面端落点完全一致。
- 部署产物会归一权限，保证「后续还能覆盖、非 root 的 Web 服务也能读」：上传的 JAR / Node 入口为 0644（Windows 清只读位，否则下次换包覆盖会 Permission denied）；解压出的站点目录统一为目录 0755 / 文件 0644（nginx worker 往往不是 opx 的运行用户，0600 会直接变成 HTTP 403）。
- 全新安装首启默认开启 Web 入口与局域网访问，并强制进入一次性引导页（语言 / 端口 / 局域网开关，含 HTTP 明文风险提示）。含令牌的完整访问地址会打印到控制台（systemd 下 `journalctl -u opx`）。
- 端口冲突自愈：默认端口（17580）或自动挑选端口被占用时，自动向后重试至 17599 并回写实际端口；用户显式配置的端口被占则明确报错、绝不静默漂移。
- Linux 包（deb / rpm）内置 systemd 单元与维护脚本（安装即 `systemctl enable --now opx`）。数据根通过 `OPX_APP_ROOT` 环境变量指向 `/var/lib/opx`——该变量可把整套便携布局（settings.json / apps / config / logs）重定向到任意目录。未设置该变量且从系统前缀直接运行（如 `/usr/bin/opx`）时，用户级数据回退到 `$XDG_DATA_HOME/opx`（默认 `~/.local/share/opx`），不再写二进制所在目录。
- 无显示环境下服务自动经 Xvfb 虚拟显示运行（Tauri 事件循环需要 X server）：deb/rpm 以 depends 硬依赖 xvfb，并内置服务启动包装脚本（有真实显示时直连）。
- 中文界面依赖系统 CJK 字体：deb/rpm 以 recommends 推荐中文字体（Debian/Ubuntu 为 `fonts-noto-cjk`，Fedora/openSUSE 为 `google-noto-sans-cjk-fonts`），`apt`/`dnf` 默认随之安装。最小化系统（如精简服务器、WSL 全新镜像）若未装任何中文字体，界面中文会显示为方框 —— 属**缺字形**，非编码问题，手动 `apt install fonts-noto-cjk` 即可。

## 主题切换

支持三种主题模式，点击顶部栏主题图标循环切换：

- **浅色** — 中性灰底 + 蓝宝石强调
- **深色** — 中性暖灰基底 + 琥珀强调
- **暖色** — 暖白纸张基底 + 琥珀强调

主题偏好保存在系统设置中，支持跟随系统设置（auto）。

## 下载代理

系统设置支持两种代理配置：

1. **GitHub 加速代理** — 下载 GitHub 资源时前缀代理 URL（默认 `https://ghfast.top`）
2. **全局 HTTP 代理** — 所有下载请求通过指定代理（VPN 类优先，直连 GitHub）

代理配置保存后立即生效，无需重启。

## 贡献

本项目为个人开发环境管理工具，欢迎提 Issue 和 PR。

## 许可

MIT

___

> 以下内容为 Tauri + Vue 3 项目构建与打包指南

## Tauri + Vue 3 + TypeScript + I18n 项目最佳实践

- **项目初始化检查清单**：
  - 必须创建 `src-tauri/icons` 目录并添加应用图标
  - 必须完善 `Cargo.toml` 中的元数据（license、repository、authors）
  - 必须安装 `@types/node` 以支持 Node.js 类型提示
  - 构建命令需在 `package.json` 中正确配置
- **验证流程**：
  - 始终先运行 `npm install` 安装依赖
  - 运行 `npm run build` 验证生产构建
  - 运行 `npm run tauri info` 检查 Tauri 环境

## 打包步骤

本项目用 Tauri v2 打包，`package.json` 已配置 `"tauri": "tauri"` 脚本，`tauri.conf.json` 中 `build.beforeBuildCommand = "npm run build"` 会在打包前自动执行前端构建（vue-tsc 类型检查 + vite 构建）。`bundle.targets = "all"` 下各平台产出各自的原生安装包（Windows：NSIS + MSI；Linux：deb + rpm + AppImage；macOS：dmg）。

### 跨平台发布（CI）

合并到 `master` 会触发 **Release** 工作流（`.github/workflows/release.yml`），三平台 matrix 构建：

| 平台 | Runner | 产物 |
|---|---|---|
| Windows | `windows-latest` | `opx_<v>_x64-setup.exe`（NSIS）、`opx_<v>_x64_en-US.msi`（WiX）、`opx_<v>_x64-portable.zip`（便携版） |
| Linux | `ubuntu-latest` | `opx_<v>_amd64.deb`、`opx_<v>_x86_64.rpm`、`opx_<v>_amd64.AppImage` |
| macOS | `macos-latest` | `opx_<v>_universal.dmg`（Intel + Apple Silicon 通用；未签名，首次打开需右键「打开」） |

全部产物发布到 [GitHub Releases](https://github.com/396743672/opx/releases)。工作流从 `tauri.conf.json` 读版本号，**若 `v<版本>` tag 已存在则整条跳过**——要发新版先把版本号改大。publish 阶段还会合并出多平台 `latest.json`（自动更新清单）及 `ghfast.top` 镜像版本。

> **便携版与自动更新**：便携 zip 内含 `portable.mode` 标记，opx 据此判定「便携版」并**阻断应用内更新**——Tauri updater 只能交付 NSIS/MSI 安装器，便携 `opx.exe` 不会被原位替换，反而会在 `%LOCALAPPDATA%\opx` 装出第二份副本且数据不随迁。便携版升级方式：下载新版 `opx_<v>_x64-portable.zip`，解压后**直接覆盖 `opx.exe`**，`apps/`、`config/`、`data/` 等数据目录原样保留。安装版（NSIS/MSI）不受影响，仍可在「关于」页一键更新。

### 环境前置条件（Windows）
- **Rust 工具链**：`rustup` 安装（https://rustup.rs/），`cargo --version` 可用
- **Visual Studio Build Tools**：含「使用 C++ 的桌面开发」工作负载（MSVC + Windows SDK），首次打包需编译全部 Rust 依赖，耗时较长
- **WebView2 Runtime**：Windows 11 已预装；Windows 10 需安装（打包出的安装包会自动引导安装）
- **Node.js + npm**：`npm install` 安装前端依赖

### 打包命令

`package.json` 已配置便捷脚本，可直接 `npm run <脚本名>` 调用。

#### 1. 准备依赖（首次或 package.json/Cargo.toml 变更后）
```bash
npm install              # 安装前端依赖
```

#### 2. Release 打包（生成可分发安装包）
```bash
# 一键打包：自动跑前端构建(vue-tsc+vite) + Rust release 编译 + 生成 MSI 与 NSIS 安装包 + 免安装 exe
npm run tauri:build

# 仅生成 NSIS .exe 安装包（跳过 MSI，无需 WiX）—— 国内推荐
npm run tauri:build:nsis

# 仅生成 MSI 安装包（跳过 NSIS，需 WiX 工具）
npm run tauri:build:msi
```

> **重要**：免安装 exe（`target/release/opx.exe`）由 `tauri build` 流程产出，**前端资源已嵌入**，可独立运行。不要用 `cargo build --release` 产免安装 exe——它不触发 Tauri 资源嵌入流程，产出的 exe 运行后页面空白。

#### 3. Debug 打包（快速验证，不优化，编译快）
```bash
# Debug 模式打包，产物在 target/debug/ 下，生成安装包 + 免安装 exe
npm run tauri:build:debug

# 开发模式运行（热重载，不打包）
npm run tauri:dev
```

#### 4. 仅前端构建（验证类型 + 产物）
```bash
# vue-tsc 类型检查 + vite 构建，产出 dist/ 静态资源
npm run build
```

#### 5. 查看环境信息
```bash
npm run tauri:info        # 检查 Tauri/Rust/Node 版本与插件状态
```

#### 6. 清理构建产物
```bash
# 清理 Rust 构建缓存（release + debug），下次打包会全量重编译
cd src-tauri && cargo clean

# 仅清理前端 dist
rm -rf dist
```

### 命令-产物对照表

| 命令 | 产物 | 路径 | 用途 |
|---|---|---|---|
| `npm run tauri:build` | MSI + NSIS 安装包 + 免安装 exe | `src-tauri/target/release/bundle/{msi,nsis}/` + `target/release/opx.exe` | 完整发版分发 |
| `npm run tauri:build:nsis` | 仅 NSIS 安装包 + 免安装 exe | `src-tauri/target/release/bundle/nsis/opx_0.5.12_x64-setup.exe` + `target/release/opx.exe` | 普通用户分发（国内推荐，无需 WiX） |
| `npm run tauri:build:msi` | 仅 MSI 安装包 + 免安装 exe | `src-tauri/target/release/bundle/msi/opx_0.5.12_x64_en-US.msi` + `target/release/opx.exe` | 企业部署（组策略友好） |
| `npm run tauri:build:debug` | Debug 安装包 + Debug 免安装 exe | `src-tauri/target/debug/bundle/nsis/` + `target/debug/opx.exe` | 快速验证打包流程 |
| `npm run tauri:dev` | 开发模式运行（不产文件） | — | 开发调试，热重载 |
| `npm run build` | 前端静态资源 | `dist/` | 仅前端构建验证 |
| `npm run tauri:info` | 环境信息（不产文件） | — | 检查工具链 |
| `npm run tauri dev` | 开发模式运行（不产文件） | — | 开发调试，热重载 |
| `cd src-tauri && cargo build --release` | 免安装 exe | `src-tauri/target/release/opx.exe` | 仅要 exe，不要安装包 |
| `npm run build` | 前端静态资源 | `dist/` | 仅前端构建验证 |

### 产物位置总览
打包产物在 `src-tauri/target/release/bundle/` 下（此处为 Windows；Linux 产 deb/rpm/AppImage、macOS 产 dmg，均在各自平台子目录）：
- `msi/opx_<v>_x64_en-US.msi` — MSI 安装包（推荐企业分发，组策略部署友好）
- `nsis/opx_<v>_x64-setup.exe` — NSIS 安装程序（推荐普通用户分发）
- `src-tauri/target/release/opx.exe` — 免安装可执行文件（需目标机有 WebView2，Win11 自带）

> **注意**：MSI 与 NSIS 安装包内已内嵌 WebView2 Bootstrapper，安装时会自动引导安装 WebView2 Runtime。免安装 exe 不含，需目标机预装 WebView2。

### 打包前检查清单
1. `npm run build` 必须无类型错误、无构建报错（vue-tsc + vite）
2. `cargo build --release`（或 `cd src-tauri && cargo build`）后端无编译错误
3. `src-tauri/icons/` 图标齐全（`tauri.conf.json` 的 `bundle.icon` 引用的文件必须存在）
4. `tauri.conf.json` 的 `version`、`identifier`、`productName` 正确
5. `Cargo.toml` 元数据完整（license、repository、authors）
6. 发版前确认 `git status` 干净、已提交推送

### 版本号管理
打包版本来自 `tauri.conf.json` 的 `version` 字段（当前 `0.5.12`）。发新版本时同步更新 `tauri.conf.json`、`package.json` 与 `Cargo.toml` 的 `version`，保持一致——CI 发版仅在新版本号没有对应 `v<版本>` tag 时触发。

- **常见问题**：
  - 缺少 Rust 环境：需从 https://rustup.rs/ 安装
  - 缺少 Visual Studio 构建工具：需安装 VS Build Tools
  - 首次 `npm run tauri build` 很慢：需编译全部 Rust 依赖（含 Tauri、WebView2 绑定），后续增量编译会快很多
  - 打包报图标错误：检查 `src-tauri/icons/` 下文件是否齐全，必要时用 `npm run tauri icon <源图>` 重新生成全套图标
  - MSI 打包失败：Windows 上 MSI 需要 WiX，Tauri 会自动下载；若网络受限可改用 `--bundles nsis`
