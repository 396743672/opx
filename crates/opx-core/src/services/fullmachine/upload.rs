//! 整机包上传（§5）：复用 `TransferService` 的 5 后端 + 8MiB 分片 / 断点续传 /
//! sha256 / sidecar，仅以 `package_kind=FullMachine` 分支。不改 trait、不改 5 后端。
//!
//! 整机 job：`installed_id=__fullmachine__`、`source_key=fullmachine`、
//! `software_name=整机基线`、远端目录固定 `fullmachine/`，文件名 `<id>.zip`。

use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::config::{new_id, now_rfc3339};
use crate::services::backup_transfer::model::{
    Destination, DestinationKind, JobStatus, PackageKind, RemotePath, TransferJob,
};
use crate::services::backup_transfer::service::TransferService;

use super::error::{from_transfer, FullMachineError};
use super::manifest;
use super::model::{FULLMACHINE_BAIDU_MAX, FULLMACHINE_SENTINEL_ID, FULLMACHINE_SOURCE_KEY, FULLMACHINE_SOFTWARE_NAME};

/// `upload_fullmachine_snapshot(snapshot_id, dest_ids)` 的 core 实现（入队即返回）。
pub async fn enqueue_upload(
    svc: &TransferService,
    snapshot_id: &str,
    dest_ids: &[String],
) -> Result<Vec<TransferJob>, FullMachineError> {
    if dest_ids.is_empty() {
        return Err(FullMachineError::NoDestination);
    }

    let cfg = svc.inner.config.lock().await.clone();
    let targets: Vec<Destination> = cfg
        .items
        .iter()
        .filter(|d| dest_ids.contains(&d.id))
        .filter(|d| d.enabled && d.deleted_at.is_none())
        .cloned()
        .collect();
    // 不能静默跳过已删除/禁用的目的地：其余任务成功后将触发本地清理。
    if targets.len() != dest_ids.iter().collect::<std::collections::HashSet<_>>().len() {
        return Err(FullMachineError::NoDestination);
    }

    for dest in &targets {
        crate::services::backup_transfer::validate_keep(dest.keep_count)
            .and_then(|_| crate::services::backup_transfer::validate_remote_base(dest))
            .map_err(|e| from_transfer(&e))?;
    }
    let mut state = svc.inner.state.lock().await;
    let meta = manifest::find_by_id(snapshot_id)
        .ok_or_else(|| FullMachineError::SnapshotNotFound(snapshot_id.to_string()))?;
    if state.fullmachine_in_use(snapshot_id) {
        return Err(FullMachineError::InUse(snapshot_id.to_string()));
    }
    if meta.size_bytes > FULLMACHINE_BAIDU_MAX
        && targets.iter().any(|d| d.kind == DestinationKind::CloudApi)
    {
        return Err(FullMachineError::PackageTooLarge);
    }

    let mut jobs = Vec::with_capacity(targets.len());
    for dest in &targets {
        let remote = RemotePath {
            template: "fullmachine/".into(),
            dir: "fullmachine/".into(),
            filename: format!("{snapshot_id}.zip"),
        };
        let now = now_rfc3339();
        let job = TransferJob {
            id: new_id(),
            snapshot_id: snapshot_id.to_string(),
            installed_id: FULLMACHINE_SENTINEL_ID.to_string(),
            destination_id: dest.id.clone(),
            source_key: FULLMACHINE_SOURCE_KEY.to_string(),
            software_name: FULLMACHINE_SOFTWARE_NAME.to_string(),
            software_version: meta.opx_version.clone(),
            snapshot_created_at: meta.created_at.clone(),
            location_key: Some(dest.location_key().map_err(|e| from_transfer(&e))?),
            remote_path: Some(remote),
            status: JobStatus::Queued,
            package_kind: PackageKind::FullMachine,
            bytes_total: meta.size_bytes,
            bytes_sent: 0,
            sha256: Some(meta.sha256_hex.clone()),
            error_code: None,
            created_at: now,
            finished_at: None,
        };
        jobs.push(job);
    }

    // 第一份小文件可能在第二个任务入队前传完。完整登记后再启动，防止误删源文件。
    let mut handles = svc.inner.handles.lock().await;
    state.upsert_batch(&jobs).map_err(|e| from_transfer(&e))?;
    for (job, dest) in jobs.iter().zip(targets) {
        let cancel = CancellationToken::new();
        handles.insert(job.id.clone(), crate::services::backup_transfer::service::JobHandle {
            cancel: cancel.clone(),
        });
        let svc = svc.clone();
        let job_id = job.id.clone();
        tokio::spawn(async move {
            crate::services::backup_transfer::runner::run_job(&svc, &job_id, &dest, cancel).await;
        });
    }
    Ok(jobs)
}

/// 删除整机基线（本地 zip + manifest 条目）。已上传到远端的备份不受影响。
///
/// 该基线仍有上传任务在途（Queued/Running）时拒绝删除：zip 正在被 runner 读取，删了会打断上传。
pub async fn delete_snapshot(
    svc: &TransferService,
    snapshot_id: &str,
) -> Result<(), FullMachineError> {
    let state = svc.inner.state.lock().await;
    if state.fullmachine_in_use(snapshot_id) {
        return Err(FullMachineError::InUse(snapshot_id.to_string()));
    }
    manifest::delete(snapshot_id)
}

/// 上传成功后的自动清理：当该基线的全部上传任务（按目的地取最新一条）都成功时，
/// 删除本地基线（zip + manifest 条目）——本地只是暂存，远端才是备份。
/// 有任一失败/在途则保留基线，便于重试或手动清理。
pub async fn cleanup_after_upload(svc: &TransferService, snapshot_id: &str) {
    let state = svc.inner.state.lock().await;
    let jobs = state.list(Some(FULLMACHINE_SENTINEL_ID));
    if state.fullmachine_in_use(snapshot_id) || !uploads_all_succeeded(&jobs, snapshot_id) {
        return;
    }
    match manifest::delete(snapshot_id) {
        Ok(()) => tracing::info!(snapshot_id = %snapshot_id, "整机基线上传完成，已自动清理本地基线"),
        Err(FullMachineError::SnapshotNotFound(_)) => {} // 另一目的地已完成清理
        Err(e) => tracing::warn!(snapshot_id = %snapshot_id, error = %e.detail(), "整机基线上传后自动清理失败"),
    }
}

/// 纯判断：该整机基线在该批任务（需按 created_at 倒序，`state.list` 的返回顺序）里
/// 每个目的地的最新任务是否都已成功（Succeeded/Skipped）。至少需有一条任务。
pub(crate) fn uploads_all_succeeded(jobs: &[TransferJob], snapshot_id: &str) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut any = false;
    for j in jobs {
        if j.package_kind != PackageKind::FullMachine || j.snapshot_id != snapshot_id {
            continue;
        }
        any = true;
        if seen.insert(j.destination_id.as_str())
            && !matches!(j.status, JobStatus::Succeeded | JobStatus::Skipped)
        {
            return false;
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baidu_limit_constant_is_4gib() {
        assert_eq!(FULLMACHINE_BAIDU_MAX, 4 * 1024 * 1024 * 1024);
    }

    #[test]
    fn sentinel_constants_match_contract() {
        assert_eq!(FULLMACHINE_SENTINEL_ID, "__fullmachine__");
        assert_eq!(FULLMACHINE_SOURCE_KEY, "fullmachine");
        assert_eq!(FULLMACHINE_SOFTWARE_NAME, "整机基线");
    }

    fn fm_job(snapshot: &str, dest: &str, status: JobStatus, created_at: &str) -> TransferJob {
        TransferJob {
            id: format!("job-{dest}-{created_at}"),
            snapshot_id: snapshot.to_string(),
            installed_id: FULLMACHINE_SENTINEL_ID.to_string(),
            destination_id: dest.to_string(),
            source_key: FULLMACHINE_SOURCE_KEY.to_string(),
            software_name: FULLMACHINE_SOFTWARE_NAME.to_string(),
            software_version: "0.5.12".to_string(),
            snapshot_created_at: "2026-12-21T09:00:00+08:00".to_string(),
            location_key: None,
            remote_path: None,
            status,
            package_kind: PackageKind::FullMachine,
            bytes_total: 0,
            bytes_sent: 0,
            sha256: None,
            error_code: None,
            created_at: created_at.to_string(),
            finished_at: None,
        }
    }

    #[test]
    fn cleanup_requires_every_destination_latest_job_succeeded() {
        // 单目的地成功 → 清理
        let ok = vec![fm_job("s1", "d1", JobStatus::Succeeded, "t3")];
        assert!(uploads_all_succeeded(&ok, "s1"));
        // 双目的地：一个成功一个仍在跑 → 不清理
        let running = vec![
            fm_job("s1", "d1", JobStatus::Succeeded, "t3"),
            fm_job("s1", "d2", JobStatus::Running, "t3"),
        ];
        assert!(!uploads_all_succeeded(&running, "s1"));
        // 双目的地都成功 → 清理
        let both = vec![
            fm_job("s1", "d2", JobStatus::Succeeded, "t4"),
            fm_job("s1", "d1", JobStatus::Succeeded, "t3"),
        ];
        assert!(uploads_all_succeeded(&both, "s1"));
        // 幂等命中 Skipped 也算成功
        let skipped = vec![fm_job("s1", "d1", JobStatus::Skipped, "t3")];
        assert!(uploads_all_succeeded(&skipped, "s1"));
    }

    #[test]
    fn cleanup_keeps_baseline_on_failure_and_handles_retry() {
        // 一个失败 → 保留
        let failed = vec![
            fm_job("s1", "d1", JobStatus::Succeeded, "t3"),
            fm_job("s1", "d2", JobStatus::Failed, "t3"),
        ];
        assert!(!uploads_all_succeeded(&failed, "s1"));
        // 重试成功：同目的地旧 Failed 在前（按 created_at 倒序时最新成功在前）→ 只认最新一条 → 清理
        let retried = vec![
            fm_job("s1", "d2", JobStatus::Succeeded, "t5"), // 最新
            fm_job("s1", "d2", JobStatus::Failed, "t3"),    // 旧失败记录
            fm_job("s1", "d1", JobStatus::Succeeded, "t3"),
        ];
        assert!(uploads_all_succeeded(&retried, "s1"));
        // 其它快照/非整机任务不参与判定
        let other = vec![fm_job("s2", "d1", JobStatus::Failed, "t3")];
        assert!(!uploads_all_succeeded(&other, "s1"));
        let instance_job = TransferJob {
            package_kind: PackageKind::Instance,
            ..fm_job("s1", "d1", JobStatus::Succeeded, "t3")
        };
        let mixed = vec![instance_job, fm_job("s1", "d2", JobStatus::Running, "t3")];
        assert!(!uploads_all_succeeded(&mixed, "s1"));
    }
}
