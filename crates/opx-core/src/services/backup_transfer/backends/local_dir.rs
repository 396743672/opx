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
use crate::services::backup_transfer::integrity::sha256_copy;
use crate::services::backup_transfer::model::{
    validate_remote_key, Destination, DownloadedFile, RemoteBackupEntry, RemoteEntryKind,
    RemoteManifestSidecar, Secret, TestResult, TransferJob,
};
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

    async fn test(&self, dest: &Destination, _cred: Option<&Secret>) -> Result<TestResult, TransferError> {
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
        _cred: Option<&Secret>,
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
        _cred: Option<&Secret>,
        job: &TransferJob,
        sha256_hex: &str,
        manifest: &RemoteManifestSidecar,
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
            .map_err(|e| TransferError::Io(format!("write checksum sidecar: {e}")))?;
        let manifest_sidecar = full.with_extension("manifest.json");
        let json = serde_json::to_vec_pretty(manifest)
            .map_err(|e| TransferError::Io(format!("serialize manifest sidecar: {e}")))?;
        paths::write_file_restricted(&manifest_sidecar, &json)
            .map_err(|e| TransferError::Io(format!("write manifest sidecar: {e}")))?;
        Ok(())
    }

    async fn apply_retention(&self, dest: &Destination, _cred: Option<&Secret>, keep: usize) -> Result<(), TransferError> {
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

    async fn list_remote(
        &self,
        dest: &Destination,
        _cred: Option<&Secret>,
    ) -> Result<Vec<RemoteBackupEntry>, TransferError> {
        let base = resolved_base(dest);
        LocalDirBackend::guard_path(&base)?;
        if !base.exists() {
            return Ok(vec![]); // 目录不存在 = 空列表，非错误
        }
        let mut entries = Vec::new();
        for item in walkdir::WalkDir::new(&base).into_iter().filter_map(|e| e.ok()) {
            let path = item.into_path();
            if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("zip") {
                continue;
            }
            let Some(filename) = path.file_name().and_then(|s| s.to_str()) else { continue };
            if filename.ends_with(".part") || filename.ends_with(".zip.sha256") {
                continue;
            }
            let Some(snapshot_id) = crate::services::backup_transfer::model::snapshot_id_from_filename(filename)
            else { continue };
            let rel = path
                .strip_prefix(&base)
                .map_err(|e| TransferError::Io(format!("strip remote base: {e}")))?;
            let key = rel.to_string_lossy().replace('\\', "/");
            let meta = std::fs::metadata(&path).ok();
            let modified_at = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339());
            entries.push(RemoteBackupEntry {
                key,
                snapshot_id,
                filename: filename.to_string(),
                kind: RemoteEntryKind::SnapshotZip,
                size_bytes: meta.map(|m| m.len()).unwrap_or(0),
                modified_at,
                has_manifest: path.with_extension("manifest.json").exists(),
                has_checksum: path.with_extension("zip.sha256").exists(),
                manifest: None,
            });
        }
        entries.sort_by(|a, b| b.snapshot_id.cmp(&a.snapshot_id));
        Ok(entries)
    }

    async fn download_remote(
        &self,
        dest: &Destination,
        _cred: Option<&Secret>,
        entry: &RemoteBackupEntry,
        local_path: &Path,
        cancel: &CancellationToken,
    ) -> Result<DownloadedFile, TransferError> {
        if cancel.is_cancelled() {
            return Err(TransferError::Cancelled);
        }
        let (_, kind) = validate_remote_key(&entry.key)?;
        if kind != entry.kind {
            return Err(TransferError::InvalidPath("entry kind mismatch".into()));
        }
        let base = resolved_base(dest);
        LocalDirBackend::guard_path(&base)?;
        let full = base.join(&entry.key);
        if !full.starts_with(&base) {
            return Err(TransferError::InvalidPath("remote key escape".into()));
        }
        if !full.is_file() {
            return Err(TransferError::RemoteNotFound(entry.key.clone()));
        }
        let local_path = local_path.to_owned();
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            let source = std::fs::File::open(&full)
                .map_err(|e| TransferError::Io(format!("open remote: {e}")))?;
            if let Some(parent) = local_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| TransferError::Io(format!("mkdir staging: {e}")))?;
            }
            let mut out = std::fs::File::create(&local_path)
                .map_err(|e| TransferError::Io(format!("create staging file: {e}")))?;
            let (bytes_written, sha256_hex) = sha256_copy(source, &mut out, &cancel)?;
            Ok(DownloadedFile {
                local_path,
                bytes_written,
                sha256_hex,
            })
        }).await.map_err(|e| TransferError::Io(format!("local download worker: {e}")))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::software::SnapshotMeta;
    use crate::services::backup_transfer::model::{JobStatus, RemotePath};

    fn manifest() -> RemoteManifestSidecar {
        RemoteManifestSidecar {
            schema_version: 1,
            installed_id: "i".into(),
            snapshot: SnapshotMeta {
                id: "20261217_093104".into(),
                created_at: "2026-12-17T09:31:04+08:00".into(),
                source_key: "nginx".into(),
                source_version: "1.24".into(),
                major_version: Some(1),
                size_bytes: 11,
                format: "zip".into(),
                name: None,
                note: None,
            },
            cloud: None,
        }
    }

    fn job() -> TransferJob {
        TransferJob {
            id: "j".into(), snapshot_id: "20261217_093104".into(), installed_id: "i".into(),
            destination_id: "d".into(), source_key: "nginx".into(), software_name: "nginx".into(),
            software_version: "1.24".into(), snapshot_created_at: "2026-12-17T09:31:04+08:00".into(),
            remote_path: Some(RemotePath { template: "x".into(), dir: "nginx/i/".into(), filename: "20261217_093104.zip".into() }),
            status: JobStatus::Queued, package_kind: Default::default(), bytes_total: 0, bytes_sent: 0, sha256: None,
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
        assert_eq!(b.remote_size(&d, None, &job()).await.unwrap(), Some(6));
        // 分片 2（续传）
        let n = b.upload_chunk(&d, None, &job(), 6, b"world", &tok).await.unwrap();
        assert_eq!(n, 5);
        b.finalize(&d, None, &job(), "deadbeef", &manifest()).await.unwrap();
        let full = dir.path().join("nginx/i/20261217_093104.zip");
        assert_eq!(std::fs::read(&full).unwrap(), b"hello world");
        let side = dir.path().join("nginx/i/20261217_093104.zip.sha256");
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "deadbeef");
        let ms = dir.path().join("nginx/i/20261217_093104.manifest.json");
        assert_eq!(
            serde_json::from_str::<RemoteManifestSidecar>(&std::fs::read_to_string(&ms).unwrap())
                .unwrap()
                .snapshot
                .source_key,
            "nginx"
        );
    }

    #[tokio::test]
    async fn local_dir_list_and_download() {
        let dir = tempfile::tempdir().unwrap();
        let d = dest(&dir.path().to_string_lossy());
        // 日期分层 + 一个旧备份（无 sidecar）
        let nested = dir.path().join("2026/12/17");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("20261217_093104.zip"), b"payload").unwrap();
        std::fs::write(nested.join("20261217_093104.zip.sha256"), b"abc\n").unwrap();
        std::fs::write(nested.join("20261217_093104.manifest.json"), b"{}").unwrap();
        std::fs::write(dir.path().join("20261201_010101.zip"), b"old").unwrap();
        let b = LocalDirBackend;
        let listed = b.list_remote(&d, None).await.unwrap();
        assert_eq!(listed.len(), 2);
        let new = listed
            .iter()
            .find(|e| e.snapshot_id == "20261217_093104")
            .unwrap();
        assert!(new.has_manifest && new.has_checksum);
        assert_eq!(new.key, "2026/12/17/20261217_093104.zip");
        let tok = CancellationToken::new();
        let out = dir.path().join("staging/dl.part");
        let got = b.download_remote(&d, None, new, &out, &tok).await.unwrap();
        assert_eq!(got.bytes_written, 7);
        assert_eq!(std::fs::read(&out).unwrap(), b"payload");
        assert_eq!(
            got.sha256_hex,
            crate::services::backup_transfer::integrity::sha256_file(&out).unwrap().0
        );
        let missing = RemoteBackupEntry {
            key: "2026/12/17/20261217_093104.zip.sha256".into(),
            kind: RemoteEntryKind::ChecksumSidecar,
            manifest: None,
            ..new.clone()
        };
        let sidecar_out = dir.path().join("staging/checksum.txt");
        let got = b.download_remote(&d, None, &missing, &sidecar_out, &tok).await.unwrap();
        assert_eq!(std::fs::read(&sidecar_out).unwrap(), b"abc\n");
        assert_eq!(got.bytes_written, 4);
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
