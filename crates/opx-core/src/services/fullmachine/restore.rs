//! 整机还原编排（§4.4 七步）：目标预检 → 下 sidecar → 下载+sha → 复查 →
//! 解压 → 原子替换（失败逆序回滚）→ token 重生（命令层）→ 增量扫描。
//!
//! 安全边界：`remote_key` 命令层 + core 双重校验；本地落点只由已校验的
//! `snapshot_id` + 当前 `paths::app_root()` 构造（§8.1，不接受前端传路径）。

use std::path::Path;

use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::integrity::normalize_expected_hex;
use crate::services::backup_transfer::model::{RemoteBackupEntry, RemoteEntryKind, Secret};
use crate::services::backup_transfer::restore_support::{resolve_cred, resolve_dest};
use crate::services::backup_transfer::service::TransferService;
use crate::utils::paths;

use super::restore_staging;

use super::error::{completed_payload, from_transfer, progress_payload, FullMachineError};
use super::event_degrade::{emit_completed, emit_progress};
use super::model::{FullMachinePhase, FullMachineRestoreResult};
use super::{redact, restore_support as support, target};

/// `download_and_restore_fullmachine` 的 core 实现（token 重生由命令层负责）。
pub async fn download_and_restore(
    svc: &TransferService,
    dest_id: &str,
    remote_key: &str,
    current_version: &str,
    allow_runtime_config: bool,
    finish: impl FnOnce(FullMachineRestoreResult) -> Result<FullMachineRestoreResult, FullMachineError> + Send + 'static,
) -> Result<FullMachineRestoreResult, FullMachineError> {
    // 0. 不可信 key 双重校验（命令层也会校验；这里是 core 边界）
    let (snapshot_id, kind) = crate::services::backup_transfer::model::validate_remote_key(remote_key)
        .map_err(|e| from_transfer(&e))?;
    if kind != RemoteEntryKind::SnapshotZip {
        return Err(FullMachineError::InvalidPath("remote key must point to a zip".into()));
    }

    let dest = resolve_dest(svc, dest_id).await.map_err(|e| from_transfer(&e))?;
    let cred: Option<Secret> = resolve_cred(svc, &dest).map_err(|e| from_transfer(&e))?;
    let backend = svc
        .inner
        .backends
        .get(&dest.kind)
        .map_err(|e| from_transfer(&e))?;

    let guard = std::sync::Arc::new(restore_staging::try_acquire(&snapshot_id)?);
    let staging = restore_staging::staging_dir(&snapshot_id)?;
    let app_root = paths::app_root();
    // 先返回覆盖确认或真实冲突，不为一次确认重复下载整个 ZIP。
    target::check_target_empty(&app_root, allow_runtime_config)?;
    restore_staging::prepare_staging(&staging)?;
    let cancel = CancellationToken::new();

    let result = restore_inner(
        svc,
        backend.as_ref(),
        &dest,
        cred.as_ref(),
        remote_key,
        &snapshot_id,
        current_version,
        allow_runtime_config,
        &app_root,
        finish,
        guard.clone(),
        &staging,
        &cancel,
    )
    .await;

    // 落地中断或回滚不完整时保留现场；下次 prepare_staging 也不会覆盖原数据。
    if result.is_ok() || !staging.join("seed-backup").try_exists().unwrap_or(true) {
        let dir = staging.clone();
        let _ = tokio::task::spawn_blocking(move || restore_staging::cleanup_after_restore(&dir)).await;
    }
    match &result {
        Ok(r) => emit_completed(
            svc.inner.sink.as_ref(),
            &completed_payload("Succeeded", "Restore", Some(r.snapshot_id.clone()), None),
        ),
        Err(e) => emit_completed(
            svc.inner.sink.as_ref(),
            &completed_payload("Failed", "Restore", Some(snapshot_id.clone()), Some(e.to_i18n_key())),
        ),
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn restore_inner(
    svc: &TransferService,
    backend: &dyn crate::services::backup_transfer::backend::TransferBackend,
    dest: &crate::services::backup_transfer::model::Destination,
    cred: Option<&Secret>,
    remote_key: &str,
    snapshot_id: &str,
    current_version: &str,
    allow_runtime_config: bool,
    app_root: &Path,
    finish: impl FnOnce(FullMachineRestoreResult) -> Result<FullMachineRestoreResult, FullMachineError> + Send + 'static,
    guard: std::sync::Arc<tokio::sync::MutexGuard<'static, ()>>,
    staging: &Path,
    cancel: &CancellationToken,
) -> Result<FullMachineRestoreResult, FullMachineError> {
    let sink = svc.inner.sink.as_ref();
    let emit = |phase: FullMachinePhase, done: u64, total: u64| {
        emit_progress(sink, &progress_payload(phase, done, total, Some(snapshot_id.to_string())));
    };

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

    // 1. [先 sidecar] 下 .zip.sha256 → expected hex
    emit(FullMachinePhase::Listing, 0, 0);
    let checksum_path = staging.join(format!("{snapshot_id}.zip.sha256"));
    backend
        .download_remote(dest, cred, &zip_entry.checksum_entry(), &checksum_path, cancel)
        .await
        .map_err(|e| match e {
            TransferError::RemoteNotFound(_) => FullMachineError::ChecksumMissing {
                snapshot_id: snapshot_id.to_string(),
            },
            other => from_transfer(&other),
        })?;
    let checksum_bytes = std::fs::read(&checksum_path)
        .map_err(|e| FullMachineError::Io(format!("read sidecar: {e}")))?;
    let expected = normalize_expected_hex(&checksum_bytes).map_err(|e| from_transfer(&e))?;

    // 2. [下载+校验] 下 .zip → .part，流式 hash
    emit(FullMachinePhase::Downloading, 0, 0);
    let part = staging.join(format!("{snapshot_id}.zip.part"));
    let downloaded = backend
        .download_remote(dest, cred, &zip_entry, &part, cancel)
        .await
        .map_err(|e| from_transfer(&e))?;
    emit(FullMachinePhase::Downloading, downloaded.bytes_written, downloaded.bytes_written);
    support::verify_expected(&downloaded.sha256_hex, &expected, snapshot_id)?;
    // 校验通过后 .part 改名为固定文件名 <snapshot_id>.zip：最终 zip 路径稳定，
    // 安全软件按同一路径加白；后续从 .zip 解压（不再从 .part 读）。
    let zip = staging.join(format!("{snapshot_id}.zip"));
    std::fs::rename(&part, &zip)
        .map_err(|e| FullMachineError::Io(format!("finalize zip: {e}")))?;

    emit(FullMachinePhase::VerifyingTarget, 0, 0);
    target::check_target_empty(app_root, allow_runtime_config)?;
    emit(FullMachinePhase::Extracting, 0, 0);
    let (svc, app_root, staging) = (svc.clone(), app_root.to_owned(), staging.to_owned());
    let (snapshot_id, current_version) = (snapshot_id.to_owned(), current_version.to_owned());
    tokio::task::spawn_blocking(move || {
        // 解压、扫描、换入和命令层收尾均是同步 IO；取消等待也不能提前释放目录互斥。
        let _guard = guard;
        let expand = staging.join("expand");
        std::fs::create_dir_all(&expand)
            .map_err(|e| FullMachineError::Io(format!("mkdir expand: {e}")))?;
        support::extract_zip(&zip, &expand)?;
        let embedded = support::read_embedded_meta(&expand, &snapshot_id)?;
        support::check_version(&embedded.snapshot.opx_version, &current_version)?;
        let sink = svc.inner.sink.as_ref();
        emit_progress(sink, &progress_payload(FullMachinePhase::Landing, 0, 0, Some(snapshot_id.clone())));
        let seed = staging.join("seed-backup");
        // 阻止目的地编辑在目录换入和内存同步之间写回旧配置。
        let mut config = svc.inner.config.blocking_lock();
        let (restored_roots, mut journal) = support::land_assets(&app_root, &expand, &seed, allow_runtime_config)?;
        let result = (|| {
            let new_config = crate::services::backup_transfer::config::load_config().map_err(|e| from_transfer(&e))?;
            let policy = crate::services::backup_transfer::policy::resolve_policy().map_err(|e| from_transfer(&e))?;
            let settings = crate::utils::settings::read_settings()
                .map_err(|e| FullMachineError::Io(format!("read restored settings: {e}")))?;
            let result = finish(FullMachineRestoreResult {
                snapshot_id: snapshot_id.clone(),
                opx_version: embedded.snapshot.opx_version,
                restored_roots,
                needs_refill: redact::needs_refill_items(&embedded.snapshot.redacted_fields, &settings.ddns_provider),
                web_token_regenerated: false,
                applied_incrementals: scan_incrementals(&embedded.snapshot.created_at),
                error_code: None,
            })?;
            *config = new_config;
            *svc.inner.policy.write().unwrap() = policy;
            Ok(result)
        })();
        if result.is_err() {
            support::rollback_landing(&app_root, &mut journal)?;
            crate::services::backup_transfer::restore_support::cleanup_staging(&seed);
        } else {
            let bytes = downloaded.bytes_written;
            emit_progress(sink, &progress_payload(FullMachinePhase::Done, bytes, bytes, Some(snapshot_id)));
        }
        result
    }).await.map_err(|e| FullMachineError::Io(format!("restore worker: {e}")))?
}

/// 扫描 config/installed.json 中每个实例，列出 created_at 晚于基线的增量快照 id（§3.3）。
fn scan_incrementals(baseline_created_at: &str) -> Vec<String> {
    use crate::models::software::InstalledSoftwareList;
    use crate::services::software_manager::backup;
    use chrono::DateTime;

    let installed_path = paths::config_dir().join("installed.json");
    let Ok(bytes) = std::fs::read(&installed_path) else {
        return Vec::new();
    };
    let Ok(list) = serde_json::from_slice::<InstalledSoftwareList>(&bytes) else {
        return Vec::new();
    };
    let Ok(base) = DateTime::parse_from_rfc3339(baseline_created_at) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for sw in list.software {
        let Ok(metas) = backup::list_snapshots(&sw.id) else {
            continue;
        };
        for m in metas {
            if let Ok(created) = DateTime::parse_from_rfc3339(&m.created_at) {
                if created > base {
                    result.push(m.id);
                }
            }
        }
    }
    result.sort();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_remote_key_accepts_fullmachine_key() {
        let (id, kind) = crate::services::backup_transfer::model::validate_remote_key(
            "fullmachine/20261221_090000.zip",
        )
        .unwrap();
        assert_eq!(id, "20261221_090000");
        assert_eq!(kind, RemoteEntryKind::SnapshotZip);
    }

    #[test]
    fn validate_remote_key_rejects_escape() {
        assert!(crate::services::backup_transfer::model::validate_remote_key(
            "../fullmachine/20261221_090000.zip"
        )
        .is_err());
        assert!(crate::services::backup_transfer::model::validate_remote_key(
            "fullmachine/not-a-snapshot.zip"
        )
        .is_err());
    }

    #[test]
    fn check_version_rejects_newer_baseline() {
        assert!(support::check_version("9.0.1", "0.5.12").is_err());
        assert!(support::check_version("0.4.0", "0.5.12").is_ok());
        assert!(support::check_version("0.5.12", "0.5.12").is_ok());
        assert!(support::check_version("vX", "vY").is_ok(), "无法解析则跳过");
    }
}
