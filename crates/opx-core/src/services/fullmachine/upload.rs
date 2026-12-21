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
    let meta = manifest::find_by_id(snapshot_id)
        .ok_or_else(|| FullMachineError::SnapshotNotFound(snapshot_id.to_string()))?;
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
    if targets.is_empty() {
        return Err(FullMachineError::NoDestination);
    }

    let mut jobs = Vec::new();
    for dest in targets {
        // 百度 4GiB 单文件上限：入队前大声失败，不上传半截（§5.3）
        if dest.kind == DestinationKind::CloudApi && meta.size_bytes > FULLMACHINE_BAIDU_MAX {
            return Err(FullMachineError::PackageTooLarge);
        }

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
        svc.inner.state.lock().await.upsert(&job).map_err(|e| from_transfer(&e))?;

        let cancel = CancellationToken::new();
        svc.inner
            .handles
            .lock()
            .await
            .insert(job.id.clone(), crate::services::backup_transfer::service::JobHandle {
                cancel: cancel.clone(),
            });
        let svc_clone = svc.clone();
        let job_id = job.id.clone();
        let dest_clone = dest.clone();
        tokio::spawn(async move {
            crate::services::backup_transfer::runner::run_job(&svc_clone, &job_id, &dest_clone, cancel).await;
        });
        jobs.push(job);
    }
    Ok(jobs)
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
}
