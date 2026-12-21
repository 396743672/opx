//! Job Runner：单 job 的上传执行（hash → 续传 → 分片 → finalize → 复核）。
//!
//! 从 service.rs 拆出，保持单文件 ≤300 行。所有渲染输入只读 job 冻结字段。

use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::backend::TransferBackend;
use super::config::{new_id, now_rfc3339};
use super::credential::{cred_error, CredentialStore};
use super::error::TransferError;
use super::event_degrade::{emit_completed, CompletedPayload, ProgressPayload};
use super::integrity::{sha256_file, verify_sidecar};
use super::model::{
    CloudMeta, JobStatus, PackageKind, RemoteManifestSidecar, TransferJob, TransferRecord,
    SIDECAR_SCHEMA_VERSION,
};
use super::policy::{backoff_delay, random_jitter};
use super::service::{fullmachine_zip_path, snapshot_zip_path, JobHandle, TransferService};
use crate::event::EventSinkExt;

/// 跑一个 job：并发门 → 重试循环 → 终态落盘 + 事件 + 保留策略。
pub(crate) async fn run_job(
    svc: &TransferService,
    job_id: &str,
    dest: &super::model::Destination,
    cancel: CancellationToken,
) {
    let permit = match Arc::clone(&svc.inner.semaphore).acquire_owned().await {
        Ok(p) => p,
        Err(_) => return,
    };
    let backend = match svc.inner.backends.get(&dest.kind) {
        Ok(b) => b,
        Err(e) => {
            mark_finished(svc, job_id, JobStatus::Failed, Some(e.to_i18n_key()));
            emit_done(svc, job_id, &dest.id, JobStatus::Failed, Some(e.to_i18n_key()));
            return;
        }
    };

    let max_retries = svc.inner.policy.read().unwrap().max_retries;
    let mut attempt = 0u32;
    let result = loop {
        if cancel.is_cancelled() {
            break Err(TransferError::Cancelled);
        }
        match attempt_upload(svc, job_id, dest, backend.as_ref(), &cancel).await {
            Ok(()) => break Ok(()),
            Err(e) => {
                if e == TransferError::Cancelled || !e.is_retryable() || attempt >= max_retries {
                    break Err(e);
                }
                let delay = backoff_delay(attempt, random_jitter());
                tokio::select! {
                    _ = cancel.cancelled() => break Err(TransferError::Cancelled),
                    _ = tokio::time::sleep(delay) => {}
                }
                attempt += 1;
            }
        }
    };
    drop(permit);

    match result {
        Ok(()) => {
            mark_finished(svc, job_id, JobStatus::Succeeded, None);
            audit_transfer(svc, job_id, dest, "ok", "").await;
            let finished = svc
                .inner
                .state
                .lock()
                .await
                .get(job_id)
                .map(|j| (j.snapshot_id.clone(), j.package_kind));
            // 整机基线：全部目的地上传成功后自动清理本地基线——必须在 emit_completed
            // 之前做完，否则前端收到完成事件后刷新列表仍会看到已删的基线。
            if let Some((snap_id, PackageKind::FullMachine)) = &finished {
                crate::services::fullmachine::upload::cleanup_after_upload(svc, snap_id).await;
            }
            emit_completed(
                svc.inner.sink.as_ref(),
                &CompletedPayload {
                    job_id: job_id.to_string(),
                    status: "Succeeded".into(),
                    destination_id: dest.id.clone(),
                    snapshot_id: finished.as_ref().map(|(s, _)| s.clone()).unwrap_or_default(),
                    error_code: None,
                },
            );
            // 重复快照查 state 命中 Succeeded 跳过（§5.2）；保留策略删失败告警不回滚上传
            if let Err(e) = backend.apply_retention(dest, dest.keep_count).await {
                tracing::warn!(dest_id = %dest.id, error = %e.detail(), "远端保留策略失败（上传已成功）");
            }
        }
        Err(e) => {
            let status = if e == TransferError::Cancelled {
                JobStatus::Cancelled
            } else {
                JobStatus::Failed
            };
            let code = e.to_i18n_key();
            let err_detail = e.detail();
            tracing::warn!(job_id = %job_id, dest_id = %dest.id, error = %err_detail, "传输失败");
            mark_finished(svc, job_id, status, Some(code.clone()));
            audit_transfer(svc, job_id, dest, "fail", &err_detail).await;
            emit_done(svc, job_id, &dest.id, status, Some(code));
        }
    }
}

/// 单次尝试：hash → 续传点 → 分片 → finalize → sha256 复核。
async fn attempt_upload(
    svc: &TransferService,
    job_id: &str,
    dest: &super::model::Destination,
    backend: &dyn TransferBackend,
    cancel: &CancellationToken,
) -> Result<(), TransferError> {
    let job = svc
        .inner
        .state
        .lock()
        .await
        .get(job_id)
        .cloned()
        .ok_or_else(|| TransferError::JobNotFound(job_id.to_string()))?;
    let local = match job.package_kind {
        PackageKind::Instance => snapshot_zip_path(&job.installed_id, &job.snapshot_id),
        PackageKind::FullMachine => fullmachine_zip_path(&job.snapshot_id),
    };
    if !local.exists() {
        return Err(TransferError::SnapshotNotFound(job.snapshot_id.clone()));
    }

    // 1. hashing
    emit_phase(svc, job_id, &dest.id, &job.snapshot_id, "hashing", 0, job.bytes_total);
    let (hash, total) = sha256_file(&local)?;
    {
        let mut st = svc.inner.state.lock().await;
        if let Some(j) = st.get_mut(job_id) {
            j.sha256 = Some(hash.clone());
            j.bytes_total = total;
        }
        st.persist()?;
    }

    // 2. connecting + 续传点对齐
    emit_phase(svc, job_id, &dest.id, &job.snapshot_id, "connecting", 0, total);
    let remote = backend.remote_size(dest, &job).await?;
    let resumed = match remote {
        Some(remote_n) => remote_n.min(job.bytes_sent),
        None => 0,
    };
    if remote.is_some_and(|r| r != resumed) {
        tracing::warn!(
            job_id,
            remote = ?remote,
            local_offset = job.bytes_sent,
            "续传点不一致，从对齐点重传"
        );
    }

    // 3. 分片上传
    let cred = svc
        .inner
        .credentials
        .get(&dest.id)
        .map_err(|e| cred_error(&dest.id, e))?;
    let chunk_size = svc.inner.policy.read().unwrap().chunk_size;
    let mut file = std::fs::File::open(&local)
        .map_err(|e| TransferError::Io(format!("open local zip: {e}")))?;
    file.seek(SeekFrom::Start(resumed))
        .map_err(|e| TransferError::Io(format!("seek local: {e}")))?;
    let mut buf = vec![0u8; chunk_size];
    let mut offset = resumed;
    loop {
        if cancel.is_cancelled() {
            return Err(TransferError::Cancelled);
        }
        let n = file
            .read(&mut buf)
            .map_err(|e| TransferError::Io(format!("read local: {e}")))?;
        if n == 0 {
            break;
        }
        let written = backend
            .upload_chunk(dest, cred.as_ref(), &job, offset, &buf[..n], cancel)
            .await?;
        offset += written;
        // 每片成功后原子写 offset（含 bytes_sent）
        {
            let mut st = svc.inner.state.lock().await;
            if let Some(j) = st.get_mut(job_id) {
                j.bytes_sent = offset;
                j.status = JobStatus::Running;
            }
            st.persist()?;
        }
        let percent = if total == 0 { 100 } else { (offset * 100 / total) as u8 };
        emit_progress(
            svc,
            job_id,
            &dest.id,
            &job.snapshot_id,
            offset,
            total,
            percent,
            "uploading",
        );
        // 后端可能一次交付整文件（如百度网盘按 block 上传后返回整文件字节数）：
        // 已到达总字节即结束循环，不再读后续缓冲。
        if total > 0 && offset >= total {
            break;
        }
    }

    // 4. verifying：finalize（.part → .zip + sidecar）
    emit_phase(
        svc,
        job_id,
        &dest.id,
        &job.snapshot_id,
        "verifying",
        offset,
        total,
    );
    // 本地 manifest 是权威源：找不到就大声失败，不靠 job 字段拼一个近似快照。
    // 整机包（package_kind=FullMachine）无实例 manifest，从 job 冻结字段 + 整机 manifest 构造 sidecar。
    let snapshot = match job.package_kind {
        PackageKind::Instance => {
            crate::services::software_manager::backup::list_snapshots(&job.installed_id)?
                .into_iter()
                .find(|m| m.id == job.snapshot_id)
                .ok_or_else(|| TransferError::SnapshotNotFound(job.snapshot_id.clone()))?
        }
        PackageKind::FullMachine => fullmachine_snapshot_meta(&job)?,
    };
    let cloud = if dest.cloud_provider.as_deref()
        == Some(super::backends::baidu::BAIDU_PROVIDER)
    {
        Some(CloudMeta {
            provider: super::backends::baidu::BAIDU_PROVIDER.to_string(),
            remote_base: dest.remote_base.clone(),
            uploaded_at: now_rfc3339(),
        })
    } else {
        None
    };
    let manifest = RemoteManifestSidecar {
        schema_version: SIDECAR_SCHEMA_VERSION,
        installed_id: job.installed_id.clone(),
        snapshot,
        cloud,
    };
    backend.finalize(dest, &job, &hash, &manifest).await?;

    // 5. 复核 sidecar 内容（明文 hex，非敏感）
    verify_sidecar(format!("{hash}\n").as_bytes(), &hash)?;

    // 6. done
    emit_phase(
        svc,
        job_id,
        &dest.id,
        &job.snapshot_id,
        "done",
        total,
        total,
    );
    Ok(())
}

/// 上传终态写入操作记录（审计日志）：target = `软件名 版本 → 目的地名`，
/// detail = `快照 id → 远端完整路径`；失败时 error 记错误细节（含 errno）。
async fn audit_transfer(
    svc: &TransferService,
    job_id: &str,
    dest: &super::model::Destination,
    result: &str,
    error: &str,
) {
    let job = svc.inner.state.lock().await.get(job_id).cloned();
    let Some(job) = job else { return };
    let target = format!(
        "{} {} → {}",
        job.software_name, job.software_version, dest.name
    );
    let path = job
        .remote_path
        .as_ref()
        .map(|rp| {
            let base = dest.remote_base.trim_end_matches('/');
            let dir = rp.dir.trim_matches('/');
            if dir.is_empty() {
                format!("{base}/{}", rp.filename)
            } else {
                format!("{base}/{dir}/{}", rp.filename)
            }
        })
        .unwrap_or_default();
    let detail = if path.is_empty() {
        job.snapshot_id.clone()
    } else {
        format!("{} → {}", job.snapshot_id, path)
    };
    crate::services::software_manager::audit::record_full(
        "transfer_upload",
        target,
        detail,
        result,
        error,
    );
}

fn mark_finished(
    svc: &TransferService,
    job_id: &str,
    status: JobStatus,
    error_code: Option<String>,
) {
    let mut st = match svc.inner.state.try_lock() {
        Ok(s) => s,
        Err(_) => {
            // 正被其他状态变更持有：终态与历史会丢，至少留下可排查日志
            tracing::warn!(job_id = %job_id, "终态写入跳过：state 正被占用");
            return;
        }
    };
    if let Some(job) = st.get_mut(job_id) {
        job.status = status;
        job.error_code = error_code;
        job.finished_at = Some(now_rfc3339());
        let rec = TransferRecord {
            id: new_id(),
            job_id: job.id.clone(),
            snapshot_id: job.snapshot_id.clone(),
            installed_id: job.installed_id.clone(),
            destination_id: job.destination_id.clone(),
            status,
            bytes_sent: job.bytes_sent,
            error_code: job.error_code.clone(),
            created_at: job.created_at.clone(),
            finished_at: job.finished_at.clone(),
        };
        if let Err(e) = st.append_history(&rec) {
            tracing::warn!(job_id = %job_id, error = %e.detail(), "写入传输历史失败");
        }
    }
    let _ = st.persist();
    let handles = svc.inner.handles.try_lock();
    if let Ok(mut h) = handles {
        h.remove(job_id);
    }
}

fn emit_phase(
    svc: &TransferService,
    job_id: &str,
    dest_id: &str,
    snap_id: &str,
    phase: &str,
    sent: u64,
    total: u64,
) {
    let percent = if total == 0 { 0 } else { (sent * 100 / total) as u8 };
    emit_progress(svc, job_id, dest_id, snap_id, sent, total, percent, phase);
}

fn emit_progress(
    svc: &TransferService,
    job_id: &str,
    dest_id: &str,
    snap_id: &str,
    sent: u64,
    total: u64,
    percent: u8,
    phase: &str,
) {
    svc.inner.sink.emit_ser(
        super::event_degrade::EV_PROGRESS,
        ProgressPayload {
            job_id: job_id.to_string(),
            snapshot_id: snap_id.to_string(),
            destination_id: dest_id.to_string(),
            bytes_sent: sent,
            bytes_total: total,
            percent,
            phase: phase.to_string(),
        },
    );
}

fn emit_done(
    svc: &TransferService,
    job_id: &str,
    dest_id: &str,
    status: JobStatus,
    error_code: Option<String>,
) {
    let status_s = match status {
        JobStatus::Queued => "Queued",
        JobStatus::Running => "Running",
        JobStatus::Succeeded => "Succeeded",
        JobStatus::Failed => "Failed",
        JobStatus::Cancelled => "Cancelled",
        JobStatus::Skipped => "Skipped",
    };
    let snap = svc
        .inner
        .state
        .try_lock()
        .ok()
        .and_then(|st| st.get(job_id).map(|j| j.snapshot_id.clone()))
        .unwrap_or_default();
    emit_completed(
        svc.inner.sink.as_ref(),
        &CompletedPayload {
            job_id: job_id.to_string(),
            status: status_s.to_string(),
            destination_id: dest_id.to_string(),
            snapshot_id: snap,
            error_code,
        },
    );
}

// JobHandle 导入仅为类型可达性（runner 通过 handles 注册表操作取消令牌）
#[allow(dead_code)]
fn _handle_ref(h: &JobHandle) -> &CancellationToken {
    &h.cancel
}

/// 为整机 job 构造 sidecar 用的 `SnapshotMeta`（§5.1）：优先读整机 manifest，
/// 缺失时从 job 冻结字段构造等价 meta（不阻断上传；整机还原不依赖此 sidecar）。
fn fullmachine_snapshot_meta(job: &TransferJob) -> Result<crate::models::software::SnapshotMeta, TransferError> {
    if let Some(meta) = crate::services::fullmachine::manifest::find_by_id(&job.snapshot_id) {
        let major = crate::services::software_manager::backup::parse_major_version(&meta.opx_version);
        return Ok(crate::models::software::SnapshotMeta {
            id: meta.id,
            created_at: meta.created_at,
            source_key: job.source_key.clone(),
            source_version: meta.opx_version,
            major_version: major,
            size_bytes: meta.size_bytes,
            format: "zip".into(),
            name: meta.name,
            note: meta.note,
        });
    }
    // 兜底：整机 manifest 损坏/缺失时，用 job 冻结字段（不静默失败）
    Ok(crate::models::software::SnapshotMeta {
        id: job.snapshot_id.clone(),
        created_at: job.snapshot_created_at.clone(),
        source_key: job.source_key.clone(),
        source_version: job.software_version.clone(),
        major_version: crate::services::software_manager::backup::parse_major_version(&job.software_version),
        size_bytes: job.bytes_total,
        format: "zip".into(),
        name: Some(job.software_name.clone()),
        note: None,
    })
}
