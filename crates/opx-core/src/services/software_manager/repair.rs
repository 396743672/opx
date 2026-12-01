//! 安装目录迁移后的诊断与修复。扫描只读，应用前重新校验并备份。
use super::{providers, SoftwareManager};
use crate::models::software::{
    InstallSource, InstalledSoftware, InstalledSoftwareList, SoftwareStatus,
};
use crate::utils::{exec, paths};
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[path = "repair_config.rs"]
mod config;

#[derive(Debug, Clone, Serialize)]
pub struct InstallationRepairItem {
    pub id: String,
    pub installed_id: Option<String>,
    pub key: String,
    pub name: String,
    pub version: String,
    pub current_path: String,
    pub detected_path: Option<String>,
    pub problems: Vec<String>,
    pub changes: Vec<String>,
    pub java_version: Option<String>,
    pub repairable: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct InstallationRepairReport {
    pub root_path: String,
    pub items: Vec<InstallationRepairItem>,
    pub warnings: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct InstallationRepairResult {
    pub repaired_count: usize,
    pub backup_path: String,
    pub report: InstallationRepairReport,
}
#[derive(Serialize)]
struct FileChange {
    path: PathBuf,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}
struct RepairAction {
    id: String,
    previous_id: Option<String>,
    replacement: InstalledSoftware,
    files: Vec<FileChange>,
}
struct RepairPlan {
    report: InstallationRepairReport,
    actions: Vec<RepairAction>,
    registry: Option<Vec<u8>>,
}

impl SoftwareManager {
    pub fn scan_installation_repair(&self) -> Result<InstallationRepairReport> {
        let list = self.installed.read().unwrap().clone();
        Ok(scan_at(&paths::app_root(), &list, true)?.report)
    }
    pub fn apply_installation_repair(
        &self,
        item_ids: &[String],
    ) -> Result<InstallationRepairResult> {
        // 与安装任务登记/启动占位共用锁，避免校验后安装或启动修改同一文件。
        let tasks = self.install_tasks.lock().unwrap_or_else(|e| e.into_inner());
        if !tasks.is_empty() {
            bail!("有软件正在安装，请等待安装完成后再修复");
        }
        let mut list = self.installed.write().unwrap();
        apply_at(&paths::app_root(), &mut list, item_ids, true)
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("无法读取 {}", path.display())),
    };
    if file.metadata()?.len() > 8 * 1024 * 1024 {
        bail!("文件过大，需手动检查：{}", path.display());
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 8 * 1024 * 1024 {
        bail!("文件过大，需手动检查：{}", path.display());
    }
    Ok(Some(bytes))
}

/// 对已存在的最近祖先做 canonicalize，阻止 .. 和目录链接越过允许根目录。
fn contained_path(base: &Path, candidate: &Path) -> bool {
    if candidate.components().any(|c| c == Component::ParentDir) || !candidate.starts_with(base) {
        return false;
    }
    let Ok(base) = base.canonicalize() else {
        return false;
    };
    let mut ancestor = candidate;
    loop {
        match ancestor.symlink_metadata() {
            Ok(_) => return ancestor.canonicalize().is_ok_and(|p| p.starts_with(&base)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let Some(parent) = ancestor.parent() else {
                    return false;
                };
                ancestor = parent;
            }
            Err(_) => return false,
        }
    }
}
fn safe_component(value: &str) -> bool {
    !value.is_empty() && !value.contains(['/', '\\', ':']) && value != "." && value != ".."
}
fn install_path(root: &Path, stored: &str) -> PathBuf {
    let p = Path::new(stored);
    if p.is_absolute() {
        p.to_owned()
    } else {
        root.join("apps").join(p)
    }
}
fn portable_path(root: &Path, p: &Path) -> Option<String> {
    if !contained_path(&root.join("apps"), p) {
        return None;
    }
    Some(
        p.strip_prefix(root.join("apps"))
            .ok()?
            .to_string_lossy()
            .replace('\\', "/"),
    )
}
fn busy(sw: &InstalledSoftware) -> bool {
    matches!(
        sw.status,
        SoftwareStatus::Running
            | SoftwareStatus::Starting
            | SoftwareStatus::Stopping
            | SoftwareStatus::Initializing
    ) || sw.pid.is_some_and(super::health_check::is_process_alive)
}

// Include unregistered/external processes; an orphan record has no trustworthy status or PID.
fn running_paths() -> Vec<PathBuf> {
    let system = sysinfo::System::new_all();
    let mut paths = Vec::new();
    for process in system.processes().values() {
        if let Some(path) = process.exe().and_then(|p| p.canonicalize().ok()) {
            paths.push(path);
        }
        // Java and script-based services may execute through a runtime outside their own installation.
        for argument in process.cmd() {
            if let Some(argument) = argument.to_str() {
                let value = argument
                    .split_once('=')
                    .map_or(argument, |(_, value)| value);
                let path = Path::new(value.trim_matches('"'));
                if path.is_absolute() {
                    if let Ok(path) = path.canonicalize() {
                        paths.push(path);
                    }
                }
            }
        }
    }
    paths
}

fn installation_in_use(install: &Path, running: &[PathBuf]) -> bool {
    install
        .canonicalize()
        .is_ok_and(|install| running.iter().any(|path| path.starts_with(&install)))
}

/// 只验证已知软件的实际入口，不根据空文件夹猜测已安装状态。
fn entry_point(key: &str, root: &Path) -> Option<PathBuf> {
    let binary = match key {
        "jdk" | "jre" => "java",
        "node" => "node",
        "mysql" => "mysqld",
        "postgresql" => "postgres",
        "redis" => "redis-server",
        "nginx" => "nginx",
        "minio" => "minio",
        "rustfs" => "rustfs",
        "consul" => "consul",
        "mongodb" => "mongod",
        "influxdb" => "influxd",
        "influxdb3" => "influxdb3",
        _ => "",
    };
    if !binary.is_empty() {
        if let Some(p) = exec::resolve_bin(root, binary) {
            return Some(p);
        }
        for dir in ["src", "sbin", "objs"] {
            let p = root.join(dir).join(providers::exe_name(binary));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let relative = match key {
        "kafka" => {
            if cfg!(windows) {
                "bin/windows/kafka-server-start.bat"
            } else {
                "bin/kafka-server-start.sh"
            }
        }
        "elasticsearch" => {
            if cfg!(windows) {
                "bin/elasticsearch.bat"
            } else {
                "bin/elasticsearch"
            }
        }
        "nacos" => "target/nacos-server.jar",
        _ => return None,
    };
    if root.join(relative).is_file() {
        return Some(root.join(relative));
    }
    for e in std::fs::read_dir(root).ok()?.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) && e.path().join(relative).is_file() {
            return Some(e.path().join(relative));
        }
    }
    None
}

fn candidate_path(root: &Path, sw: &InstalledSoftware) -> Option<PathBuf> {
    let candidate = if sw.is_custom {
        let stored = sw.install_path.replace('\\', "/");
        let parts: Vec<_> = stored.split('/').collect();
        if parts.len() < 2 || parts[parts.len() - 2] != "custom" || !safe_component(parts.last()?) {
            return None;
        }
        root.join("apps/custom").join(parts.last()?)
    } else {
        if !safe_component(&sw.key) || !safe_component(&sw.version) {
            return None;
        }
        root.join("apps").join(&sw.key).join(&sw.version)
    };
    if !candidate.is_dir() || !contained_path(&root.join("apps"), &candidate) {
        return None;
    }
    // 未知/自定义软件不能仅凭同名空目录重定位。
    if sw.is_custom || entry_point(&sw.key, &candidate).is_none() {
        return None;
    }
    Some(candidate)
}

fn probe_java(bin: &Path, timeout: Duration) -> Result<String> {
    let mut command = Command::new(bin);
    command
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for env in ["JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "JDK_JAVA_OPTIONS"] {
        command.env_remove(env);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("Java 无法执行：{}", bin.display()))?;
    let (tx, rx) = std::sync::mpsc::channel();
    // 同时读取两个管道，避免某个输出管道填满后阻塞；每个最多保留 64 KiB。
    fn capture(mut pipe: impl Read + Send + 'static, tx: std::sync::mpsc::Sender<Vec<u8>>) {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.by_ref().take(65536).read_to_end(&mut bytes);
            let _ = tx.send(bytes);
        });
    }
    capture(child.stdout.take().unwrap(), tx.clone());
    capture(child.stderr.take().unwrap(), tx);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                if let Err(e) = result {
                    return Err(e.into());
                }
                bail!(
                    "Java 版本检测超时（{} 秒）：{}",
                    timeout.as_secs(),
                    bin.display()
                );
            }
        }
    };
    let mut bytes = Vec::new();
    for _ in 0..2 {
        if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(200)) {
            bytes.extend(chunk);
        }
    }
    if !status.success() {
        bail!("Java 版本检测失败（退出状态 {status}）：{}", bin.display());
    }
    let output = String::from_utf8_lossy(&bytes);
    output
        .lines()
        .find(|l| l.contains("version") && !l.trim().is_empty())
        .map(|l| l.chars().take(240).collect())
        .ok_or_else(|| anyhow!("未获得可识别的 Java 版本：{}", bin.display()))
}

fn record_item(
    root: &Path,
    registry: &Option<Vec<u8>>,
    original: Option<&InstalledSoftware>,
    mut sw: InstalledSoftware,
    probe: bool,
    running: &[PathBuf],
    plan: &mut RepairPlan,
) -> Result<()> {
    let mut item = InstallationRepairItem {
        id: String::new(),
        installed_id: original.map(|s| s.id.clone()),
        key: sw.key.clone(),
        name: sw.name.clone(),
        version: sw.version.clone(),
        current_path: original.map(|s| s.install_path.clone()).unwrap_or_default(),
        detected_path: None,
        problems: vec![],
        changes: vec![],
        java_version: None,
        repairable: false,
    };
    let mut actual = install_path(root, &sw.install_path);
    let mut stale_directory = false;
    let existing_entry =
        actual.is_dir() && (sw.is_custom || entry_point(&sw.key, &actual).is_some());
    if !existing_entry {
        if actual.exists() {
            stale_directory = true;
        } else {
            item.problems.push("安装记录指向的目录不存在".into());
        }
        if let Some(found) = candidate_path(root, &sw) {
            if found != actual {
                actual = found;
            } else {
                item.problems
                    .push("软件目录没有可识别的程序入口，可能未完整迁移".into());
                item.id = format!("missing:{}", sw.id);
                plan.report.items.push(item);
                return Ok(());
            }
        } else {
            item.problems.push(
                if stale_directory {
                    "原目录仍存在，但未找到可确认的软件程序入口"
                } else {
                    "当前 apps 目录没有找到可确认的对应安装，请检查软件文件是否一起迁移"
                }
                .into(),
            );
            item.id = format!("missing:{}", sw.id);
            plan.report.items.push(item);
            return Ok(());
        }
        if stale_directory {
            item.problems
                .push("记录路径下没有有效程序入口，已在当前 apps 目录找到对应安装".into());
        }
    }
    item.detected_path = Some(actual.display().to_string());
    let owned = portable_path(root, &actual);
    if let Some(relative) = &owned {
        if sw.install_path != *relative {
            sw.install_path = relative.clone();
            item.changes
                .push(format!("安装路径改为相对路径：{relative}"));
        }
    }
    let binary = if sw.is_custom {
        None
    } else {
        entry_point(&sw.key, &actual)
    };
    if !sw.is_custom && binary.is_none() {
        item.problems
            .push("安装目录存在，但没有找到该软件的程序入口，可能未完整迁移".into());
    }
    if matches!(sw.key.as_str(), "jdk" | "jre") {
        if let Some(bin) = &binary {
            // 扫描不补执行位，也不修改二进制；权限问题明确交给用户处理。
            if probe {
                match probe_java(bin, Duration::from_secs(3)) {
                    Ok(version) => item.java_version = Some(version),
                    Err(e) => item.problems.push(e.to_string()),
                }
            }
        }
    }
    let original_record = original.unwrap_or(&sw).clone();
    let mut files = Vec::new();
    if owned.is_some() && !sw.is_custom && binary.is_some() {
        match config::inspect(
            root,
            &original_record,
            &mut sw,
            &actual,
            &mut item.problems,
            &mut item.changes,
        ) {
            Ok(found) => files = found,
            Err(e) => {
                item.problems
                    .push(format!("配置读取失败，保留原文件：{e:#}"));
                item.changes.clear();
                if let Some(original) = original {
                    sw = original.clone();
                }
            }
        }
    }
    if original.is_none() {
        item.problems.push("磁盘上存在软件，但缺少安装记录；原安装 ID 和未保存的参数无法从目录推断，恢复后需重新检查应用关联".into());
        item.changes
            .insert(0, "根据已识别的软件目录恢复安装记录，不自动启动软件".into());
    }
    if original.is_some_and(busy) || installation_in_use(&actual, running) {
        if !item.changes.is_empty() {
            item.problems
                .push("软件正在运行或启停中，请停止后重新扫描再修复".into());
        }
        item.changes.clear();
        files.clear();
    }
    if !item.changes.is_empty() {
        let mut digest = Sha256::new();
        digest.update(root.to_string_lossy().as_bytes());
        digest.update(serde_json::to_vec(registry)?);
        let mut signature = serde_json::to_value(&sw)?;
        // Windows 目录修改时间可能延迟落盘；恢复记录的展示时间不参与变更校验。
        if original.is_none() {
            signature.as_object_mut().unwrap().remove("install_time");
        }
        digest.update(serde_json::to_vec(&signature)?);
        digest.update(serde_json::to_vec(&files)?);
        if let Some(bin) = &binary {
            if let Ok(meta) = bin.metadata() {
                digest.update(meta.len().to_le_bytes());
                digest.update(format!("{:?}", meta.modified()).as_bytes());
            }
        }
        item.id = format!("{:x}", digest.finalize());
        item.repairable = true;
        plan.actions.push(RepairAction {
            id: item.id.clone(),
            previous_id: original.map(|s| s.id.clone()),
            replacement: sw,
            files,
        });
    } else {
        item.id = format!("check:{}", sw.id);
    }
    plan.report.items.push(item);
    Ok(())
}

fn scan_at(root: &Path, list: &InstalledSoftwareList, probe: bool) -> Result<RepairPlan> {
    let mut plan = RepairPlan {
        report: InstallationRepairReport {
            root_path: root.display().to_string(),
            items: vec![],
            warnings: vec![],
        },
        actions: vec![],
        registry: None,
    };
    let registry = read_optional(&root.join("config/installed.json"))?;
    if let Some(bytes) = &registry {
        match serde_json::from_slice::<InstalledSoftwareList>(bytes) {
            Ok(disk) if serde_json::to_value(&disk)? != serde_json::to_value(list)? => {
                bail!("安装记录文件与当前内存记录不同，请重新启动 OPX 后再检查，避免覆盖其他修改");
            }
            Err(_) => plan.report.warnings.push("installed.json 无法解析；执行修复前会保留原文件备份，目录扫描无法还原全部原始参数和关联".into()),
            _ => {}
        }
    }
    let running = running_paths();
    let mut referenced = HashSet::new();
    for sw in &list.software {
        referenced.insert(install_path(root, &sw.install_path).canonicalize().ok());
        // 同 key/version 在当前根下的候选已归属现有记录，不能再次登记成新 ID。
        if let Some(candidate) = candidate_path(root, sw) {
            referenced.insert(candidate.canonicalize().ok());
        }
        record_item(
            root,
            &registry,
            Some(sw),
            sw.clone(),
            probe,
            &running,
            &mut plan,
        )?;
    }
    let apps = root.join("apps");
    for provider in providers::all_providers() {
        let dir = apps.join(provider.key());
        if !dir.is_dir() || !contained_path(&apps, &dir) {
            continue;
        }
        let mut versions: Vec<_> = std::fs::read_dir(&dir)?.collect::<std::io::Result<Vec<_>>>()?;
        versions.sort_by_key(|e| e.file_name());
        for e in versions {
            let version = e.file_name().to_string_lossy().to_string();
            if !e.file_type()?.is_dir()
                || !safe_component(&version)
                || [".bak", ".tmp", ".partial", ".installing"]
                    .iter()
                    .any(|s| version.ends_with(s))
                || referenced.contains(&e.path().canonicalize().ok())
                || !contained_path(&apps, &e.path())
                || entry_point(provider.key(), &e.path()).is_none()
            {
                continue;
            }
            let entry = provider.catalog_entry();
            let relative = format!("{}/{}", provider.key(), version);
            let hash = Sha256::digest(relative.as_bytes());
            let id = uuid::Uuid::from_bytes(hash[..16].try_into().unwrap()).to_string();
            if list.software.iter().any(|s| s.id == id) {
                continue;
            }
            let config = config::recovered_config(provider.key(), &e.path());
            let install_time: chrono::DateTime<chrono::Local> = e
                .metadata()?
                .modified()
                .unwrap_or(std::time::UNIX_EPOCH)
                .into();
            let sw = InstalledSoftware {
                id,
                key: provider.key().into(),
                name: entry.name,
                version,
                install_path: relative,
                install_time: install_time.naive_local(),
                status: SoftwareStatus::Stopped,
                port: config
                    .get("port")
                    .and_then(Value::as_u64)
                    .filter(|p| *p <= u16::MAX as u64)
                    .unwrap_or(0) as u16,
                config,
                is_custom: false,
                auto_start_on_app_start: false,
                startup_order: 0,
                source: InstallSource::Custom {
                    archive_name: "recovered-from-disk".into(),
                },
                pid: None,
                last_started_at: None,
                last_stopped_at: None,
                last_error: None,
                custom_start_command: None,
                icon: entry.icon,
                category: Some(entry.category),
                depends_on: vec![],
                auto_restart: false,
            };
            record_item(root, &registry, None, sw, probe, &running, &mut plan)?;
        }
    }
    plan.registry = registry;
    check_references(root, list, &mut plan.report);
    Ok(plan)
}

fn check_references(
    root: &Path,
    list: &InstalledSoftwareList,
    report: &mut InstallationRepairReport,
) {
    let ids: HashSet<_> = list.software.iter().map(|s| s.id.as_str()).collect();
    for sw in &list.software {
        for dependency in &sw.depends_on {
            if !ids.contains(dependency.as_str()) {
                report.warnings.push(format!(
                    "{} 引用的依赖记录不存在：{}，请重新选择依赖",
                    sw.name, dependency
                ));
            }
        }
        if let Some(id) = sw
            .config
            .get("jdk")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            if !list
                .software
                .iter()
                .any(|s| s.id == id && matches!(s.key.as_str(), "jdk" | "jre"))
            {
                report.warnings.push(format!(
                    "{} 关联的 JDK/JRE 记录不存在，请重新选择运行时",
                    sw.name
                ));
            }
        }
    }
    let app_store = root.join("data/springboot/apps.json");
    match read_optional(&app_store) {
        Ok(Some(bytes)) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(store) => if let Some(apps) = store.get("applications").and_then(Value::as_array) {
                for app in apps {
                    let id = app.get("jdk_installed_id").and_then(Value::as_str).unwrap_or("");
                    if !list.software.iter().any(|s| s.id == id && matches!(s.key.as_str(), "jdk" | "jre")) {
                        report.warnings.push(format!("Spring Boot 应用 {} 的 JDK/JRE 关联失效，请编辑应用重新选择；修复不会自动改绑其他 Java 版本",
                            app.get("name").and_then(Value::as_str).unwrap_or("未命名")));
                    }
                }
            },
            Err(_) => report.warnings.push("Spring Boot 应用记录无法解析，请检查 data/springboot/apps.json；安装修复不会覆盖此文件".into()),
        },
        Err(e) => report.warnings.push(format!("无法检查 Spring Boot 应用关联：{e:#}")),
        _ => {}
    }
    if let Ok(Some(bytes)) = read_optional(&root.join("settings.json")) {
        if let Ok(settings) = serde_json::from_slice::<Value>(&bytes) {
            if let Some(id) = settings.get("jre_default_id").and_then(Value::as_str) {
                if !ids.contains(id) {
                    report
                        .warnings
                        .push("默认 JRE 关联的安装记录不存在，请在运行时管理中重新选择".into());
                }
            }
        }
    }
}

fn apply_at(
    root: &Path,
    list: &mut InstalledSoftwareList,
    ids: &[String],
    probe: bool,
) -> Result<InstallationRepairResult> {
    if ids.is_empty() {
        bail!("请先选择需要修复的项目");
    }
    let selected: HashSet<_> = ids.iter().cloned().collect();
    if selected.len() != ids.len() {
        bail!("修复项目重复，请重新扫描");
    }
    let plan = scan_at(root, list, probe)?;
    apply_plan_at(root, list, ids, probe, plan)
}

fn apply_plan_at(
    root: &Path,
    list: &mut InstalledSoftwareList,
    ids: &[String],
    probe: bool,
    plan: RepairPlan,
) -> Result<InstallationRepairResult> {
    let selected: HashSet<_> = ids.iter().cloned().collect();
    let actions: Vec<_> = plan
        .actions
        .into_iter()
        .filter(|a| selected.contains(&a.id))
        .collect();
    if actions.len() != ids.len() {
        bail!("扫描后安装记录或文件已变化，请重新扫描后再修复；本次未修改文件");
    }
    let running = running_paths();
    for action in &actions {
        if action
            .previous_id
            .as_ref()
            .and_then(|id| list.software.iter().find(|sw| &sw.id == id))
            .is_some_and(busy)
            || installation_in_use(
                &install_path(root, &action.replacement.install_path),
                &running,
            )
        {
            bail!("软件已开始运行，请停止后重新扫描；本次未修改文件");
        }
    }
    let mut next = list.clone();
    let mut changes = Vec::new();
    for action in actions {
        if let Some(id) = &action.previous_id {
            let sw = next
                .software
                .iter_mut()
                .find(|s| &s.id == id)
                .ok_or_else(|| anyhow!("安装记录已变化，请重新扫描"))?;
            *sw = action.replacement;
        } else {
            next.software.push(action.replacement);
        }
        changes.extend(action.files);
    }
    let registry_path = root.join("config/installed.json");
    changes.push(FileChange {
        before: plan.registry,
        path: registry_path,
        after: serde_json::to_vec_pretty(&next)?,
    });
    let backup = commit_changes(root, &changes, atomic_write)?;
    *list = next;
    let report = match scan_at(root, list, probe) {
        Ok(plan) => plan.report,
        Err(e) => InstallationRepairReport {
            root_path: root.display().to_string(),
            items: vec![],
            warnings: vec![format!("修复已完成，但重新检查失败：{e:#}")],
        },
    };
    Ok(InstallationRepairResult {
        repaired_count: ids.len(),
        backup_path: backup.display().to_string(),
        report,
    })
}

fn commit_changes(
    root: &Path,
    changes: &[FileChange],
    mut write: impl FnMut(&Path, &[u8]) -> Result<()>,
) -> Result<PathBuf> {
    let mut seen = HashSet::new();
    for file in changes {
        if !contained_path(root, &file.path) {
            bail!("拒绝修改当前 OPX 目录之外的文件：{}", file.path.display());
        }
        if !seen.insert(&file.path) {
            bail!(
                "多个修复项目涉及同一文件，请分批处理：{}",
                file.path.display()
            );
        }
        if read_optional(&file.path)? != file.before {
            bail!("文件已变化，请重新扫描：{}", file.path.display());
        }
    }
    let backup = root.join("config/repair-backups").join(format!(
        "{}-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        uuid::Uuid::new_v4()
    ));
    if !contained_path(root, &backup) {
        bail!("备份路径超出当前 OPX 目录");
    }
    std::fs::create_dir_all(&backup)?;
    let mut manifest = Vec::new();
    // 所有备份成功后才开始变更。未存在的文件在 manifest 标记，回滚时删除新建文件。
    for file in changes {
        let relative = file.path.strip_prefix(root)?;
        manifest.push(serde_json::json!({ "path": relative.to_string_lossy(), "existed": file.before.is_some() }));
        if let Some(bytes) = &file.before {
            let p = backup.join(relative);
            std::fs::create_dir_all(p.parent().unwrap())?;
            let permissions = file.path.metadata().ok().map(|m| m.permissions());
            atomic_write_with_permissions(&p, bytes, permissions.as_ref(), false)?;
        }
    }
    atomic_write(
        &backup.join("manifest.json"),
        &serde_json::to_vec_pretty(&manifest)?,
    )?;
    for (index, file) in changes.iter().enumerate() {
        // 备份期间也可能被外部编辑，紧贴写入再次验证，避免覆盖外部修改。
        let result = (|| {
            if !contained_path(root, &file.path) || read_optional(&file.path)? != file.before {
                bail!("文件已变化：{}", file.path.display());
            }
            std::fs::create_dir_all(file.path.parent().unwrap())?;
            write(&file.path, &file.after)
        })();
        if let Err(error) = result {
            let mut rollback_errors = Vec::new();
            // 当前文件采用原子替换，失败时原文件未被截断；只恢复已经成功写入的文件。
            for done in changes[..index].iter().rev() {
                let restored = if let Some(bytes) = &done.before {
                    atomic_write(&done.path, bytes)
                } else {
                    std::fs::remove_file(&done.path).map_err(anyhow::Error::from)
                };
                if let Err(e) = restored {
                    rollback_errors.push(format!("{}: {e}", done.path.display()));
                }
            }
            if rollback_errors.is_empty() {
                bail!(
                    "修复失败，已回滚本次变更：{error:#}；原文件备份：{}",
                    backup.display()
                );
            }
            bail!(
                "修复失败：{error:#}；部分文件回滚失败：{}；请从备份恢复：{}",
                rollback_errors.join("；"),
                backup.display()
            );
        }
    }
    Ok(backup)
}

fn atomic_write(path: &Path, content: &[u8]) -> Result<()> {
    let is_registry = path.file_name().is_some_and(|n| n == "installed.json")
        && path
            .parent()
            .is_some_and(|p| p.file_name().is_some_and(|n| n == "config"));
    atomic_write_with_permissions(path, content, None, is_registry)
}

fn atomic_write_with_permissions(
    path: &Path,
    content: &[u8],
    permissions: Option<&std::fs::Permissions>,
    restrict_registry: bool,
) -> Result<()> {
    let parent = path.parent().ok_or_else(|| anyhow!("文件没有父目录"))?;
    let temp = parent.join(format!(".opx-repair-{}.tmp", uuid::Uuid::new_v4()));
    let old_permissions = path.metadata().ok().map(|m| m.permissions());
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        f.write_all(content)?;
        f.sync_all()?;
        drop(f);
        if let Some(permissions) = permissions {
            std::fs::set_permissions(&temp, permissions.clone())?;
        } else if let Some(permissions) = &old_permissions {
            std::fs::set_permissions(&temp, permissions.clone())?;
        } else if restrict_registry {
            paths::restrict_file_permissions(&temp);
        }
        #[cfg(windows)]
        if let Some(permissions) = &old_permissions {
            if permissions.readonly() {
                let mut writable = permissions.clone();
                writable.set_readonly(false);
                std::fs::set_permissions(path, writable)?;
            }
        }
        std::fs::rename(&temp, path)?;
        Ok::<_, anyhow::Error>(())
    })();
    if result.is_err() {
        #[cfg(windows)]
        if let Ok(metadata) = temp.metadata() {
            let mut permissions = metadata.permissions();
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(&temp, permissions);
        }
        let _ = std::fs::remove_file(&temp);
        #[cfg(windows)]
        if let Some(permissions) = old_permissions {
            let _ = std::fs::set_permissions(path, permissions);
        }
    }
    result
}

#[cfg(test)]
#[path = "repair_tests.rs"]
mod tests;
