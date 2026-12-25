use std::time::{Duration, Instant};

use std::sync::Arc;

use crate::event::{EventSink, EventSinkExt};

use crate::models::software::SoftwareStatus;
use crate::models::springboot::AppStatus;
use crate::services::springboot_manager::SpringBootManager;
use crate::services::springboot_credentials;
use crate::services::software_manager::lifecycle;
use crate::services::software_manager::SoftwareManager;
use crate::utils::process::hidden;

// 注入通道只在 Windows 需要（Unix 的 SIGTERM 本身就是 JVM 能响应的信号）
#[cfg(windows)]
use super::agent;

// 进程判活委托给 health_check 的单 PID 刷新版本：停止流程按秒轮询，
// 全量 `refresh_processes(All)` 会把整个等待期变成反复枚举全系统进程。
pub(crate) fn is_pid_alive(pid: u32) -> bool {
    crate::services::software_manager::health_check::is_process_alive(pid)
}

/// 定位 JDK/JRE 里的 `java` 可执行文件。
///
/// 走 [`crate::utils::exec::resolve_bin`]：正常安装是 `<根>/bin/java[e]`，但存量安装
/// 可能多一层（`apps/jdk/<ver>/jdk-<ver>/bin/java`，历史 tar 解压没剥顶层目录），
/// 直接拼 `bin/java` 必然报「java 不存在」。安装侧已在
/// `utils::archive::flatten_single_root` 修好新装，这里负责让**存量装坏的实例不重装也能跑**。
///
/// 找到后顺手补齐执行位（存量的 `bin/java` 可能是 0644 → `os error 13`）。
fn resolve_java_bin(root: &std::path::Path) -> Option<std::path::PathBuf> {
    let exec = if cfg!(windows) { "java.exe" } else { "java" };
    let found = crate::utils::exec::resolve_bin(root, exec)?;
    crate::utils::exec::ensure_executable(&found);
    Some(found)
}

/// 启动 Spring Boot 应用
pub async fn start_app(
    app_id: &str,
    springboot_mgr: &SpringBootManager,
    software_mgr: &SoftwareManager,
    sink: &Arc<dyn EventSink>,
) -> Result<(), String> {
    let app = springboot_mgr.find_app(app_id).map_err(|e| e.to_string())?;

    if matches!(app.status, AppStatus::Running | AppStatus::Starting) {
        return Err("应用已在运行中".to_string());
    }

    // 前置依赖验证
    if !app.dependencies.is_empty() {
        let installed = software_mgr.get_installed();
        for dep_id in &app.dependencies {
            if let Some(dep) = installed.iter().find(|s| s.id == *dep_id) {
                if dep.status != SoftwareStatus::Running {
                    return Err(format!("前置依赖 [{}] 未运行，请先启动后再试", dep.name));
                }
            }
        }
    }

    springboot_mgr
        .update_status(app_id, AppStatus::Starting, None, None)
        .map_err(|e| e.to_string())?;
    sink.emit_ser(
        "springboot-status-changed",
        (app_id.to_string(), "Starting", None::<u32>, None::<String>),
    );

    // 失败统一出口：写入 Starting 之后的任何失败都必须把状态回滚为 Error 并带上原因，
    // 否则应用永久卡在「启动中」——编辑/删除/换包按钮全灰，只能重启 opx 恢复。
    // 这正是便携版目录迁移后旧 JDK 记录失效时用户遇到的现象。
    let fail = |msg: String| -> String {
        let _ = springboot_mgr.update_status(
            app_id,
            AppStatus::Error,
            None,
            Some(msg.clone()),
        );
        sink.emit_ser(
            "springboot-status-changed",
            (app_id.to_string(), "Error", None::<u32>, Some(msg.clone())),
        );
        msg
    };

    // 获取 JDK 路径
    let jdk = match software_mgr.find_installed(&app.jdk_installed_id) {
        Some(j) => j,
        None => return Err(fail(format!(
            "所选 JDK 未找到（记录 {}），请重新选择 JDK 后再启动",
            app.jdk_installed_id
        ))),
    };
    let java_home = std::path::Path::new(&jdk.install_path);
    let java_exec = if cfg!(windows) { "java.exe" } else { "java" };
    let java_bin = match resolve_java_bin(java_home) {
        Some(p) => p,
        None => {
            let expected = java_home.join("bin").join(java_exec);
            return Err(fail(format!(
                "JDK [{}] 的 {} 不存在：{}（目录可能已被移动或卸载，请在编辑中重新选择 JDK）",
                jdk.name,
                java_exec,
                expected.display()
            )));
        }
    };

    // JDK 检查通过后再放行端口（便携版迁移后 JDK 可能已不存在）：JAR 的端口写在表单/配置里，和内置软件一样会遇到
    // 「服务起来了但外部连不上」。失败只记日志（见 services::firewall 边界说明），
    // 绝不阻断启动。
    if let Some(port) = app.port {
        let (allowed, errors) = crate::services::firewall::allow_tcp(&[port]);
        if !allowed.is_empty() {
            tracing::info!(port, "JAR 启动前已放行端口");
        }
        for e in errors {
            tracing::warn!(port, error = %e, "JAR 端口放行失败（不影响启动）");
        }
    }

    // ponytail: 日志目录（JAR 同级 logs/）
    let log_dir = std::path::Path::new(&app.jar_path).parent().unwrap().join("logs");
    let _ = std::fs::create_dir_all(&log_dir);

    // 构建命令
    let mut cmd = hidden(&java_bin);
    for opt in &app.jvm_opts {
        cmd.arg(opt);
    }
    // 本机 IP：Spring Boot 用 Spring Cloud InetUtils 自探测 IP，会误取 VMware/VirtualBox
    // 等虚拟网卡 IP。默认注入 ignored-interfaces 剔除虚拟网卡；若配置了 local_ip 或能
    // 自动探测到真实物理网卡 IP，则通过 default-ip-address 钉死该 IP（避免服务发现错址）。
    cmd.arg(format!(
        "-Dspring.cloud.inetutils.ignored-interfaces={}",
        crate::utils::local_ip::IGNORED_INTERFACES
    ));
    let sb_local_ip = app.local_ip.trim();
    let ip = if !sb_local_ip.is_empty() {
        Some(sb_local_ip.to_string())
    } else {
        crate::utils::local_ip::preferred_local_ip()
    };
    if let Some(ip) = ip {
        cmd.arg(format!("-Dspring.cloud.inetutils.default-ip-address={}", ip));
    }
    // ponytail: 设工作目录 = JAR 所在目录，Spring Boot 相对路径日志写到正确位置
    if let Some(parent) = std::path::Path::new(&app.jar_path).parent() {
        cmd.current_dir(parent);
    }
    cmd.arg("-jar").arg(&app.jar_path);
    if let Some(p) = app.port { cmd.arg(format!("--server.port={}", p)); }
    if !app.profile.is_empty() { cmd.arg(format!("--spring.profiles.active={}", app.profile)); }
    for arg in &app.program_args { cmd.arg(arg); }
    if should_inject_graceful_shutdown(&app, springboot_mgr) {
        cmd.arg("--server.shutdown=graceful");
        tracing::info!(app_id, "Spring Boot 未配置 server.shutdown，已临时追加 graceful");
    } else if spring_boot_supports_graceful(app.spring_boot_version.as_deref()) {
        tracing::info!(app_id, "检测到用户已配置 server.shutdown，保持原参数");
    }
    // 注入环境变量：全局 → 分组 → 应用（同名覆盖）
    for (k, v) in springboot_mgr.get_global_env_vars() { cmd.env(k, v); }
    if let Some(ref group) = app.group {
        for (k, v) in springboot_mgr.get_group_env_vars(group) { cmd.env(k, v); }
    }
    for (k, v) in &app.env_vars { cmd.env(k, v); }

    // ponytail: stdout/stderr → console.log，Spring Boot 自己的日志（info.log 等）不受影响
    let console = std::fs::File::create(log_dir.join("console.log"))
        .map_err(|e| fail(format!("无法创建控制台日志: {}", e)))?;
    let console_clone = console.try_clone()
        .map_err(|e| fail(format!("无法克隆句柄: {}", e)))?;
    cmd.stdout(std::process::Stdio::from(console));
    cmd.stderr(std::process::Stdio::from(console_clone));

    let child = cmd.spawn().map_err(|e| fail(format!("启动失败: {}", e)))?;
    let pid = child.id();

    // 注册到全局进程注册表
    lifecycle::register(app_id.to_string(), pid, app.name.clone(), "springboot".to_string(), "springboot".to_string(), 0);

    let console_path = log_dir.join("console.log");
    // ponytail: 每 5s 读日志尾部 4KB 检测 "Started "，不等固定超时；PID 死则秒报
    let mut started = app.port.is_none();
    for _ in 0..60 {
        if !is_pid_alive(pid) {
            springboot_mgr
                .update_status(app_id, AppStatus::Error, Some(pid), Some("进程意外退出".to_string()))
                .ok();
            sink.emit_ser(
                "springboot-status-changed",
                (app_id.to_string(), "Error", Some(pid), Some("进程意外退出".to_string())),
            );
            return Err("应用启动失败：进程意外退出，请检查 console.log 或 JAR 配置".to_string());
        }
        // 检测日志尾部 4KB 中 Spring Boot 启动完成标记
        if !started && console_path.exists() {
            if let Ok(mut f) = std::fs::File::open(&console_path) {
                use std::io::{Read, Seek, SeekFrom};
                let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                let skip = len.saturating_sub(4096);
                let mut tail = vec![0u8; (len - skip) as usize];
                if f.seek(SeekFrom::Start(skip)).is_ok() && f.read_exact(&mut tail).is_ok() {
                    if String::from_utf8_lossy(&tail).contains("Started ") {
                        started = true;
                    }
                }
            }
        }
        if let Some(port) = app.port {
            if started && tokio::net::TcpStream::connect(format!("127.0.0.1:{}", port)).await.is_ok() {
                springboot_mgr
                    .update_status(app_id, AppStatus::Running, Some(pid), None)
                    .map_err(|e| e.to_string())?;
                sink.emit_ser(
                    "springboot-status-changed",
                    (app_id.to_string(), "Running", Some(pid), None::<String>),
                );
                return Ok(());
            }
        } else if started {
            // 无端口应用：日志显示启动即视为 Running
            springboot_mgr
                .update_status(app_id, AppStatus::Running, Some(pid), None)
                .map_err(|e| e.to_string())?;
            sink.emit_ser(
                "springboot-status-changed",
                (app_id.to_string(), "Running", Some(pid), None::<String>),
            );
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }

    // 300s 兜底
    springboot_mgr
        .update_status(app_id, AppStatus::Error, Some(pid), Some("启动超时（5min），请检查日志".to_string()))
        .map_err(|e| e.to_string())?;
    sink.emit_ser(
        "springboot-status-changed",
        (app_id.to_string(), "Error", Some(pid), Some("启动超时（5min），请检查日志".to_string())),
    );
    Err("应用启动超时（5min），PID 仍存活但未就绪，请检查日志和端口配置".to_string())
}

/// Spring Boot 2.3 起支持 server.shutdown=graceful。
fn spring_boot_supports_graceful(version: Option<&str>) -> bool {
    let Some(version) = version else { return false };
    let mut parts = version.trim().split('.');
    let Some(major) = parts.next().and_then(|v| v.parse::<u32>().ok()) else { return false };
    let minor = parts.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    major > 2 || (major == 2 && minor >= 3)
}

fn has_server_shutdown_arg(args: &[String]) -> bool {
    args.iter().enumerate().any(|(index, arg)| {
        let trimmed = arg.trim();
        trimmed == "--server.shutdown"
            || trimmed.starts_with("--server.shutdown=")
            || (trimmed == "--server.shutdown" && args.get(index + 1).is_some())
    })
}

fn has_server_shutdown_sysprop(opts: &[String]) -> bool {
    opts.iter().any(|opt| opt.trim().starts_with("-Dserver.shutdown="))
}

fn has_server_shutdown_env(env_vars: &[(String, String)]) -> bool {
    env_vars
        .iter()
        .any(|(key, _value)| key.trim().eq_ignore_ascii_case("SERVER_SHUTDOWN"))
}

fn should_inject_graceful_shutdown(
    app: &crate::models::springboot::SpringBootApp,
    manager: &SpringBootManager,
) -> bool {
    if !spring_boot_supports_graceful(app.spring_boot_version.as_deref())
        || has_server_shutdown_arg(&app.program_args)
        || has_server_shutdown_sysprop(&app.jvm_opts)
        || has_server_shutdown_env(&app.env_vars)
    {
        return false;
    }
    if has_server_shutdown_env(&manager.get_global_env_vars()) {
        return false;
    }
    if let Some(group) = app.group.as_deref() {
        if has_server_shutdown_env(&manager.get_group_env_vars(group)) {
            return false;
        }
    }
    true
}

/// 只允许访问本机回环地址，避免把“停止应用”配置成远程 HTTP 操作。
fn actuator_url(app: &crate::models::springboot::SpringBootApp) -> Result<Option<reqwest::Url>, String> {
    let raw = if app.actuator_url.trim().is_empty() {
        let Some(port) = app.port else { return Ok(None) };
        format!("http://127.0.0.1:{port}/actuator/shutdown")
    } else {
        app.actuator_url.trim().to_string()
    };
    let mut url = reqwest::Url::parse(&raw).map_err(|e| format!("Actuator 地址无效: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Actuator 地址只支持 http 或 https".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Actuator 地址不能内嵌用户名或密码，请使用认证配置".to_string());
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        return Err("Actuator 地址必须是本机回环地址（127.0.0.1、localhost 或 ::1）".to_string());
    }
    if url.path().is_empty() || url.path() == "/" {
        url.set_path("/actuator/shutdown");
    }
    Ok(Some(url))
}

/// Actuator 只负责发起关闭；进程是否真正退出仍由 PID 轮询确认。
async fn request_actuator_shutdown(app: &crate::models::springboot::SpringBootApp) -> bool {
    let Some(url) = (match actuator_url(app) {
        Ok(value) => value,
        Err(reason) => {
            tracing::warn!(app_id = %app.id, reason = %reason, "Actuator 停止地址不可用，继续后备停止流程");
            return false;
        }
    }) else {
        return false;
    };
    let client = match reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(750))
        .timeout(Duration::from_millis(1500))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(app_id = %app.id, %error, "Actuator HTTP 客户端创建失败");
            return false;
        }
    };

    let password = if app.actuator_username.trim().is_empty() {
        None
    } else {
        match springboot_credentials::get_password(&app.id) {
            Ok(password) => password,
            Err(error) => {
                tracing::warn!(app_id = %app.id, %error, "Actuator 密码读取失败，将尝试无认证请求");
                None
            }
        }
    };
    if !app.actuator_username.trim().is_empty() && password.is_none() {
        tracing::warn!(app_id = %app.id, "Actuator 已配置用户名但没有可用密码，将尝试无认证请求");
    }

    let mut request = client.post(url.clone());
    if let Some(password) = password.as_deref() {
        request = request.basic_auth(app.actuator_username.trim(), Some(password));
    }
    match request.send().await {
        Ok(response) if response.status().is_success() => {
            tracing::info!(app_id = %app.id, status = response.status().as_u16(), "Actuator 已接受停止请求");
            true
        }
        Ok(response) => {
            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
                tracing::warn!(app_id = %app.id, status = status.as_u16(), "Actuator 需要认证或权限不足，继续后备停止流程");
            } else {
                tracing::info!(app_id = %app.id, status = status.as_u16(), "Actuator 停止端点不可用，继续后备停止流程");
            }
            false
        }
        Err(error) => {
            // 连接阶段失败表示请求未到达；对端断开/超时可能已经触发了关闭，
            // 所以仍先等待 PID，再决定是否进入下一层。
            let may_have_been_accepted = !error.is_connect();
            tracing::info!(app_id = %app.id, %error, may_have_been_accepted, "Actuator 请求失败");
            may_have_been_accepted
        }
    }
}

async fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    if !is_pid_alive(pid) {
        return true;
    }
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        tokio::time::sleep(remaining.min(Duration::from_millis(250))).await;
        if !is_pid_alive(pid) {
            return true;
        }
    }
}

/// 强杀前尽可能核对 PID 仍然是本应用的 Java 进程，避免 PID 复用误杀其他进程。
fn pid_matches_app(app_id: &str, pid: u32, jar_path: &str) -> bool {
    if lifecycle::get(app_id).is_some_and(|registered| registered.pid != pid) {
        return false;
    }
    let mut system = sysinfo::System::new();
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[sysinfo::Pid::from_u32(pid)]));
    let Some(process) = system.process(sysinfo::Pid::from_u32(pid)) else { return false };
    let target = std::path::Path::new(jar_path)
        .canonicalize()
        .unwrap_or_else(|_| std::path::PathBuf::from(jar_path));
    let target = normalize_identity(&target.to_string_lossy());
    process.cmd().iter().any(|argument| {
        let value = argument.to_string_lossy().trim_matches('"').to_string();
        let value_path = std::path::Path::new(&value)
            .canonicalize()
            .map(|p| normalize_identity(&p.to_string_lossy()))
            .unwrap_or_else(|_| normalize_identity(&value));
        value_path == target || value_path.contains(&target)
    })
}

fn normalize_identity(value: &str) -> String {
    let normalized = value.replace('\\', "/").trim().to_string();
    if cfg!(windows) { normalized.to_ascii_lowercase() } else { normalized }
}

#[cfg(not(windows))]
fn send_jvm_shutdown(pid: u32) -> Result<(), String> {
    let result = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

#[cfg(windows)]
fn force_kill(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, PROCESS_TERMINATE,
    };
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle == 0 {
        return Err(format!("打开目标进程失败，Windows 错误码 {}", unsafe { GetLastError() }));
    }
    let terminated = unsafe { TerminateProcess(handle, 1) } != 0;
    let error = if terminated {
        None
    } else {
        Some(unsafe { GetLastError() })
    };
    unsafe { CloseHandle(handle) };
    match error {
        None => Ok(()),
        Some(code) => Err(format!("TerminateProcess 失败，Windows 错误码 {code}")),
    }
}

#[cfg(unix)]
fn force_kill(pid: u32) -> Result<(), String> {
    let result = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

/// 停止结果：把「操作是否成功」与「是否走了优雅路径」分开。
///
/// 应用被强制终止**同样是停止成功**，只是没能执行 shutdown hook —— 这属于要告知
/// 用户的提示，不是失败。早先把强杀当 `Err` 返回，而 Windows 上「应用没开端点」
/// 恰恰是默认情况，于是 `restart_app` / 换包重启里的 `?` 在主路径上短路
/// （重启退化成「只停不起」），分组停止也会在第一个被强杀的应用处中断。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StopOutcome {
    /// 是否走完了应用的优雅停机（`false` = 强制终止，未执行 shutdown hook）
    pub graceful: bool,
    /// 需要告知用户的提示，仅在 `graceful = false` 时存在
    pub message: Option<String>,
}

impl StopOutcome {
    fn graceful() -> Self {
        Self { graceful: true, message: None }
    }

    fn forced(message: String) -> Self {
        Self { graceful: false, message: Some(message) }
    }
}

/// 停止判定：把「有没有通道 / 有没有自行退出」到结果的决策抽成纯函数，便于覆盖测试。
///
/// `no_channel_reason` 是没有通道时的**具体原因**（如「本机未安装 JDK」），由
/// [`stop_app`] 从注入失败的返回值里透传上来。光说「没有通道」用户无从下手——同一句
/// 提示背后可能是「没装 JDK」「所选运行时被删了」「启动器起不来」三种完全不同的处置。
fn stop_outcome(
    pid: u32,
    has_channel: bool,
    exited: bool,
    timeout_secs: u64,
    no_channel_reason: Option<&str>,
) -> StopOutcome {
    if exited {
        return StopOutcome::graceful();
    }
    if has_channel {
        StopOutcome::forced(format!(
            "应用 PID {pid} 在 {timeout_secs}s 内未退出，已强制终止（本次未执行 shutdown hook）"
        ))
    } else {
        let why = match no_channel_reason {
            Some(r) if !r.trim().is_empty() => format!("（{r}）"),
            _ => String::new(),
        };
        StopOutcome::forced(format!(
            "应用 PID {pid} 没有可用的优雅停止通道{why}，已直接强制终止（未执行 shutdown hook）"
        ))
    }
}

/// 停止 Spring Boot 应用。
///
/// 停止顺序固定为：Actuator → 平台 JVM 关闭通道 → 身份校验后的强制结束。
/// 每一层都先等待真实 PID 退出；只有确认进程已消失才更新为 Stopped。
#[cfg_attr(not(windows), allow(unused_variables))]
pub async fn stop_app(
    app_id: &str,
    springboot_mgr: &SpringBootManager,
    software_mgr: &SoftwareManager,
    sink: &Arc<dyn EventSink>,
) -> Result<StopOutcome, String> {
    let app = springboot_mgr.find_app(app_id).map_err(|e| e.to_string())?;

    if !matches!(app.status, AppStatus::Running | AppStatus::Error) {
        return Err("应用未运行".to_string());
    }

    springboot_mgr
        .update_status(app_id, AppStatus::Stopping, None, None)
        .map_err(|e| e.to_string())?;
    sink.emit_ser(
        "springboot-status-changed",
        (app_id.to_string(), "Stopping", None::<u32>, None::<String>),
    );

    let fail_stop = |message: String| -> String {
        let _ = springboot_mgr.update_status(
            app_id,
            AppStatus::Error,
            app.pid,
            Some(message.clone()),
        );
        sink.emit_ser(
            "springboot-status-changed",
            (app_id.to_string(), "Error", app.pid, Some(message.clone())),
        );
        message
    };

    let mut outcome = StopOutcome::graceful();
    if let Some(pid) = app.pid {
        let timeout = Duration::from_secs(app.stop_timeout_secs.clamp(1, 600));
        let mut graceful_exited = !is_pid_alive(pid);
        let mut has_channel = false;
        let mut no_channel_reason: Option<String> = None;

        // ① 优先请求用户明确配置的 Actuator，未配置地址但有端口时使用默认端点。
        if !graceful_exited && request_actuator_shutdown(&app).await {
            has_channel = true;
            graceful_exited = wait_for_exit(pid, timeout).await;
        }

        // ② Actuator 未触发或等待超时后，使用平台 JVM 关闭通道。
        if !graceful_exited {
            #[cfg(not(windows))]
            {
                match send_jvm_shutdown(pid) {
                    Ok(()) => {
                        has_channel = true;
                        tracing::info!(app_id, pid, "已发送 SIGTERM");
                    }
                    Err(reason) => {
                        no_channel_reason = Some(format!("发送 SIGTERM 失败：{reason}"));
                        tracing::warn!(app_id, pid, reason = %reason, "SIGTERM 不可用");
                    }
                }
                graceful_exited = wait_for_exit(pid, timeout).await;
            }
            #[cfg(windows)]
            {
                match agent::resolve_launcher(&app, software_mgr) {
                    Ok(launcher) => match agent::request_graceful_exit(pid, launcher).await {
                        Ok(agent::InjectOutcome::Accepted) => {
                            has_channel = true;
                            tracing::info!(app_id, pid, "已注入停止 agent，JVM 将自行退出");
                        }
                        Ok(agent::InjectOutcome::Failed(reason)) => {
                            has_channel = true;
                            tracing::info!(app_id, pid, reason = %reason, "停止 agent 返回错误，仍等待目标退出");
                        }
                        Err(reason) => {
                            no_channel_reason = Some(reason.clone());
                            tracing::warn!(app_id, pid, reason = %reason, "停止 agent 不可用");
                        }
                    },
                    Err(reason) => {
                        no_channel_reason = Some(reason.clone());
                        tracing::warn!(app_id, pid, reason = %reason, "停止 agent 不可用");
                    }
                }
                graceful_exited = wait_for_exit(pid, if has_channel { timeout } else { Duration::ZERO }).await;
            }
        }

        // ③ 所有优雅通道都没有让进程退出：核对身份后才允许强杀。
        if !graceful_exited {
            if !is_pid_alive(pid) {
                graceful_exited = true;
            } else if !pid_matches_app(app_id, pid, &app.jar_path) {
                return Err(fail_stop(format!(
                    "停止已中止：PID {pid} 不再对应应用 JAR，未执行强制结束，避免误杀其他进程"
                )));
            } else {
                match force_kill(pid) {
                    Ok(()) => tracing::warn!(app_id, pid, "优雅停止未完成，已发送强制结束"),
                    Err(reason) => {
                        if is_pid_alive(pid) {
                            return Err(fail_stop(format!("强制结束 PID {pid} 失败：{reason}")));
                        }
                    }
                }
                if !wait_for_exit(pid, Duration::from_secs(5)).await {
                    return Err(fail_stop(format!("强制结束后 PID {pid} 仍存活，未标记为已停止")));
                }
                outcome = stop_outcome(
                    pid,
                    has_channel,
                    false,
                    timeout.as_secs(),
                    no_channel_reason.as_deref(),
                );
            }
        }
        if graceful_exited {
            outcome = stop_outcome(
                pid,
                has_channel,
                true,
                timeout.as_secs(),
                no_channel_reason.as_deref(),
            );
        }
    }

    lifecycle::unregister(app_id);
    springboot_mgr
        .update_status(app_id, AppStatus::Stopped, None, None)
        .map_err(|e| e.to_string())?;
    sink.emit_ser(
        "springboot-status-changed",
        (app_id.to_string(), "Stopped", None::<u32>, None::<String>),
    );

    Ok(outcome)
}

/// 重启 Spring Boot 应用。
///
/// 返回停止阶段的结论：重启本身成功即 `Ok`，若停止时走的是强杀，
/// 提示会挂在本结果的 `message` 上，供 UI 一并告知用户。
pub async fn restart_app(
    app_id: &str,
    springboot_mgr: &SpringBootManager,
    software_mgr: &SoftwareManager,
    sink: &Arc<dyn EventSink>,
) -> Result<StopOutcome, String> {
    let outcome = stop_app(app_id, springboot_mgr, software_mgr, sink).await?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    start_app(app_id, springboot_mgr, software_mgr, sink).await?;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::{stop_outcome, StopOutcome, AppStatus, SpringBootManager, SoftwareManager, Arc, EventSink};
    use crate::models::springboot::{CreateAppParams, SpringBootStore};
    use std::time::Duration;

    // OPX_APP_ROOT 是全局环境变量；并行测试会互相覆盖导致污染，统一串行化。
    static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn test_app() -> crate::models::springboot::SpringBootApp {
        serde_json::from_value(serde_json::json!({
            "id": "lifecycle-test", "name": "lifecycle-test", "jar_path": "springboot/test/app.jar",
            "version": "1.0", "spring_boot_version": "2.7.18", "jdk_installed_id": "jdk",
            "jvm_opts": [], "program_args": [], "profile": "", "env_vars": [],
            "status": "Stopped", "pid": null, "port": 8080,
            "log_path": "springboot/test/logs/console.log", "start_time": null,
            "last_error": null, "dependencies": [], "auto_start": false, "startup_order": 0,
            "auto_restart": false, "group": null, "jdk_type": "jdk", "stop_timeout_secs": 30,
            "local_ip": "", "actuator_url": "", "actuator_username": "", "actuator_password_set": false
        })).expect("测试应用应可解析")
    }


    /// 应用自行退出＝真正的优雅停止，不应带任何警告
    #[test]
    fn stop_outcome_graceful_when_app_exited() {
        assert_eq!(stop_outcome(4242, true, true, 30, None), StopOutcome::graceful());
        // 即使没有任何通道，只要进程退了就是优雅退出
        assert_eq!(stop_outcome(4242, false, true, 0, None), StopOutcome::graceful());
    }

    /// 强杀**不是失败**：必须返回可序列化的结果而不是 Err，
    /// 否则 `restart_app` / 换包重启里的 `?` 会在主路径上短路（重启变「只停不起」）。
    #[test]
    fn stop_outcome_forced_is_not_an_error() {
        let waited = stop_outcome(4242, true, false, 30, None);
        assert!(!waited.graceful);
        let msg = waited.message.expect("强杀应带提示");
        assert!(msg.contains("4242") && msg.contains("30s"), "实际: {msg}");

        let no_channel = stop_outcome(4242, false, false, 0, None);
        assert!(!no_channel.graceful);
        let msg = no_channel.message.expect("无通道强杀应带提示");
        assert!(msg.contains("没有可用的优雅停止通道"), "实际: {msg}");
    }

    /// 无通道时必须把**具体原因**带给用户，否则同一句「没有通道」背后可能是
    /// 「没装 JDK」「运行时被删」「启动器起不来」三种完全不同的处置方式。
    #[test]
    fn stop_outcome_carries_the_no_channel_reason() {
        let outcome = stop_outcome(
            7720,
            false,
            false,
            0,
            Some("本机未安装 JDK，装任意一个 JDK 即可通过 attach 注入优雅停止"),
        );
        let msg = outcome.message.expect("应带提示");
        assert!(msg.contains("本机未安装 JDK"), "原因应出现在提示里，实际: {msg}");
        assert!(msg.contains("7720"), "实际: {msg}");

        // 空白原因不该留下一对空括号
        let blank = stop_outcome(7720, false, false, 0, Some("  "));
        let msg = blank.message.expect("应带提示");
        assert!(!msg.contains("（）"), "空原因不应渲染成空括号，实际: {msg}");
    }

    /// 返回前端的字段名必须与 snake_case 约定一致，前端按 `graceful` / `message` 读取
    #[test]
    fn stop_outcome_serializes_with_expected_fields() {
        let json = serde_json::to_value(stop_outcome(1, false, false, 0, None)).expect("序列化");
        assert_eq!(json["graceful"], serde_json::json!(false));
        assert!(json["message"].is_string());
        let ok = serde_json::to_value(StopOutcome::graceful()).expect("序列化");
        assert_eq!(ok["graceful"], serde_json::json!(true));
        assert!(ok["message"].is_null());
    }

    #[test]
    fn graceful_shutdown_injection_respects_version_and_overrides() {
        let manager = SpringBootManager::new();
        let mut app = test_app();
        app.spring_boot_version = Some("2.2.13.RELEASE".to_string());
        assert!(!super::spring_boot_supports_graceful(app.spring_boot_version.as_deref()));
        assert!(!super::should_inject_graceful_shutdown(&app, &manager));

        app.spring_boot_version = Some("2.3.0.RELEASE".to_string());
        assert!(super::should_inject_graceful_shutdown(&app, &manager));

        app.program_args = vec!["--server.shutdown=immediate".to_string()];
        assert!(!super::should_inject_graceful_shutdown(&app, &manager));
        app.program_args.clear();
        app.jvm_opts = vec!["-Dserver.shutdown=immediate".to_string()];
        assert!(!super::should_inject_graceful_shutdown(&app, &manager));
        app.jvm_opts.clear();
        app.env_vars = vec![("SERVER_SHUTDOWN".to_string(), "immediate".to_string())];
        assert!(!super::should_inject_graceful_shutdown(&app, &manager));
    }

    #[tokio::test]
    async fn actuator_shutdown_uses_post_and_only_loopback() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("监听回环地址");
        let address = listener.local_addr().expect("读取测试地址");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("接受 Actuator 请求");
            let mut request = [0_u8; 2048];
            let size = stream.read(&mut request).expect("读取请求");
            let text = String::from_utf8_lossy(&request[..size]);
            assert!(text.starts_with("POST /actuator/shutdown HTTP/1.1"), "请求: {text}");
            stream
                .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .expect("写响应");
        });

        let mut app = test_app();
        app.actuator_url = format!("http://{address}/actuator/shutdown");
        assert!(super::request_actuator_shutdown(&app).await);
        server.join().expect("测试服务线程应正常结束");

        app.actuator_url = "http://192.0.2.1:8080/actuator/shutdown".to_string();
        assert!(!super::request_actuator_shutdown(&app).await);
    }

    /// 真实进程验证：强杀确实让进程消失。
    ///
    /// 这是「强杀算停止成功、返回 Ok」的前提 —— 若进程没死却返回 Ok，调用方会带着
    /// 一个还活着的进程继续往下走（重启时端口占用、新旧进程并存），比返回 Err 更糟。
    #[tokio::test]
    async fn force_kill_ends_real_process() {
        #[cfg(windows)]
        let mut cmd = {
            let ping = std::path::Path::new(&std::env::var("WINDIR").unwrap())
                .join("System32")
                .join("PING.EXE");
            let mut c = super::hidden(ping);
            c.args(["-n", "30", "127.0.0.1"]);
            c
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = std::process::Command::new("sleep");
            c.arg("30");
            c
        };
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());

        let mut child = cmd.spawn().expect("启动测试进程");
        let pid = child.id();
        assert!(super::is_pid_alive(pid), "测试进程应已启动");

        super::force_kill(pid).expect("强杀测试子进程");

        let mut dead = false;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            // 先回收（reap）僵尸：SIGKILL 后子进程在父进程 wait 前是 zombie，
            // is_pid_alive（sysinfo）仍会把它判为「存活」，必须 try_wait 让它退出。
            let _ = child.try_wait();
            if !super::is_pid_alive(pid) {
                dead = true;
                break;
            }
        }
        let _ = child.wait();
        assert!(dead, "force_kill 后 PID {pid} 仍存活");

        // 进程确实没了 → 结论必须是「成功但未优雅」，而不是 Err
        assert!(!stop_outcome(pid, false, false, 0, None).graceful);
    }

    /// 复现：启动前校验失败（JDK 记录找不到）后，状态绝不能停在 `Starting`。
    ///
    /// 用户把便携版从 Desktop\opx 移到 d:/opx 后，旧 JRE 目录已不存在，
    /// 启动时 `find_installed` 拿到的记录指向无效目录 → java.exe 检查失败。
    /// 旧代码在写入 Starting 之后直接 `return Err`，没有回滚，导致应用永久
    /// 卡在「启动中」、所有按钮灰化，只能重启 opx 恢复。本测试钉死回滚行为。
    #[tokio::test]
    async fn start_failure_rolls_back_status_from_starting() {
        let _env_guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Noop sink：只关心状态持久化，不校验事件广播
        struct NoopSink;
        impl EventSink for NoopSink {
            fn emit(&self, _event: &str, _payload: serde_json::Value) {}
        }

        let root = std::env::temp_dir().join(format!("opx-sb-rollback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("建测试根目录");
        std::env::set_var("OPX_APP_ROOT", &root);
        // create_app 会校验源 JAR 存在并复制到 data 目录；造一个占位文件即可。
        // 真正 spawn 之前就会因 JDK 记录不存在而失败，JAR 内容不会被解析。
        let dummy_jar = root.join("dummy-source.jar");
        std::fs::write(&dummy_jar, b"placeholder").expect("写占位 JAR");

        let sb = SpringBootManager::new();
        let sw = SoftwareManager::new();
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);

        // 造一个指向不存在 JDK 记录的应用，避免真的 spawn java 进程。
        // start_app 在 find_installed 失败处返回，须把状态写回 Error/Stopped。
        let app = sb.create_app(CreateAppParams {
            jar_path: dummy_jar.to_string_lossy().to_string(),
            name: "rollback-probe".to_string(),
            jdk_installed_id: "nonexistent-jdk-id".to_string(),
            jvm_opts: vec![],
            program_args: vec![],
            profile: String::new(),
            env_vars: vec![],
            port: Some(18080),
            log_path: String::new(),
            dependencies: vec![],
            auto_start: false,
            startup_order: 0,
            auto_restart: false,
            group: None,
            jdk_type: "jdk".to_string(),
            stop_timeout_secs: 30,
            local_ip: String::new(),
            actuator_url: String::new(),
            actuator_username: String::new(),
            actuator_password: None,
        }).expect("创建测试应用");

        let result = super::start_app(&app.id, &sb, &sw, &sink).await;
        assert!(result.is_err(), "JDK 不存在时启动必须失败");

        // 核心断言：失败后状态绝不能是 Starting（否则 UI 永久卡死）
        let after = sb.find_app(&app.id).expect("应用应仍在列表中");
        assert_ne!(
            after.status,
            AppStatus::Starting,
            "启动失败后状态必须从 Starting 回滚，实际={:?}",
            after.status
        );
        assert_eq!(after.pid, None, "失败后不应残留 PID");
        assert!(
            after.last_error.as_deref().unwrap_or("").contains("JDK"),
            "失败原因应写入 last_error 供 UI 展示，实际={:?}",
            after.last_error
        );

        std::env::remove_var("OPX_APP_ROOT");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 复现：存量的「卡在 Starting 且 pid=null」应用在 list_apps 时必须自愈为 Stopped。
    ///
    /// 用户当前 apps.json 里 demo-jdk21 正是 status=Starting、pid=null。
    /// 旧兜底逻辑 `if let Some(pid)` 在 pid 为 null 时整段跳过，导致 UI 永久灰化，
    /// 不重启 opx 就无法恢复。本测试钉死自愈行为。
    #[test]
    fn list_apps_self_heals_stuck_starting_without_pid() {
        let _env_guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("opx-sb-stuck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("建测试根目录");
        std::env::set_var("OPX_APP_ROOT", &root);

        // 直接落一份「卡在 Starting、无 pid」的存量数据
        let store_dir = root.join("data").join("springboot");
        std::fs::create_dir_all(&store_dir).expect("建 store 目录");
        let json = r#"{
            "applications": [{
                "id": "stuck-1", "name": "stuck", "jar_path": "springboot/stuck/app.jar",
                "version": "1.0", "jvm_opts": [], "program_args": [], "profile": "",
                "env_vars": [], "status": "Starting", "pid": null, "port": 8080,
                "log_path": "springboot/stuck/logs/console.log", "start_time": null,
                "last_error": null, "dependencies": [], "auto_start": false,
                "startup_order": 0, "auto_restart": false, "group": null,
                "jdk_type": "jre", "stop_timeout_secs": 30, "local_ip": "",
                "jdk_installed_id": "", "spring_boot_version": null
            }],
            "groups": [], "global_env_vars": []
        }"#;
        std::fs::write(store_dir.join("apps.json"), json).expect("写存量 apps.json");

        let sb = SpringBootManager::new();
        let apps = sb.list_apps();
        assert_eq!(apps.len(), 1, "应用不应丢失");
        assert_eq!(
            apps[0].status,
            AppStatus::Stopped,
            "卡在 Starting 且无 pid 的存量应用须自愈为 Stopped，实际={:?}",
            apps[0].status
        );

        std::env::remove_var("OPX_APP_ROOT");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 复现：apps.json 缺 `jdk_installed_id` 字段时仍须能反序列化。
    ///
    /// 用户为排查手动删掉该字段。若无 `#[serde(default)]`，整个 store
    /// 反序列化失败 → load_store().unwrap_or_default() → 应用列表被清空。
    #[test]
    fn apps_json_without_jdk_installed_id_deserializes() {
        let json = r#"{
            "applications": [{
                "id": "x1", "name": "demo", "jar_path": "springboot/demo/app.jar",
                "version": "1.0", "jvm_opts": [], "program_args": [], "profile": "",
                "env_vars": [], "status": "Stopped", "pid": null, "port": 8080,
                "log_path": "springboot/demo/logs/console.log", "start_time": null,
                "last_error": null, "dependencies": [], "auto_start": false,
                "startup_order": 0, "auto_restart": false, "group": null,
                "jdk_type": "jre", "stop_timeout_secs": 30, "local_ip": "",
                "spring_boot_version": null
            }],
            "groups": [], "global_env_vars": []
        }"#;
        let store: SpringBootStore = serde_json::from_str(json)
            .expect("缺 jdk_installed_id 字段的 apps.json 仍须能反序列化");
        assert_eq!(store.applications.len(), 1, "缺字段不应清空整个应用列表");
        assert_eq!(store.applications[0].jdk_installed_id, "", "缺失字段应回退为空串");
    }

    /// 回归：存量安装把官方包多解了一层（`<ver>/jdk-<ver>/bin/java`），
    /// 解析必须能兜底找到，否则用户不重装就永远起不来。
    #[test]
    fn resolve_java_bin_finds_nested_layout() {
        let exec = if cfg!(windows) { "java.exe" } else { "java" };
        let root = std::env::temp_dir().join(format!("opx_jdk_{}", uuid::Uuid::new_v4()));

        // 正常结构：<root>/bin/java
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin").join(exec), b"x").unwrap();
        assert_eq!(
            super::resolve_java_bin(&root).unwrap(),
            root.join("bin").join(exec)
        );

        // 多一层结构：<root>/jdk-25/bin/java
        std::fs::remove_dir_all(root.join("bin")).unwrap();
        let nested = root.join("jdk-25.0.5.1+2");
        std::fs::create_dir_all(nested.join("bin")).unwrap();
        std::fs::write(nested.join("bin").join(exec), b"x").unwrap();
        assert_eq!(
            super::resolve_java_bin(&root).unwrap(),
            nested.join("bin").join(exec)
        );

        // 找不到就返回 None（让上层给出明确报错，而不是静默用错路径）
        std::fs::remove_dir_all(&nested).unwrap();
        assert!(super::resolve_java_bin(&root).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }
}
