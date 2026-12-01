# 跨平台 Spring Boot 优雅停止设计

日期：2026-12-01

## 目标

为 OPX 管理的 Spring Boot JAR 建立一个安全、可解释、跨 Windows/Linux/macOS 的停止流程，满足：

1. JAR 不需要重新打包，也不要求安装 Actuator。
2. Spring Boot 应用启动时，在没有显式停止模式参数时，临时追加 `--server.shutdown=graceful`；不修改已保存的启动参数和 JAR 文件。
3. 停止时优先尝试默认 Actuator `POST /actuator/shutdown`；接口不存在、未授权、连接失败或超时，不立即判定停止失败，而是进入下一层。
4. Actuator 无法使用时，使用平台通用的 JVM 关闭通道：Windows 优先使用可用 JDK 的 Attach，Linux/macOS 发送 `SIGTERM`。
5. 最后才强制结束，并验证目标进程确实退出；不能因为 `taskkill`/`kill` 命令返回就直接把应用标记为 `Stopped`。
6. 若 Windows 只有 JRE、没有 Actuator 且目标禁用 Attach，明确返回“无可用优雅通道”，最后的强制停止仍必须由用户可观察并确认结果。

## 非目标

- 不修改用户 JAR、解包重打包或写入 JAR 内配置。
- 不扫描任意端口或任意 URL，不把接口探测扩展为安全风险。
- 不承诺业务代码一定保存事务数据；优雅关闭只保证进入 JVM/Spring 的关闭流程，业务保存逻辑仍由应用负责。
- 不为所有未知 JAR 强行追加 Spring Boot 参数。
- 不把 Actuator 认证密码保存到 apps.json、普通配置文件、JVM 参数、启动命令行或日志；认证失败仍必须继续走后备停止流程。

## 现状和约束

当前 `SpringBootApp` 已有 `spring_boot_version`、`program_args`、`stop_timeout_secs`、`port` 和 PID，但没有独立停机接口配置。Windows 已有 `opx-stop.jar` Attach agent；Unix 已有 `SIGTERM` 路径。当前主要缺陷是：

- 停止流程没有先尝试默认 Actuator；
- `server.shutdown=graceful` 尚未在启动命令中临时注入；
- 强制终止函数忽略平台命令结果，进程仍存活时也可能继续写入 `Stopped`；
- 只保存 PID，强杀前缺少目标进程身份校验，存在 PID 复用风险。

## 设计

### 1. 启动参数注入

在 `start_app` 构建 Java 命令时生成临时参数列表，不回写 `app.program_args`：

- 仅当 `spring_boot_version` 可识别且版本为 `>= 2.3` 时考虑注入；`server.shutdown` 是 Spring Boot 2.3 引入的配置。
- 如果用户参数中已有 `--server.shutdown=...`，或存在成对参数 `--server.shutdown` + 下一项值，保持原样，不重复追加。
- 未配置时追加 `--server.shutdown=graceful`。
- 不自动追加 `spring.lifecycle.timeout-per-shutdown-phase`，避免覆盖应用自己的关闭阶段配置；OPX 的 `stop_timeout_secs` 单独控制外部等待上限。
- 非 Spring Boot JAR、不明版本 JAR 不注入该参数，但仍可使用通用 JVM 停止流程。
- 通过日志记录“已注入/已检测到用户配置/版本不支持”三种结果，便于排查。

边界说明：Spring Boot 允许通过任意外部配置位置、环境变量和 `SPRING_APPLICATION_JSON` 提供配置，OPX 无法可靠解析所有来源。本次把 OPX 的 `program_args` 作为明确用户覆盖入口；后续若用户显式设置了 `SERVER_SHUTDOWN` 或复杂外部配置，应在 UI/日志提示其命令行参数具有更高优先级。不会静默修改已保存参数。

### 2. Actuator 第一层

停止 Spring Boot 应用且 `port` 已知时，先请求本机回环地址的默认接口：

```text
POST http://127.0.0.1:<app.port>/actuator/shutdown
```

请求约束：

- 使用不读取代理环境的 HTTP client、短连接超时、禁止自动跟随重定向。
- 只访问 `127.0.0.1` 和应用已记录的端口；不扫描端口、不猜测其他服务。
- 只尝试一次；2xx 视为请求已接受，连接被关闭也要先等待并检查目标 PID，因为应用可能已经开始关闭。
- 404/405、401/403、连接失败、超时和其他响应均记录原因，然后进入 JVM 通道；不把它们直接当成最终错误。
- 不保存或猜测认证凭据；401/403 明确显示“Actuator 需要认证或权限不足”。
- `management.server.port`、自定义 base-path 或安全策略导致默认地址不可用时，直接进入下一层，不做任意探测。

Actuator 请求只负责发起关闭；`server.shutdown=graceful` 负责 Spring WebServer 在 ApplicationContext 关闭时停止新请求并等待在途请求。二者不是互相替代的两个关闭动作。

### 3. Actuator 地址与认证配置

应用配置增加以下字段：

- `actuator_url`：可选的完整 POST 停止地址；为空时按已记录端口生成 `http://127.0.0.1:<port>/actuator/shutdown`。
- `actuator_username`：可选的 HTTP Basic 用户名。
- Actuator 密码：只保存到当前用户的系统凭据存储；Windows 使用 Credential Manager，macOS 使用 Keychain，Linux 使用 Secret Service/keyring。应用列表只返回“密码已保存”的布尔状态，不返回密码。

安全边界：

- 只允许 `127.0.0.1`、`localhost`、`::1` 回环地址；禁止把 OPX 配置成远程停止器。
- HTTP 客户端关闭环境代理、禁止自动跟随重定向，连接/请求使用短超时。
- 未配置用户名时先尝试无认证；配置了用户名和密码时使用 HTTP Basic。
- `401/403`、404、连接失败、超时和其他非 2xx 响应均不阻断后备停止；日志只记录状态和原因，不记录密码。
- 本机单用户且应用只监听回环地址时，Actuator 认证默认可以不启用；多用户机器或应用对外监听时建议配置认证。

`actuator_url` 只负责发起关闭，不能替代 PID 退出确认；成功响应后仍必须等待真实目标进程退出。

### 4. 等待和后备顺序

所有停止请求严格串行，前一层触发后先等待真实进程退出：

```text
Actuator（一次）
  -> 等待 PID 退出
  -> 未退出：平台 JVM 优雅关闭通道
  -> 再等待 PID 退出
  -> 未退出：身份校验后强制结束
  -> 再等待并确认 PID 消失
```

等待使用 `stop_timeout_secs`，范围限制为 1–600 秒。Actuator 已接受后，不马上并发发送 Attach/SIGTERM；否则会打断应用正在执行的关闭流程。

### 5. 平台通道

- Windows：
  - 绑定 JDK 时使用该 JDK；绑定 JRE 时按现有规则选择已安装 JDK，优先同主版本。
  - Attach 成功或客户端跨版本报错，都必须以目标 PID 是否自行退出和退出日志/状态为准，不能只看启动器退出码。
  - 无可用 JDK、目标禁用 Attach 或注入失败，进入强制停止前的明确提示。
- Linux/macOS：
  - 使用 `libc::kill(pid, SIGTERM)`，不依赖 PATH 上的 `kill` 命令。
  - 等待目标进程退出；Unix 的 JVM 会按标准 shutdown hook 路径关闭 Spring Context。
- 所有平台：
  - 强杀前验证 PID 仍存在且尽可能匹配已记录的 Java/JAR 身份。
  - 强杀函数返回结构化结果，包含发送是否成功、等待后是否仍存活、失败原因。
  - 只有确认进程已经退出才注销进程注册表并更新为 `Stopped`。
  - 强杀失败或进程仍存活时返回错误，保留 `Stopping`/`Error` 状态和 PID，禁止伪造成功。

### 6. 结果模型和界面

继续区分“停止成功”和“是否优雅”：

- `graceful=true`：Actuator 或 JVM shutdown hook 完成，进程自行退出。
- `graceful=false`：进程确认已退出，但最后使用了强制结束；显示警告。
- `Err`：强制结束失败或 PID 仍存活；应用不得显示为已停止。

停止消息包含实际路径，例如“Actuator 未启用，已使用 Windows JDK Attach”或“未找到 JDK，已强制终止，未执行 shutdown hook”，避免用户误以为所有 JAR 都具备同样能力。

## 测试计划

### 单元测试

- Spring Boot 2.2 不注入；2.3、2.7、3.x、4.x 注入。
- 已有 `--server.shutdown=immediate` 或成对参数时不重复、不覆盖。
- 非 Spring Boot 和未知版本不注入。
- Actuator 响应分类：2xx、连接断开、404、401/403、超时。
- 超时后才进入 Attach/SIGTERM；Actuator 已触发时不并发发送下一层。
- 强杀命令失败、PID 仍存活、PID 已退出三种结果。
- PID 身份匹配失败时不强杀。
- Windows、Unix 条件编译下分别覆盖平台实现；Linux/macOS 共用 Unix 分支。

### 实机/集成测试

使用 `D:\startjar` 中的 `demo-jdk8.jar`（Spring Boot 2.7）、`demo-jdk17.jar`（Spring Boot 3.5）和 `demo-jdk21.jar`（Spring Boot 4.0）：

1. 使用各自 JRE 启动，不改原始 JAR，确认启动参数临时包含 graceful。
2. 确认默认 `/actuator/shutdown` 返回 404 后，Windows JDK Attach 仍能让三者退出且退出码为 0。
3. 使用已启用 `server.shutdown=graceful` 的参数验证请求排空日志。
4. 仅 JRE、无外部 JDK、无 Actuator时验证进入强制路径并正确提示能力边界。
5. 目标禁用 Attach 时验证不误报成功。
6. 强杀失败时验证 UI 和持久化状态不显示 `Stopped`。

## 采用理由

采用“Actuator → 平台 JVM 通道 → 身份校验强杀”的分层方案，而不是只依赖 Actuator 或只依赖 Attach：

- Actuator 在纯 JRE Windows 场景可用，但不是每个应用都开放；
- JVM 通道不要求应用提供 HTTP 接口，但 Windows 需要外部 JDK/Attach；
- 强杀是最后保障，但必须显式标记风险并验证结果；
- 全平台共用顺序和结果模型，仅平台通道实现分支化，减少行为差异。
