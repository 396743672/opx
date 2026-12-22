//! 整机还原编排（§4.4 七步）：命令层校验 → 下 sidecar → 下载+sha → 空目录 →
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

    // 同一 snapshot_id 进程内互斥：第二个并发还原复用既有 InUse 错误码拒绝，
    // 不共享 staging，杜绝两个任务互相删文件（守卫 RAII 释放名额）。
    let _guard = restore_staging::try_acquire(&snapshot_id)?;
    let staging = restore_staging::staging_dir(&snapshot_id)?;
    let handoff = restore_staging::handoff_dir(&snapshot_id)?;

    // 目标空目录判定必须在建 staging 之前取快照：staging 现在位于 data/ 下，
    // 先建会被 check_target_empty 当成 data 里的用户数据而拒绝。判定结果延后到
    // 原步骤 3 才返回，阶段事件顺序与错误码完全不变。
    let app_root = paths::app_root();
    let target_check = target::check_target_empty(&app_root, allow_runtime_config);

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
        target_check,
        &staging,
        &handoff,
        &cancel,
    )
    .await;

    // 成功与失败统一清理：zip / sidecar / expand / seed-backup 全部删除，
    // 保留 data/fullmachine/inbox/ 空目录（安全软件加白一次永久生效）。
    restore_staging::cleanup_after_restore(&restore_staging::inbox_dir(), &staging, &handoff);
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
    target_check: Result<(), FullMachineError>,
    staging: &Path,
    handoff: &Path,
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

    // 3. [空目录校验] 目标资产根必须空（settings/web-token 按裁决放行；
    //    allow_runtime_config=true 时 dns-accounts.json / destinations.json 也放行）
    //    判定在 staging 创建前已取快照，此处只按原时序返回结果（不改事件顺序/错误码）。
    emit(FullMachinePhase::VerifyingTarget, 0, 0);
    target_check?;

    // 4. [解压] 到 staging/expand，逐 entry 校验 zip slip / CRC / 符号链接
    emit(FullMachinePhase::Extracting, 0, 0);
    let expand = staging.join("expand");
    std::fs::create_dir_all(&expand)
        .map_err(|e| FullMachineError::Io(format!("mkdir expand: {e}")))?;
    support::extract_zip(&zip, &expand)?;
    let embedded = support::read_embedded_meta(&expand, snapshot_id)?;
    support::check_version(&embedded.snapshot.opx_version, current_version)?;

    // 5. [原子替换] apps → data → config → settings.json；失败逆序回滚。
    //    land_assets 会整体替换 app_root/data；staging 若留在 data/fullmachine/inbox
    //    会被一起删掉（连 expand/data 源也没了）。落地前把 staging 整体移到 tmp
    //    交接目录，终态由调用方统一清理；inbox 空目录在清理阶段重建。
    emit(FullMachinePhase::Landing, 0, 0);
    restore_staging::prepare_handoff(handoff)?;
    std::fs::rename(staging, handoff)
        .map_err(|e| FullMachineError::Io(format!("handoff staging: {e}")))?;
    let expand_land = handoff.join("expand");
    let seed_backup = handoff.join("seed-backup");
    let (restored_roots, _journal) =
        support::land_assets(&app_root, &expand_land, &seed_backup, allow_runtime_config)?;

    // 6. [token] 由命令层调 load_or_generate()（core 不依赖 opx-http）
    // 7. [增量扫描] 列出晚于基线 created_at 的增量 id（仅列出，不自动恢复）
    let applied_incrementals = scan_incrementals(&embedded.snapshot.created_at);

    // needs_refill：从内嵌 meta 的 redacted_fields + 还原后 settings 的 ddns_provider 派生
    let settings = crate::utils::settings::read_settings().unwrap_or_default();
    let needs_refill = redact::needs_refill_items(&embedded.snapshot.redacted_fields, &settings.ddns_provider);

    emit(FullMachinePhase::Done, downloaded.bytes_written, downloaded.bytes_written);
    Ok(FullMachineRestoreResult {
        snapshot_id: snapshot_id.to_string(),
        opx_version: embedded.snapshot.opx_version,
        restored_roots,
        needs_refill,
        web_token_regenerated: false, // 命令层 load_or_generate 成功后置 true
        applied_incrementals,
        error_code: None,
    })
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
