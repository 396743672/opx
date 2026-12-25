//! 备份 / 恢复 / 重置后端服务（C 扩展 · 备份与恢复）
//!
//! 负责：对 provider 暴露的 `data_dirs()` 做 zip 快照（复用现有 zip 0.6 + walkdir + chrono）、
//! 列出 / 恢复 / 删除快照（manifest.json 持久化元信息），以及一键重置（对每个 data_dir 重建空态）。
//!
//! 设计要点（见 design 文档 §3.3 / 共享知识 §6）：
//! - 快照存储根：<app_data>/backups/<installed_id>/，内含 `<ts>.zip` + `manifest.json`
//! - 恢复前若实例运行中则拒绝（先停服）；跨大版本恢复需 `force` 确认（决策 8）

mod restore;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use chrono::Local;
use restore::extract_zip_to_data_dirs;

use crate::models::software::{BackupMode, SnapshotMeta, SoftwareStatus};
use crate::services::software_manager::health_check;
use crate::services::software_manager::lifecycle;
use crate::services::software_manager::providers::{all_providers, DataDirContext};
use crate::services::software_manager::SoftwareManager;
use crate::services::website_manager::WebsiteManager;
use crate::utils::paths;

const SNAPSHOT_FORMAT: &str = "zip";
const WEBSITE_LIST_ENTRY: &str = ".opx/websites.json";

// 网站管理仅使用首个 Nginx 实例。其他实例不能覆盖这份全局站点记录。
fn managed_nginx(manager: &SoftwareManager, id: &str) -> bool {
    crate::utils::website::resolve_nginx(&manager.get_installed()).is_ok_and(|sw| sw.id == id)
}

/// 备份根目录：<app_data>/backups/<installed_id>/
fn backups_root(installed_id: &str) -> PathBuf {
    paths::data_dir().join("backups").join(installed_id)
}

/// 解析大版本号：版本必须以数字开头才解析（如 "8.4.11" -> 8；"RELEASE.2025" -> None，与 MinIO 等对齐）。
pub fn parse_major_version(version: &str) -> Option<u32> {
    let first = version.chars().next()?;
    if !first.is_ascii_digit() {
        return None;
    }
    version
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse::<u32>()
        .ok()
}

fn manifest_path(installed_id: &str) -> PathBuf {
    backups_root(installed_id).join("manifest.json")
}

fn read_manifest(installed_id: &str) -> anyhow::Result<Vec<SnapshotMeta>> {
    match fs::read(manifest_path(installed_id)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

// 登记、淘汰、下载和手动删除共享同一把短锁；锁不跨越上传或等待网络。
#[derive(Default)]
struct Pin {
    users: usize,
    deferred: bool,
}

type Pins = std::collections::HashMap<PathBuf, Pin>;
static PINS: std::sync::LazyLock<std::sync::Mutex<Pins>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Pins::new()));

pub(crate) struct SnapshotPin {
    installed_id: String,
    snapshot_id: String,
    path: PathBuf,
}

pub(crate) fn pin_snapshot(installed_id: &str, id: &str) -> anyhow::Result<SnapshotPin> {
    let mut pins = PINS.lock().unwrap();
    let path = backups_root(installed_id).join(format!("{id}.zip"));
    anyhow::ensure!(
        path.is_file() && read_manifest(installed_id)?.iter().any(|m| m.id == id),
        "快照不存在: {id}"
    );
    pins.entry(path.clone()).or_default().users += 1;
    Ok(SnapshotPin {
        installed_id: installed_id.into(),
        snapshot_id: id.into(),
        path,
    })
}

impl Drop for SnapshotPin {
    fn drop(&mut self) {
        let mut pins = PINS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(pin) = pins.get_mut(&self.path) else {
            return;
        };
        pin.users -= 1;
        if pin.users != 0 {
            return;
        }
        let deferred = pin.deferred;
        pins.remove(&self.path);
        if deferred && backups_root(&self.installed_id) == self.path.parent().unwrap() {
            if let Err(e) = delete_locked(&self.installed_id, &self.snapshot_id) {
                tracing::warn!(error = %e, path = %self.path.display(), "延迟清理快照失败");
            }
        }
    }
}

/// 先提交含在途条目的完整清单，再淘汰未被占用的文件。
fn rotate(
    pins: &mut Pins,
    installed_id: &str,
    mut metas: Vec<SnapshotMeta>,
    keep: usize,
) -> anyhow::Result<()> {
    let root = backups_root(installed_id);
    let cutoff = metas.len().saturating_sub(keep.max(1));
    let mut dropped = Vec::new();
    let mut pending = Vec::new();
    let mut index = 0;
    metas.retain(|meta| {
        let old = index < cutoff;
        index += 1;
        let path = root.join(format!("{}.zip", meta.id));
        if pins.contains_key(&path) {
            pending.push((path, old));
            true
        } else if old {
            dropped.push(path);
            false
        } else {
            true
        }
    });
    write_manifest(installed_id, &metas, metas.len())?;
    for (path, deferred) in pending {
        if let Some(pin) = pins.get_mut(&path) {
            pin.deferred = deferred;
        }
    }
    for path in dropped {
        if let Err(e) = fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), error = %e, "清理已淘汰快照失败");
        }
    }
    Ok(())
}

/// 每实例快照滚动保留数量的默认值（可配置，见 AppSettings.snapshot_keep）
#[cfg(test)]
const DEFAULT_MAX_SNAPSHOTS: usize = 5;

fn write_manifest(
    installed_id: &str,
    metas: &[SnapshotMeta],
    max_keep: usize,
) -> anyhow::Result<()> {
    let p = manifest_path(installed_id);
    let dir = p.parent().context("快照清单路径无父目录")?;
    std::fs::create_dir_all(dir)?;
    // 滚动保留最近 max_keep 个快照（按传入顺序保留末尾最近）
    let kept: &[SnapshotMeta] = if metas.len() > max_keep {
        &metas[metas.len() - max_keep..]
    } else {
        metas
    };
    // 原子写：先写同目录临时文件 → fsync → rename 覆盖。
    // 断电或崩溃时保留上一个可读版本。
    let mut candidate = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(candidate.as_file_mut(), kept)?;
    candidate.as_file().sync_all()?;
    // 保留原有只读保护状态（Windows 有只读位；Unix 下不改权限位），manifest 本身不加只读。
    paths::persist_keeping_readonly(candidate, &p)?;
    Ok(())
}

/// 解析快照 id 与 zip 路径：同一秒内重复创建时 zip 会重名（`File::create` 会覆盖旧文件），
/// 故已存在时追加序号 `-1`、`-2`…，保证快照 id（= zip 文件名 stem）唯一。
fn resolve_snapshot_id(root: &Path, ts: &str) -> (String, PathBuf) {
    let mut id = ts.to_string();
    let mut zip_path = root.join(format!("{}.zip", id));
    let mut seq = 1u32;
    while zip_path.exists() {
        id = format!("{}-{}", ts, seq);
        zip_path = root.join(format!("{}.zip", id));
        seq += 1;
    }
    (id, zip_path)
}

/// 数据目录应彼此独立，恢复时只能替换实际的数据目录，不能移动安装根或上级目录。
fn snapshot_dirs(install: &Path, dirs: Vec<PathBuf>) -> anyhow::Result<Vec<PathBuf>> {
    let mut result = Vec::<PathBuf>::new();
    for dir in dirs {
        let dir = install.join(dir);
        anyhow::ensure!(
            !install.starts_with(&dir)
                && !dir
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
                && !result
                    .iter()
                    .any(|d| dir.starts_with(d) || d.starts_with(&dir)),
            "数据目录无效或重叠: {}",
            dir.display()
        );
        result.push(dir);
    }
    Ok(result)
}

/// 安装目录内的路径按相对路径存储，跨版本恢复时不再依赖旧安装目录。
/// 自定义外部数据目录仍按绝对路径存储，由恢复逻辑与当前数据目录匹配。
fn write_snapshot_zip(
    path: &Path,
    data_dirs: &[PathBuf],
    install: &Path,
    websites: Option<&WebsiteManager>,
) -> anyhow::Result<()> {
    // 打包期间阻止网站发布或换包，保证配置与发布目录来自同一时刻。
    let sites = websites.map(WebsiteManager::snapshot_sites).transpose()?;
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("快照路径无父目录")?)?;
    let mut zip = zip::ZipWriter::new(temp.as_file_mut());
    let opts =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut has_files = false;
    for dir in data_dirs {
        if !dir.try_exists()? {
            continue;
        }
        anyhow::ensure!(
            dir.is_dir() && !path.starts_with(dir),
            "数据目录无效: {}",
            dir.display()
        );
        for entry in walkdir::WalkDir::new(dir) {
            let entry = entry?;
            let src = entry.path();
            let rel = src.strip_prefix(install).unwrap_or(src);
            let name = rel
                .to_str()
                .context("快照文件名不是有效 UTF-8")?
                .replace('\\', "/");
            if entry.file_type().is_dir() {
                zip.add_directory(name, opts)?;
            } else {
                let mut input =
                    fs::File::open(src).with_context(|| format!("读取 {} 失败", src.display()))?;
                zip.start_file(
                    name,
                    opts.large_file(input.metadata()?.len() >= u32::MAX as u64),
                )?;
                std::io::copy(&mut input, &mut zip)?;
                has_files = true;
            }
        }
    }
    if let Some(sites) = sites {
        zip.start_file(WEBSITE_LIST_ENTRY, opts)?;
        serde_json::to_writer(&mut zip, &*sites)?;
        // 有站点记录时，站点列表本身就是备份内容（数据目录为空也仍是有效快照）；
        // 但**空**站点列表不算：否则「数据目录空 + 没有站点」会产出一个什么都恢复不了的
        // 空快照，把 ensure!(has_files) 这道空快照门槛架空。
        if !sites.websites.is_empty() {
            has_files = true;
        }
    }
    zip.finish()?.sync_all()?;
    drop(zip);
    anyhow::ensure!(has_files, "未找到可备份的数据文件，未创建空快照");
    temp.persist_noclobber(path)?;
    Ok(())
}

/// 创建快照：压缩 data_dirs() → <backups>/<ts>.zip，并写入/更新 manifest.json
#[allow(clippy::too_many_arguments)]
pub fn create_snapshot(
    manager: &SoftwareManager,
    websites: &WebsiteManager,
    sink: &std::sync::Arc<dyn crate::event::EventSink>,
    installed_id: &str,
    mode: BackupMode,
    name: Option<String>,
    note: Option<String>,
    max_keep: usize,
) -> anyhow::Result<SnapshotMeta> {
    let sw = manager
        .find_installed(installed_id)
        .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;

    let install_path = PathBuf::from(&sw.install_path);
    let providers = all_providers();
    let provider = providers
        .iter()
        .find(|p| p.key() == sw.key)
        .ok_or_else(|| anyhow::anyhow!("未找到 provider: {}", sw.key))?;
    let dctx = DataDirContext {
        install_path: sw.install_path.clone(),
        version: sw.version.clone(),
        config: sw.config.clone(),
    };
    let data_dirs = snapshot_dirs(&install_path, provider.data_dirs(&dctx))?;

    // StopAndBackup 模式：先停服（决策 2 默认提示停服）
    if mode == BackupMode::StopAndBackup {
        if let Some(pid) = sw.pid {
            if health_check::is_process_alive(pid) {
                let (stopped, status) = lifecycle::stop_one(pid);
                anyhow::ensure!(stopped, "停止进程失败，无法创建停服备份: {}", status);
                manager.update_runtime_fields(
                    installed_id,
                    SoftwareStatus::Stopped,
                    None,
                    None,
                    Some(Local::now().naive_local()),
                    None,
                )?;
                lifecycle::emit_status_changed(
                    sink,
                    installed_id,
                    SoftwareStatus::Stopped,
                    None,
                    None,
                );
            }
        }
    }

    let root = backups_root(installed_id);
    std::fs::create_dir_all(&root)?;
    let ts = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let (snap_id, zip_path) = resolve_snapshot_id(&root, &ts);

    let sites = (sw.key == "nginx" && managed_nginx(manager, installed_id)).then_some(websites);
    write_snapshot_zip(&zip_path, &data_dirs, &install_path, sites)?;

    let size_bytes = std::fs::metadata(&zip_path)?.len();
    let meta = SnapshotMeta {
        id: snap_id,
        created_at: Local::now().to_rfc3339(),
        source_key: sw.key.clone(),
        source_version: sw.version.clone(),
        major_version: parse_major_version(&sw.version),
        size_bytes,
        format: SNAPSHOT_FORMAT.to_string(),
        name,
        note,
    };
    let mut pins = PINS.lock().unwrap();
    let commit = read_manifest(installed_id).and_then(|mut manifest| {
        manifest.push(meta.clone());
        rotate(&mut pins, installed_id, manifest, max_keep)
    });
    if let Err(e) = commit {
        // 清单没写成功 → 刚落的 zip 不在任何列表里，`resolve_snapshot_id` 又会按 zip 存在
        // 继续顺延，于是它永远查不到也清不掉（孤立快照）。必须回删已落盘的 zip。
        if let Err(rm) = std::fs::remove_file(&zip_path) {
            tracing::warn!(
                path = %zip_path.display(),
                error = %rm,
                "快照清单写入失败，且孤立 zip 清理失败，请手工删除"
            );
        }
        return Err(e);
    }
    Ok(meta)
}

/// 列出某实例的全部快照（读 manifest.json）
pub fn list_snapshots(installed_id: &str) -> anyhow::Result<Vec<SnapshotMeta>> {
    read_manifest(installed_id)
}

/// 把一条快照元数据按 id upsert 进 `<backups>/<installed_id>/manifest.json`。
///
/// 与本地创建、删除及在途保护共用清单事务。
pub fn upsert_snapshot_meta(
    installed_id: &str,
    meta: SnapshotMeta,
    max_keep: usize,
) -> anyhow::Result<()> {
    let mut pins = PINS.lock().unwrap();
    upsert_locked(&mut pins, installed_id, meta, max_keep)
}

fn upsert_locked(
    pins: &mut Pins,
    installed_id: &str,
    meta: SnapshotMeta,
    max_keep: usize,
) -> anyhow::Result<()> {
    let path = backups_root(installed_id).join(format!("{}.zip", meta.id));
    anyhow::ensure!(!pins.contains_key(&path), "快照正在上传");
    let mut metas = read_manifest(installed_id)?;
    let updating = metas.iter().any(|m| m.id == meta.id);
    upsert_in_vec(&mut metas, meta);
    if updating {
        // 修改元数据不是新建快照，不借机触发轮换或删除本次刚复用的本地 ZIP。
        write_manifest(installed_id, &metas, metas.len())
    } else {
        rotate(pins, installed_id, metas, max_keep)
    }
}

/// 仅新建或复用内容完全一致的 ZIP。清单提交失败只回滚本次新建的文件。
pub(crate) fn land_download(
    installed_id: &str,
    id: &str,
    candidate: tempfile::NamedTempFile,
    digest: &str,
    meta: Option<SnapshotMeta>,
    keep: usize,
) -> anyhow::Result<()> {
    let mut pins = PINS.lock().unwrap();
    let path = backups_root(installed_id).join(format!("{id}.zip"));
    anyhow::ensure!(!pins.contains_key(&path), "快照正在上传");
    let created = match candidate.persist_noclobber(&path) {
        Ok(_) => true,
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let (previous, _) = crate::services::backup_transfer::integrity::sha256_file(&path)?;
            anyhow::ensure!(
                previous.eq_ignore_ascii_case(digest),
                "本地同名快照内容不同: {id}"
            );
            false
        }
        Err(e) => return Err(e.error.into()),
    };
    if let Some(meta) = meta {
        if let Err(e) = upsert_locked(&mut pins, installed_id, meta, keep) {
            if created {
                fs::remove_file(&path).context("回滚下载文件失败")?;
            }
            return Err(e);
        }
    }
    Ok(())
}

/// 纯内存 upsert（按 id 去重）；抽出以便并行安全地测幂等性。
fn upsert_in_vec(metas: &mut Vec<SnapshotMeta>, meta: SnapshotMeta) {
    if let Some(slot) = metas.iter_mut().find(|m| m.id == meta.id) {
        *slot = meta;
    } else {
        metas.push(meta);
    }
}

/// 恢复快照：运行态必须停服；跨大版本/跨软件校验（不一致且非 force 则返回警告错误）
pub fn restore_snapshot(
    manager: &SoftwareManager,
    websites: &WebsiteManager,
    installed_id: &str,
    snapshot_id: &str,
    force: bool,
) -> anyhow::Result<()> {
    let sw = manager
        .find_installed(installed_id)
        .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;

    // 运行态必须停服（决策 2：热备外需停服；此处统一要求先停服再恢复）
    if let Some(pid) = sw.pid {
        if health_check::is_process_alive(pid) {
            return Err(anyhow::anyhow!("实例正在运行，请先停止后再恢复快照"));
        }
    }

    let manifest = read_manifest(installed_id)?;
    let meta = manifest
        .iter()
        .find(|m| m.id == snapshot_id)
        .ok_or_else(|| anyhow::anyhow!("未找到快照: {}", snapshot_id))?
        .clone();

    // P1: 跨软件 / 跨大版本校验（决策 8）
    if !force {
        if meta.source_key != sw.key {
            return Err(anyhow::anyhow!(
                "快照来源({})与当前实例({})不一致，如需继续请使用强制恢复",
                meta.source_key,
                sw.key
            ));
        }
        if let (Some(mv), Some(cmv)) = (meta.major_version, parse_major_version(&sw.version)) {
            if mv != cmv {
                return Err(anyhow::anyhow!(
                    "快照大版本({})与当前实例大版本({})不一致，跨大版本恢复可能不兼容；如需继续请使用强制恢复（force）",
                    mv,
                    cmv
                ));
            }
        }
    }

    let zip_path = backups_root(installed_id).join(format!("{}.zip", snapshot_id));
    if !zip_path.exists() {
        return Err(anyhow::anyhow!("快照文件不存在: {}", zip_path.display()));
    }

    let install_path = PathBuf::from(&sw.install_path);
    let providers = all_providers();
    let provider = providers
        .iter()
        .find(|p| p.key() == sw.key)
        .ok_or_else(|| anyhow::anyhow!("未找到 provider: {}", sw.key))?;
    let dctx = DataDirContext {
        install_path: sw.install_path.clone(),
        version: sw.version.clone(),
        config: sw.config.clone(),
    };
    let data_dirs = snapshot_dirs(&install_path, provider.data_dirs(&dctx))?;
    let sites = (sw.key == "nginx" && managed_nginx(manager, installed_id)).then_some(websites);
    extract_zip_to_data_dirs(
        &zip_path,
        &data_dirs,
        &install_path,
        &meta.source_version,
        sites,
    )
}

/// 删除快照：删 zip + 更新 manifest
pub fn delete_snapshot(
    installed_id: &str,
    snapshot_id: &str,
    _max_keep: usize,
) -> anyhow::Result<()> {
    let pins = PINS.lock().unwrap();
    let path = backups_root(installed_id).join(format!("{snapshot_id}.zip"));
    anyhow::ensure!(!pins.contains_key(&path), "快照正在上传");
    delete_locked(installed_id, snapshot_id)
}

fn delete_locked(installed_id: &str, snapshot_id: &str) -> anyhow::Result<()> {
    let mut manifest = read_manifest(installed_id)?;
    // 先删 zip 再写清单：反序（先写清单）一旦 zip 删不掉，就会留下「清单里没有、
    // 文件还在」的孤立快照，永远查不到也清不掉。zip 删不掉就整条失败、清单保持原样，
    // 用户可以重试。
    let zip_path = backups_root(installed_id).join(format!("{}.zip", snapshot_id));
    match std::fs::remove_file(&zip_path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("删除快照文件失败: {}", zip_path.display()))
        }
    }
    manifest.retain(|m| m.id != snapshot_id);
    write_manifest(installed_id, &manifest, manifest.len())?;
    Ok(())
}

/// 一键重置：对每个 data_dir 重建空态（含护栏：必须位于 install_path 下且为目录）
pub fn reset_instance(manager: &SoftwareManager, installed_id: &str) -> anyhow::Result<()> {
    let sw = manager
        .find_installed(installed_id)
        .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;
    let install_path = PathBuf::from(&sw.install_path);
    let providers = all_providers();
    let provider = providers
        .iter()
        .find(|p| p.key() == sw.key)
        .ok_or_else(|| anyhow::anyhow!("未找到 provider: {}", sw.key))?;
    let dctx = DataDirContext {
        install_path: sw.install_path.clone(),
        version: sw.version.clone(),
        config: sw.config.clone(),
    };
    let data_dirs = provider.data_dirs(&dctx);

    // 1. 确保实例进程真正退出：只要记录里有存活 pid 就停止并等待。
    //    覆盖 Running / Starting / **Stopping 卡住** 三种情形——旧实现只处理 Running/Starting，
    //    实例停在 Stopping（JVM 尚未退完）时会直接跳到清空，被未释放的文件句柄挡住 → 重置失败。
    if let Some(pid) = sw.pid {
        if crate::services::software_manager::health_check::is_process_alive(pid) {
            let (ok, st) = lifecycle::stop_one(pid);
            if !ok {
                return Err(anyhow::anyhow!(
                    "停止实例进程失败（PID {} 仍在运行，{}），请先手动停止后再重置",
                    pid,
                    st
                ));
            }
        }
        lifecycle::unregister(installed_id);
    }

    // 2. 清空所有数据目录（重建空态）。Windows 杀进程后目录句柄释放有短暂延迟，
    //    remove_dir_all 可能瞬时 PermissionDenied → 带重试（护栏已在 reset_data_dirs 内）。
    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 0..5 {
        match lifecycle::reset_data_dirs(&data_dirs, &install_path) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(e) => {
                last_err = Some(e);
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                }
            }
        }
    }
    if let Some(e) = last_err {
        return Err(e);
    }

    // 3. 归零初始化态：清 last_started_at / last_stopped_at / pid + **config.initialized=false**，
    //    状态置 Stopped。重置后凭据锁自动解除，且下次启动会重新执行 first_run_init。
    manager.clear_init_state(installed_id)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::paths::data_dir;
    use std::fs;
    use std::io::Write;

    fn unique_suffix() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    }

    fn meta(id: &str) -> SnapshotMeta {
        SnapshotMeta {
            id: id.to_string(),
            created_at: "2024-01-01T00:00:00+00:00".to_string(),
            source_key: "mysql".to_string(),
            source_version: "8.4.11".to_string(),
            major_version: Some(8),
            size_bytes: 1024,
            format: "zip".to_string(),
            name: None,
            note: None,
        }
    }

    #[test]
    fn test_parse_major_version() {
        assert_eq!(parse_major_version("8.4.11"), Some(8));
        assert_eq!(parse_major_version("9.7.2"), Some(9));
        assert_eq!(parse_major_version("10"), Some(10));
        assert_eq!(parse_major_version("RELEASE.2025"), None);
        assert_eq!(parse_major_version("v1.2.3"), None);
        assert_eq!(parse_major_version(""), None);
    }

    fn make_zip(path: &Path, entries: &[(&str, &str)]) {
        let mut archive = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let opts =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, body) in entries {
            if name.ends_with('/') {
                archive.add_directory(*name, opts).unwrap();
            } else {
                archive.start_file(*name, opts).unwrap();
                archive.write_all(body.as_bytes()).unwrap();
            }
        }
        archive.finish().unwrap();
    }

    #[test]
    fn public_restore_error_keeps_redis_data() {
        use crate::models::software::{Catalog, InstalledSoftwareList};
        use std::sync::RwLock;

        let root = tempfile::tempdir().unwrap();
        let id = format!("__restore_{}", uuid::Uuid::new_v4());
        let sw = serde_json::from_value(serde_json::json!({
            "id": id, "name": "redis", "key": "redis", "version": "8.4.11",
            "install_path": root.path(), "install_time": "2024-01-01T00:00:00",
            "status": "Stopped", "port": 6379, "config": {}, "is_custom": false,
            "auto_start_on_app_start": false, "startup_order": 0,
            "source": { "Builtin": { "version": "8.4.11" } }
        }))
        .unwrap();
        let manager = SoftwareManager {
            installed: RwLock::new(InstalledSoftwareList { software: vec![sw] }),
            catalog: RwLock::new(Catalog {
                updated_at: None,
                entries: vec![],
            }),
            install_tasks: Default::default(),
            install_progress: Default::default(),
        };
        let dir = root.path().join("data");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("current"), "original").unwrap();
        let mut snapshot = meta("broken");
        snapshot.source_key = "redis".into();
        write_manifest(&id, &[snapshot], 5).unwrap();
        let backups = backups_root(&id);
        fs::write(backups.join("broken.zip"), "not a zip").unwrap();
        let websites = WebsiteManager::with_store(root.path().join("websites.json"));
        let error = restore_snapshot(&manager, &websites, &id, "broken", false).unwrap_err();
        fs::remove_dir_all(backups).unwrap();
        assert!(error.to_string().contains("快照格式错误"));
        assert_eq!(fs::read_to_string(dir.join("current")).unwrap(), "original");
    }

    #[test]
    fn reject_snapshot_roots_with_ambiguous_replacement() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path();
        assert!(snapshot_dirs(path, vec![path.into()]).is_err());
        assert!(snapshot_dirs(path, vec![path.join("a"), path.join("a/b")]).is_err());
        assert!(snapshot_dirs(path, vec![path.join("a/b"), path.join("a")]).is_err());
    }

    #[test]
    fn empty_and_damaged_snapshots_leave_original_files_untouched() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("data");
        fs::create_dir(&dir).unwrap();
        let current = dir.join("current");
        fs::write(&current, "original").unwrap();
        let archive = base.path().join("test.zip");
        let restore = || {
            extract_zip_to_data_dirs(
                &archive,
                std::slice::from_ref(&dir),
                base.path(),
                "1.2",
                None,
            )
        };

        fs::write(&archive, "broken").unwrap();
        assert!(restore().is_err());
        make_zip(&archive, &[]);
        assert!(restore().is_err());
        make_zip(&archive, &[("data/", "")]);
        assert!(restore().is_err());
        // 第一项可完整读取，第二项解压时 CRC 校验失败。
        make_zip(
            &archive,
            &[("data/current", "new"), ("data/other", "bad body")],
        );
        let mut bytes = fs::read(&archive).unwrap();
        let offset = bytes.windows(8).position(|v| v == b"bad body").unwrap();
        bytes[offset] ^= 1;
        fs::write(&archive, bytes).unwrap();
        assert!(restore().is_err());
        assert_eq!(fs::read_to_string(current).unwrap(), "original");
        assert!(!dir.join("other").exists());
    }

    #[test]
    fn nginx_backup_uses_instance_paths() {
        let base = tempfile::tempdir().unwrap();
        let ctx = DataDirContext {
            install_path: base.path().to_string_lossy().into_owned(),
            version: "1.2".into(),
            config: serde_json::json!({}),
        };
        let providers = all_providers();
        let nginx = providers.iter().find(|p| p.key() == "nginx").unwrap();
        let dirs = nginx.data_dirs(&ctx);
        assert_eq!(
            dirs,
            [
                base.path().join("sites-data"),
                base.path().join("conf/sites")
            ]
        );

        let archive = base.path().join("site.zip");
        fs::create_dir_all(&dirs[0]).unwrap();
        assert!(write_snapshot_zip(&archive, &dirs, base.path(), None).is_err());
        assert!(!archive.exists());
        fs::create_dir_all(&dirs[1]).unwrap();
        fs::write(dirs[0].join("index.html"), "web").unwrap();
        fs::write(dirs[1].join("site.conf"), "config").unwrap();
        write_snapshot_zip(&archive, &dirs, base.path(), None).unwrap();

        // 跨版本恢复使用相对路径，已删除的文件不应残留。
        let next = base.path().join("1.3");
        let dirs = snapshot_dirs(&next, vec!["sites-data".into(), "conf/sites".into()]).unwrap();
        fs::create_dir_all(&dirs[0]).unwrap();
        fs::write(dirs[0].join("deleted"), "old").unwrap();
        extract_zip_to_data_dirs(&archive, &dirs, &next, "1.2", None).unwrap();
        assert!(!dirs[0].join("deleted").exists());
        assert_eq!(
            fs::read_to_string(dirs[0].join("index.html")).unwrap(),
            "web"
        );
        assert_eq!(
            fs::read_to_string(dirs[1].join("site.conf")).unwrap(),
            "config"
        );
    }

    #[test]
    fn nginx_restore_keeps_published_files_site_list_and_config_in_sync() {
        use crate::event::{sinks::FanOutSink, EventSink};
        use crate::models::software::{Catalog, InstalledSoftware, InstalledSoftwareList};
        use crate::models::website::Site;
        use crate::services::website_manager::{nginx_conf, stage_site_bundle};
        use std::sync::{Arc, RwLock};

        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        let store = base.join("websites.json");
        let websites = WebsiteManager::with_store(store.clone());
        let id = format!("__nginx_{}", uuid::Uuid::new_v4());
        let nginx: InstalledSoftware = serde_json::from_value(serde_json::json!({
            "id":id, "key":"nginx", "name":"Nginx", "version":"1.0", "install_path":base,
            "install_time":"2026-01-01T00:00:00", "status":"Stopped", "port":80, "config":{},
            "is_custom":false, "auto_start_on_app_start":false, "startup_order":0,
            "source":{"Builtin":{"version":"1.0"}}
        }))
        .unwrap();
        let manager = SoftwareManager {
            installed: RwLock::new(InstalledSoftwareList {
                software: vec![nginx.clone()],
            }),
            catalog: RwLock::new(Catalog {
                updated_at: None,
                entries: vec![],
            }),
            install_tasks: Default::default(),
            install_progress: Default::default(),
        };
        let sink: Arc<dyn EventSink> = Arc::new(FanOutSink::new(vec![]));
        let publish = |content: &str| {
            let zip = base.join("upload.zip");
            make_zip(&zip, &[("dist/index.html", content)]);
            let root = stage_site_bundle(base, "app", &fs::read(zip).unwrap()).unwrap();
            let site: Site = serde_json::from_value(serde_json::json!({
                "id":"app", "name":"app", "listen":8080, "enabled":true,
                "locations":[{"kind":"Static", "path":"/", "source":"Upload", "root":root}]
            }))
            .unwrap();
            websites.save_site(&nginx, site).unwrap().locations[0]
                .root
                .clone()
                .unwrap()
        };
        let first = publish("first");
        let legacy = base.join("legacy.zip");
        let dirs = [base.join("sites-data"), base.join("conf/sites")];
        write_snapshot_zip(&legacy, &dirs, base, None).unwrap();
        let restore_legacy =
            || extract_zip_to_data_dirs(&legacy, &dirs, base, "1.0", Some(&websites));
        restore_legacy().unwrap();
        let snapshot = create_snapshot(
            &manager,
            &websites,
            &sink,
            &id,
            BackupMode::Hot,
            None,
            None,
            5,
        )
        .unwrap();
        let second = publish("second");
        assert!(!base.join(&first).exists());
        let restore = || restore_snapshot(&manager, &websites, &id, &snapshot.id, false);
        let current =
            |wm: &WebsiteManager| wm.get("app").unwrap().locations[0].root.clone().unwrap();
        let conf = base.join("conf/sites").join(nginx_conf::site_conf_filename(
            &websites.get("app").unwrap(),
        ));

        // 无站点列表的旧快照只在现有站点仍能找到对应的发布目录时兼容。
        assert!(restore_legacy()
            .unwrap_err()
            .to_string()
            .contains("发布目录"));
        assert_eq!(current(&websites), second);
        assert!(base.join(&second).join("index.html").is_file());
        assert!(fs::read_to_string(&conf).unwrap().contains(&second));

        // 模拟目录切换后站点列表写入失败，此时仍须保留第二版。
        let saved = base.join("sites-saved.json");
        fs::rename(&store, &saved).unwrap();
        fs::create_dir(&store).unwrap();
        assert!(restore()
            .unwrap_err()
            .to_string()
            .contains("保存恢复后的站点列表失败"));
        assert_eq!(current(&websites), second);
        assert_eq!(
            fs::read_to_string(base.join(&second).join("index.html")).unwrap(),
            "second"
        );
        assert!(fs::read_to_string(&conf).unwrap().contains(&second));
        fs::remove_dir(&store).unwrap();
        fs::rename(saved, &store).unwrap();

        restore().unwrap();
        assert_eq!(current(&websites), first);
        assert_eq!(current(&WebsiteManager::with_store(store)), first);
        websites
            .save_site(&nginx, websites.get("app").unwrap())
            .unwrap();
        assert!(fs::read_to_string(&conf).unwrap().contains(&first));
        assert_eq!(
            fs::read_to_string(base.join(&first).join("index.html")).unwrap(),
            "first"
        );
        assert!(!base.join(&second).exists());
        fs::remove_dir_all(backups_root(&id)).unwrap();
    }

    #[test]
    fn old_absolute_snapshot_maps_only_versioned_data_to_new_install() {
        let base = tempfile::tempdir().unwrap();
        let next = base.path().join("2.0");
        let data = next.join("data");
        let external = base.path().join("external");
        let archive = base.path().join("snap.zip");
        let old = base
            .path()
            .join("1.0/data/file")
            .to_string_lossy()
            .replace('\\', "/");
        let other = external.join("other").to_string_lossy().replace('\\', "/");
        make_zip(&archive, &[(&old, "old"), (&other, "external")]);
        let dirs = [data.clone(), external.clone()];
        extract_zip_to_data_dirs(&archive, &dirs, &next, "1.0", None).unwrap();
        assert_eq!(fs::read_to_string(data.join("file")).unwrap(), "old");
        assert_eq!(
            fs::read_to_string(external.join("other")).unwrap(),
            "external"
        );
        assert!(!base.path().join("1.0").exists());
    }

    #[test]
    fn partial_restore_does_not_clear_empty_or_missing_roots() {
        let base = tempfile::tempdir().unwrap();
        let archive = base.path().join("snap.zip");
        let dirs = ["first", "empty", "absent"].map(|s| base.path().join(s));
        for dir in &dirs {
            fs::create_dir(dir).unwrap();
            fs::write(dir.join("old"), "original").unwrap();
        }
        make_zip(&archive, &[("first/new", "replacement"), ("empty/", "")]);
        extract_zip_to_data_dirs(&archive, &dirs, base.path(), "1.0", None).unwrap();
        assert_eq!(
            fs::read_to_string(dirs[0].join("new")).unwrap(),
            "replacement"
        );
        for dir in &dirs[1..] {
            assert_eq!(fs::read_to_string(dir.join("old")).unwrap(), "original");
        }
    }

    #[test]
    fn later_swap_failure_rolls_back_earlier_roots() {
        let base = tempfile::tempdir().unwrap();
        let archive = base.path().join("snap.zip");
        let first = base.path().join("first");
        let second = base.path().join("second");
        fs::create_dir(&first).unwrap();
        fs::write(first.join("current"), "original").unwrap();
        // 第二个目标是普通文件。解压可以完成，切换到这个目标时必须回退。
        fs::write(&second, "occupied").unwrap();
        make_zip(
            &archive,
            &[("first/current", "replacement"), ("second/new", "data")],
        );
        let dirs = [first.clone(), second.clone()];
        assert!(extract_zip_to_data_dirs(&archive, &dirs, base.path(), "1.0", None).is_err());
        assert_eq!(
            fs::read_to_string(first.join("current")).unwrap(),
            "original"
        );
        assert_eq!(fs::read_to_string(second).unwrap(), "occupied");
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 3);
    }

    /// 回归（H-4）：清单写失败时，刚落盘的 zip 必须回删，否则成为永远查不到、也清不掉的孤立快照。
    #[test]
    fn snapshot_manifest_failure_removes_the_orphan_zip() {
        use crate::event::{sinks::FanOutSink, EventSink};
        use crate::models::software::{Catalog, InstalledSoftwareList};
        use std::sync::{Arc, RwLock};

        let root = tempfile::tempdir().unwrap();
        let id = format!("__orphan_{}", uuid::Uuid::new_v4());
        let data = root.path().join("data");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("dump.rdb"), "payload").unwrap();
        let sw = serde_json::from_value(serde_json::json!({
            "id": id, "name": "redis", "key": "redis", "version": "8.4.11",
            "install_path": root.path(), "install_time": "2024-01-01T00:00:00",
            "status": "Stopped", "port": 6379, "config": {}, "is_custom": false,
            "auto_start_on_app_start": false, "startup_order": 0,
            "source": { "Builtin": { "version": "8.4.11" } }
        }))
        .unwrap();
        let manager = SoftwareManager {
            installed: RwLock::new(InstalledSoftwareList { software: vec![sw] }),
            catalog: RwLock::new(Catalog {
                updated_at: None,
                entries: vec![],
            }),
            install_tasks: Default::default(),
            install_progress: Default::default(),
        };
        let sink: Arc<dyn EventSink> = Arc::new(FanOutSink::new(vec![]));
        let websites = WebsiteManager::with_store(root.path().join("websites.json"));
        // 用同名目录占住 manifest.json → write_manifest 必然失败
        let backups = backups_root(&id);
        fs::create_dir_all(backups.join("manifest.json")).unwrap();
        let _error = create_snapshot(&manager, &websites, &sink, &id, BackupMode::Hot, None, None, 5)
            .expect_err("清单写不进去时必须报错，不能假装成功");
        let zips: Vec<String> = fs::read_dir(&backups)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".zip"))
            .collect();
        fs::remove_dir_all(&backups).unwrap();
        assert!(zips.is_empty(), "清单写失败不得留下孤立 zip: {zips:?}");
    }

    /// 回归（H-4）：清单原子写——写完不残留临时文件，连续重写后读回内容完整。
    #[test]
    fn test_write_manifest_is_atomic_and_leaves_no_temp_files() {
        let id = format!("__atomic_{}", unique_suffix());
        let backups = backups_root(&id);
        let metas = vec![meta("a"), meta("b")];
        write_manifest(&id, &metas, 5).unwrap();
        let mut names: Vec<String> = fs::read_dir(&backups)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        // 同目录临时文件必须在 rename 时被一并消费掉
        let _ = fs::remove_dir_all(&backups);
        assert_eq!(names, vec!["manifest.json".to_string()]);
    }

    /// 回归（H-4）：连续两次写入都能完整读回（rename 覆盖不会截断/串内容）。
    #[test]
    fn test_write_manifest_rewrites_keep_full_content() {
        let id = format!("__rewrite_{}", unique_suffix());
        let backups = backups_root(&id);
        let first: Vec<SnapshotMeta> = (0..2).map(|i| meta(&format!("f{}", i))).collect();
        let second: Vec<SnapshotMeta> = (0..3).map(|i| meta(&format!("s{}", i))).collect();
        write_manifest(&id, &first, 5).unwrap();
        write_manifest(&id, &second, 5).unwrap();
        let raw = fs::read_to_string(manifest_path(&id)).unwrap();
        let got = read_manifest(&id).unwrap();
        let entries: Vec<String> = fs::read_dir(&backups)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let _ = fs::remove_dir_all(&backups);

        assert_eq!(got.len(), 3);
        assert_eq!(
            got.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
            vec!["s0".to_string(), "s1".to_string(), "s2".to_string()]
        );
        // 落盘 JSON 本身完整可解析（不是半截文件）
        let parsed: Vec<SnapshotMeta> = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[2].source_version, "8.4.11");
        assert_eq!(entries, vec!["manifest.json".to_string()]);
    }

    /// 回归（H-4）：数据目录里没有文件、但站点列表有内容时仍是有效快照。
    #[test]
    fn snapshot_with_site_list_only_is_not_empty() {
        let base = tempfile::tempdir().unwrap();
        let dirs = [base.path().join("sites-data")];
        fs::create_dir_all(&dirs[0]).unwrap();
        let store = base.path().join("websites.json");
        let list = serde_json::json!({
            "websites": [{
                "id": "app", "name": "app", "listen": 8080, "enabled": false,
                "locations": [{ "kind": "Static", "path": "/" }]
            }]
        });
        fs::write(&store, serde_json::to_vec_pretty(&list).unwrap()).unwrap();
        let websites = WebsiteManager::with_store(store.clone());
        let archive = base.path().join("site.zip");
        write_snapshot_zip(&archive, &dirs, base.path(), Some(&websites)).unwrap();
        assert!(archive.is_file(), "有站点记录时，站点列表本身就是备份内容");

        // 空数据目录 + 没有站点列表 → 仍然是空快照，必须报错
        assert!(write_snapshot_zip(&base.path().join("empty.zip"), &dirs, base.path(), None).is_err());

        // 空数据目录 + **空**站点列表 → 同样是空快照，不得创建（否则什么也恢复不了）
        fs::write(&store, br#"{"websites":[]}"#).unwrap();
        let empty = WebsiteManager::with_store(store);
        let rejected = base.path().join("empty-list.zip");
        let error = write_snapshot_zip(&rejected, &dirs, base.path(), Some(&empty)).unwrap_err();
        assert!(
            error.to_string().contains("未找到可备份的数据文件"),
            "空站点列表不应算作备份内容: {error}"
        );
        assert!(!rejected.exists());
    }

    /// 回归（H-4）：删除快照先删 zip 再写清单；zip 删不掉时清单保持原样以便重试。
    #[test]
    fn delete_snapshot_removes_zip_before_manifest() {
        let id = format!("__delete_{}", uuid::Uuid::new_v4());
        let backups = backups_root(&id);
        fs::create_dir_all(&backups).unwrap();
        write_manifest(&id, &[meta("a"), meta("b")], 5).unwrap();
        fs::write(backups.join("a.zip"), "zip").unwrap();
        delete_snapshot(&id, "a", 5).unwrap();
        assert!(!backups.join("a.zip").exists());
        assert_eq!(read_manifest(&id).unwrap().len(), 1);

        // zip 删不掉（被同名目录占住）→ 整条失败，清单里那条仍在，用户可重试
        fs::create_dir(backups.join("b.zip")).unwrap();
        assert!(delete_snapshot(&id, "b", 5).is_err());
        let left = read_manifest(&id).unwrap();
        fs::remove_dir_all(&backups).unwrap();
        assert_eq!(left.len(), 1, "zip 未删成功时不得先改清单");
        assert_eq!(left[0].id, "b");
    }

    /// 预期：默认保留 5 个快照（write_manifest 按 max_keep 滚动保留末尾最近的）。
    #[test]
    fn test_snapshot_retention_keeps_five() {
        let id = format!("__qa_retention_{}", unique_suffix());
        let metas: Vec<SnapshotMeta> = (0..6).map(|i| meta(&format!("s{}", i))).collect();
        write_manifest(&id, &metas, DEFAULT_MAX_SNAPSHOTS).unwrap();
        let got = read_manifest(&id).unwrap();
        // 清理：避免污染 target 目录下的数据目录
        let _ = fs::remove_dir_all(data_dir().join("backups").join(&id));
        assert!(
            got.len() <= 5,
            "应保留最多 5 个快照（默认滚动保留），实际 {} 个",
            got.len()
        );
    }

    /// 预期：max_keep 可配置——传 10 时 6 条全保留，不被裁剪。
    #[test]
    fn test_snapshot_retention_respects_configured_max() {
        let id = format!("__qa_retention_cfg_{}", unique_suffix());
        let metas: Vec<SnapshotMeta> = (0..6).map(|i| meta(&format!("s{}", i))).collect();
        write_manifest(&id, &metas, 10).unwrap();
        let got = read_manifest(&id).unwrap();
        let _ = fs::remove_dir_all(data_dir().join("backups").join(&id));
        assert_eq!(got.len(), 6, "max_keep=10 时 6 条应全部保留");
    }

    /// 预期：同一秒重复创建（zip 已存在）时 id 追加序号，不覆盖已有文件。
    #[test]
    fn test_resolve_snapshot_id_avoids_collision() {
        let base = std::env::temp_dir().join(format!("opx_qa_resolve_{}", unique_suffix()));
        let _ = fs::create_dir_all(&base);
        let ts = "20260923_140816";
        let (id1, p1) = resolve_snapshot_id(&base, ts);
        assert_eq!(id1, ts, "首次解析直接用时间戳");
        fs::File::create(&p1).unwrap(); // 模拟快照文件已落盘
        let (id2, p2) = resolve_snapshot_id(&base, ts);
        assert_eq!(id2, format!("{}-1", ts), "冲突时追加 -1");
        assert_ne!(p1, p2);
        fs::File::create(&p2).unwrap();
        let (id3, _p3) = resolve_snapshot_id(&base, ts);
        assert_eq!(id3, format!("{}-2", ts), "再次冲突追加 -2");
        let _ = fs::remove_dir_all(&base);
    }

    /// 恢复拒绝包含上级目录的条目。
    #[test]
    fn test_restore_rejects_path_traversal() {
        let base = std::env::temp_dir().join(format!("opx_qa_restore_{}", unique_suffix()));
        let _ = fs::create_dir_all(&base);
        let zip_path = base.join("snap.zip");
        {
            let f = fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            // 恶意 entry：尝试逃出 install_path
            zw.start_file("../__opx_qa_escape__.txt", opts).unwrap();
            zw.write_all(b"pwned").unwrap();
            zw.finish().unwrap();
        }
        let install_path = base.join("install");
        let _ = fs::create_dir_all(&install_path);
        let result = extract_zip_to_data_dirs(&zip_path, &[], &install_path, "1.2", None);
        // 清理：含可能被错误写出到上级目录的文件
        let _ = fs::remove_file(base.join("__opx_qa_escape__.txt"));
        let _ = fs::remove_dir_all(&base);
        assert!(
            result.is_err(),
            "restore 应包含 ../ 的 entry 拒绝/归一化（zip-slip 防护）"
        );
    }

    #[test]
    fn upsert_snapshot_meta_is_idempotent_by_id() {
        let make = |note: &str| SnapshotMeta {
            id: "20261217_093104".into(),
            created_at: "2026-12-17T09:31:04+08:00".into(),
            source_key: "nginx".into(),
            source_version: "1.24".into(),
            major_version: Some(1),
            size_bytes: 10,
            format: "zip".into(),
            name: None,
            note: Some(note.into()),
        };
        let mut metas = Vec::new();
        upsert_in_vec(&mut metas, make("first"));
        upsert_in_vec(&mut metas, make("second"));
        assert_eq!(metas.len(), 1, "同一 id 重复写入不新增条目");
        assert_eq!(metas[0].note.as_deref(), Some("second"), "后写覆盖先写");
    }

    /// 兼容旧快照中保存的数据目录绝对路径。
    #[test]
    fn test_restore_allows_absolute_entry_in_data_dir() {
        let base = std::env::temp_dir().join(format!("opx_qa_restore_abs_{}", unique_suffix()));
        let install_path = base.join("install");
        let data_dir = install_path.join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let zip_path = base.join("snap.zip");
        let abs_entry = data_dir.join("payload.txt");
        {
            let f = fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file(abs_entry.to_string_lossy().replace('\\', "/"), opts)
                .unwrap();
            zw.write_all(b"hello").unwrap();
            zw.finish().unwrap();
        }
        extract_zip_to_data_dirs(&zip_path, &[data_dir.clone()], &install_path, "1.2", None)
            .unwrap();
        let restored = fs::read_to_string(&abs_entry).unwrap();
        let _ = fs::remove_dir_all(&base);
        assert_eq!(restored, "hello", "绝对路径条目应恢复到原 data_dir 内");
    }
}
