//! 上传包和发布目录各自唯一。候选站点未通过校验时，TempDir 只清理本次解压的文件。
use crate::models::website::{Site, StaticSource};
use crate::utils::archive;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn site_key(id: &str) -> String {
    format!("{:x}", Sha256::digest(id))[..32].to_owned()
}

/// 同名站点、相似路由和同时打开的编辑窗口都不能共用暂存文件。
pub fn stage_site_bundle(base: &Path, id: &str, bytes: &[u8]) -> Result<String, String> {
    let pending = base.join("sites-data/.pending");
    fs::create_dir_all(&pending).map_err(|e| e.to_string())?;
    let name = format!("{}-{}.zip", site_key(id), uuid::Uuid::new_v4().simple());
    let mut file = tempfile::NamedTempFile::new_in(&pending).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.persist_noclobber(pending.join(&name)).map_err(|e| e.to_string())?;
    Ok(format!("_pending_/{name}"))
}

pub(super) struct Bundles(Vec<(tempfile::TempDir, PathBuf)>);

impl Bundles {
    pub(super) fn prepare(base: &Path, site: &mut Site) -> anyhow::Result<Self> {
        let mut uploads = Vec::new();
        let key = site_key(&site.id);
        let folder = format!("sites-data/.opx/{key}");
        for loc in &mut site.locations {
            let Some(name) = loc.root.as_deref().and_then(|s| s.strip_prefix("_pending_/")) else {
                continue;
            };
            let token = name.strip_prefix(&format!("{key}-")).and_then(|s| s.strip_suffix(".zip"));
            anyhow::ensure!(token.is_some_and(|t| t.len() == 32 && t.bytes().all(|c| c.is_ascii_hexdigit())),
                "上传标记无效，请重新上传静态包");
            let zip = base.join("sites-data/.pending").join(name);
            anyhow::ensure!(zip.is_file(), "暂存的静态包不存在，请重新上传");
            let parent = base.join(&folder);
            fs::create_dir_all(&parent)?;
            let release = tempfile::Builder::new().prefix("release-").rand_bytes(16).tempdir_in(parent)?;
            archive::extract_zip_flatten(&zip, release.path(), |_, _| {})?;
            archive::normalize_public_mode(release.path())?;
            anyhow::ensure!(walkdir::WalkDir::new(release.path()).into_iter().any(|entry|
                entry.is_ok_and(|e| e.file_type().is_file())), "静态包中没有可发布的文件");
            loc.root = Some(format!("{folder}/{}", release.path().file_name().unwrap().to_string_lossy()));
            loc.source = Some(StaticSource::Upload);
            uploads.push((release, zip));
        }
        Ok(Self(uploads))
    }

    /// 持有站点写锁后再核对。旧目录可能仍被其他站点引用，不能只检查文件是否存在。
    pub(super) fn validate_roots(
        &self,
        base: &Path,
        current: Option<&Site>,
        candidate: &Site,
    ) -> Result<(), String> {
        for loc in &candidate.locations {
            if loc.source != Some(StaticSource::Upload) {
                continue;
            }
            let Some(root) = loc.root.as_deref().filter(|r| !r.is_empty()) else {
                continue;
            };
            let path = base.join(root);
            let managed = root.starts_with("sites-data/.opx/");
            let fresh = self.0.iter().any(|(dir, _)| dir.path() == path);
            let stale = match current {
                // 允许路由改名。同一路径已换包时，其他路由的共享引用不能代表本路由仍有效。
                Some(site) => match site.locations.iter().find(|old| old.path == loc.path) {
                    Some(old) => old.root != loc.root,
                    None => !site.locations.iter().any(|old| old.root == loc.root),
                },
                None => root.starts_with(&format!("sites-data/.opx/{}/", site_key(&candidate.id))),
            };
            if (!fresh && stale) || (managed && !path.is_dir()) {
                return Err("站点静态包已变更或目录缺失，请刷新站点后重试".into());
            }
        }
        Ok(())
    }

    pub(super) fn commit(self) {
        for (dir, zip) in self.0 {
            let _ = dir.keep();
            if let Err(e) = fs::remove_file(&zip) {
                tracing::warn!(error = %e, path = %zip.display(), "清理暂存包失败");
            }
        }
    }
}

/// 仅清理由本版本创建、属于该站点且已没有引用的发布目录。
/// 旧版按站名存放的目录可能由多站共用，包含证书或用户文件，保留原样。
pub(super) fn cleanup(base: &Path, old: &Site, current: &[Site]) {
    let prefix = format!("sites-data/.opx/{}/", site_key(&old.id));
    for loc in &old.locations {
        if loc.source != Some(StaticSource::Upload) {
            continue;
        }
        let Some(root) = loc.root.as_deref() else { continue };
        let Some(id) = root.strip_prefix(&prefix).and_then(|s| s.strip_prefix("release-")) else {
            continue;
        };
        if id.len() != 16 || !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let path = base.join(root);
        let referenced = current.iter().flat_map(|s| &s.locations).filter_map(|l| l.root.as_deref())
            .filter(|r| !r.is_empty()).any(|r| {
                let other = base.join(r);
                if path == other { return true; }
                match (path.canonicalize(), other.canonicalize()) {
                    (Ok(p), Ok(o)) => p.starts_with(&o) || o.starts_with(&p),
                    _ => false,
                }
            });
        if !referenced && path.is_dir() {
            if let Err(e) = fs::remove_dir_all(&path) {
                tracing::warn!(error = %e, path = %path.display(), "旧静态目录清理失败");
            }
        }
    }
}
