//! 安装、升级和回滚共用目录占位。版本切换保留原实例 ID 和所有用户配置。
use super::{InstallTaskState, SoftwareManager};
use crate::models::software::{InstalledSoftware, InstalledSoftwareList, SoftwareStatus};
use crate::utils::paths;
use anyhow::{ensure, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub struct VersionChange<'a> {
    target: InstallTarget<'a>,
    source: &'a InstalledSoftware,
    version: &'a str,
}

/// 目标目录由 create_dir 独占创建。提交前退出（包括下载或解压失败）只清理这个目录。
pub(super) struct InstallTarget<'a> {
    manager: &'a SoftwareManager,
    path: PathBuf,
    task_ids: Vec<String>,
    committed: bool,
}

impl SoftwareManager {
    pub(super) fn reserve_install(
        &self,
        apps: &Path,
        key: &str,
        version: &str,
        install_id: &str,
    ) -> Result<InstallTarget<'_>> {
        ensure!(
            Path::new(key).file_name() == Some(key.as_ref())
                && Path::new(version).file_name() == Some(version.as_ref()),
            "无效的软件或版本目录"
        );
        let path = apps.join(key).join(version);
        let installed = self.installed.read().unwrap();
        ensure!(
            !installed.software.iter().any(|s| {
                (s.key == key && s.version == version)
                    || paths::resolve_install_path(&s.install_path) == path
            }),
            "{} {} 已安装或目录已被占用",
            key,
            version
        );
        self.reserve_directory(path, key, version, install_id, None)
    }

    /// source 来自 find_installed，包含绝对路径。与安装任务共用版本占位。
    pub fn reserve_version_change<'a>(
        &'a self,
        source: &'a InstalledSoftware,
        version: &'a str,
    ) -> Result<VersionChange<'a>> {
        let dir = Path::new(&source.install_path);
        ensure!(
            dir.is_absolute() && dir.is_dir() && dir.file_name() == Some(source.version.as_ref()),
            "当前版本目录不存在或与记录不一致：{}",
            dir.display()
        );
        ensure!(
            version != source.version && Path::new(version).file_name() == Some(version.as_ref()),
            "目标版本无效或与当前版本相同"
        );
        let path = dir.with_file_name(version);
        let installed = self.installed.read().unwrap();
        let current = installed
            .software
            .iter()
            .find(|s| s.id == source.id)
            .context("未找到安装记录")?;
        ensure!(
            current.version == source.version
                && current.key == source.key
                && current.pid == source.pid
                && current.status == source.status
                && paths::resolve_install_path(&current.install_path) == dir,
            "实例已变化，请刷新后重试"
        );
        ensure!(
            !installed.software.iter().any(|s| {
                if s.id == source.id {
                    return false;
                }
                let other = paths::resolve_install_path(&s.install_path);
                (s.key == source.key && (s.version == version || s.version == source.version))
                    || other == dir
                    || other == path
            }),
            "版本目录已被其他实例占用"
        );

        let target = self.reserve_directory(
            path,
            &source.key,
            version,
            &uuid::Uuid::new_v4().to_string(),
            Some(&source.version),
        )?;
        Ok(VersionChange {
            target,
            source,
            version,
        })
    }

    // 调用方持有 installed 读锁，锁顺序与启动、卸载一致。查重和占位期间无需跨 await 持锁。
    fn reserve_directory(
        &self,
        path: PathBuf,
        key: &str,
        version: &str,
        install_id: &str,
        source_version: Option<&str>,
    ) -> Result<InstallTarget<'_>> {
        let mut tasks = self.install_tasks.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            !tasks.contains_key(install_id)
                && !tasks.values().any(|t| {
                    t.key == key
                        && (t.version == version || Some(t.version.as_str()) == source_version)
                }),
            "该版本有其他安装或切换任务"
        );
        // 部分 provider 在安装过程中写绝对路径，因此直接独占最终目录。
        fs::create_dir_all(path.parent().context("缺少软件目录")?)?;
        fs::create_dir(&path)
            .with_context(|| format!("目标已存在或无法创建：{}", path.display()))?;
        let mut task_ids = vec![install_id.to_owned()];
        if source_version.is_some() {
            task_ids.push(uuid::Uuid::new_v4().to_string());
        }
        for (id, v) in task_ids
            .iter()
            .zip(std::iter::once(version).chain(source_version))
        {
            tasks.insert(
                id.clone(),
                InstallTaskState {
                    key: key.to_owned(),
                    version: v.to_string(),
                    created_at: chrono::Local::now(),
                },
            );
        }
        Ok(InstallTarget {
            manager: self,
            path,
            task_ids,
            committed: false,
        })
    }
}

impl InstallTarget<'_> {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn commit_install(
        mut self,
        software: InstalledSoftware,
        default_jre: bool,
    ) -> Result<()> {
        let jre = (default_jre && software.key == "jre").then(|| software.id.clone());
        let mut installed = self.manager.installed.write().unwrap();
        let mut next = installed.clone();
        next.software.push(software);
        persist_records(&next)?;
        *installed = next;
        self.committed = true;
        drop(installed);

        // 设置写入失败时软件已登记，不能再删除安装目录；也不能把已经成功的安装报成失败——
        // 目录已被占位、记录已落盘，用户重试会被 reserve_install 查重拒绝，陷入
        // 「失败却装上、删不掉也重装不了」。降级为独立警告，安装照常提交。
        if let Some(id) = jre {
            if let Err(e) = self.manager.update_jre_default(Some(id)) {
                tracing::warn!(
                    error = %format!("{e:#}"),
                    "安装已完成，但设置默认 JRE 失败；请到设置里手动选择默认 JRE"
                );
            }
        }
        Ok(())
    }
}

fn persist_records(list: &InstalledSoftwareList) -> Result<()> {
    let config = paths::config_dir();
    let dest = config.join("installed.json");
    let mut candidate = tempfile::NamedTempFile::new_in(config)?;
    serde_json::to_writer_pretty(candidate.as_file_mut(), list)?;
    candidate.as_file().sync_all()?;
    // 统一走 paths 的原子写助手：写前放只读位 → persist → 任何退出路径都收紧
    // （Unix 0600 / Windows 只读位），不再出现「已放开未收紧」的权限窗口。
    paths::persist_file_restricted(candidate, &dest)?;
    Ok(())
}

impl VersionChange<'_> {
    pub fn path(&self) -> &Path {
        self.target.path()
    }

    pub fn commit(self, name: &str) -> Result<()> {
        self.commit_with(name, persist_records)
    }

    pub(super) fn commit_with(
        mut self,
        name: &str,
        save: impl FnOnce(&InstalledSoftwareList) -> Result<()>,
    ) -> Result<()> {
        let mut installed = self.target.manager.installed.write().unwrap();
        let mut next = installed.clone();
        let item = next
            .software
            .iter_mut()
            .find(|s| s.id == self.source.id)
            .context("切换前安装记录已移除")?;
        ensure!(
            item.version == self.source.version
                && item.key == self.source.key
                && matches!(
                    item.status,
                    SoftwareStatus::Stopped | SoftwareStatus::Unknown | SoftwareStatus::Error
                )
                && !item.pid.is_some_and(super::health_check::is_process_alive),
            "实例版本已变化或仍在运行"
        );
        item.version = self.version.to_string();
        item.name = name.to_string();
        item.install_path = Path::new(&item.install_path)
            .with_file_name(self.version)
            .to_string_lossy()
            .replace('\\', "/");
        item.install_time = chrono::Utc::now().naive_utc();
        item.status = SoftwareStatus::Unknown;
        item.pid = None;
        item.last_error = None;
        save(&next)?;
        *installed = next;
        self.target.committed = true;
        drop(installed);
        if let Err(e) = fs::remove_dir_all(&self.source.install_path) {
            tracing::warn!(path = %self.source.install_path, error = %e, "已完成版本切换，旧目录清理失败");
        }
        Ok(())
    }
}

impl Drop for InstallTarget<'_> {
    fn drop(&mut self) {
        if !self.committed {
            if let Err(e) = fs::remove_dir_all(&self.path) {
                tracing::warn!(path = %self.path.display(), error = %e, "安装或切换未完成，临时目录清理失败");
            }
        }
        let mut tasks = self
            .manager
            .install_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for id in &self.task_ids {
            tasks.remove(id);
        }
    }
}
