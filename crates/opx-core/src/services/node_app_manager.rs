use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;

use crate::models::node_app::{
    CreateNodeAppParams, NodeApp, NodeAppStatus, UpdateNodeAppParams,
};
use crate::services::app_directory;
use crate::services::software_manager::health_check;
use crate::services::software_manager::lifecycle;
use crate::utils::paths;
use crate::utils::process::hidden;

pub struct NodeAppManager {
    inner: Mutex<NodeAppManagerInner>,
}

struct NodeAppManagerInner {
    apps: Vec<NodeApp>,
    data_path: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    fn manager(root: &Path, running: bool) -> NodeAppManager {
        let app = from_value(json!({
            "id": "id", "name": "before", "entry_path": "node-apps/before/before.js",
            "status": if running { "running" } else { "stopped" },
            "auto_restart": true, "pid": u32::MAX - 1
        })).unwrap();
        let dir = root.join("node-apps/before");
        fs::create_dir_all(dir.join("logs")).unwrap();
        fs::write(dir.join("before.js"), "original").unwrap();
        fs::write(dir.join("logs/console.log"), "old log").unwrap();
        NodeAppManager { inner: Mutex::new(NodeAppManagerInner {
            apps: vec![app], data_path: root.join("node-apps.json"),
        }) }
    }

    /// 回归（整机还原）：node-apps.json 被还原包替换后，reload 必须换成磁盘快照；
    /// 坏文件保留旧内存，绝不能把应用列表抹空。
    #[test]
    fn reload_swaps_apps_and_keeps_old_on_corrupt_file() {
        let root = tempfile::tempdir().unwrap();
        let m = manager(root.path(), false); // 旧内存：id = "before"
        let path = root.path().join("node-apps.json");
        let fresh = from_value::<NodeApp>(json!({
            "id": "fresh", "name": "restored", "entry_path": "node-apps/restored/restored.js",
            "status": "stopped", "auto_restart": true, "pid": null
        })).unwrap();
        fs::write(&path, serde_json::to_string(&vec![fresh]).unwrap()).unwrap();

        m.reload().unwrap();
        let got = m.list();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "fresh");

        fs::write(&path, b"not json").unwrap();
        assert!(m.reload().is_err());
        assert_eq!(m.list()[0].id, "fresh", "reload 失败必须保留旧内存");
    }

    #[test]
    fn list_preserves_watchdog_state_without_writing() {
        let root = tempfile::tempdir().unwrap();
        let m = manager(root.path(), true);
        assert_eq!(m.list()[0].status, NodeAppStatus::Running);
        assert_eq!(m.snapshot()[0].status, NodeAppStatus::Running);
        assert!(!root.path().join("node-apps.json").exists());
    }

    #[test]
    fn rename_moves_script_and_log_and_persists_paths() {
        let root = tempfile::tempdir().unwrap();
        let m = manager(root.path(), false);
        let app = m.update("id", from_value(json!({"name":"after"})).unwrap()).unwrap();
        assert_eq!(app.entry_path, "node-apps/after/after.js");
        assert_eq!(fs::read_to_string(root.path().join(&app.entry_path)).unwrap(), "original");
        assert_eq!(fs::read_to_string(root.path().join(&app.log_path)).unwrap(), "old log");
        assert!(!root.path().join("node-apps/before").exists());
        let saved = NodeAppManager::read_apps(&root.path().join("node-apps.json"));
        assert_eq!(saved[0].entry_path, app.entry_path);
    }

    #[test]
    fn failed_rename_preserves_files_and_state() {
        let root = tempfile::tempdir().unwrap();
        let m = manager(root.path(), false);
        let dest = root.path().join("node-apps/occupied");
        fs::create_dir(&dest).unwrap();
        let update = |name: &str| m.update("id", from_value(json!({"name":name})).unwrap());
        assert!(update("occupied").is_err());
        fs::create_dir(root.path().join("node-apps.json")).unwrap();
        assert!(update("after").is_err());
        assert_eq!(m.get("id").unwrap().name, "before");
        assert_eq!(fs::read_to_string(root.path().join("node-apps/before/before.js")).unwrap(), "original");
        assert!(!root.path().join("node-apps/after").exists());
    }

    /// 回归（H-1）：回滚某一步失败时，其余步骤仍必须执行。
    /// 场景：删除新入口失败（Windows 被杀软/索引占用很常见）时，原始入口必须从 .bak 还原、
    /// 目录必须改回原名，并在失败列表里写明保留路径。
    #[test]
    fn rollback_keeps_going_after_a_failed_step() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("node-apps");
        let from = base.join("before");
        let to = base.join("after");
        fs::create_dir_all(&to).unwrap();
        let original = to.join("before.js");
        let backup = to.join(".old.bak");
        fs::write(&backup, "original").unwrap();
        // 新入口用同名目录占位：remove_file 在 Unix/Windows 都必然失败。
        let target = to.join("after.js");
        fs::create_dir(&target).unwrap();

        let failures = rollback_entry(true, true, true, &target, &backup, &original, &to, &from);
        assert_eq!(failures.len(), 1, "只有删除新入口这一步应失败: {failures:?}");
        assert!(failures[0].contains(&target.display().to_string()));
        // 原始入口已从 .bak 还原，并随目录改回原名一起回到 node-apps/before/before.js
        assert_eq!(fs::read_to_string(from.join("before.js")).unwrap(), "original");
        assert!(!backup.exists());
        assert!(from.is_dir(), "应用目录必须改回原名");
        assert!(!to.exists());
    }

    /// 回归（P0）：入口复制走 NamedTempFile 的已打开句柄，不二次打开同一路径。
    /// 复制完成后入口内容正确，且目录内不残留临时文件，换名后仍保持可覆盖（0644/非只读）。
    #[test]
    fn replace_entry_keeps_uploaded_entry_and_leaves_no_temp_files() {
        let root = tempfile::tempdir().unwrap();
        let m = manager(root.path(), false);
        let upload = root.path().join("uploaded.js");
        fs::write(&upload, "new entry").unwrap();
        let mut params: UpdateNodeAppParams = from_value(json!({"name": "before"})).unwrap();
        params.entry_path = Some(upload.to_string_lossy().into_owned());
        let app = m.update("id", params).unwrap();
        let entry = root.path().join(&app.entry_path);
        assert_eq!(fs::read_to_string(&entry).unwrap(), "new entry");
        let names: Vec<String> = fs::read_dir(entry.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".bak")), "备份应已清理: {names:?}");
        assert_eq!(names.iter().filter(|n| n.ends_with(".js")).count(), 1);
        // 入口文件必须可覆盖（下一次换包要能写进去），Unix 上即非 0600 的只读态
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&entry).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o644, "入口应被归一为 0644");
        }
    }
}

/// 回滚 `replace_entry` 已做的文件操作：删新入口 → 还原原始入口 → 目录改回原名。
///
/// 每一步独立捕获错误并继续尝试，返回未能完成的步骤（含保留路径），由调用方合并进错误信息。
/// 不在中途 `?` 返回：任一步失败就短路会让后面两步都不执行，原始入口滞留在 `.bak` /
/// 目录停在改名后的位置，内存与清单却仍指旧路径，Node 应用直接起不来。
fn rollback_entry(
    installed: bool,
    moved: bool,
    renamed: bool,
    target: &Path,
    backup: &Path,
    original: &Path,
    to: &Path,
    from: &Path,
) -> Vec<String> {
    let mut failures = Vec::new();
    if installed {
        if let Err(e) = fs::remove_file(target) {
            failures.push(format!(
                "删除新入口 {} 失败: {e}（请手工删除，否则入口文件与新清单不一致）",
                target.display()
            ));
        }
    }
    if moved {
        if let Err(e) = fs::rename(backup, original) {
            failures.push(format!(
                "还原原始入口 {} 失败: {e}（原始入口保留在 {}，请手工改回）",
                original.display(),
                backup.display()
            ));
        }
    }
    if renamed {
        if let Err(e) = fs::rename(to, from) {
            failures.push(format!(
                "应用目录改回 {} 失败: {e}（目录当前为 {}）",
                from.display(),
                to.display()
            ));
        }
    }
    failures
}

impl NodeAppManager {
    pub fn new() -> Self {
        let data_path = paths::data_dir().join("node-apps.json");
        let apps = Self::read_apps(&data_path);
        Self {
            inner: Mutex::new(NodeAppManagerInner { apps, data_path }),
        }
    }

    fn read_apps(data_path: &Path) -> Vec<NodeApp> {
        // new() 的启动兜底语义：坏文件/不可读一律当空列表，不阻断启动。
        // reload() 不能用这个兜底——还原后坏文件必须保留旧内存，见 read_apps_checked。
        Self::read_apps_checked(data_path).unwrap_or_default()
    }

    /// 严格版读取：坏文件返回 Err，供 `reload` 区分「读失败」与「文件不存在」。
    /// 文件不存在视为空清单（与 `new()` 一致），不算失败。
    fn read_apps_checked(data_path: &Path) -> anyhow::Result<Vec<NodeApp>> {
        if !data_path.exists() {
            return Ok(Vec::new());
        }
        let content = fs::read_to_string(data_path)
            .map_err(|e| anyhow::anyhow!("读取 {} 失败: {e}", data_path.display()))?;
        serde_json::from_str(&content)
            .map_err(|e| anyhow::anyhow!("解析 {} 失败: {e}", data_path.display()))
    }

    /// 整机还原后从磁盘重建 Node 应用内存快照。
    ///
    /// 失败语义：读取/解析失败时保留旧内存并返回 Err（不 panic、不清空）。
    /// `data_path` 构造后不变，先取路径再重新加锁不会带来竞态。
    pub fn reload(&self) -> anyhow::Result<()> {
        let path = self.inner.lock().unwrap_or_else(|e| e.into_inner()).data_path.clone();
        let apps = Self::read_apps_checked(&path)?; // Err → 旧内存原样保留
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.apps = apps;
        Ok(())
    }

    fn save(&self) -> Result<(), String> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::persist(&inner.data_path, &inner.apps).map_err(|e| format!("写入失败: {e}"))
    }

    fn persist(path: &Path, apps: &[NodeApp]) -> anyhow::Result<()> {
        paths::write_config_atomic(path, &serde_json::to_vec_pretty(apps)?)?;
        Ok(())
    }

    fn extension(path: &Path) -> Result<String, String> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match ext.as_str() {
            "js" | "cjs" | "mjs" | "ts" => Ok(ext),
            _ => Err("仅支持 .js / .mjs / .cjs / .ts 入口文件".into()),
        }
    }

    fn directory(inner: &NodeAppManagerInner, idx: usize) -> Result<PathBuf, String> {
        let root = inner.data_path.parent().ok_or("应用清单路径无效")?;
        app_directory::exclusive(
            root,
            "node-apps",
            &inner.apps[idx].entry_path,
            inner
                .apps
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != idx)
                .map(|(_, a)| a.entry_path.as_str()),
        )
        .map_err(|e| e.to_string())
    }

    pub fn list(&self) -> Vec<NodeApp> {
        // 意外退出由看门狗统一处理。列表轮询不得抢先修改 Running 状态。
        self.snapshot()
    }

    pub fn get(&self, id: &str) -> Option<NodeApp> {
        // 返回相对路径（前端展示用；启动/读取时由调用方解析为绝对）
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).apps.iter().find(|a| a.id == id).cloned()
    }

    pub fn create(&self, payload: CreateNodeAppParams) -> Result<NodeApp, String> {
        let name = app_directory::name(&payload.name).map_err(|e| e.to_string())?;
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner
            .apps
            .iter()
            .any(|a| app_directory::same_name(&a.name, &name))
        {
            return Err("应用名称已存在，请更换名称".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let ext = Self::extension(Path::new(&payload.entry_path))?;
        let base = inner
            .data_path
            .parent()
            .ok_or("应用清单路径无效")?
            .join("node-apps");
        let dir = app_directory::allocate(&base, &id).map_err(|e| e.to_string())?;
        let target = dir.path().join(format!("app.{ext}"));
        fs::write(
            dir.path().join("package.json"),
            b"{ \"type\": \"commonjs\" }\n",
        )
        .map_err(|e| e.to_string())?;
        fs::copy(&payload.entry_path, &target).map_err(|e| format!("复制入口文件失败: {e}"))?;
        paths::relax_file_permissions(&target);
        let entry_rel = format!("node-apps/{id}/app.{ext}");
        let log_path = format!("node-apps/{id}/logs/console.log");
        let app = NodeApp {
            id,
            name,
            entry_path: entry_rel,
            node_installed_id: payload.node_installed_id,
            args: payload.args,
            env_vars: payload.env_vars,
            auto_start: payload.auto_start,
            startup_order: payload.startup_order,
            auto_restart: payload.auto_restart,
            status: NodeAppStatus::Stopped,
            pid: None,
            last_error: None,
            log_path,
        };
        let mut next = inner.apps.clone();
        next.push(app.clone());
        Self::persist(&inner.data_path, &next).map_err(|e| format!("写入失败: {e}"))?;
        let _ = dir.keep();
        inner.apps = next;
        Ok(app)
    }

    pub fn update(&self, id: &str, params: UpdateNodeAppParams) -> Result<NodeApp, String> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let idx = inner
            .apps
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| "未找到应用".to_string())?;
        // 名称唯一校验（在取得可变借用前，避免借用冲突）
        let mut rename_to: Option<String> = None;
        if let Some(v) = params.name {
            let nn = app_directory::name(&v).map_err(|e| e.to_string())?;
            if nn != inner.apps[idx].name {
                let conflict = inner
                    .apps
                    .iter()
                    .enumerate()
                    .any(|(i, x)| i != idx && app_directory::same_name(&x.name, &nn));
                if conflict {
                    return Err("应用名称已存在，请更换名称".to_string());
                }
                rename_to = Some(nn);
            }
        }
        if inner.apps[idx].status == NodeAppStatus::Running {
            return Err("运行中的应用不可修改配置".to_string());
        }

        let mut app = inner.apps[idx].clone();
        let upload = params.entry_path.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if rename_to.is_some() || upload.is_some() {
            let dir = Self::directory(&inner, idx)?;
            let legacy = dir.file_name().and_then(|s| s.to_str()) != Some(app.id.as_str());
            let ext = Self::extension(Path::new(upload.unwrap_or(&app.entry_path)))?;
            if let Some(nn) = rename_to { app.name = nn; }
            if legacy {
                app.entry_path = format!("node-apps/{0}/{0}.{ext}", app.name);
                app.log_path = format!("node-apps/{}/logs/console.log", app.name);
            } else {
                app.entry_path = format!("node-apps/{}/app.{ext}", app.id);
            }
        }
        if let Some(v) = params.node_installed_id {
            app.node_installed_id = v;
        }
        if let Some(v) = params.args {
            app.args = v;
        }
        if let Some(v) = params.env_vars {
            app.env_vars = v;
        }
        if let Some(v) = params.auto_start {
            app.auto_start = v;
        }
        if let Some(v) = params.startup_order {
            app.startup_order = v;
        }
        if let Some(v) = params.auto_restart {
            app.auto_restart = v;
        }
        let mut next = inner.apps.clone();
        next[idx] = app.clone();
        let commit = || Self::persist(&inner.data_path, &next);
        let old = &inner.apps[idx];
        if old.entry_path != app.entry_path || upload.is_some() {
            let root = inner.data_path.parent().ok_or("应用清单路径无效")?;
            Self::replace_entry(root, old, &app, upload, commit).map_err(|e| e.to_string())?;
        } else {
            commit().map_err(|e| e.to_string())?;
        }
        inner.apps = next;
        Ok(app)
    }

    /// 先准备入口，再移动目录（保留日志和依赖）。清单写入失败时回退文件操作。
    fn replace_entry(
        root: &Path,
        old: &NodeApp,
        app: &NodeApp,
        upload: Option<&str>,
        commit: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let base = root.join("node-apps");
        let old_entry = root.join(&old.entry_path);
        let target = root.join(&app.entry_path);
        let from = old_entry.parent().ok_or_else(|| anyhow::anyhow!("原应用目录无效"))?;
        let to = target.parent().ok_or_else(|| anyhow::anyhow!("目标应用目录无效"))?;
        let renamed = from != to;
        if renamed && to.try_exists()? {
            // 先确认源目录在，才能区分「目标已存在」与「源目录缺失」；
            // 直接 canonicalize()? 会因源不存在报 io 错误，掩盖真正的冲突原因。
            anyhow::ensure!(
                from.try_exists()? && from.canonicalize()? == to.canonicalize()?,
                "目标应用目录已存在: {}",
                to.display()
            );
        }
        let source = upload.map(PathBuf::from).unwrap_or_else(|| root.join(&old.entry_path));
        let mut staged = tempfile::NamedTempFile::new_in(&base)?;
        // 写已打开的句柄：Windows 下 NamedTempFile 是独占句柄，fs::copy(_, staged.path())
        // 会以第二句柄重开同一路径 → Sharing Violation（os error 32）。
        {
            let mut input = fs::File::open(&source)
                .map_err(|e| anyhow::anyhow!("打开入口文件失败 {}: {e}", source.display()))?;
            std::io::copy(&mut input, staged.as_file_mut())
                .map_err(|e| anyhow::anyhow!("复制入口文件失败: {e}"))?;
        }
        // 入口是部署产物，需可读可覆盖（Unix 0644 / Windows 清只读）。
        // 走句柄而不是路径：独占句柄期间按路径设置属性会被拒绝且静默失败。
        paths::relax_handle_permissions(staged.as_file());
        if renamed {
            fs::rename(&from, &to)?;
        }
        let original = to.join(old_entry.file_name().unwrap());
        let backup = to.join(format!(".{}.bak", uuid::Uuid::new_v4()));
        let mut moved = false;
        let mut installed = false;
        let result = (|| {
            if original.try_exists()? {
                fs::rename(&original, &backup)?;
                moved = true;
            }
            staged.persist_noclobber(&target)?;
            installed = true;
            commit()
        })();
        if let Err(error) = result {
            // 回滚逐步尝试、互不短路：Windows 上删除/改名常被索引或杀软占用，
            // 若第一步失败就 `?` 返回，后面的还原全部跳过 → 入口滞留在 .bak、
            // 目录已改名、内存与清单仍指旧路径，应用彻底起不来。
            let failures = rollback_entry(installed, moved, renamed, &target, &backup, &original, &to, &from);
            if failures.is_empty() {
                return Err(error);
            }
            anyhow::bail!("{error:#}；回滚未完成：{}", failures.join("；"));
        }
        if moved {
            if let Err(e) = fs::remove_file(&backup) {
                tracing::warn!(path = %backup.display(), error = %e, "入口替换成功，旧入口备份清理失败");
            }
        }
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Result<bool, String> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let idx = inner
            .apps
            .iter()
            .position(|a| a.id == id)
            .ok_or("未找到应用")?;
        if inner.apps[idx].status == NodeAppStatus::Running {
            return Err("运行中的应用不可删除".into());
        }
        let dir = Self::directory(&inner, idx)?;
        let mut next = inner.apps.clone();
        next.remove(idx);
        Self::persist(&inner.data_path, &next).map_err(|e| format!("写入失败: {e}"))?;
        inner.apps = next;
        if dir.exists() {
            fs::remove_dir_all(dir).map_err(|e| format!("记录已删除，运行目录清理失败: {e}"))?;
        }
        Ok(true)
    }

    /// 用指定 node.exe 启动应用（stdout/stderr 重定向到 <app_data>/node-logs/<id>.log）
    pub fn start(&self, app_id: &str, node_exe: &Path) -> Result<(), String> {
        let app = self.get(app_id).ok_or_else(|| "未找到应用".to_string())?;
        let entry = paths::resolve_data_path(&app.entry_path);
        if !entry.exists() {
            return Err(format!("入口文件不存在: {}", app.entry_path));
        }
        if !node_exe.exists() {
            return Err("未找到已安装的 Node.js 运行时".to_string());
        }
        if let Some(pid) = app.pid {
            if health_check::is_process_alive(pid) {
                return Err("应用已在运行".to_string());
            }
        }

        let mut cmd = hidden(node_exe);
        cmd.arg(&entry);
        for a in &app.args {
            cmd.arg(a);
        }
        if let Some(cwd) = entry.parent() {
            cmd.current_dir(cwd);
        }
        for (k, v) in &app.env_vars {
            cmd.env(k, v);
        }
        let log_rel = if app.log_path.is_empty() {
            format!("node-apps/{}/logs/console.log", app.name)
        } else { app.log_path.clone() };
        let log_path = paths::resolve_data_path(&log_rel);
        if let Some(parent) = log_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let file = fs::File::create(&log_path).map_err(|e| format!("创建日志失败: {}", e))?;
        cmd.stdout(Stdio::from(file.try_clone().map_err(|e| format!("日志: {}", e))?))
            .stderr(Stdio::from(file));

        let child = cmd.spawn().map_err(|e| format!("启动失败: {}", e))?;
        let pid = child.id();

        // 最小就绪探测：Node 应用无端口字段，无法做端口级探活；
        // 这里在短暂等待后复核 pid 是否仍存活，捕获入口语法错/依赖缺失导致的秒退，
        // 避免状态被虚高成 Running（此前 spawn 后立即置 Running）。
        std::thread::sleep(std::time::Duration::from_millis(1200));
        if !health_check::is_process_alive(pid) {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(a) = inner.apps.iter_mut().find(|a| a.id == app_id) {
                a.pid = Some(pid);
                a.status = NodeAppStatus::Error;
                a.last_error = Some("进程启动后退出（检查入口文件与依赖）".to_string());
                a.log_path = log_rel;
            }
            drop(inner);
            let _ = self.save();
            return Err("Node 应用启动后退出，请检查入口文件与依赖".to_string());
        }

        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = inner.apps.iter_mut().find(|a| a.id == app_id) {
            a.pid = Some(pid);
            a.status = NodeAppStatus::Running;
            a.last_error = None;
            a.log_path = log_rel;
        }
        drop(inner);
        let _ = self.save();
        Ok(())
    }

    pub fn stop(&self, app_id: &str) -> Result<(), String> {
        let app = self.get(app_id).ok_or_else(|| "未找到应用".to_string())?;
        // 先置 Stopping（进程随后可能死亡），避免看门狗把「已死但状态仍 Running」
        // 误判为意外退出而重新拉起用户主动停止的应用（与 software/springboot 一致）
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(a) = inner.apps.iter_mut().find(|a| a.id == app_id) {
                a.status = NodeAppStatus::Stopping;
            }
        }
        if let Some(pid) = app.pid {
            if health_check::is_process_alive(pid) {
                lifecycle::stop_one(pid);
            }
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = inner.apps.iter_mut().find(|a| a.id == app_id) {
            a.pid = None;
            a.status = NodeAppStatus::Stopped;
        }
        drop(inner);
        let _ = self.save();
        Ok(())
    }

    /// 只读快照：不改状态、不落盘（供看门狗判定意外退出）
    pub fn snapshot(&self) -> Vec<NodeApp> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).apps.clone()
    }

    /// 写回状态/pid/错误并落盘（看门狗复位或放弃时使用）
    pub fn set_status(
        &self,
        app_id: &str,
        status: NodeAppStatus,
        pid: Option<u32>,
        error: Option<String>,
    ) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let a = inner
            .apps
            .iter_mut()
            .find(|a| a.id == app_id)
            .ok_or_else(|| format!("未找到 Node 应用: {}", app_id))?;
        a.status = status;
        a.pid = pid;
        a.last_error = error;
        let apps = inner.apps.clone();
        if let Some(parent) = inner.data_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(content) = serde_json::to_string_pretty(&apps) {
            let _ = fs::write(&inner.data_path, content);
        }
        Ok(())
    }

    /// 返回 auto_start 的应用（按 startup_order 升序），供启动编排协调器聚合
    pub fn auto_start_list(&self) -> Vec<NodeApp> {
        let apps = self.inner.lock().unwrap_or_else(|e| e.into_inner()).apps.clone();
        let mut pick: Vec<NodeApp> = apps.into_iter().filter(|a| a.auto_start).collect();
        pick.sort_by_key(|a| a.startup_order);
        pick
    }

    /// 应用启动时按 order 拉起 auto_start 的应用（node_exe 由命令层解析已装 Node）
    pub fn auto_start_all(&self, node_exe: &Path) {
        let apps = self.inner.lock().unwrap_or_else(|e| e.into_inner()).apps.clone();
        let mut pick: Vec<NodeApp> = apps.into_iter().filter(|a| a.auto_start).collect();
        pick.sort_by_key(|a| a.startup_order);
        for a in pick {
            if a.status != NodeAppStatus::Running {
                let _ = self.start(&a.id, node_exe);
            }
        }
    }
}
