//! 本地目录后端：远端目标是一个本地路径（含挂载的网络盘）。
//!
//! - `.part` → `.zip` 同目录 rename；`.sha256` sidecar。
//! - 仅使用 OPX 目录之外的独立绝对路径。
//! - 断点续传：以 `OpenOptions.append` 追加（offset 由 state + remote_size 对齐）。

use std::io::SeekFrom;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::backend::{part_path, resolve_remote_full_path, TransferBackend};
use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::integrity::{sha256_copy, sha256_file};
use crate::services::backup_transfer::model::{
    validate_remote_key, Destination, DownloadedFile, RemoteBackupEntry, RemoteEntryKind,
    RemoteManifestSidecar, Secret, TestResult, TransferJob,
};
use crate::utils::paths;

pub struct LocalDirBackend;

// 尚未创建的目标也要校验：先解析最近存在的祖先（包括盘符、联接点和符号链接）。
fn canonical_candidate(path: &Path) -> Result<PathBuf, TransferError> {
    let mut ancestor = path;
    loop {
        match ancestor.canonicalize() {
            Ok(real) => return Ok(real.join(path.strip_prefix(ancestor).unwrap())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| TransferError::InvalidPath(path.display().to_string()))?;
            }
            Err(e) => return Err(TransferError::Io(format!("resolve directory: {e}"))),
        }
    }
}

fn path_key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    return PathBuf::from(path.to_string_lossy().to_lowercase());
    #[cfg(not(windows))]
    path.to_owned()
}

pub(crate) fn resolved_base(dest: &Destination) -> Result<PathBuf, TransferError> {
    let path = Path::new(&dest.remote_base);
    if !path.is_absolute()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(TransferError::InvalidPath(
            "use a dedicated absolute backup directory".into(),
        ));
    }
    let base = canonical_candidate(path)?;
    let root = std::path::absolute(paths::app_root()).map_err(io_error)?;
    let key = path_key(&base);
    // data 等子目录也可能是联接点，不能只比较应用根的字符串前缀。
    for source in [
        root.clone(),
        root.join("data"),
        root.join("apps"),
        root.join("config"),
        root.join("logs"),
    ] {
        let source = path_key(&canonical_candidate(&source)?);
        if key.starts_with(&source) || source.starts_with(&key) || base.parent().is_none() {
            return Err(TransferError::InvalidPath(
                "backup directory overlaps OPX or is a volume root".into(),
            ));
        }
    }
    Ok(base)
}

fn io_error(e: std::io::Error) -> TransferError {
    TransferError::Io(format!("local backup: {e}"))
}

fn local_zip(dest: &Destination, job: &TransferJob) -> Result<PathBuf, TransferError> {
    let base = resolved_base(dest)?;
    let mut resolved = dest.clone();
    resolved.remote_base = base.to_string_lossy().into_owned();
    let zip = resolve_remote_full_path(job, &resolved)?;
    let parent = zip
        .parent()
        .ok_or_else(|| TransferError::InvalidPath("missing parent".into()))?;
    if !path_key(&canonical_candidate(parent)?).starts_with(path_key(&base)) {
        return Err(TransferError::InvalidPath(
            "backup subdirectory escapes destination".into(),
        ));
    }
    for file in [
        &zip,
        &part_path(&zip),
        &zip.with_extension("zip.sha256"),
        &zip.with_extension("manifest.json"),
    ] {
        match file.symlink_metadata() {
            Ok(m) if !m.is_file() => {
                return Err(TransferError::InvalidPath(file.display().to_string()))
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io_error(e)),
            _ => {}
        }
    }
    Ok(zip)
}

// 只有完整且相互匹配的 OPX 文件组才参与滚动；损坏、未知或不完整的文件一律不动。
fn managed_zip(zip: &Path) -> bool {
    use crate::services::backup_transfer::{
        model::snapshot_id_from_filename, restore_support::parse_manifest_sidecar,
    };
    let Some(id) = zip
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(snapshot_id_from_filename)
    else {
        return false;
    };
    let manifest = zip.with_extension("manifest.json");
    let checksum = zip.with_extension("zip.sha256");
    if !manifest
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024)
        || !checksum
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == 64)
    {
        return false;
    }
    let Ok(bytes) = std::fs::read(manifest) else {
        return false;
    };
    let Ok(meta) = parse_manifest_sidecar(&bytes, &id) else {
        return false;
    };
    meta.snapshot.format == "zip"
        && !meta.installed_id.is_empty()
        && zip
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == meta.snapshot.size_bytes)
        && std::fs::read(checksum).is_ok_and(|s| s.iter().all(u8::is_ascii_hexdigit))
}

fn prune(base: &Path, keep: usize, protected: Option<&Path>) -> Result<(), TransferError> {
    crate::services::backup_transfer::validate_keep(keep)?;
    if !base.try_exists().map_err(io_error)? {
        return Ok(());
    }
    let mut zips = Vec::new();
    for entry in walkdir::WalkDir::new(base).follow_links(false) {
        let entry = entry.map_err(|e| TransferError::Io(format!("scan backups: {e}")))?;
        let zip = entry.path();
        if entry.file_type().is_file()
            && zip.extension().is_some_and(|e| e == "zip")
            && managed_zip(zip)
        {
            let modified = zip
                .with_extension("manifest.json")
                .metadata()
                .and_then(|m| m.modified())
                .map_err(io_error)?;
            zips.push((modified, entry.into_path()));
        }
    }
    zips.sort_unstable_by(|a, b| b.cmp(a));
    for (_, zip) in zips.into_iter().skip(keep) {
        if protected == Some(zip.as_path()) || !managed_zip(&zip) {
            continue;
        }
        // 仅对即将淘汰的文件回读摘要，防止用户替换 ZIP 后误删同名文件。
        let checksum =
            std::fs::read_to_string(zip.with_extension("zip.sha256")).map_err(io_error)?;
        if !sha256_file(&zip)?.0.eq_ignore_ascii_case(&checksum) {
            continue;
        }
        for file in [
            &zip,
            &zip.with_extension("zip.sha256"),
            &zip.with_extension("manifest.json"),
        ] {
            #[cfg(windows)]
            paths::relax_file_permissions(file);
            std::fs::remove_file(file).map_err(io_error)?;
        }
    }
    Ok(())
}

#[async_trait]
impl TransferBackend for LocalDirBackend {
    fn kind(&self) -> &'static str {
        "local_dir"
    }

    async fn test(&self, dest: &Destination, _cred: Option<&Secret>) -> Result<TestResult, TransferError> {
        let start = std::time::Instant::now();
        let base = resolved_base(dest)?;
        if !base.is_dir() {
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
        let full = local_zip(dest, job)?;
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
        let full = local_zip(dest, job)?;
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
        let full = local_zip(dest, job)?;
        let part = part_path(&full);
        let expected = sha256_hex.to_owned();
        let expected_size = manifest.snapshot.size_bytes;
        let mismatch = TransferError::IntegrityMismatch {
            dest_id: dest.id.clone(),
            snapshot_id: job.snapshot_id.clone(),
        };
        let json = serde_json::to_vec_pretty(manifest)
            .map_err(|e| TransferError::Io(format!("serialize manifest sidecar: {e}")))?;
        tokio::task::spawn_blocking(move || {
            // 长度相同不代表断点内容正确。校验失败丢弃坏断点，下次从零开始。
            let part = tempfile::TempPath::try_from_path(part).map_err(io_error)?;
            let (actual, len) = sha256_file(&part)?;
            if len != expected_size || !actual.eq_ignore_ascii_case(&expected) {
                return Err(mismatch);
            }
            if let Err(e) = part.persist_noclobber(&full) {
                if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(io_error(e.error));
                }
                if sha256_file(&full)? != (actual, len) {
                    return Err(mismatch);
                }
            }
            for (path, bytes) in [
                (full.with_extension("zip.sha256"), expected.as_bytes()),
                (full.with_extension("manifest.json"), json.as_slice()),
            ] {
                use std::io::Write;
                let mut tmp =
                    tempfile::NamedTempFile::new_in(full.parent().unwrap()).map_err(io_error)?;
                tmp.write_all(bytes).map_err(io_error)?;
                tmp.as_file().sync_all().map_err(io_error)?;
                paths::persist_file_restricted(tmp, &path).map_err(io_error)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| TransferError::Io(format!("local finalize worker: {e}")))?
    }

    async fn apply_retention(
        &self,
        dest: &Destination,
        _cred: Option<&Secret>,
        keep: usize,
    ) -> Result<(), TransferError> {
        let base = resolved_base(dest)?;
        tokio::task::spawn_blocking(move || prune(&base, keep, None))
            .await
            .map_err(|e| TransferError::Io(format!("local retention worker: {e}")))?
    }

    async fn retain_after_upload(
        &self,
        dest: &Destination,
        _cred: Option<&Secret>,
        job: &TransferJob,
    ) -> Result<(), TransferError> {
        let base = resolved_base(dest)?;
        let current = local_zip(dest, job)?;
        let keep = dest.keep_count;
        tokio::task::spawn_blocking(move || prune(&base, keep, Some(&current)))
            .await
            .map_err(|e| TransferError::Io(format!("local retention worker: {e}")))?
    }

    async fn list_remote(
        &self,
        dest: &Destination,
        _cred: Option<&Secret>,
    ) -> Result<Vec<RemoteBackupEntry>, TransferError> {
        let base = resolved_base(dest)?;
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
        let base = resolved_base(dest)?;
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
            location_key: None,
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
        let digest = crate::services::backup_transfer::integrity::sha256_reader(&b"hello world"[..]).unwrap();
        b.finalize(&d, None, &job(), &digest, &manifest()).await.unwrap();
        let full = dir.path().join("nginx/i/20261217_093104.zip");
        assert_eq!(std::fs::read(&full).unwrap(), b"hello world");
        let side = dir.path().join("nginx/i/20261217_093104.zip.sha256");
        assert_eq!(std::fs::read_to_string(&side).unwrap(), digest);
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
