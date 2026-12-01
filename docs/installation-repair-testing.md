# 安装修复的隔离测试

正常安装无需故意损坏。使用 `scripts/prepare-repair-lab.ps1` 在全新目录中准备故障副本，测试数据通过 `OPX_APP_ROOT` 与正常安装隔离。

## 准备与启动

先构建当前开发版与前端。脚本需要完整的 Windows JDK/JRE，不能只提供单个 java.exe。

```powershell
npm run build
cargo build -p opx --locked --offline

.\scripts\prepare-repair-lab.ps1 -JavaHome 'D:\jdks\jdk8u492-full\jre' -JarPath 'D:\startjar\demo-jdk8.jar' -Port 17682
```

将输出中的 `Root` 作为测试目录。在单独的 PowerShell 中运行该目录下的 `start-lab.ps1`，用启动日志打印的本机 Web 地址进入软件管理，点击“检查并修复”。测试服务器只监听 127.0.0.1。

脚本每次创建全新目录，拒绝覆盖已有目录。所有自动启动均关闭。若不提供 `JarPath`，仅测试安装记录与配置恢复；传入的 JAR 必须兼容所选 Java 版本。端口被占用时，用 `-Port` 指定其他空闲端口。

## 四个样例

| 样例 | 修复前 | 预期结果 |
| --- | --- | --- |
| JRE 8-lab | 完整运行时已复制到新目录，记录仍指向不存在的旧目录 | 改为 `jre/8-lab`，原安装 ID、默认 JRE 与 Spring Boot 关联不变 |
| Redis 7-backup | `redis.conf` 缺失，有可用备份和模拟数据 | 从备份原样恢复，密码、自定义指令和数据保留 |
| Redis 7-orphan | 目录和配置存在，但没有安装记录 | 恢复一条记录，不自动启动；提示检查应用关联 |
| MySQL 8-manual | 配置与备份均缺失，但有模拟数据库文件 | 提示人工恢复，不生成默认配置、不覆盖数据 |

**Redis/MySQL 的程序是故意不可执行的诊断占位文件，不能用来验证服务启动。** JRE 是完整副本，可以配合兼容的真实 JAR 测试：先尝试启动，观察旧路径错误；修复后重试。当前示例 JAR 的 HTTP 检查路径是 `/ping`，端口为 18088。

## 对照文件

- `config/installed.json`：修复前后对比 JRE 的 `install_path` 和 `id`，以及新增的恢复记录。
- `apps/redis/7-backup/redis.conf`：修复前不存在；修复后应与 `backups/20261201_000000_redis.conf` 字节一致。
- `config/repair-backups/`：本次修复前的文件备份及变更清单。
- `lab-manifest.json`：原安装 ID、测试端口，以及应保留文件的 SHA-256。
- `data/springboot/apps.json`：JRE 关联 ID 应保持不变。启动尝试会正常更新应用状态和错误信息，因此操作应用后不应要求此文件整体字节不变。

重复扫描应不再出现可修复项目，MySQL 仍应显示需人工恢复。需要重测时，停止该测试服务器，再运行生成脚本创建新的故障副本。

## 已执行的验证（2026-12-01）

- 工作区库测试：481 项通过，2 项默认忽略。
- 真实 JRE 副本：旧路径启动失败，修复后原 ID 保持不变，并成功启动 demo-jdk8.jar，`/ping` 返回 HTTP 200。
- 配置恢复、记录恢复、数据保留、重复扫描及需人工恢复边界均通过隔离 HTTP 验证。
- 前端生产构建与修复弹窗的选择、提交、失败提示、移动端布局检查通过。

完整工作区测试命令会尝试重建 opx.exe；Windows 下已有开发窗口/测试服务器占用此文件时会报访问被拒绝。可先运行 `cargo test --workspace --lib --locked --offline --quiet` 保留窗口进行库测试，或关闭这些进程后再执行完整工作区测试。