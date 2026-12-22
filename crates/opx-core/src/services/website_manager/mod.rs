mod bundles;
pub use bundles::stage_site_bundle;
pub mod nginx_conf;
pub mod regenerate;
mod snapshot;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::RwLock;

use anyhow::Result;

use crate::models::software::InstalledSoftware;
use crate::models::website::{Site, WebsiteList};
use crate::utils::paths;

pub struct WebsiteManager {
    websites: RwLock<WebsiteList>,
    store: PathBuf,
}

impl WebsiteManager {
    pub fn new() -> Self {
        Self::with_store(Self::store_path())
    }

    pub fn store_path() -> PathBuf {
        paths::config_dir().join("websites.json")
    }

    pub(crate) fn with_store(store: PathBuf) -> Self {
        let websites = std::fs::read(&store).ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        Self { websites: RwLock::new(websites), store }
    }

    /// 整机还原后从磁盘重建站点内存快照。
    ///
    /// 失败语义：读取/解析失败时保留旧内存并返回 Err（不 panic、不清空）。
    /// 文件不存在按空清单成功处理（与 `new()` / `with_store()` 的加载语义一致）。
    pub fn reload(&self) -> Result<()> {
        if !self.store.exists() {
            *self.websites.write().unwrap_or_else(|e| e.into_inner()) = WebsiteList::default();
            return Ok(());
        }
        let data = std::fs::read(&self.store)?;
        let websites: WebsiteList = serde_json::from_slice(&data)?;
        *self.websites.write().unwrap_or_else(|e| e.into_inner()) = websites;
        Ok(())
    }

    pub fn list(&self) -> Vec<Site> {
        self.websites.read().unwrap().websites.clone()
    }

    pub fn get(&self, id: &str) -> Option<Site> {
        self.websites.read().unwrap().websites.iter().find(|s| s.id == id).cloned()
    }

    /// 所有站点写操作在同一个写锁中串行化。配置、校验及持久化成功前不发布候选列表。
    fn apply(
        &self,
        nginx: &InstalledSoftware,
        id: &str,
        source: Option<&str>,
        edit: impl FnOnce(&mut Vec<Site>) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut current = self.websites.write().unwrap();
        let mut next = current.clone();
        edit(&mut next.websites)?;
        let base = std::path::Path::new(&nginx.install_path);
        regenerate::commit(nginx, &current, &next, &self.store, source.map(|text| (id, text)))?;
        if let Some(old) = current.websites.iter().find(|s| s.id == id) {
            bundles::cleanup(base, old, &next.websites);
        }
        *current = next;
        Ok(())
    }

    pub fn save_site(&self, nginx: &InstalledSoftware, mut site: Site) -> Result<Site, String> {
        let base = std::path::Path::new(&nginx.install_path);
        let uploads = bundles::Bundles::prepare(base, &mut site).map_err(|e| e.to_string())?;
        self.apply(nginx, &site.id, None, |sites| {
            let current = sites.iter_mut().find(|s| s.id == site.id);
            uploads.validate_roots(base, current.as_deref(), &site)?;
            if let Some(old) = current {
                *old = site.clone();
            } else {
                sites.push(site.clone());
            }
            Ok(())
        })?;
        uploads.commit();
        Ok(site)
    }

    pub fn delete_site(&self, nginx: &InstalledSoftware, id: &str) -> Result<(), String> {
        self.apply(nginx, id, None, |sites| {
            if sites.iter().any(|s| s.id == id && s.enabled) {
                return Err("i18n:deleteRunningHint".into());
            }
            sites.retain(|s| s.id != id);
            Ok(())
        })
    }

    pub fn update_site(
        &self,
        nginx: &InstalledSoftware,
        id: &str,
        update: impl FnOnce(&mut Site) -> Result<(), String>,
    ) -> Result<(), String> {
        self.apply(nginx, id, None, |sites| {
            let site = sites.iter_mut().find(|s| s.id == id).ok_or("i18n:siteNotFound")?;
            update(site)
        })
    }

    /// 传入源码即锁定为手写模式；传入 None 从表单重新生成配置。
    pub fn set_source(&self, nginx: &InstalledSoftware, id: &str, source: Option<&str>) -> Result<(), String> {
        self.apply(nginx, id, source, |sites| {
            let site = sites.iter_mut().find(|s| s.id == id).ok_or("i18n:siteNotFound")?;
            site.custom_conf = source.is_some();
            Ok(())
        })
    }
}

impl Default for WebsiteManager {
    fn default() -> Self {
        Self::new()
    }
}
