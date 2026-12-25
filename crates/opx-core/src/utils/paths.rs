use std::fs;
use std::path::{Path, PathBuf};

/// 应用根目录 = `OPX_APP_ROOT` 环境变量（若设）> exe 所在目录 > cwd。
///
/// 服务化部署（systemd，安装引导设计 §6）：deb/rpm 把二进制装到 `/usr/bin/opx`，
/// 便携布局会把 `apps/`、`settings.json` 等可变数据写进 exe 同级——即系统目录
/// `/usr/bin`（FHS 违例且升级丢失）。systemd 单元以 `Environment=OPX_APP_ROOT=
/// /var/lib/opx` 显式指定数据根；任何 shell 亦可借此覆盖便携目录。
pub fn app_root() -> PathBuf {
    resolve_app_root(
        std::env::var("OPX_APP_ROOT").ok(),
        std::env::current_exe().ok(),
        std::env::current_dir().ok(),
        xdg_data_home(),
    )
}

/// XDG 用户数据根（Unix GUI 回退用）：`$XDG_DATA_HOME` 或 `$HOME/.local/share`。
#[cfg(unix)]
fn xdg_data_home() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(d));
    }
    std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(|h| PathBuf::from(h).join(".local/share"))
}

#[cfg(not(unix))]
fn xdg_data_home() -> Option<PathBuf> {
    None
}

/// Unix 上包管理器安装前缀：exe 位于这些目录时，exe 同级目录不可写也不应写
/// （FHS 规定 /usr 归包管理器），数据必须回退用户 XDG 目录。
/// Windows 无此概念（恒 false）；/opt 等便携解压区不在列表（保留便携语义）。
#[cfg(unix)]
fn is_system_bin_dir(dir: &Path) -> bool {
    matches!(
        dir.to_str(),
        Some("/usr/bin") | Some("/bin") | Some("/sbin") | Some("/usr/sbin") | Some("/usr/local/bin")
    )
}

#[cfg(not(unix))]
fn is_system_bin_dir(_dir: &Path) -> bool {
    false
}

/// 纯逻辑拆出便于单测（env 为 Some 但空白时视为未设）。
fn resolve_app_root(
    env: Option<String>,
    exe: Option<PathBuf>,
    cwd: Option<PathBuf>,
    xdg_data: Option<PathBuf>,
) -> PathBuf {
    if let Some(root) = env.filter(|s| !s.trim().is_empty()) {
        return PathBuf::from(root);
    }
    if let Some(exe) = exe {
        if let Some(parent) = exe.parent() {
            if is_system_bin_dir(parent) {
                if let Some(xdg) = xdg_data {
                    return xdg.join("opx");
                }
            }
            return parent.to_path_buf();
        }
    }
    if let Some(cwd) = cwd {
        return cwd;
    }
    PathBuf::from(".")
}

/// settings.json 路径（exe 同级）。父目录即 app_root，确保存在。
pub fn settings_path() -> PathBuf {
    let root = app_root();
    let _ = fs::create_dir_all(&root);
    root.join("settings.json")
}

/// 通用：在 root 下解析子目录名，自动创建。
/// name 为空时使用 fallback 兜底。
fn ensure_dir(root: &Path, name: &str, fallback: &str) -> PathBuf {
    let n = if name.trim().is_empty() { fallback } else { name };
    let p = root.join(n);
    let _ = fs::create_dir_all(&p);
    p
}

/// 用户安装的软件目录：<app_root>/apps
pub fn apps_dir() -> PathBuf {
    ensure_dir(&app_root(), "apps", "apps")
}

/// 用户软件配置目录：<app_root>/config
pub fn config_dir() -> PathBuf {
    ensure_dir(&app_root(), "config", "config")
}

/// OPX 运行数据目录：<app_root>/data
pub fn data_dir() -> PathBuf {
    ensure_dir(&app_root(), "data", "data")
}

/// 临时目录：<app_root>/tmp
pub fn tmp_dir() -> PathBuf {
    ensure_dir(&app_root(), "tmp", "tmp")
}

/// 缓存目录：<app_root>/cache
/// 持久保留下载的压缩包，避免相同版本重复下载
pub fn cache_dir() -> PathBuf {
    ensure_dir(&app_root(), "cache", "cache")
}

/// 日志目录：<app_root>/logs
pub fn logs_dir() -> PathBuf {
    ensure_dir(&app_root(), "logs", "logs")
}

/// 解析内置资源文件路径，跨平台兼容。
/// Windows 上 resource_dir() 返回 exe 目录，资源实际在 resources/ 子目录下；
/// macOS 上 resource_dir() 返回 .app/Contents/Resources/，资源直接在其下；
/// Linux 上路径形如 /usr/lib/<exe>/，资源在其中的 resources/ 或根目录。
/// 该函数尝试多个候选路径，返回第一个存在的。
pub fn resolve_builtin_resource(resource_dir: &Path, rel: &str) -> Option<PathBuf> {
    // 候选 1: resource_dir/resources/{rel}（Windows 打包后 + dev 模式）
    let p1 = resource_dir.join("resources").join(rel);
    if p1.exists() {
        return Some(p1);
    }
    // 候选 2: resource_dir/{rel}（macOS / Linux / 旧式布局）
    let p2 = resource_dir.join(rel);
    if p2.exists() {
        return Some(p2);
    }
    None
}

/// 解析软件安装路径：若为相对路径则拼接 apps_dir()，否则直接返回（兼容旧版绝对路径）。
/// 存储时存 `{key}/{version}` 或 `custom/{name}`，运行时解析为完整路径。
pub fn resolve_install_path(rel_or_abs: &str) -> PathBuf {
    let p = Path::new(rel_or_abs);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        apps_dir().join(p)
    }
}

/// 解析应用数据路径：若为相对路径则拼接 data_dir()，否则直接返回。
/// 用于 SpringBoot 的 jar_path/log_path 等数据目录下的路径。
pub fn resolve_data_path(rel_or_abs: &str) -> PathBuf {
    let p = Path::new(rel_or_abs);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        data_dir().join(p)
    }
}

/// 便携版标记文件名。CI 打便携 zip 时与 `opx.exe` 一同放入；
/// 解压即用的便携布局以此为「未经安装器安装」的权威信号。
pub const PORTABLE_MARKER: &str = "portable.mode";

/// 是否为便携版（解压即用、未经安装器安装）。
///
/// 便携版**不能**走应用内更新：Tauri updater 只能交付安装器型产物（NSIS/MSI），
/// 便携 `opx.exe` 不会被原位替换，反而会在 `%LOCALAPPDATA%\opx` 装出第二份副本，
/// 用户数据（`apps/`、`config/`、`data/`）不随迁——即「更新后已装软件丢失」的根因。
/// 调用方（应用内更新器）应据此阻断更新并引导手动下载便携包。
///
/// 判定优先级（命中即定）：
/// 1. `app_root()/portable.mode` 存在 → 便携（CI 便携 zip 内置标记，最可靠）
/// 2. 同目录 `uninstall.exe` 存在 → 非便携（NSIS 安装器落点特征）
/// 3. exe 位于已知安装目录（`%LOCALAPPDATA%\opx` / `%PROGRAMFILES%\opx`）→ 非便携
/// 4. 其余（含历史便携版：无标记、无卸载程序、非安装目录）→ 便携
///
/// 说明：
/// - 仅 Windows 有便携分发（CI 只对 windows 打 portable zip）；Linux/macOS 恒为非便携。
/// - 开发/调试构建默认按「已安装」处理（保证应用内更新流程可验证）；仅当显式设置
///   `OPX_APP_ROOT`（测试 / 运维覆盖）时才走真实便携判定。
pub fn is_portable() -> bool {
    #[cfg(windows)]
    {
        // dev 默认视为「已安装」以便验证应用内更新；设了 OPX_APP_ROOT（测试/运维）则走真实判定。
        if cfg!(debug_assertions) && std::env::var_os("OPX_APP_ROOT").is_none() {
            return false;
        }
        resolve_portable(
            app_root().join(PORTABLE_MARKER).exists(),
            has_installer_evidence(),
        )
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 纯判定逻辑（拆出便于单测）：标记优先，其次看安装痕迹。
#[cfg_attr(not(windows), allow(dead_code))]
fn resolve_portable(marker_exists: bool, installer_evidence: bool) -> bool {
    if marker_exists {
        return true;
    }
    !installer_evidence
}

/// Windows 安装痕迹探测（非 Windows 无安装器概念，恒 false）。
///
/// **不查 NSIS 注册表键**：注册表键由安装器写入、与具体 exe 解耦——便携版与安装版可共存，
/// 同机存在安装记录不代表「当前运行的是安装版」。查注册表会把手动解压的便携版误判为已安装
/// （更新不被拦截、复现丢数据）。改用与「当前 exe 同目录」强绑定的信号：
/// `uninstall.exe`（NSIS 落点必有）与已知安装目录位置。
#[cfg(windows)]
fn has_installer_evidence() -> bool {
    app_root().join("uninstall.exe").exists() || is_in_known_install_dir(&app_root())
}

/// exe 是否位于 NSIS 安装器默认落点：`%LOCALAPPDATA%\opx`（perUser）或
/// `%PROGRAMFILES%\opx`、`%PROGRAMFILES(X86)%\opx`（perMachine）。命中即视为已安装版。
#[cfg(windows)]
fn is_in_known_install_dir(root: &Path) -> bool {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(p).join("opx"));
    }
    if let Ok(p) = std::env::var("PROGRAMFILES") {
        candidates.push(PathBuf::from(p).join("opx"));
    }
    if let Ok(p) = std::env::var("PROGRAMFILES(X86)") {
        candidates.push(PathBuf::from(p).join("opx"));
    }
    candidates
        .iter()
        .any(|base| root == base || root.starts_with(base))
}

/// 落盘敏感文件后收紧权限，缓解「权限不当可被读」（P2-6 明文凭据持久化）。
///
/// - Unix/macOS：设为 `0600`（仅 owner 可读写，group/other 无任何权限）。
/// - Windows：best-effort 设为只读位。NTFS 默认 ACL 已限制其他用户读取，
///   真正的 owner-only ACL 需调用 Windows API，留待跨平台（P2-1）统一处理。
///
/// 失败不致命，仅静默忽略——权限收紧是加固项，不应阻断主流程。
pub fn restrict_file_permissions(path: &Path) {
    let _ = restrict_file_permissions_inner(path);
}

#[cfg(unix)]
fn restrict_file_permissions_inner(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o600);
    fs::set_permissions(path, perms)
}

#[cfg(windows)]
fn restrict_file_permissions_inner(path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_READONLY,
    };
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // best-effort：保留其他属性位，仅置只读位（防误改）。
    // 真正 owner-only ACL（防同用户读）需 windows-sys DACL，留待 P2-1 跨平台统一处理。
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    let target = if attrs == u32::MAX {
        FILE_ATTRIBUTE_READONLY
    } else {
        attrs | FILE_ATTRIBUTE_READONLY
    };
    let _ = unsafe { SetFileAttributesW(wide.as_ptr(), target) };
    Ok(())
}

/// 放开**部署产物**的权限，让「同机其他进程可读、可覆盖」。
///
/// 与 [`restrict_file_permissions`] 相反，用于上传/部署产生的非敏感文件
/// （上传的 jar、Node 入口 js、站点静态文件）。两个必须做放开的原因：
///
/// 1. **可覆盖**：`std::fs::copy` 会把源文件的权限位带到目标文件。上传暂存用的是
///    [`write_file_restricted`]（Unix 0600 / Windows 只读位），若不做归一，
///    `app.jar` 会继承只读位 → 下次「换包」覆盖时直接 `Permission denied`。
/// 2. **可读取**：站点静态文件由 nginx worker（往往不是 opx 的运行用户）读取，
///    0600 会让浏览器端拿到 403。
///
/// 失败静默：权限是加固项，不应阻断部署主流程。
pub fn relax_file_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }
    #[cfg(windows)]
    clear_readonly_if_windows(path);
    #[cfg(not(any(unix, windows)))]
    let _ = path;
}

/// 写敏感文件并「落盘即收紧权限」，且**支持重写**（修复 P2-6 只读位阻断覆盖写）。
///
/// 顺序（关键）：
/// 1. 写前清除只读位（仅 Windows 需要；NTFS 只读属性会让 `std::fs::write` 覆盖既有文件失败）。
/// 2. 写入内容。
/// 3. 收紧权限（Unix 0600 / Windows 只读位）。
///
/// 这样首次写入与重启重写走同一落点，避免 P2-6 的只读位把 `installed.json`、
/// influxdb3 `admin-token.json` 等**会被反复重写**的文件锁死为不可写。
pub fn write_file_restricted<C: AsRef<[u8]>>(path: &Path, content: C) -> std::io::Result<()> {
    clear_readonly_if_windows(path);
    std::fs::write(path, content)?;
    restrict_file_permissions(path);
    Ok(())
}

/// 放开**已打开文件句柄**的权限（Unix 0644 / Windows 清只读）。
///
/// 与 [`relax_file_permissions`] 语义一致，但作用在句柄上而不是路径上：Windows 下
/// `tempfile::NamedTempFile` 持有独占句柄（`share_mode(0)`），按**路径**再设置属性会被
/// 共享冲突拒绝（`relax_file_permissions` 是静默失败，等于没放开），换包覆盖时仍继承只读位。
pub fn relax_handle_permissions(file: &std::fs::File) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o644));
    }
    #[cfg(windows)]
    {
        if let Ok(meta) = file.metadata() {
            let mut perms = meta.permissions();
            perms.set_readonly(false);
            let _ = file.set_permissions(perms);
        }
    }
    #[cfg(not(any(unix, windows)))]
    let _ = file;
}

/// 原子替换**敏感文件**：清只读位（Windows）→ `persist` 改名覆盖 → 落盘即收紧。
///
/// 与 [`write_file_restricted`] 同一套权限约定（Unix 0600 / Windows 只读位），区别是
/// 用「同目录临时文件 + rename」保证原子性，因此写入方必须先把内容写进 `candidate`。
///
/// 顺序保证：**任何退出路径都会收紧**。`persist` 失败时目标仍是旧内容，权限被原样
/// 恢复，不会留下「已放开却未收紧」的权限窗口。
pub fn persist_file_restricted(
    candidate: tempfile::NamedTempFile,
    dest: &Path,
) -> std::io::Result<()> {
    clear_readonly_if_windows(dest);
    let result = candidate.persist(dest).map(|_| ());
    restrict_file_permissions(dest);
    result.map_err(|e| e.error)
}

/// 普通配置用同目录临时文件提交；不解除用户设置的只读保护。
pub fn write_config_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    if fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// 原子替换配置类文件，**保留目标原有的只读保护状态**（仅 Windows 有该属性）。
///
/// 顺序：记录目标只读位 → 清除（NTFS 只读属性会让 rename 覆盖被拒）→ `persist`
/// → 原来只读就恢复只读。Unix 下覆盖只受目录写权限约束，本函数**不改动任何权限位**，
/// 调用方（如 nginx 配置）自己设的模式原样保留。
pub fn persist_keeping_readonly(
    candidate: tempfile::NamedTempFile,
    dest: &Path,
) -> std::io::Result<()> {
    #[cfg(windows)]
    let was_readonly = fs::metadata(dest).is_ok_and(|m| m.permissions().readonly());
    clear_readonly_if_windows(dest);
    let result = candidate.persist(dest).map(|_| ());
    #[cfg(windows)]
    if was_readonly {
        restrict_file_permissions(dest);
    }
    result.map_err(|e| e.error)
}

#[cfg(windows)]
fn clear_readonly_if_windows(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_READONLY,
    };
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    // 仅当文件已存在且带只读位时才清除；文件不存在（首次创建）时 GetFileAttributesW 返回 MAX，跳过。
    if attrs != u32::MAX && attrs & FILE_ATTRIBUTE_READONLY != 0 {
        let _ = unsafe { SetFileAttributesW(wide.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY) };
    }
}

#[cfg(not(windows))]
fn clear_readonly_if_windows(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn app_root_prefers_env_over_exe_dir() {
        // OPX_APP_ROOT 优先（服务化部署，安装引导设计 §6）
        let root = resolve_app_root(
            Some("/var/lib/opx".into()),
            Some(PathBuf::from("/usr/bin/opx")),
            Some(PathBuf::from("/tmp")),
            None,
        );
        assert_eq!(root, PathBuf::from("/var/lib/opx"));
        // 空白 env 视为未设 → 回落 exe 同级（非系统前缀 /opt 保留便携语义）
        let root = resolve_app_root(
            Some("   ".into()),
            Some(PathBuf::from("/opt/opx/bin/opx")),
            Some(PathBuf::from("/tmp")),
            None,
        );
        assert_eq!(root, PathBuf::from("/opt/opx/bin"));
        // 无 env → exe 同级（便携布局原行为）
        let root = resolve_app_root(None, Some(PathBuf::from("/opt/opx/bin/opx")), None, None);
        assert_eq!(root, PathBuf::from("/opt/opx/bin"));
        // exe 缺失 → cwd 兜底
        let root = resolve_app_root(None, None, Some(PathBuf::from("/tmp")), None);
        assert_eq!(root, PathBuf::from("/tmp"));
        // 全缺 → "."
        assert_eq!(resolve_app_root(None, None, None, None), PathBuf::from("."));
    }

    /// Unix 上 exe 位于包管理器前缀（/usr/bin 等）时，数据回退 XDG 用户目录，
    /// 不再把可变数据写进 /usr/bin（FHS 违例且普通用户不可写 → 日志初始化 panic）。
    #[cfg(unix)]
    #[test]
    fn app_root_falls_back_to_xdg_for_system_installed_binary() {
        let xdg = Some(PathBuf::from("/home/u/.local/share"));
        let root = resolve_app_root(
            None,
            Some(PathBuf::from("/usr/bin/opx")),
            Some(PathBuf::from("/tmp")),
            xdg.clone(),
        );
        assert_eq!(root, PathBuf::from("/home/u/.local/share/opx"));
        // 其余系统前缀同样回退
        for bin in ["/bin/x", "/usr/local/bin/x", "/usr/sbin/x", "/sbin/x"] {
            let root = resolve_app_root(
                None,
                Some(PathBuf::from(bin)),
                Some(PathBuf::from("/tmp")),
                xdg.clone(),
            );
            assert_eq!(root, PathBuf::from("/home/u/.local/share/opx"), "bin={bin}");
        }
        // 拿不到 XDG/HOME（None）时维持旧行为兜底，不至于无根可用
        let root = resolve_app_root(
            None,
            Some(PathBuf::from("/usr/bin/opx")),
            Some(PathBuf::from("/tmp")),
            None,
        );
        assert_eq!(root, PathBuf::from("/usr/bin"));
    }

    #[test]
    fn resolve_portable_marker_takes_priority() {
        // 有 portable.mode 标记 → 便携（即使同机存在安装记录，也可能是便携/安装双份并存，
        // 以「当前运行的这一份」为准）
        assert!(resolve_portable(true, true));
        assert!(resolve_portable(true, false));
    }

    #[test]
    fn resolve_portable_falls_back_to_installer_evidence() {
        // 无标记：有安装痕迹 → 安装版（应用内更新可用）；无任何痕迹 → 便携。
        // 后者覆盖「历史便携版」：旧 zip 无标记、也从未经安装器注册。
        assert!(!resolve_portable(false, true));
        assert!(resolve_portable(false, false));
    }

    /// 仅 Windows：`is_portable()` 在非 Windows 上按设计恒 false（Linux 走 deb/系统安装，
    /// 无便携版概念），在 Linux 跑该断言必然失败——CI 只在 Linux 构建，故此前未暴露。
    #[cfg(windows)]
    #[test]
    fn is_portable_detection_end_to_end() {
        // 端到端覆盖真实场景（需绕过 dev 默认「已安装」守卫：设 OPX_APP_ROOT 即走真实判定）。
        // 场景一：手动解压的便携版（无标记、无 uninstall.exe、不在安装目录）→ 便携。
        let portable = std::env::temp_dir().join(format!("opx-probe-portable-{}", std::process::id()));
        let _ = fs::create_dir_all(&portable);
        std::env::set_var("OPX_APP_ROOT", &portable);
        assert!(!portable.join(PORTABLE_MARKER).exists());
        assert!(!portable.join("uninstall.exe").exists());
        assert!(is_portable(), "手动解压便携版应判便携，否则更新不拦截会复现丢数据");
        std::env::remove_var("OPX_APP_ROOT");
        let _ = fs::remove_dir_all(&portable);

        // 场景二：NSIS 安装版（同目录带 uninstall.exe）→ 非便携，应用内更新可用。
        let installed = std::env::temp_dir().join(format!("opx-probe-installed-{}", std::process::id()));
        let _ = fs::create_dir_all(&installed);
        let _ = fs::File::create(installed.join("uninstall.exe")).unwrap();
        std::env::set_var("OPX_APP_ROOT", &installed);
        assert!(!is_portable(), "带 uninstall.exe 应判为已安装版");
        std::env::remove_var("OPX_APP_ROOT");
        let _ = fs::remove_dir_all(&installed);
    }

    #[test]
    fn restrict_file_permissions_tightens_access() {
        let dir = std::env::temp_dir().join(format!("opx-perm-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let p = dir.join("secret.txt");
        {
            let mut f = fs::File::create(&p).unwrap();
            f.write_all(b"secret").unwrap();
        }
        // 先放宽，确保测试前是宽松权限
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perm = fs::metadata(&p).unwrap().permissions();
            perm.set_mode(0o644);
            fs::set_permissions(&p, perm).unwrap();
        }
        restrict_file_permissions(&p);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "group/other 不应有任何权限");
        }
        #[cfg(windows)]
        {
            assert!(
                fs::metadata(&p).unwrap().permissions().readonly(),
                "Windows 上应设为只读"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_file_restricted_allows_rewrite() {
        // 复现 P2-6 只读位阻断重写：首次写后收紧权限，第二次写（如 influxdb3 每次启动重写 token）应成功。
        let dir = std::env::temp_dir().join(format!("opx-perm-rewrite-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let p = dir.join("secret.txt");
        write_file_restricted(&p, b"first").unwrap();
        // 第二次写入不应因只读位失败（Windows 上无 clear_readonly 会 ACCESS_DENIED）。
        write_file_restricted(&p, b"second").unwrap();
        let content = fs::read_to_string(&p).unwrap();
        assert_eq!(content, "second");
        // 权限仍被收紧
        #[cfg(windows)]
        assert!(
            fs::metadata(&p).unwrap().permissions().readonly(),
            "重写后应为只读"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
