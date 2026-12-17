# 安装配置检查与修复实现计划

**目标：** 从当前 apps 目录检查已安装软件，修复迁移后的安装路径，恢复可识别的遗漏记录和可恢复的配置，校验 Java，并保留现有安装 ID 与用户设置。

**架构：** 核心扫描返回只读报告和内部修复操作。客户端只提交所选报告 ID；执行前重新扫描验证状态，备份全部待修改文件后写入，失败时回滚，最后更新管理器内存。桌面 IPC 和 HTTP 共用核心实现。

**技术栈：** Rust / serde / sha2 / std::process、Tauri v2、Vue 3 / TypeScript / 现有 CSS 令牌。

## 文件职责

- 创建 crates/opx-core/src/services/software_manager/repair.rs：报告、磁盘扫描、路径重定位、记录恢复、Java 有界探测、变更备份与回滚、管理器接口。
- 创建 crates/opx-core/src/services/software_manager/repair_config.rs：配置备份识别、可支持配置的恢复、受控路径字段更新，保持扫描无副作用。
- 创建 crates/opx-core/src/services/software_manager/repair_tests.rs：使用隔离根目录验证迁移、配置与失败路径。
- 修改 crates/opx-core/src/services/software_manager/mod.rs：声明模块。
- 修改 src-tauri/src/commands/software.rs、src-tauri/src/lib.rs、src-tauri/src/commands/http_registry.rs：注册扫描与应用命令，在阻塞线程执行。
- 创建 src/modules/software-manager/components/InstallationRepairDialog.vue：扫描结果、逐项选择、执行结果与备份位置。
- 修改 src/models/software.ts、src/modules/software-manager/pages/SoftwareListPage.vue、src/locales/zh-CN.ts、src/locales/en-US.ts：类型、入口和双语文案。

## 执行步骤（当前会话内联执行）

- [x] 编写隔离测试并确认失败。核心断言包括：

```rust
assert_eq!(repaired.id, original.id);
assert_eq!(repaired.install_path, "jdk/17");
assert_eq!(repaired.config, original.config);
assert_eq!(std::fs::read(config_path).unwrap(), expected_bytes);
```

- [x] 实现只读扫描：仅识别已知软件布局；排除安装残留与备份目录；拒绝越界路径；Java 检测有超时。
- [x] 实现配置恢复：现存文件仅更新能确认属于旧安装根的路径字段；缺失文件优先采用已有备份；无法恢复的设置明确提示。不会重跑包含编译或初始化行为的 post_install。
- [x] 实现应用：重新扫描校验 ID，禁止安装中或受影响软件运行时写入；先备份，失败回滚；保持原 ID、启动设置、依赖、密码与数据。
- [x] 接入 IPC 和 HTTP；新增界面沿用现有配色、弹窗、图标与按钮，明确区分可修复和需人工处理。
- [ ] 运行核心定向测试、workspace 测试、前端构建和 Tauri 环境检查；使用真实 Java 及迁移后的隔离目录验证扫描和幂等性。

## 验证命令

- cargo test -p opx-core --locked --offline repair -- --nocapture
- cargo test --workspace --locked --offline --quiet
- npm run build
- npm run tauri info

## 验收边界

扫描不改文件；有效的外部绝对路径不擅自改指向；无效旧路径仅在当前目录存在唯一对应安装时重定位；丢失原 UUID 的恢复记录明确要求重新关联应用；不猜测密码、不清空数据、不自动启动或重启软件；重复修复不产生新增变更。所有待写路径必须属于当前 apps/config 根，配置内容不返回客户端。

## 2026-12-01 测试进展

- 工作区库测试 481 项通过、2 项默认忽略；前端生产构建和 UI QA 通过。
- HTTP 隔离样例验证了 JRE 路径迁移、备份恢复、遗漏记录恢复、已有数据保护及幂等性；真实 demo-jdk8.jar 修复后 /ping 返回 200。
- 已提供 scripts/prepare-repair-lab.ps1 和 docs/installation-repair-testing.md，支持创建全新故障副本供手动测试。
- 完整 workspace 命令因运行中的 opx.exe 文件锁未完成，需关闭开发窗口与测试后台后再跑；不把库测试等同于完整 workspace 验证。
