# OPX 监控工作台与全局刷新配置实施计划

> 依据设计：`docs/superpowers/specs/2026-12-01-monitor-workbench-refresh-design.md`
> 当前实施基线：`dev` 分支，设计提交 `46c0ebd`
> 本计划按可独立构建、可测试的阶段执行；每个阶段完成后运行对应检查，再进入下一阶段。

## 目标与实施边界

- 沿用 `/dashboard` 与 `/monitor` 两个现有路由，避免破坏外层菜单链接和 Web 书签。
- `/dashboard` 重构为总览 + CPU/内存/磁盘/网络/GPU 资源详情；`/monitor` 成为系统进程列表和进程详情页。
- 进程列表应覆盖系统可枚举到的普通进程，不限于 OPX 管理的软件；权限不足的路径、命令行等字段标明不可用。
- 为降低误操作风险，第一版仅对 OPX 已管理的软件/Spring Boot 应用保留停止操作；不向任意系统进程提供结束按钮。
- 设置统一管理采集周期、曲线动画模式/FPS、可视历史窗口和页面隐藏降频。
- 持久化的 30 秒历史记录与告警采样周期继续保持原语义，不因 UI 实时刷新设置而意外改成高频写盘或改变告警行为。
- Web 与桌面端复用同一 Vue、Pinia、CSS 和 IPC/HTTP 命令契约。
- GPU/温度/功耗等指标采用能力探测和可选数据；未实现或系统不支持时展示原因，不伪造 0。

## 阶段 1：全局性能设置模型与设置界面

### 修改

1. 在 `crates/opx-core/src/models/settings.rs` 为 `AppSettings` 新增带 Serde 默认值的字段：
   - `monitor_collect_interval_ms`：250、500、1000、2000、5000 之一；默认 1000。
   - `monitor_animation_mode`：smooth、balanced、power_saver、off；默认 balanced。
   - `monitor_chart_fps`：15、30、60 或 display；默认 60。
   - `monitor_history_window_secs`：60、300、900、3600；默认 60。
   - `monitor_background_interval_ms`：默认 5000。
   - `monitor_reduce_when_hidden`：默认 true。
2. 为设置保存增加集中验证/归一化：无效 enum、间隔、超范围 FPS 或窗口值回退到安全默认；不要拒绝旧配置文件。
3. 在 `src/models/settings.ts` 同步类型和联合类型。
4. 在 `src/modules/settings/pages/SettingsPage.vue` 增加“性能与动画”分类/设置组，控件使用现有表单组件和全局保存流程。
5. 在 `src/locales/zh-CN.ts` 和 `src/locales/en-US.ts` 增加分类名、标签、帮助文本和选项名称；清楚说明帧率只影响绘制，不提升真实采样频率。
6. 增加旧 `settings.json` 缺字段反序列化、字段默认值和非法值归一化测试。

### 验证

- `cargo test -p opx-core --lib models::settings::tests`
- `npm run build`
- 手工确认旧配置启动后正常，保存设置后桌面和 Web 读取值一致。

## 阶段 2：统一监控快照模型与采集协调器

### 修改

1. 扩展 `crates/opx-core/src/models/system.rs` 与 `src/models/system.ts`：
   - 每个网络接口独立的名称、收发累计计数和接口元数据；
   - 采样时间戳与字段可用性状态；
   - 需要时新增进程列表摘要 DTO，字段按平台权限使用 Option/availability。
   - 保留现有 `SystemInfo.network` 总量字段或提供兼容映射，避免无意破坏已有消费者。
2. 重构 `crates/opx-core/src/services/system_monitor/info.rs`：
   - 复用磁盘和网络枚举器，不在每次样本中重新发现设备；设备变化时刷新列表。
   - 按接口返回网络计数器；CPU/内存/磁盘容量仍使用当前跨平台 sysinfo 路径。
   - 速率按真实采样时间戳在统一 store 中计算，并正确处理计数器回退、接口增删和系统休眠。
   - 暴露设备详情可用性；对当前采集 API 无法提供的磁盘 I/O、温度、功耗标成 unavailable，留出后续平台适配接口。
3. 在 `src/stores/system.ts` 建立唯一前端实时协调器：
   - 单个不重叠的调度循环（上一轮未完成时不并发启动）；
   - 采集间隔从全局设置读取，保存设置后热更新；
   - 页面隐藏时按后台设置降频，恢复时还原前台周期；
   - 保存有上限的实时环形缓冲区；
   - 统一发布整机/设备样本、速率、采样状态和更新时间；
   - Web 与桌面端都仅通过现有 `invoke` 传输层取样。
4. 整机持久化 recorder (`system_monitor/recorder.rs`) 继续使用独立慢采样，不能与实时协调器共享 CPU 增量窗口。
5. 在 `src/layouts/MainLayout.vue` 保证 store 只启动一次、注销监听和退出清理正确；删除页面重复采集整机指标的路径。

### 验证

- Rust 单测覆盖接口数据映射、计数器回退、时间间隔为零、设备增删和旧模型 JSON 兼容。
- TypeScript/Vitest（若仓库已有相应配置）覆盖间隔变更、请求未完成时不重叠、可见性降频、环形缓冲裁剪；若无测试框架，则把纯计算抽到可单测模块并补充最小测试设施，不能用只靠目测替代关键调度测试。
- `cargo test -p opx-core --lib services::system_monitor`
- `npm run build`

## 阶段 3：实时曲线动画与 FPS 控制

### 修改

1. 新建 `src/components/LiveMetricChart.vue`，与当前持久化历史曲线 `TrendChart.vue` 分离，避免改变历史/告警图表的时间语义。
2. 图表实例仅创建和销毁一次；样本更新只写入数据集。使用稳定时间轴和实时环形缓冲区，不因每个 tick 重建 Canvas/Chart 实例。
3. 实现动画插值器：两个真实采样之间插值显示，`requestAnimationFrame` 按 15/30/60 FPS 上限绘制；关闭模式直接落在新样本。动画帧不生成或持久化伪样本。
4. `display` FPS 在 Web 与 Tauri WebView 统一以浏览器可用刷新帧为上限，不承诺超出设备能力。
5. 模式预设映射：smooth=60 FPS、balanced=用户 FPS 默认 60 且限制多图绘制负载、power_saver=低频/简化插值、off=无插值；显式 FPS 设置优先于模式建议，切换模式不能覆盖全局采集周期。
6. 图表 tooltip 显示真实样本时间和值；无数据、过期数据和采集错误分别展示明确状态。
7. 将 CPU/内存等总览实时卡片 Sparkline 接入同一缓存；现有 `TrendChart.vue` 保持历史数据显示职责。

### 验证

- 测试插值边界、负值/NaN 处理、FPS 帧间隔节流、暂停/恢复和配置热切换。
- 浏览器性能面板确认不随每次采样创建新图表实例；检查 15/30/60 FPS 的帧率上限。
- `npm run build`。

## 阶段 4：多设备能力与系统配置数据

### 修改

1. 为硬件/设备详情添加结构化模型：磁盘设备、挂载点、网卡、GPU、CPU 规格、内存规格和每个指标的 availability。
2. 多磁盘和多网络适配器动态展示；按稳定设备 ID 而非仅名称作为 Vue key，热插拔后清理已消失设备对应的短期曲线。
3. 继续使用现有跨平台可用来源提供 OS、主机名、启动时间、CPU 核数和内存总量。
4. GPU、温度、功耗、磁盘 I/O 按平台能力适配：先实现可确定且可测试的数据源；平台不支持或权限不足时返回缺失原因，不跨平台调用仅 Windows 命令、不显示假 0。
5. 对新增平台特定采集模块增加 cfg 分支和通用模型测试；保持 Linux、macOS 构建可通过。

### 验证

- 具有 1 个和多个磁盘/网卡/GPU 的 mock 数据渲染测试；设备移除和权限拒绝情形测试。
- 当前开发机实测设备数量和系统信息与 OS 一致。
- 可用时运行 Linux/macOS CI `cargo check`；没有目标 runner 时明确记录为未验证，不声称全平台实测。

## 阶段 5：系统监控总览和资源详情 UI

### 修改

1. 重构 `src/modules/system-monitor/pages/DashboardPage.vue` 为 A 方案：顶部实时概览、资源选择栏、中间主图表、右侧“本机配置”和下方服务/应用摘要。
2. 内部导航提供总览、CPU、内存、磁盘、网络、GPU、进程；保持现有 `/dashboard` 外层菜单和 `/monitor` 路由不变。进程入口导航至 `/monitor`。
3. 选择 CPU/内存/磁盘/网络/GPU 时显示对应详细曲线和指标；磁盘/网卡按实际设备生成子项，右侧本机配置始终列出全部设备。
4. 沿用现有系统信息、启动报告和运行中服务/应用功能，不能因重排页面丢失或重复请求。
5. 复用 `StatCard.vue`、Iconify、主题 token；新增组件拆分到 `src/modules/system-monitor/components/`，避免继续把所有逻辑塞进 Dashboard 单文件。

### 验证

- 对总览、每个资源详情和无 GPU/无温度能力状态逐一检查。
- 检查外层所有已有菜单和直接访问 `/dashboard`、`/monitor` 的路由。

## 阶段 6：完整系统进程列表与详情

### 修改

1. 新增进程快照 DTO 和 Rust 服务查询：PID、名称、父 PID、CPU、RSS/内存、运行状态、可选可执行路径、启动时间；命令行参数默认不暴露或按权限谨慎处理。
2. 使用 `sysinfo` 复用进程 System，单次枚举生成快照；保留 `sample_processes` 当前后代聚合语义，避免改变 OPX 托管软件的告警/指标。
3. 暴露桌面 Tauri command 和 HTTP registry 中完全相同的进程列表命令/JSON contract。
4. 重构 `src/modules/monitor/pages/MonitorCenterPage.vue`：可搜索、可排序的完整进程表；选中行展示进程详情和 CPU/内存短期曲线；响应式窄屏改抽屉。
5. 保留 OPX 管理的软件/Spring Boot 的停止入口；非托管系统进程只读，不添加通用 kill 按钮。
6. 权限不足、进程退出竞争、PID 复用时将字段或状态标为 unavailable/stale，不将旧 PID 数据拼给新进程。
7. 移除该页面重复的 `setInterval` 和针对已托管进程的重复实时采集；改订阅阶段 2 的统一协调器。

### 验证

- Rust 单测覆盖 PID 消失、权限拒绝、PID 重用标识、父子进程和 Linux 线程去重。
- 前端检查大进程数排序/搜索性能、空列表、访问拒绝、长名称、窄屏详情抽屉。
- Web 与桌面端返回字段一致；任意系统进程行不显示终止按钮。

## 阶段 7：主题 Token、响应式和交互收尾

### 修改

1. 全局主题 CSS 中统一 app/sidebar/content/card/border/text/primary/danger 与 CPU/内存/磁盘/网络/GPU 的语义色。
2. 兼容浅色、深色、跟随系统和现有 warm theme；不在组件里硬编码一套新背景色。
3. 为 1280px、1024px、中等浏览器和窄窗口定义断点：右配置可折叠、资源栏图标化、图表单列、表格水平滚动、详情转抽屉。
4. 所有 icon-only 控件补 tooltip、aria-label 和键盘焦点样式；按钮尺寸、圆角、hover/active/disabled/focus 统一。
5. 中英文文案补齐；数值/速率/字节使用现有格式化工具。

### 验证

- 浅色/深色/auto/warm 主题切换后检查背景、图表和文字对比。
- 100%、125%、150%、200% 缩放；浏览器 Web 与桌面窗口缩窄/放大；键盘导航和 Tooltip 检查。
- 无水平溢出遮挡主要操作；检查高 DPI 图表清晰度。

## 阶段 8：回归、性能和交付

### 自动化

- `cargo fmt --check`（仅在变更文件格式干净的前提下；不得全仓格式化引入无关 diff）。
- `cargo check -p opx-core`
- `cargo test -p opx-core --lib`
- `cargo check -p opx`（桌面命令与 HTTP registry 均编译）
- `npm run build`
- 项目现有 Rust/前端集成测试。

### 手工验收

- 桌面和 Web 用相同设置对比数据和布局。
- 采集周期 250/500/1000/2000/5000ms；动画关闭及 15/30/60 FPS。
- 在 CPU 忙、内存变化、网络传输、磁盘读写时确认曲线连续且指标不虚构。
- 隐藏页面降频与重新显示恢复；路由切换不会增加采样循环数量。
- 多磁盘/网卡动态渲染；GPU 缺失时状态清晰。
- 全局菜单、设置、现有启动报告、告警、持久历史数据无回归。
- 记录各目标 OS 实际验证情况和未支持指标。

## 执行纪律

- 每阶段完成后查看 `git diff --check`、`git status` 和改动范围。
- 为兼容性字段新增 Serde 默认值，避免旧用户配置升级后整体反序列化失败。
- 采集代码不得在采样循环内做慢磁盘写入、图表代码不得在每帧查 OS。
- 不将明文敏感数据（进程命令行可能含密钥）写入持久历史、日志或无保护 API 响应。
- 若性能测试表明 250ms 全进程扫描代价不可接受，应在执行对应阶段前收窄采集范围或单独拆分进程刷新策略，不默默改变界面展示的采集周期。
