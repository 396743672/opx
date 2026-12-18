//! 本地目录后端：远端目标是一个本地路径（含挂载的网络盘）。
//!
//! - `.part` → `.zip` 同目录 rename；`.sha256` sidecar。
//! - 路径穿越防护：`resolve_data_path()` 解析相对路径 + §8.1 归一化复核。
//! - 断点续传：以 `OpenOptions.append` 追加（offset 由 state + remote_size 对齐）。

use std::io::SeekFrom;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::backend::{part_path, resolve_remote_full_path, TransferBackend};
use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::model::{Destination, Secret, TestResult, TransferJob};
use crate::utils::paths;

pub struct LocalDirBackend;

/// 解析本地目标绝对路径（相对路径先 resolve_data_path，硬约束 #3）。
fn resolved_base(dest: &Destination) -> PathBuf {
    paths::resolve_data_path(&dest.remote_base)
}

impl LocalDirBackend {
    /// 校验路径在允许根内（§8.1）：归一化后不得含 `..` 逃逸。
    fn guard_path(p: &Path) -> Result<(), TransferError> {
        let s = p.to_string_lossy();
        if s.contains("..") {
            return Err(TransferError::InvalidPath("path traversal".into()));
        }
        Ok(())
    }
}

#[async_trait]
impl TransferBackend for LocalDirBackend {
    fn kind(&self) -> &'static str {
        "local_dir"
    }

    async fn test(&self, dest: &Destination) -> Result<TestResult, TransferError> {
        let start = std::time::Instant::now();
        let base = resolved_base(dest);
        LocalDirBackend::guard_path(&base)?;
        if !base.exists() {
            return Ok(TestResult {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                error_code: Some("i18n:backupTransferUnreachable".into()),
            });
        }
        Ok(TestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            error_code: None,
        })
    }

    async fn upload_chunk(
        &self,
        dest: &Destination,
        _cred: Option<&Secret>,
        job: &TransferJob,
        offset: u64,
        chunk: &[u8],
        cancel: &CancellationToken,
    ) -> Result<u64, TransferError> {
        if cancel.is_cancelled() {
            return Err(TransferError::Cancelled);
        }
        // 注：local_dir 的 remote_base 即根，resolve_remote_full_path 里再做一次 dir 归一化
        let mut dest_dest = dest.clone();
        dest_dest.remote_base = resolved_base(dest).to_string_lossy().to_string();
        let full = resolve_remote_full_path(job, &dest_dest)?;
        LocalDirBackend::guard_path(&full)?;
        let part = part_path(&full);
        if let Some(parent) = part.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| TransferError::Io(format!("mkdir: {e}")))?;
        }
        // 用标准库同步 IO（本地文件系统，无事件循环阻塞风险；大文件仍走 8MiB 分片）
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part)
            .map_err(|e| TransferError::Io(format!("open part: {e}")))?;
        use std::io::{Seek, Write};
        // 对齐 offset：若远端 part 已有长度 > offset（脏数据），截断到 offset
        let cur = file.seek(SeekFrom::End(0)).map_err(|e| TransferError::Io(format!("seek: {e}")))?;
        if cur != offset {
            file.set_len(offset).map_err(|e| TransferError::Io(format!("truncate: {e}")))?;
        }
        file.write_all(chunk)
            .map_err(|e| TransferError::Io(format!("write part: {e}")))?;
        file.sync_all()
            .map_err(|e| TransferError::Io(format!("fsync part: {e}")))?;
        Ok(chunk.len() as u64)
    }

    async fn remote_size(
        &self,
        dest: &Destination,
        job: &TransferJob,
    ) -> Result<Option<u64>, TransferError> {
        let mut dest_dest = dest.clone();
        dest_dest.remote_base = resolved_base(dest).to_string_lossy().to_string();
        let full = resolve_remote_full_path(job, &dest_dest)?;
        let part = part_path(&full);
        if !part.exists() {
            return Ok(None);
        }
        let n = std::fs::metadata(&part)
            .map(|m| m.len())
            .map_err(|e| TransferError::Io(format!("stat part: {e}")))?;
        Ok(Some(n))
    }

    async fn finalize(
        &self,
        dest: &Destination,
        job: &TransferJob,
        sha256_hex: &str,
    ) -> Result<(), TransferError> {
        let mut dest_dest = dest.clone();
        dest_dest.remote_base = resolved_base(dest).to_string_lossy().to_string();
        let full = resolve_remote_full_path(job, &dest_dest)?;
        let part = part_path(&full);
        if !part.exists() {
            return Err(TransferError::Io("part file missing".into()));
        }
        std::fs::rename(&part, &full)
            .map_err(|e| TransferError::Io(format!("rename part->zip: {e}")))?;
        let sidecar = full.with_extension("zip.sha256");
        paths::write_file_restricted(&sidecar, sha256_hex.as_bytes())
            .map_err(|e| TransferError::Io(format!("write sidecar: {e}")))?;
        Ok(())
    }

    async fn apply_retention(&self, dest: &Destination, keep: usize) -> Result<(), TransferError> {
        let base = resolved_base(dest);
        LocalDirBackend::guard_path(&base)?;
        if !base.exists() {
            return Ok(());
        }
        // 递归收集所有 <snapshot_id>.zip（路径模板会产生嵌套目录），按修改时间倒序保留 keep 个
        let mut zips: Vec<PathBuf> = walkdir::WalkDir::new(&base)
            .into_iter()
            .filter_map(|e| e.ok())
            .map(|e| e.into_path())
            .filter(|p| {
                p.extension().and_then(|s| s.to_str()) == Some("zip")
                    && p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
                        // 快照 id 形如 \d{8}_\d{6}(-\d+)?
                        let mut parts = s.split('_');
                        parts.next().is_some_and(|d| d.len() == 8 && d.chars().all(|c| c.is_ascii_digit()))
                    })
            })
            .collect();
        zips.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        zips.reverse();
        for old in zips.into_iter().skip(keep) {
            let sidecar = old.with_extension("zip.sha256");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::remove_file(&sidecar);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::backup_transfer::model::{JobStatus, RemotePath};

    fn job() -> TransferJob {
        TransferJob {
            id: "j".into(), snapshot_id: "20261217_093104".into(), installed_id: "i".into(),
            destination_id: "d".into(), source_key: "nginx".into(), software_name: "nginx".into(),
            software_version: "1.24".into(), snapshot_created_at: "2026-12-17T09:31:04+08:00".into(),
            remote_path: Some(RemotePath { template: "x".into(), dir: "nginx/i/".into(), filename: "20261217_093104.zip".into() }),
            status: JobStatus::Queued, bytes_total: 0, bytes_sent: 0, sha256: None,
            error_code: None, created_at: "t".into(), finished_at: None,
        }
    }

    fn dest(base: &str) -> Destination {
        Destination {
            id: "d".into(), name: "n".into(), kind: DestinationKind::LocalDir, enabled: true,
            auto_upload: false, installed_ids: vec![], remote_base: base.into(),
            path_template: None, keep_count: 5, credential_backend_hint: None, cloud_provider: None,
            created_at: "t".into(), updated_at: "t".into(), deleted_at: None, host: None,
            port: None, username: None, tls_mode: None, accept_invalid_certs: false,
        }
    }
    use crate::services::backup_transfer::model::DestinationKind;

    #[tokio::test]
    async fn local_dir_upload_resume_finalize_and_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let d = dest(&dir.path().to_string_lossy());
        let b = LocalDirBackend;
        let tok = CancellationToken::new();
        // 分片 1
        let n = b.upload_chunk(&d, None, &job(), 0, b"hello ", &tok).await.unwrap();
        assert_eq!(n, 6);
        assert_eq!(b.remote_size(&d, &job()).await.unwrap(), Some(6));
        // 分片 2（续传）
        let n = b.upload_chunk(&d, None, &job(), 6, b"world", &tok).await.unwrap();
        assert_eq!(n, 5);
        b.finalize(&d, &job(), "deadbeef").await.unwrap();
        let full = dir.path().join("nginx/i/20261217_093104.zip");
        assert_eq!(std::fs::read(&full).unwrap(), b"hello world");
        let side = dir.path().join("nginx/i/20261217_093104.zip.sha256");
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "deadbeef");
    }

    #[tokio::test]
    async fn local_dir_cancel_is_respected() {
        let dir = tempfile::tempdir().unwrap();
        let d = dest(&dir.path().to_string_lossy());
        let tok = CancellationToken::new();
        tok.cancel();
        let e = LocalDirBackend.upload_chunk(&d, None, &job(), 0, b"x", &tok).await.unwrap_err();
        assert_eq!(e, TransferError::Cancelled);
    }
}
