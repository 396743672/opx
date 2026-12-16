//! 上传包和发布目录各自唯一。候选站点未通过校验时，TempDir 只清理本次解压的文件。
use crate::models::website::{Site, StaticSource};
use crate::utils::archive;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// 暂存包最多保留 24 小时：取消编辑、保存失败、关掉窗口都不会通知后端，
/// 已废弃的上传只能靠时限兜底，否则 `_pending_/` 会被单包 ≤200MB 且无上限地打满磁盘。
pub(super) const PENDING_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// 暂存区总量上限。超过后从最旧的包开始回收。
pub(super) const PENDING_MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// 刚上传的包视为「可能正被某个打开的编辑窗口使用」，不参与容量淘汰
/// （过期回收不受此限制：一天前的包不可能还在编辑中）。
pub(super) const PENDING_MIN_AGE: Duration = Duration::from_secs(60 * 60);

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
    gc_pending(&pending, Some(&name), SystemTime::now(), PENDING_MAX_AGE, PENDING_MAX_BYTES);
    Ok(format!("_pending_/{name}"))
}

/// 回收 `_pending_/` 里过期或超量的暂存包。
///
/// 假设（不做引用追踪）：取消编辑、保存失败、关掉窗口都不会通知后端，因此没有
/// 「谁正在引用哪个暂存包」的引用计数——只能按时限 + 容量粗粒度回收，并接受两个代价：
///
/// - 打开超过 `max_age`（24h）仍未保存的编辑窗口所引用的包会被回收；用户点保存时
///   会显式收到「暂存的静态包不存在，请重新上传」并可自愈（重新上传一份即可）。
/// - 新上传的包只受 [`PENDING_MIN_AGE`] 保护一段时间，并非永久免疫淘汰。
///
/// 三趟淘汰：
/// - 第一趟（保留期）：超过 `max_age`（相对 `now`）的直接删除，`keep` 除外。
/// - 第二趟（容量软上限）：超 `max_bytes` 时从最旧（mtime）开始删，但跳过 `keep`
///   与 [`PENDING_MIN_AGE`] 内的新包——它们可能正被某个打开的编辑窗口使用。
/// - 第三趟（容量硬上限）：软上限一趟全被新包挡住时（多个刚上传的包总量就超了），
///   仍按 mtime 从旧到新删除（继续跳过 `keep`），直到总量 ≤ `max_bytes`。
/// 删除失败只 warn（下一轮再试）：文件仍在磁盘上，故**照常计入总量与后续淘汰候选**，
/// 否则真实占用被掩盖、硬上限形同虚设；同一文件在本轮后续趟次不再重复尝试/warn。
pub(super) fn gc_pending(
    pending: &Path,
    keep: Option<&str>,
    now: SystemTime,
    max_age: Duration,
    max_bytes: u64,
) {
    gc_pending_with(pending, keep, now, max_age, max_bytes, |path, reason| {
        remove_pending(path, reason)
    });
}

/// [`gc_pending`] 的实现体：删除动作经 `remove` 注入（默认是真实删文件的
/// [`remove_pending`]），以便单测模拟「删除失败」这条真实磁盘上很难稳定复现的路径。
/// 返回 `false` 表示没删掉（文件仍在磁盘上）。
pub(super) fn gc_pending_with(
    pending: &Path,
    keep: Option<&str>,
    now: SystemTime,
    max_age: Duration,
    max_bytes: u64,
    mut remove: impl FnMut(&Path, &str) -> bool,
) {
    let Ok(entries) = fs::read_dir(pending) else {
        return;
    };
    // (name, path, modified, len, attempted)：attempted = 本轮已试过删除但失败，
    // 后续趟次据此跳过，避免同一文件被反复重试、反复 warn。
    let mut live: Vec<(String, PathBuf, SystemTime, u64, bool)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".zip") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let age = now.duration_since(modified).unwrap_or_default();
        let mut attempted = false;
        if Some(name.as_str()) != keep && age > max_age {
            if remove(&entry.path(), "暂存包超过保留期") {
                continue;
            }
            // 删不掉 = 文件还在：必须照常计入总量并留作容量淘汰候选。
            attempted = true;
        }
        total += meta.len();
        live.push((name, entry.path(), modified, meta.len(), attempted));
    }
    if total <= max_bytes {
        return;
    }
    live.sort_by_key(|(_, _, modified, _, _)| *modified);
    // 第二趟（软上限）：超量时从最旧开始删，跳过 keep / 新包 / 已试过失败的项。
    for (name, path, modified, len, attempted) in live.iter_mut() {
        if total <= max_bytes {
            break;
        }
        if *attempted
            || Some(name.as_str()) == keep
            || now.duration_since(*modified).unwrap_or_default() < PENDING_MIN_AGE
        {
            continue;
        }
        *attempted = true;
        if remove(path, "暂存区超过容量上限") {
            total = total.saturating_sub(*len);
        }
    }
    // 第三趟（硬上限）：软上限被新包挡住时也要守住 max_bytes（keep 本身不删）。
    for (name, path, _, len, attempted) in live.iter_mut() {
        if total <= max_bytes {
            break;
        }
        if *attempted || Some(name.as_str()) == keep {
            continue;
        }
        *attempted = true;
        if remove(path, "暂存区超过容量硬上限") {
            total = total.saturating_sub(*len);
        }
    }
}

/// 删除暂存包；失败只 warn 并返回 false（调用方据此决定是否扣减总量）。
fn remove_pending(path: &Path, reason: &str) -> bool {
    match fs::remove_file(path) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, reason, "清理暂存包失败");
            false
        }
    }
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
                "i18n:uploadMarkerInvalid");
            let zip = base.join("sites-data/.pending").join(name);
            anyhow::ensure!(zip.is_file(), "i18n:pendingBundleMissing");
            let parent = base.join(&folder);
            fs::create_dir_all(&parent)?;
            let release = tempfile::Builder::new().prefix("release-").rand_bytes(16).tempdir_in(parent)?;
            archive::extract_zip_flatten(&zip, release.path(), |_, _| {})?;
            archive::normalize_public_mode(release.path())?;
            anyhow::ensure!(walkdir::WalkDir::new(release.path()).into_iter().any(|entry|
                entry.is_ok_and(|e| e.file_type().is_file())), "i18n:bundleNoPublishableFiles");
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
                return Err("i18n:siteBundleChanged".into());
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
