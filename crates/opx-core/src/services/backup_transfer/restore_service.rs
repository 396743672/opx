//! 远程恢复编排（04-remote-restore-spec §2.4 / §4）：列远端 → 下 sidecar → 校验 →
//! 落 zip → 重建 manifest。只放公共 API 与编排；下载 IO 在 `backends/*`，与 `runner.rs` 对称。
//!
//! 安全边界：`remote_key` 只用于向后端索取远端对象；本地落点永远由
//! `target_installed_id` + 已校验的 `snapshot_id` 构造（§6.1）。

use std::path::Path;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::models::software::SnapshotMeta;
use crate::services::software_manager::backup;
use crate::utils::paths;

use super::backend::TransferBackend;
use super::config::new_id;
use super::error::TransferError;
use super::integrity::normalize_expected_hex;
use super::model::{
    validate_remote_key, Destination, DownloadResult, ManualSnapshotMeta, ManifestSource,
    RemoteBackupEntry, RemoteEntryKind, Secret,
};
use super::restore_enrich::enrich_manifests;
use super::restore_support::{
    checksum_or_missing, cleanup_staging, completed, ensure_installed, parse_manifest_sidecar,
    phase, resolve_cred, resolve_dest, spawn_progress, stop_progress, verify_digest,
};
use super::service::{snapshot_zip_path, TransferService};

/// 命令 `list_remote_backups`：列远端 `<snapshot_id>.zip`（含 sidecar 摘要补读）。
///
/// 错误语义严格分两段（IA-fix §1.4）：段 1 列远端失败照旧上抛；段 2 补读 sidecar
/// **永不返回 Err**（读不到只是该行 `manifest = None`）。
pub async fn list_remote_backups(
    svc: &TransferService,
    dest_id: &str,
) -> Result<Vec<RemoteBackupEntry>, TransferError> {
    // 段 1（原样保留，错误照旧上抛）：列远端
    let dest = resolve_dest(svc, dest_id).await?;
    let backend = svc.inner.backends.get(&dest.kind)?;
    let cred = resolve_cred(svc, &dest)?;
    let mut entries = tokio::time::timeout(
        Duration::from_secs(15),
        backend.list_remote(&dest, cred.as_ref()),
    )
    .await
    .map_err(|_| TransferError::Timeout)??;

    // 段 2（新增，绝不 Err）：补读 sidecar 摘要供列表展示与实例匹配
    enrich_manifests(backend.as_ref(), &dest, cred.as_ref(), &mut entries).await;
    Ok(entries)
}

/// 命令 `download_remote_backup` 的 core 实现：校验顺序钉死，失败绝不落半截 zip。
pub async fn download_verified(
    svc: &TransferService,
    dest_id: &str,
    remote_key: &str,
    target_installed_id: &str,
) -> Result<DownloadResult, TransferError> {
    // 0. 不可信 key 双重校验（命令层也会校验；这里是 core 边界）
    let (snapshot_id, kind) = validate_remote_key(remote_key)?;
    if kind != RemoteEntryKind::SnapshotZip {
        return Err(TransferError::InvalidPath("remote key must point to a zip".into()));
    }
    let dest = resolve_dest(svc, dest_id).await?;
    ensure_installed(svc, target_installed_id)?;
    let backend = svc.inner.backends.get(&dest.kind)?;
    let cred = resolve_cred(svc, &dest)?;

    let staging = paths::data_dir()
        .join("backup_transfer")
        .join("inbox")
        .join(new_id());
    std::fs::create_dir_all(&staging)
        .map_err(|e| TransferError::Io(format!("create staging: {e}")))?;
    let part = staging.join(format!("{snapshot_id}.zip.part"));
    let progress = spawn_progress(svc, dest_id, &snapshot_id, part.clone());
    let cancel = CancellationToken::new();

    let result = download_inner(
        svc,
        backend.as_ref(),
        &dest,
        cred.as_ref(),
        remote_key,
        &snapshot_id,
        target_installed_id,
        &staging,
        &cancel,
    )
    .await;
    stop_progress(progress);

    match result {
        Ok((size, sha, source)) => {
            phase(svc, dest_id, &snapshot_id, "done", size, size);
            cleanup_staging(&staging);
            completed(svc, dest_id, &snapshot_id, "Succeeded", source, None);
            Ok(DownloadResult {
                snapshot_id,
                installed_id: target_installed_id.to_string(),
                destination_id: dest_id.to_string(),
                size_bytes: size,
                sha256_hex: sha,
                manifest_source: source,
                error_code: None,
            })
        }
        Err(e) => {
            let code = e.to_i18n_key();
            cleanup_staging(&staging);
            completed(
                svc,
                dest_id,
                &snapshot_id,
                "Failed",
                ManifestSource::None,
                Some(code),
            );
            Err(e)
        }
    }
}

/// 下载主体：1 sidecar → 2 zip+hash → 3 比对 → 4 落地 → 5 重建 manifest。
#[allow(clippy::too_many_arguments)]
async fn download_inner(
    svc: &TransferService,
    backend: &dyn TransferBackend,
    dest: &Destination,
    cred: Option<&Secret>,
    remote_key: &str,
    snapshot_id: &str,
    target_installed_id: &str,
    staging: &Path,
    cancel: &CancellationToken,
) -> Result<(u64, String, ManifestSource), TransferError> {
    phase(svc, &dest.id, snapshot_id, "listing", 0, 0);
    let zip_entry = RemoteBackupEntry {
        key: remote_key.to_string(),
        snapshot_id: snapshot_id.to_string(),
        filename: format!("{snapshot_id}.zip"),
        kind: RemoteEntryKind::SnapshotZip,
        size_bytes: 0,
        modified_at: None,
        has_manifest: true,
        has_checksum: true,
        manifest: None,
    };

    // 1. 先取校验 sidecar（缺失即拒绝，无校验基线）
    let checksum_path = staging.join(format!("{snapshot_id}.zip.sha256"));
    backend
        .download_remote(dest, cred, &zip_entry.checksum_entry(), &checksum_path, cancel)
        .await
        .map_err(|e| checksum_or_missing(e, snapshot_id))?;
    let expected = normalize_expected_hex(&std::fs::read(&checksum_path)
        .map_err(|e| TransferError::Io(format!("read checksum sidecar: {e}")))?)?;

    let manifest_path = staging.join(format!("{snapshot_id}.manifest.json"));
    let manifest_bytes = match backend
        .download_remote(dest, cred, &zip_entry.manifest_entry(), &manifest_path, cancel)
        .await
    {
        Ok(_) => Some(std::fs::read(&manifest_path)
            .map_err(|e| TransferError::Io(format!("read manifest sidecar: {e}")))?),
        Err(TransferError::RemoteNotFound(_)) => None, // 旧备份：走手动补录
        Err(e) => return Err(e),
    };

    // 2. 下载 zip（流式算 hash）
    phase(svc, &dest.id, snapshot_id, "downloading", 0, 0);
    let part = staging.join(format!("{snapshot_id}.zip.part"));
    let downloaded = backend
        .download_remote(dest, cred, &zip_entry, &part, cancel)
        .await?;

    // 3. 比对不符 → 不落 zip（清理由外层统一做）
    phase(svc, &dest.id, snapshot_id, "verifying", downloaded.bytes_written, downloaded.bytes_written);
    verify_digest(&downloaded.sha256_hex, &expected, &dest.id, snapshot_id)?;

    // 4. 原子落地（Windows 只读位由 persist_keeping_readonly 处理）
    phase(svc, &dest.id, snapshot_id, "landing", downloaded.bytes_written, downloaded.bytes_written);
    let final_dir = paths::data_dir().join("backups").join(target_installed_id);
    std::fs::create_dir_all(&final_dir)
        .map_err(|e| TransferError::Io(format!("create backups dir: {e}")))?;
    let final_zip = final_dir.join(format!("{snapshot_id}.zip"));
    let mut candidate = tempfile::NamedTempFile::new_in(&final_dir)
        .map_err(|e| TransferError::Io(format!("create landing temp: {e}")))?;
    {
        use std::io::Write;
        let mut src = std::fs::File::open(&part)
            .map_err(|e| TransferError::Io(format!("open staging zip: {e}")))?;
        let dst = candidate.as_file_mut();
        std::io::copy(&mut src, dst)
            .map_err(|e| TransferError::Io(format!("copy to landing temp: {e}")))?;
        dst.flush()
            .map_err(|e| TransferError::Io(format!("flush landing temp: {e}")))?;
        dst.sync_all()
            .map_err(|e| TransferError::Io(format!("sync landing temp: {e}")))?;
    }
    paths::persist_keeping_readonly(candidate, &final_zip)
        .map_err(|e| TransferError::Io(format!("persist zip: {e}")))?;

    // 5. 重建 manifest（sidecar 自动；无 sidecar 留 None，等 import_remote_manifest）
    let source = match manifest_bytes {
        Some(bytes) => {
            rebuild_manifest(target_installed_id, snapshot_id, &bytes)?;
            ManifestSource::Sidecar
        }
        None => ManifestSource::None,
    };
    Ok((downloaded.bytes_written, downloaded.sha256_hex, source))
}

/// 解析 sidecar 并 upsert 进本地 manifest；schema 未知大声失败。
fn rebuild_manifest(
    target_installed_id: &str,
    snapshot_id: &str,
    bytes: &[u8],
) -> Result<(), TransferError> {
    let sidecar = parse_manifest_sidecar(bytes, snapshot_id)?;
    let max_keep = crate::utils::settings::read_settings()
        .unwrap_or_default()
        .snapshot_keep
        .max(1) as usize;
    backup::upsert_snapshot_meta(target_installed_id, sidecar.snapshot, max_keep)
        .map_err(|e| TransferError::Io(format!("upsert snapshot meta: {e:#}")))
}

/// 命令 `import_remote_manifest`：旧备份手动补录，zip 必须已落地。
pub async fn import_remote_manifest(
    svc: &TransferService,
    dest_id: &str,
    remote_key: &str,
    target_installed_id: &str,
    manual: ManualSnapshotMeta,
) -> Result<SnapshotMeta, TransferError> {
    let (snapshot_id, kind) = validate_remote_key(remote_key)?;
    if kind != RemoteEntryKind::SnapshotZip {
        return Err(TransferError::InvalidPath("remote key must point to a zip".into()));
    }
    // 目的地必须存在（D3：凭证只在桌面录入），但不读取其 secret
    let dest_exists = svc
        .inner
        .config
        .lock()
        .await
        .items
        .iter()
        .any(|d| d.id == dest_id && d.deleted_at.is_none());
    if !dest_exists {
        return Err(TransferError::NoDestination);
    }
    ensure_installed(svc, target_installed_id)?;
    if manual.source_key.trim().is_empty()
        || manual.source_version.trim().is_empty()
        || manual.created_at.trim().is_empty()
    {
        return Err(TransferError::InvalidPath("manual meta required fields".into()));
    }
    chrono::DateTime::parse_from_rfc3339(&manual.created_at)
        .map_err(|_| TransferError::InvalidPath("manual created_at RFC3339".into()))?;
    let zip = snapshot_zip_path(target_installed_id, &snapshot_id);
    let size_bytes = std::fs::metadata(&zip)
        .map_err(|_| TransferError::RemoteNotFound(remote_key.to_string()))?
        .len();
    let meta = SnapshotMeta {
        id: snapshot_id,
        created_at: manual.created_at,
        source_key: manual.source_key,
        source_version: manual.source_version.clone(),
        major_version: backup::parse_major_version(&manual.source_version),
        size_bytes,
        format: "zip".to_string(),
        name: manual.name,
        note: manual.note,
    };
    let max_keep = crate::utils::settings::read_settings()
        .unwrap_or_default()
        .snapshot_keep
        .max(1) as usize;
    backup::upsert_snapshot_meta(target_installed_id, meta.clone(), max_keep)
        .map_err(|e| TransferError::Io(format!("upsert snapshot meta: {e:#}")))?;
    Ok(meta)
}
