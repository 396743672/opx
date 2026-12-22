//! 远程恢复支撑能力（从 `restore_service.rs` 拆出，保持单文件 ≤300 行）：
//! 目的地/凭证解析、事件节流、staging 清理、sidecar 解析与下载校验纯函数。

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::FutureExt;
use tokio::task::JoinHandle;

use crate::event::EventSink;

use super::credential::{cred_error, CredentialStore};
use super::error::TransferError;
use super::event_degrade::{
    emit_restore_completed, emit_restore_progress, DownloadCompleted, DownloadProgress,
};
use super::model::{
    Destination, DestinationKind, ManifestSource, RemoteManifestSidecar, Secret,
    SIDECAR_SCHEMA_VERSION,
};
use super::service::TransferService;

/// 取未软删的目的地；不存在 → `NoDestination`（三条命令共用）。
pub(crate) async fn resolve_dest(
    svc: &TransferService,
    dest_id: &str,
) -> Result<Destination, TransferError> {
    svc.inner
        .config
        .lock()
        .await
        .items
        .iter()
        .find(|d| d.id == dest_id && d.deleted_at.is_none())
        .cloned()
        .ok_or(TransferError::NoDestination)
}

/// 凭证：本地目录/百度走各自通道；其余后端须已录入凭证（D3 重新录入）。
pub(crate) fn resolve_cred(
    svc: &TransferService,
    dest: &Destination,
) -> Result<Option<Secret>, TransferError> {
    if matches!(dest.kind, DestinationKind::LocalDir | DestinationKind::CloudApi) {
        return Ok(None);
    }
    let cred = svc
        .inner
        .credentials
        .get(&dest.id)
        .map_err(|e| cred_error(&dest.id, e))?;
    if cred.is_none() {
        return Err(TransferError::CredentialMissing {
            dest_id: dest.id.clone(),
        });
    }
    Ok(cred)
}

pub(crate) fn ensure_installed(svc: &TransferService, installed_id: &str) -> Result<(), TransferError> {
    if svc.inner.manager.find_installed(installed_id).is_none() {
        return Err(TransferError::SoftwareNotFound(installed_id.to_string()));
    }
    Ok(())
}

pub(crate) fn phase(
    svc: &TransferService,
    dest_id: &str,
    snapshot_id: &str,
    name: &str,
    done: u64,
    total: u64,
) {
    let percent = if total == 0 { 0 } else { (done * 100 / total) as u8 };
    emit_restore_progress(
        svc.inner.sink.as_ref(),
        &DownloadProgress {
            dest_id: dest_id.to_string(),
            snapshot_id: snapshot_id.to_string(),
            bytes_downloaded: done,
            bytes_total: total,
            percent,
            phase: name.to_string(),
        },
    );
}

pub(crate) fn completed(
    svc: &TransferService,
    dest_id: &str,
    snapshot_id: &str,
    status: &str,
    source: ManifestSource,
    error_code: Option<String>,
) {
    emit_restore_completed(
        svc.inner.sink.as_ref(),
        &DownloadCompleted {
            dest_id: dest_id.to_string(),
            snapshot_id: snapshot_id.to_string(),
            status: status.to_string(),
            manifest_source: source,
            error_code,
        },
    );
}

/// 停止进度轮询：`abort` 后轮询到静止，最终由 tokio 回收。
pub(crate) fn stop_progress(handle: JoinHandle<()>) {
    handle.abort();
    let _ = handle.now_or_never();
}

/// 每 200ms 轮询 staging 文件字节数，驱动下载进度条（不改 trait 签名）。
pub(crate) fn spawn_progress(
    svc: &TransferService,
    dest_id: &str,
    snapshot_id: &str,
    part: PathBuf,
) -> JoinHandle<()> {
    let sink: std::sync::Arc<dyn EventSink> = svc.inner.sink.clone();
    let dest_id = dest_id.to_string();
    let snapshot_id = snapshot_id.to_string();
    tokio::spawn(async move {
        let mut last = 0u64;
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let now = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            if now == last {
                continue;
            }
            last = now;
            emit_restore_progress(
                sink.as_ref(),
                &DownloadProgress {
                    dest_id: dest_id.clone(),
                    snapshot_id: snapshot_id.clone(),
                    bytes_downloaded: now,
                    bytes_total: 0, // 服务端未报告总长时按流式字节推进
                    percent: 0,
                    phase: "downloading".to_string(),
                },
            );
        }
    })
}

/// 清理 staging：先 `symlink_metadata` 判符号链接，绝不递归跟随（§6.2）。
pub(crate) fn cleanup_staging(staging: &Path) {
    match std::fs::symlink_metadata(staging) {
        Ok(m) if m.file_type().is_symlink() => {
            let _ = std::fs::remove_file(staging);
        }
        Ok(_) => {
            let _ = std::fs::remove_dir_all(staging);
        }
        Err(_) => {}
    }
}

/// sidecar 缺失 → `ChecksumMissing`（无校验基线，拒绝继续）。
pub(crate) fn checksum_or_missing(e: TransferError, snapshot_id: &str) -> TransferError {
    match e {
        TransferError::RemoteNotFound(_) => TransferError::ChecksumMissing {
            snapshot_id: snapshot_id.to_string(),
        },
        other => other,
    }
}

/// 校验和比对：大小写不敏感，不符 → 不可重试的 `IntegrityMismatch`。
pub(crate) fn verify_digest(
    computed: &str,
    expected: &str,
    dest_id: &str,
    snapshot_id: &str,
) -> Result<(), TransferError> {
    if computed.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(TransferError::IntegrityMismatch {
            dest_id: dest_id.to_string(),
            snapshot_id: snapshot_id.to_string(),
        })
    }
}

/// sidecar JSON + schema 校验：未知版本大声失败，不静默当旧备份处理。
pub(crate) fn parse_manifest_sidecar(
    bytes: &[u8],
    snapshot_id: &str,
) -> Result<RemoteManifestSidecar, TransferError> {
    let sidecar: RemoteManifestSidecar = serde_json::from_slice(bytes)
        .map_err(|e| TransferError::ManifestInvalid(format!("sidecar JSON: {e}")))?;
    if sidecar.schema_version != SIDECAR_SCHEMA_VERSION {
        return Err(TransferError::ManifestInvalid(format!(
            "schema_version {}",
            sidecar.schema_version
        )));
    }
    if sidecar.snapshot.id != snapshot_id {
        return Err(TransferError::ManifestInvalid("snapshot id mismatch".into()));
    }
    Ok(sidecar)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sidecar_json(schema: u32, id: &str) -> Vec<u8> {
        serde_json::json!({
            "schema_version": schema,
            "installed_id": "old",
            "snapshot": {
                "id": id,
                "created_at": "2026-12-17T09:31:04+08:00",
                "source_key": "nginx",
                "source_version": "1.24",
                "major_version": 1,
                "size_bytes": 10,
                "format": "zip",
                "name": null,
                "note": null
            }
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn checksum_missing_maps_only_404() {
        let e = checksum_or_missing(
            TransferError::RemoteNotFound("k".into()),
            "20261217_093104",
        );
        assert_eq!(
            e,
            TransferError::ChecksumMissing {
                snapshot_id: "20261217_093104".into()
            }
        );
        assert_eq!(
            checksum_or_missing(TransferError::Timeout, "20261217_093104"),
            TransferError::Timeout
        );
    }

    #[test]
    fn digest_mismatch_is_not_retryable() {
        assert!(verify_digest("ABCD", "abcd", "d", "s").is_ok());
        let e = verify_digest("dead", "abcd", "d", "s").unwrap_err();
        assert_eq!(
            e,
            TransferError::IntegrityMismatch {
                dest_id: "d".into(),
                snapshot_id: "s".into()
            }
        );
        assert!(!e.is_retryable());
    }

    #[test]
    fn unknown_schema_fails_loudly() {
        let bytes = sidecar_json(2, "20261217_093104");
        assert!(matches!(
            parse_manifest_sidecar(&bytes, "20261217_093104"),
            Err(TransferError::ManifestInvalid(_))
        ));
        let ok = parse_manifest_sidecar(&sidecar_json(1, "20261217_093104"), "20261217_093104")
            .unwrap();
        assert_eq!(ok.snapshot.source_key, "nginx");
        assert!(matches!(
            parse_manifest_sidecar(&bytes, "20261217_093105"),
            Err(TransferError::ManifestInvalid(_))
        ));
    }

    #[test]
    fn manifest_sidecar_roundtrip_keeps_all_snapshot_fields() {
        let sidecar = parse_manifest_sidecar(&sidecar_json(1, "20261217_093104"), "20261217_093104")
            .unwrap();
        let json = serde_json::to_vec(&sidecar).unwrap();
        let back: RemoteManifestSidecar = serde_json::from_slice(&json).unwrap();
        assert_eq!(back.snapshot.id, "20261217_093104");
        assert_eq!(back.snapshot.major_version, Some(1));
        assert_eq!(back.cloud, None);
    }

    /// 固定 inbox 落点下的清理：只删 snapshot_id 子目录，保留 inbox 父目录；
    /// 成功与失败共用本函数，重复调用幂等（先 symlink_metadata，不跟随符号链接）。
    #[test]
    fn cleanup_staging_removes_snapshot_dir_and_keeps_inbox() {
        let root = std::env::temp_dir().join(format!("opx_cleanup_staging_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let inbox = root.join("fullmachine/inbox");
        let staging = inbox.join("20261221_090000");
        std::fs::create_dir_all(staging.join("expand/apps/jdk/bin")).unwrap();
        std::fs::write(staging.join("expand/apps/jdk/bin/msvcp140.dll"), b"dll").unwrap();

        cleanup_staging(&staging);
        assert!(!staging.exists(), "zip/expand 必须随 staging 一起清空");
        assert!(inbox.is_dir(), "inbox 父目录必须保留");
        cleanup_staging(&staging);
        assert!(inbox.is_dir(), "重复清理不得破坏父目录");
        let _ = std::fs::remove_dir_all(&root);
    }
}
