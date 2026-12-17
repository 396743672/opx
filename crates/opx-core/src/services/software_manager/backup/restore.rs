//! 每个数据目录在自己的父目录中暂存，跨磁盘也能逐个 rename 并回退。
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::services::website_manager::WebsiteManager;
use anyhow::{ensure, Context, Result};
use tempfile::TempDir;

struct StagedDir {
    target: PathBuf,
    work: TempDir,
    has_files: bool,
    moved_old: bool,
    installed: bool,
}

impl StagedDir {
    fn new(target: &Path) -> Result<Self> {
        let parent = target.parent().context("数据目录无父目录")?;
        fs::create_dir_all(parent)?;
        let work = tempfile::Builder::new()
            .prefix(".opx-restore-")
            .tempdir_in(parent)?;
        fs::create_dir(work.path().join("new"))?;
        Ok(Self {
            target: target.to_owned(),
            work,
            has_files: false,
            moved_old: false,
            installed: false,
        })
    }

    fn install(&mut self) -> Result<()> {
        if self.target.try_exists()? {
            ensure!(
                fs::symlink_metadata(&self.target)?.is_dir(),
                "数据路径不是目录: {}",
                self.target.display()
            );
            fs::rename(&self.target, self.work.path().join("old"))?;
            self.moved_old = true;
        }
        fs::rename(self.work.path().join("new"), &self.target)?;
        self.installed = true;
        Ok(())
    }

    fn rollback(&self) -> std::io::Result<()> {
        if self.installed {
            fs::rename(&self.target, self.work.path().join("new"))?;
        }
        if self.moved_old {
            fs::rename(self.work.path().join("old"), &self.target)?;
        }
        Ok(())
    }
}

fn commit(mut staged: Vec<StagedDir>, finish: &dyn Fn() -> Result<()>) -> Result<()> {
    // 缺失或仅含空目录的部分不能覆盖现有内容。
    staged.retain(|s| s.has_files);
    ensure!(!staged.is_empty(), "快照没有可恢复的数据文件");
    let installed = staged.iter_mut().try_for_each(|entry| {
        entry
            .install()
            .with_context(|| format!("替换数据目录 {} 失败", entry.target.display()))
    });
    if let Err(error) = installed.and_then(|_| finish()) {
        let mut message = format!("{error:#}");
        for stage in staged.into_iter().rev() {
            if let Err(e) = stage.rollback() {
                // 即使有目录被占用导致回退失败，也必须保留原始数据。
                let saved = stage.work.keep();
                message.push_str(&format!(
                    "；{} 回退失败: {}，已保留 {}",
                    stage.target.display(),
                    e,
                    saved.display()
                ));
            }
        }
        anyhow::bail!(message);
    }
    // 所有目录都已切换，TempDir 至此才可清理旧数据。
    Ok(())
}

pub(super) fn extract_zip_to_data_dirs(
    zip_path: &Path,
    data_dirs: &[PathBuf],
    install: &Path,
    source_version: &str,
    websites: Option<&WebsiteManager>,
) -> Result<()> {
    let file = fs::File::open(zip_path).context("打开快照失败")?;
    let mut archive = zip::ZipArchive::new(file).context("快照格式错误")?;
    ensure!(!archive.is_empty(), "空快照，无法恢复");
    // 旧版快照记录绝对路径，实例升级时只映射同一软件的旧版本目录。
    let old_install = install.with_file_name(source_version);
    let mut staged = data_dirs
        .iter()
        .map(|dir| StagedDir::new(dir))
        .collect::<Result<Vec<_>>>()?;
    let mut sites = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.name() == super::WEBSITE_LIST_ENTRY {
            ensure!(
                websites.is_some(),
                "此快照包含站点列表，只能恢复到网站管理使用的 Nginx 实例"
            );
            ensure!(sites.is_none(), "快照中有重复的站点列表");
            sites = Some(serde_json::from_reader(&mut entry).context("快照中的站点列表格式错误")?);
            continue;
        }
        let name = Path::new(entry.name());
        ensure!(
            !name.components().any(|c| c == Component::ParentDir),
            "快照含非法路径: {}",
            name.display()
        );
        let target = install.join(name.strip_prefix(&old_install).unwrap_or(name));
        let stage = staged
            .iter_mut()
            .find(|s| target.starts_with(&s.target))
            .with_context(|| format!("快照条目不属于当前数据目录: {}", target.display()))?;
        let rel = target.strip_prefix(&stage.target)?;
        let path = stage.work.path().join("new").join(rel);
        if entry.is_dir() {
            fs::create_dir_all(path)?;
        } else {
            fs::create_dir_all(path.parent().context("文件路径无父目录")?)?;
            let mut output = fs::File::create_new(&path)?;
            // 读到 EOF，确保 ZIP 读取器完成解压与 CRC 校验。
            let bytes = std::io::copy(&mut entry, &mut output)?;
            ensure!(
                bytes == entry.size(),
                "快照文件长度不一致: {}",
                target.display()
            );
            output.sync_all()?;
            stage.has_files = true;
        }
    }
    match websites {
        Some(manager) => manager.restore_sites(install, sites, |finish| commit(staged, finish)),
        None => commit(staged, &|| Ok(())),
    }
}
