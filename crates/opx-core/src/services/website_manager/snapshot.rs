use std::path::Path;
use std::sync::RwLockReadGuard;

use anyhow::{ensure, Context, Result};

use super::{nginx_conf, WebsiteList, WebsiteManager};

impl WebsiteManager {
    pub(crate) fn snapshot_sites(&self) -> Result<RwLockReadGuard<'_, WebsiteList>> {
        let sites = self.websites.read().unwrap();
        // 启动时解析失败会回落到空列表。此时不能把原文件当作空站点集备份。
        if self.store.try_exists()? {
            let persisted: WebsiteList = serde_json::from_slice(&std::fs::read(&self.store)?)
                .context("站点列表无法读取，已取消备份")?;
            ensure!(
                serde_json::to_value(persisted)? == serde_json::to_value(&*sites)?,
                "站点列表与磁盘不一致，请刷新后再备份"
            );
        }
        Ok(sites)
    }

    /// 在同一写锁内切换目录和列表。回调失败时，目录切换方仍持有原始文件并负责回退。
    pub(crate) fn restore_sites(
        &self,
        base: &Path,
        snapshot: Option<WebsiteList>,
        switch: impl FnOnce(&dyn Fn() -> Result<()>) -> Result<()>,
    ) -> Result<()> {
        let mut current = self.websites.write().unwrap();
        switch(&|| {
            // 旧快照没有站点元数据，只允许恢复仍与现有站点兼容的文件。
            let sites = snapshot.as_ref().unwrap_or(&current);
            validate_sites(base, sites)?;
            if snapshot.is_some() {
                let mut temp = tempfile::NamedTempFile::new_in(
                    self.store.parent().context("站点列表路径无父目录")?,
                )?;
                serde_json::to_writer_pretty(temp.as_file_mut(), sites)?;
                temp.as_file().sync_all()?;
                temp.persist(&self.store)
                    .context("保存恢复后的站点列表失败")?;
            }
            Ok(())
        })?;
        if let Some(sites) = snapshot {
            *current = sites;
        }
        Ok(())
    }
}

fn validate_sites(base: &Path, sites: &WebsiteList) -> Result<()> {
    for site in &sites.websites {
        for root in site.locations.iter().filter_map(|loc| loc.root.as_deref()) {
            if root.starts_with("sites-data/.opx/") {
                ensure!(
                    base.join(root).is_dir(),
                    "快照缺少站点 {} 的发布目录，无法恢复",
                    site.name
                );
            }
        }
        if site.enabled || site.custom_conf {
            let mut name = nginx_conf::site_conf_filename(site);
            if !site.enabled {
                name.push_str(".disabled");
            }
            ensure!(
                base.join("conf/sites").join(name).is_file(),
                "快照缺少站点 {} 的配置，无法恢复",
                site.name
            );
        }
    }
    Ok(())
}
