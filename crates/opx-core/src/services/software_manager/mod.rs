//! 软件管理服务 —— **本体模块**（阶段 3 批次 3A2 迁入`opx-core`）。
//!
//! 原在壳层 `opx::services::software_manager`。本模块零 tauri 依赖，供两个壳共用。
//!
//! ## 🚨 拆分搬迁：同名模块两个 crate 各有一份
//!
//! 壳层 `opx::services::software_manager` **仍保留**：
//! - `mod.rs` —— 只声明尚未下沉的子模块（`installer` / `backup` /
//!   `backup_scheduler` / `config_editor` / `log_watcher`）与本模块的 `pub use` 重导出；
//! - `lifecycle.rs` —— 仅含 [`lifecycle`] 的三段死代码（见该文件头注释）。
//!
//! Rust 允许两个 crate 有同名模块，**编译器不会报错**，路径写错会静默用错实现。
//! 故壳层一律用全路径 `crate::services::software_manager::X` 访问本模块。

pub mod audit;
pub mod audit_log;
pub mod backup;
pub mod backup_scheduler;
pub mod catalog;
pub mod config_editor;
pub mod health_check;
mod install_progress;
pub mod installer;
pub mod lifecycle;
pub mod log_viewer;
pub mod netutils;
pub mod process_monitor;
pub mod providers;
pub mod repair;
pub mod start_stop;
pub mod uninstall_guard;
mod version_change;
pub use version_change::VersionChange;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, RwLock};

use anyhow::Result;
use chrono::{Local, NaiveDateTime};

use crate::models::settings::AppSettings;
use crate::models::software::{Catalog, InstalledSoftware, InstalledSoftwareList, SoftwareStatus};
use crate::utils::paths;
// 注：原先此处有 `use crate::services::software_manager::catalog;`，3A2 起
// `catalog` 已作为本文件的 `pub mod catalog;` 直接声明，同作用域内 `catalog::X`
// 天然可解析，该 import 变成同模块重复定义（E0255），故删除。

/// 测试专用：串行化「真实 spawn 子进程」的测试。
///
/// `process_monitor::sample_processes` 会把**后代进程**的 WorkingSet 累加进父采样，
/// 因此任何并发测试的瞬时子进程都会污染它（典型：内存聚合测试的两次采样之间，
/// 别的测试 spawn 的 cmd.exe 被回收 → 采样反而变小 → 断言偶发失败）。
/// 凡在测试中真实 spawn 子进程的用例，开头都取一次本锁。
///
/// 可见性：**原为 `pub(crate)`**，批次 3A2 拆分搬迁时改为 `pub`。
///
/// 变更依据：搬迁时预估「壳层 `health_check` 的测试仍要取这把锁」故提为 `pub`；
/// **事后 grep 证实该预估不成立**——3 个使用点
/// （`health_check.rs:140` / `lifecycle.rs:860` / `process_monitor.rs:164`）
/// 已随文件一起迁入 core，壳层 `grep -rn PROCESS_SPAWN_TEST_LOCK src-tauri/` 为空。
///
/// 结论：3A2 拆分后壳层已无调用方；**保留 `pub` 而非退回 `pub(crate)`**，
/// 因 `#[cfg(test)]` 下该 static 仅测试期编译进本 crate、不进发布产物，
/// 无实际代价，且可避免后续搬迁再次放宽可见性。
#[cfg(test)]
pub static PROCESS_SPAWN_TEST_LOCK: Mutex<()> = Mutex::new(());

/// 进行中的安装任务状态（用于查重和未来取消）
pub struct InstallTaskState {
    pub key: String,
    pub version: String,
    pub created_at: chrono::DateTime<Local>,
}

pub struct SoftwareManager {
    catalog: RwLock<Catalog>,
    installed: RwLock<InstalledSoftwareList>,
    install_tasks: Mutex<HashMap<String, InstallTaskState>>,
    install_progress: Mutex<install_progress::InstallProgress>,
}

/// 启动对账：纠正跨启动残留的状态。
///
/// - `Running` + pid 存活 → **保留**（强杀场景子进程仍在跑，收养：监控/停止照常可用）。
///   ponytail: 只查 pid 存在，不校验进程名——pid 被复用且恰好存活时误收养，概率极低，
///   表现为停止失败，重试即可。
/// - `Running` + pid 已死 / `Starting/Stopping/Initializing`（瞬态不该跨启动存活）→
///   重置 Stopped 并清 pid。
/// - Stopped/Error/Unknown 不动。
///
/// 返回是否有修改（调用方据此落盘，保持内存与 installed.json 一致）。
fn reconcile_stale_statuses(list: &mut InstalledSoftwareList) -> bool {
    let mut changed = false;
    for s in &mut list.software {
        // 仅按 pid 判存活会漏掉「进程僵死但端口已 drop」的情形。
        // 对声明了端口（port>0）的实例，额外交叉校验端口是否仍被监听：
        // pid 存活却无监听 → 端口监听丢失 → 视为非健康（Error），避免状态虚高成 Running。
        let alive = s
            .pid
            .map(|p| health_check::is_process_alive(p))
            .unwrap_or(false);
        let reset = match s.status {
            SoftwareStatus::Running => {
                // pid 已死，或（声明端口却无监听）任一成立即视为失活
                !alive || (s.port > 0 && health_check::is_port_free(s.port))
            }
            SoftwareStatus::Starting | SoftwareStatus::Stopping | SoftwareStatus::Initializing => {
                true
            }
            _ => false,
        };
        if reset {
            // 端口丢失但进程仍在 → Error（僵死）；其余瞬态/pid 死亡 → Stopped
            if s.status == SoftwareStatus::Running && alive && s.port > 0 && health_check::is_port_free(s.port)
            {
                s.status = SoftwareStatus::Error;
            } else {
                s.status = SoftwareStatus::Stopped;
            }
            s.pid = None;
            changed = true;
        }
    }
    changed
}

impl SoftwareManager {
    pub fn new() -> Self {
        let builtin = catalog::build_builtin_catalog();
        let installed = Self::load_installed_list().unwrap_or_default();
        Self {
            catalog: RwLock::new(builtin),
            installed: RwLock::new(installed),
            install_tasks: Mutex::new(HashMap::new()),
            install_progress: Default::default(),
        }
    }

    pub fn get_catalog(&self) -> Catalog {
        self.catalog.read().unwrap().clone()
    }

    /// 用新的 catalog 替换内部 catalog（远程合并后调用）
    pub fn set_catalog(&self, catalog: Catalog) {
        *self.catalog.write().unwrap() = catalog;
    }

    /// 把某软件动态拉取的远程版本合并进 catalog（内置版本优先、去重）。
    /// 安装时 install_software 从 catalog 查版本，故网络版本必须先写回 catalog。
    pub fn merge_entry_versions(
        &self,
        key: &str,
        remote_versions: Vec<crate::models::software::CatalogVersion>,
    ) {
        let mut catalog = self.catalog.write().unwrap();
        if let Some(entry) = catalog.entries.iter_mut().find(|e| e.key == key) {
            let builtin = std::mem::take(&mut entry.versions);
            entry.versions = catalog::merge_versions(builtin, Some(remote_versions));
        }
    }

    /// 获取已安装软件列表（返回 install_path 为相对路径，供前端显示）
    pub fn get_installed(&self) -> Vec<InstalledSoftware> {
        self.installed.read().unwrap().software.clone()
    }

    pub fn is_installed(&self, key: &str, version: &str) -> bool {
        let installed = self.installed.read().unwrap();
        installed
            .software
            .iter()
            .any(|s| s.key == key && s.version == version)
    }

    pub fn is_installing(&self, key: &str, version: &str) -> bool {
        let tasks = self.install_tasks.lock().unwrap_or_else(|e| e.into_inner());
        tasks.values().any(|t| t.key == key && t.version == version)
    }

    /// 卸载已安装软件：删除安装目录 + 从 installed.json 移除记录 + 若是默认 JRE 则清除
    /// 返回被移除的 InstalledSoftware（供命令层用），找不到返回 Err
    pub fn remove_installed(&self, installed_id: &str) -> Result<InstalledSoftware> {
        let removed;
        {
            let mut installed = self.installed.write().unwrap();
            let pos = installed
                .software
                .iter()
                .position(|s| s.id == installed_id)
                .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
            let source = &installed.software[pos];
            if self.is_installing(&source.key, &source.version) {
                anyhow::bail!("版本切换中，暂时无法卸载");
            }
            let mut next = installed.clone();
            removed = next.software.remove(pos);
            Self::save_installed_list(&next)?;
            *installed = next;
        } // 写锁在此释放

        // 删除安装目录（锁已释放）
        let install_path = paths::resolve_install_path(&removed.install_path);
        if install_path.exists() {
            if let Err(e) = std::fs::remove_dir_all(&install_path) {
                eprintln!(
                    "[software] 清理安装目录失败 {}: {}",
                    install_path.display(),
                    e
                );
                // 不阻断卸载流程——记录已从 installed.json 移除，目录残留可手动清理
            }
        }

        // 若是默认 JRE，清除 jre_default_id
        if removed.key == "jre" {
            if let Some(default_id) = self.get_jre_default() {
                if default_id == removed.id {
                    if let Err(e) = self.update_jre_default(None) {
                        eprintln!("[software] 清除默认 JRE 失败: {}", e);
                    }
                }
            }
        }

        Ok(removed)
    }

    fn load_installed_list() -> Result<InstalledSoftwareList> {
        Self::load_installed_list_from(&paths::config_dir().join("installed.json"))
    }

    fn load_installed_list_from(path: &Path) -> Result<InstalledSoftwareList> {
        if !path.exists() {
            return Ok(InstalledSoftwareList::default());
        }
        let content = std::fs::read_to_string(path)?;
        let mut list: InstalledSoftwareList = serde_json::from_str(&content)?;
        if reconcile_stale_statuses(&mut list) {
            let _ = Self::save_installed_list_to(path, &list);
        }
        Ok(list)
    }

    fn save_installed_list(list: &InstalledSoftwareList) -> Result<()> {
        Self::save_installed_list_to(&paths::config_dir().join("installed.json"), list)
    }

    fn save_installed_list_to(path: &Path, list: &InstalledSoftwareList) -> Result<()> {
        let parent = path.parent().ok_or_else(|| anyhow::anyhow!("安装清单路径无效"))?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut tmp, list)?;
        tmp.as_file().sync_all()?;
        paths::persist_file_restricted(tmp, path)?;
        Ok(())
    }

    /// 整机还原后从磁盘重建「已安装软件」内存快照。
    ///
    /// 失败语义：读取/解析失败时**保留旧内存**并返回 Err（不 panic、绝不清空为默认空列表）。
    /// 与 `new()` 刻意不同——启动时坏文件用空列表兜底，还原后若照旧兜底会把刚落盘的
    /// 已安装软件在界面上抹成「暂无已安装软件」。文件不存在按空清单成功处理。
    pub fn reload(&self) -> Result<()> {
        self.reload_from_path(&paths::config_dir().join("installed.json"))
    }

    /// `reload` 的可注入路径版本：单测用临时目录，避免并行测试争抢全局 `OPX_APP_ROOT`。
    fn reload_from_path(&self, path: &Path) -> Result<()> {
        let list = Self::load_installed_list_from(path)?; // Err → 旧内存原样保留
        *self.installed.write().unwrap_or_else(|e| e.into_inner()) = list;
        Ok(())
    }

    /// 更新 settings.json 的 jre_default_id 字段（原子写）
    pub fn update_jre_default(&self, jre_id: Option<String>) -> Result<()> {
        let sp = paths::settings_path();
        let mut settings = if sp.exists() {
            let content = std::fs::read_to_string(&sp)?;
            serde_json::from_str::<AppSettings>(&content).unwrap_or_default()
        } else {
            AppSettings::default()
        };
        settings.jre_default_id = jre_id;
        let tmp = sp.with_extension("json.tmp");
        let content = serde_json::to_string_pretty(&settings)?;
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, &sp)?;
        Ok(())
    }

    pub fn get_jre_default(&self) -> Option<String> {
        let sp = paths::settings_path();
        if !sp.exists() {
            return None;
        }
        let content = std::fs::read_to_string(&sp).ok()?;
        let settings = serde_json::from_str::<AppSettings>(&content).ok()?;
        settings.jre_default_id
    }

    /// 按 installed_id 查找单条记录（返回时解析 install_path 为绝对路径）
    pub fn find_installed(&self, installed_id: &str) -> Option<InstalledSoftware> {
        let installed = self.installed.read().unwrap();
        let mut sw = installed
            .software
            .iter()
            .find(|s| s.id == installed_id)
            .cloned()?;
        sw.install_path = paths::resolve_install_path(&sw.install_path)
            .to_string_lossy()
            .to_string();
        Some(sw)
    }

    /// 更新单条记录的运行时字段（status / pid / last_started_at 等）
    /// 同时持久化到 installed.json
    ///
    /// 注：status 与 pid 是无条件覆盖（pid 传 None 表示清除 PID）。
    /// last_started_at / last_stopped_at / last_error 是条件更新——传 None
    /// 表示"不改"，需显式清空 last_error 请用 clear_last_error()。
    pub fn update_runtime_fields(
        &self,
        installed_id: &str,
        status: SoftwareStatus,
        pid: Option<u32>,
        last_started_at: Option<NaiveDateTime>,
        last_stopped_at: Option<NaiveDateTime>,
        last_error: Option<String>,
    ) -> Result<()> {
        let mut installed = self.installed.write().unwrap();
        let item = installed
            .software
            .iter_mut()
            .find(|s| s.id == installed_id)
            .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
        item.status = status;
        item.pid = pid;
        if let Some(t) = last_started_at {
            item.last_started_at = Some(t);
        }
        if let Some(t) = last_stopped_at {
            item.last_stopped_at = Some(t);
        }
        if let Some(e) = last_error {
            item.last_error = Some(e);
        }
        Self::save_installed_list(&installed)?;
        Ok(())
    }

    /// 归零实例的初始化态：清空 last_started_at / last_stopped_at / pid，状态置 Stopped，
    /// **并把 config.initialized 置 false**。供「一键重置」调用——重置数据目录后，
    /// 1) 前端凭据锁（依赖 last_started_at）自动解除，可重新填写凭据；
    /// 2) 下次启动不再跳过 first_run_init（否则会「重置后不重新初始化」，2026-09-29 修）。
    pub fn clear_init_state(&self, installed_id: &str) -> Result<()> {
        let mut installed = self.installed.write().unwrap();
        let item = installed
            .software
            .iter_mut()
            .find(|s| s.id == installed_id)
            .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
        item.status = SoftwareStatus::Stopped;
        item.pid = None;
        item.last_started_at = None;
        item.last_stopped_at = None;
        item.last_error = None;
        // 🚨 必须清 initialized：start_software 以 config.initialized 判定是否跳过 first_run_init，
        // 不清则重置后启动仍报 "already initialized, skipping first_run_init" → 不重新初始化。
        if let Some(obj) = item.config.as_object_mut() {
            obj.insert("initialized".to_string(), serde_json::json!(false));
        }
        Self::save_installed_list(&installed)?;
        Ok(())
    }

    /// 原子「校验 + 占位 Starting」：写锁内完成启动状态校验、置 Starting、清 last_error 并落盘。
    /// 供 start 命令入口调用，杜绝「入口校验通过 → 异步任务里才置 Starting」间隙内的
    /// 并发双启动（P1-2 启动竞态：双进程/端口冲突）。失败时不产生任何变更。
    pub fn try_reserve_start(&self, installed_id: &str) -> Result<()> {
        let mut installed = self.installed.write().unwrap();
        if let Some(sw) = installed.software.iter().find(|s| s.id == installed_id) {
            if self.is_installing(&sw.key, &sw.version) {
                anyhow::bail!("版本切换中，暂时无法启动");
            }
        }
        lifecycle::reserve_start_in_list(&mut installed, installed_id)?;
        Self::save_installed_list(&installed)?;
        Ok(())
    }

    /// 显式清空 last_error（update_runtime_fields 传 None 表示不改）
    pub fn clear_last_error(&self, installed_id: &str) -> Result<()> {
        let mut installed = self.installed.write().unwrap();
        let item = installed
            .software
            .iter_mut()
            .find(|s| s.id == installed_id)
            .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
        item.last_error = None;
        Self::save_installed_list(&installed)?;
        Ok(())
    }

    /// 更新 installed.json 中某条记录的 config（配置编辑后调用）
    pub fn update_config(&self, installed_id: &str, config: serde_json::Value) -> Result<()> {
        let mut installed = self.installed.write().unwrap();
        let item = installed
            .software
            .iter_mut()
            .find(|s| s.id == installed_id)
            .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
        item.config = config;
        Self::save_installed_list(&installed)?;
        Ok(())
    }

    /// 更新启动设置（auto_start + startup_order + auto_restart）
    pub fn update_startup_settings(
        &self,
        installed_id: &str,
        auto_start: bool,
        order: u32,
        auto_restart: bool,
    ) -> Result<()> {
        let mut installed = self.installed.write().unwrap();
        let item = installed
            .software
            .iter_mut()
            .find(|s| s.id == installed_id)
            .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
        item.auto_start_on_app_start = auto_start;
        item.startup_order = order;
        item.auto_restart = auto_restart;
        Self::save_installed_list(&installed)?;
        Ok(())
    }

    /// 更新软件依赖清单（depends_on）。自动去重、剔除自引用与不存在项之后保存。
    pub fn update_dependencies(&self, installed_id: &str, deps: Vec<String>) -> Result<()> {
        let mut installed = self.installed.write().unwrap();
        // 有效依赖 id：必须已安装（先取集合，避免与 item 可变借用冲突）
        let valid_ids: std::collections::HashSet<String> =
            installed.software.iter().map(|s| s.id.clone()).collect();
        let item = installed
            .software
            .iter_mut()
            .find(|s| s.id == installed_id)
            .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
        // 有效依赖：非自身、非空、必须已安装、去重
        let mut cleaned: Vec<String> = Vec::new();
        for d in deps {
            if d == installed_id || d.is_empty() || !valid_ids.contains(&d) {
                continue;
            }
            if !cleaned.contains(&d) {
                cleaned.push(d);
            }
        }
        item.depends_on = cleaned;
        Self::save_installed_list(&installed)?;
        Ok(())
    }

    /// 获取所有 auto_start=true 的实例（按 startup_order 升序排序，返回时解析路径）
    pub fn list_auto_start(&self) -> Vec<InstalledSoftware> {
        let installed = self.installed.read().unwrap();
        let mut v: Vec<_> = installed
            .software
            .iter()
            .filter(|s| s.auto_start_on_app_start)
            .cloned()
            .collect();
        for s in &mut v {
            s.install_path = paths::resolve_install_path(&s.install_path)
                .to_string_lossy()
                .to_string();
        }
        v.sort_by_key(|s| s.startup_order);
        v
    }

    /// 保存自定义软件的启动命令（任务 10 自定义启动命令命令层调用）
    pub fn set_custom_start_command(
        &self,
        installed_id: &str,
        cmd: crate::models::software::CustomStartCommand,
    ) -> Result<()> {
        let mut installed = self.installed.write().unwrap();
        let item = installed
            .software
            .iter_mut()
            .find(|s| s.id == installed_id)
            .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
        item.custom_start_command = Some(cmd);
        Self::save_installed_list(&installed)?;
        Ok(())
    }
}

impl Default for SoftwareManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::software::{InstalledSoftware, SoftwareStatus};

    /// 测试条目：走 JSON 构造避免逐字段填 20+ 个字段。
    /// 伪 pid 用不可能存活的极大值（走「死 pid → 重置」路径）。
    fn entry(status: &str, pid: Option<u32>) -> InstalledSoftware {
        let json = serde_json::json!({
            "id": "t1", "key": "mysql", "version": "1.0", "name": "T",
            "install_path": "apps/mysql/1.0",
            "install_time": "2026-01-01T00:00:00",
            "status": status, "port": 3306, "config": {},
            "is_custom": false, "auto_start_on_app_start": false,
            "startup_order": 0,
            "source": {"Mirror": {"mirror_name": "m", "url": "https://x"}},
            "pid": pid,
        });
        serde_json::from_value(json).expect("test entry parses")
    }

    fn list(items: Vec<InstalledSoftware>) -> InstalledSoftwareList {
        InstalledSoftwareList { software: items }
    }

    pub(super) fn test_manager(items: Vec<InstalledSoftware>) -> SoftwareManager {
        SoftwareManager {
            installed: RwLock::new(list(items)),
            catalog: RwLock::new(Catalog { updated_at: None, entries: vec![] }),
            install_tasks: Mutex::new(HashMap::new()),
            install_progress: Default::default(),
        }
    }

    /// 回归（整机还原）：磁盘 installed.json 被还原包替换后，reload 必须让
    /// get_installed 看到磁盘里的新清单，而不是停留在 new() 读到的旧快照。
    #[test]
    fn reload_replaces_installed_cache_from_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("installed.json");
        let mut fresh = entry("Stopped", None);
        fresh.id = "t2".into();
        fresh.key = "redis".into();
        fresh.version = "2.0".into();
        std::fs::write(&path, serde_json::to_string_pretty(&list(vec![fresh])).unwrap()).unwrap();

        // 旧内存：mysql / t1（模拟还原前 new() 读到的空/旧状态）
        let manager = test_manager(vec![entry("Stopped", None)]);
        assert_eq!(manager.get_installed()[0].id, "t1");
        manager.reload_from_path(&path).unwrap();
        let got = manager.get_installed();
        assert_eq!(got.len(), 1, "应完全替换为磁盘清单，不与旧内存合并");
        assert_eq!(got[0].id, "t2");
        assert_eq!(got[0].key, "redis");
    }

    /// reload 失败必须保留旧内存：坏 JSON 或不可读路径都不许把列表抹成空。
    #[test]
    fn reload_failure_preserves_old_installed_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = test_manager(vec![entry("Stopped", None)]);

        let bad_json = tmp.path().join("bad.json");
        std::fs::write(&bad_json, b"{ not json").unwrap();
        assert!(manager.reload_from_path(&bad_json).is_err());
        assert_eq!(manager.get_installed().len(), 1);
        assert_eq!(manager.get_installed()[0].id, "t1");

        // 路径是目录 → read_to_string 失败，同样保留旧内存
        let unreadable = tmp.path().join("as_dir");
        std::fs::create_dir(&unreadable).unwrap();
        assert!(manager.reload_from_path(&unreadable).is_err());
        assert_eq!(manager.get_installed()[0].key, "mysql");
    }

    #[test]
    fn install_and_version_change_cannot_share_target() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path();
        let old = apps.join("mysql/1.0");
        let new = apps.join("mysql/2.0");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("original"), b"live").unwrap();
        let mut sw = entry("Stopped", None);
        sw.install_path = old.to_string_lossy().into_owned();
        let manager = test_manager(vec![sw.clone()]);

        // 同时起跑，两个线程都返回后再释放胜出者的目录，避免依赖 sleep 时序。
        let barrier = std::sync::Barrier::new(2);
        let (install, change) = std::thread::scope(|scope| {
            let install = scope.spawn(|| {
                barrier.wait();
                manager.reserve_install(apps, "mysql", "2.0", "install")
            });
            let change = scope.spawn(|| {
                barrier.wait();
                manager.reserve_version_change(&sw, "2.0")
            });
            (install.join().unwrap(), change.join().unwrap())
        });
        assert_ne!(install.is_ok(), change.is_ok());
        assert!(manager.is_installing("mysql", "2.0"));
        std::fs::write(new.join("partial"), b"owned").unwrap();
        assert!(manager.reserve_install(apps, "mysql", "2.0", "retry").is_err());
        assert!(manager.reserve_version_change(&sw, "2.0").is_err());
        assert_eq!(std::fs::read(new.join("partial")).unwrap(), b"owned");
        drop((install, change));
        assert!(!new.exists());
        assert!(!manager.is_installing("mysql", "2.0"));
        assert!(!manager.is_installing("mysql", "1.0"));
        assert_eq!(std::fs::read(old.join("original")).unwrap(), b"live");
        assert!(manager.reserve_install(apps, "mysql", "2.0", "retry").is_ok());
    }

    #[test]
    fn install_preserves_existing_directories_and_allows_distinct_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path();
        let manager = test_manager(vec![]);
        let occupied = apps.join("custom/old");
        std::fs::create_dir_all(&occupied).unwrap();
        std::fs::write(occupied.join("keep"), b"live").unwrap();
        assert!(manager.reserve_install(apps, "custom", "old", "a").is_err());
        assert!(!manager.is_installing("custom", "old"));
        assert_eq!(std::fs::read(occupied.join("keep")).unwrap(), b"live");

        let first = manager.reserve_install(apps, "custom", "first", "a").unwrap();
        assert!(manager.reserve_install(apps, "custom", "first", "b").is_err());
        let second = manager.reserve_install(apps, "custom", "second", "b").unwrap();
        drop(first);
        assert!(second.path().is_dir());
        assert!(manager.is_installing("custom", "second"));
    }

    #[test]
    fn version_change_preserves_identity_and_only_cleans_its_own_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join("1.0");
        let new = tmp.path().join("2.0");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("original"), b"ok").unwrap();
        let mut sw = entry("Stopped", None);
        sw.install_path = old.to_string_lossy().into_owned();
        sw.depends_on = vec!["db".into()];
        sw.config = serde_json::json!({"setting": 3});
        sw.custom_start_command = Some(serde_json::from_value(serde_json::json!({
            "executable":"run", "args":[], "health_check":{"kind":"None"}
        })).unwrap());
        let manager = test_manager(vec![sw.clone()]);
        assert!(manager.reserve_version_change(&sw, "1.0").is_err());
        std::fs::create_dir(&new).unwrap();
        std::fs::write(new.join("other"), b"keep").unwrap();
        assert!(manager.reserve_version_change(&sw, "2.0").is_err());
        assert_eq!(std::fs::read(new.join("other")).unwrap(), b"keep");
        std::fs::remove_file(new.join("other")).unwrap();
        std::fs::remove_dir(&new).unwrap();

        let change = manager.reserve_version_change(&sw, "2.0").unwrap();
        assert!(manager.reserve_version_change(&sw, "3.0").is_err());
        assert!(manager.try_reserve_start(&sw.id).is_err());
        assert!(manager.remove_installed(&sw.id).is_err());
        assert!(change.commit_with("T 2.0", |_| anyhow::bail!("disk full")).is_err());
        assert_eq!(manager.get_installed()[0].version, "1.0");
        assert!(old.join("original").is_file());
        assert!(!new.exists());

        let change = manager.reserve_version_change(&sw, "2.0").unwrap();
        std::fs::write(change.path().join("new"), b"ok").unwrap();
        change.commit_with("T 2.0", |l| {
            assert!(old.join("original").is_file());
            assert_eq!(l.software.len(), 1);
            Ok(())
        }).unwrap();
        assert!(!old.exists());
        assert!(new.join("new").is_file());
        let result = &manager.get_installed()[0];
        assert_eq!(result.id, sw.id);
        assert_eq!(result.depends_on, sw.depends_on);
        assert_eq!(result.config, sw.config);
        assert_eq!(result.custom_start_command.as_ref().unwrap().executable, "run");
        assert_eq!(result.version, "2.0");
    }

    #[test]
    fn running_with_dead_pid_resets_to_stopped() {
        let mut l = list(vec![entry("Running", Some(9_999_999))]);
        assert!(reconcile_stale_statuses(&mut l), "死 pid 应触发修改");
        assert_eq!(l.software[0].status, SoftwareStatus::Stopped);
        assert_eq!(l.software[0].pid, None);
    }

    #[test]
    fn transient_states_reset_regardless_of_pid() {
        for st in ["Starting", "Stopping", "Initializing"] {
            let mut l = list(vec![entry(st, Some(std::process::id()))]);
            assert!(reconcile_stale_statuses(&mut l), "{st} 应无条件重置");
            assert_eq!(l.software[0].status, SoftwareStatus::Stopped);
        }
    }

    #[test]
    fn settled_states_untouched() {
        let mut l = list(vec![
            entry("Stopped", None),
            entry("Error", None),
            entry("Unknown", None),
        ]);
        assert!(!reconcile_stale_statuses(&mut l), "稳定态不应触发修改/落盘");
        assert_eq!(l.software[0].status, SoftwareStatus::Stopped);
        assert_eq!(l.software[1].status, SoftwareStatus::Error);
        assert_eq!(l.software[2].status, SoftwareStatus::Unknown);
    }

    #[test]
    fn running_without_pid_resets() {
        // Running 但 pid 缺失（数据异常）：无法探活，按死处理
        let mut l = list(vec![entry("Running", None)]);
        assert!(reconcile_stale_statuses(&mut l));
        assert_eq!(l.software[0].status, SoftwareStatus::Stopped);
    }

    /// 同 entry，但允许指定端口（测试端口交叉校验）
    fn entry_port(status: &str, pid: Option<u32>, port: u16) -> InstalledSoftware {
        let json = serde_json::json!({
            "id": "t1", "key": "mysql", "version": "1.0", "name": "T",
            "install_path": "apps/mysql/1.0",
            "install_time": "2026-01-01T00:00:00",
            "status": status, "port": port, "config": {},
            "is_custom": false, "auto_start_on_app_start": false,
            "startup_order": 0,
            "source": {"Mirror": {"mirror_name": "m", "url": "https://x"}},
            "pid": pid,
        });
        serde_json::from_value(json).expect("test entry parses")
    }

    #[test]
    fn running_alive_pid_but_free_port_marks_error() {
        // 端口监听丢失：进程存活但声明端口无人监听 → 非健康(Error)（修复 #8）
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let free_port = listener.local_addr().unwrap().port();
        drop(listener); // 释放，端口空闲
        let mut l = list(vec![entry_port("Running", Some(std::process::id()), free_port)]);
        assert!(reconcile_stale_statuses(&mut l), "端口丢失应触发修改");
        assert_eq!(l.software[0].status, SoftwareStatus::Error);
    }

    #[test]
    fn running_alive_pid_with_listener_stays_running() {
        // 正向：进程存活且端口确有监听 → 不重置（避免误判 Error）
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut l = list(vec![entry_port("Running", Some(std::process::id()), port)]);
        assert!(!reconcile_stale_statuses(&mut l), "监听正常不应触发修改");
        assert_eq!(l.software[0].status, SoftwareStatus::Running);
        drop(listener);
    }
}
