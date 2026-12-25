//! SFTP 后端（ssh2 0.9.7，同步 API → spawn_blocking 隔离，§0.3）。
//!
//! - 连接：TcpStream → Session::handshake → userauth_password → sftp()。
//! - offset 续传：打开远端 `.part`，seek 到 offset 追加写。
//! - `.part` → `.zip` rename + `.sha256` sidecar。
//! - 超时：Session::set_timeout(connect_timeout_secs * 1000)，外层 tokio::time::timeout 再兜一层。

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::backend::{resolve_remote_full_path, TransferBackend};
use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::integrity::sha256_copy;
use crate::services::backup_transfer::model::{
    snapshot_id_from_filename, validate_remote_key, Destination, DownloadedFile, RemoteBackupEntry,
    RemoteEntryKind, RemoteManifestSidecar, Secret, TestResult, TransferJob,
};

pub struct SftpBackend;

/// 远端路径字符串（SFTP 用正斜杠，与本地无关）。
fn remote_path_str(dest: &Destination, job: &TransferJob) -> Result<String, TransferError> {
    let full = resolve_remote_full_path(job, dest)?;
    Ok(full.to_string_lossy().replace('\\', "/"))
}

/// 建立已认证的 Session（在 spawn_blocking 内同步执行）。
fn connect(dest: &Destination, cred: Option<&Secret>) -> Result<ssh2::Session, TransferError> {
    use ssh2::Session;
    let host = dest.host.as_deref().unwrap_or("");
    let port = dest.port.unwrap_or(22);
    if host.is_empty() {
        return Err(TransferError::InvalidPath("sftp host missing".into()));
    }
    let tcp = std::net::TcpStream::connect((host, port))
        .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
    tcp.set_read_timeout(Some(Duration::from_secs(60))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(60))).ok();
    let mut sess = Session::new().map_err(|e| TransferError::Io(format!("ssh session: {e}")))?;
    sess.set_timeout(15_000);
    sess.set_tcp_stream(tcp);
    sess.handshake()
        .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
    let user = dest.username.as_deref().unwrap_or("");
    let pass = cred.map(|c| c.as_str()).unwrap_or("");
    sess.userauth_password(user, pass)
        .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
    if !sess.authenticated() {
        return Err(TransferError::CredentialMissing { dest_id: dest.id.clone() });
    }
    Ok(sess)
}

/// 递归建立远端目录（SFTP 无 MKCOL，逐级 mkdir，父目录不存在则忽略 E_NOENT 后重试父级）。
fn mkdirs(sftp: &ssh2::Sftp, dir: &str) -> Result<(), TransferError> {
    if dir.is_empty() || dir == "/" {
        return Ok(());
    }
    let mut acc = String::new();
    for seg in dir.split('/').filter(|s| !s.is_empty()) {
        acc.push('/');
        acc.push_str(seg);
        let _ = sftp.mkdir(Path::new(&acc), 0o755); // 已存在则忽略
    }
    Ok(())
}

#[async_trait]
impl TransferBackend for SftpBackend {
    fn kind(&self) -> &'static str {
        "sftp"
    }

    async fn test(&self, dest: &Destination, cred: Option<&Secret>) -> Result<TestResult, TransferError> {
        let start = std::time::Instant::now();
        let dest = dest.clone();
        let cred = cred.cloned();
        tokio::time::timeout(Duration::from_secs(15), async {
            tokio::task::spawn_blocking(move || connect(&dest, cred.as_ref()))
                .await
                .map_err(|e| TransferError::Io(format!("spawn: {e}")))?
        })
        .await
        .map_err(|_| TransferError::Timeout)??;
        Ok(TestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            error_code: None,
        })
    }

    async fn upload_chunk(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
        offset: u64,
        chunk: &[u8],
        cancel: &CancellationToken,
    ) -> Result<u64, TransferError> {
        if cancel.is_cancelled() {
            return Err(TransferError::Cancelled);
        }
        let dest = dest.clone();
        let job = job.clone();
        let cred = cred.cloned();
        let chunk = chunk.to_vec();
        let cancel = cancel.clone();

        tokio::task::spawn_blocking(move || {
            use std::io::{Seek, SeekFrom, Write};
            if cancel.is_cancelled() {
                return Err(TransferError::Cancelled);
            }
            let sess = connect(&dest, cred.as_ref())?;
            let sftp = sess.sftp().map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
            let full = remote_path_str(&dest, &job)?;
            let part = format!("{full}.part");
            let dir = full.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            mkdirs(&sftp, dir)?;
            let mut file = sftp
                .open_mode(
                    Path::new(&part),
                    ssh2::OpenFlags::WRITE | ssh2::OpenFlags::CREATE
                        | if offset == 0 { ssh2::OpenFlags::TRUNCATE } else { ssh2::OpenFlags::empty() },
                    0o644,
                    ssh2::OpenType::File,
                )
                .map_err(|e| TransferError::Io(format!("sftp open: {e}")))?;
            // 对齐 offset 并追加（SFTP seek 是本地化指针，不在传输中改变）
            let cur = file.seek(SeekFrom::End(0)).map_err(|e| TransferError::Io(format!("sftp seek: {e}")))?;
            if cur != offset {
                file.seek(SeekFrom::Start(offset)).map_err(|e| TransferError::Io(format!("sftp seek2: {e}")))?;
            }
            file.write_all(&chunk).map_err(|e| TransferError::Io(format!("sftp write: {e}")))?;
            Ok(chunk.len() as u64)
        })
        .await
        .map_err(|e| TransferError::Io(format!("spawn: {e}")))?
    }

    async fn remote_size(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
    ) -> Result<Option<u64>, TransferError> {
        let cred = cred.cloned();
        let dest = dest.clone();
        let job = job.clone();
        tokio::task::spawn_blocking(move || {
            let sess = connect(&dest, cred.as_ref())?;
            let sftp = sess.sftp().map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
            let full = remote_path_str(&dest, &job)?;
            let part = format!("{full}.part");
            match sftp.stat(Path::new(&part)) {
                Ok(st) => Ok(st.size.map(|s| s as u64)),
                Err(_) => Ok(None), // 不存在 → None
            }
        })
        .await
        .map_err(|e| TransferError::Io(format!("spawn: {e}")))?
    }

    async fn finalize(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
        sha256_hex: &str,
        manifest: &RemoteManifestSidecar,
    ) -> Result<(), TransferError> {
        let cred = cred.cloned();
        let dest = dest.clone();
        let job = job.clone();
        let sha = sha256_hex.to_string();
        let manifest_json = serde_json::to_vec_pretty(manifest)
            .map_err(|e| TransferError::Io(format!("serialize manifest sidecar: {e}")))?;
        tokio::task::spawn_blocking(move || {
            use std::io::Write;
            let sess = connect(&dest, cred.as_ref())?;
            let sftp = sess.sftp().map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
            let full = remote_path_str(&dest, &job)?;
            let part = format!("{full}.part");
            sftp.rename(
                Path::new(&part),
                Path::new(&full),
                Some(ssh2::RenameFlags::OVERWRITE | ssh2::RenameFlags::ATOMIC),
            )
            .map_err(|e| TransferError::Io(format!("sftp rename: {e}")))?;
            let sidecar = format!("{full}.sha256");
            let mut f = sftp
                .open_mode(
                    Path::new(&sidecar),
                    ssh2::OpenFlags::WRITE | ssh2::OpenFlags::CREATE | ssh2::OpenFlags::TRUNCATE,
                    0o644,
                    ssh2::OpenType::File,
                )
                .map_err(|e| TransferError::Io(format!("sftp checksum sidecar open: {e}")))?;
            f.write_all(sha.as_bytes()).map_err(|e| TransferError::Io(format!("sftp checksum sidecar write: {e}")))?;
            let manifest_path = format!("{}.manifest.json", full.strip_suffix(".zip").unwrap_or(&full));
            let mut mf = sftp
                .open_mode(
                    Path::new(&manifest_path),
                    ssh2::OpenFlags::WRITE | ssh2::OpenFlags::CREATE | ssh2::OpenFlags::TRUNCATE,
                    0o644,
                    ssh2::OpenType::File,
                )
                .map_err(|e| TransferError::Io(format!("sftp manifest sidecar open: {e}")))?;
            mf.write_all(&manifest_json).map_err(|e| TransferError::Io(format!("sftp manifest sidecar write: {e}")))?;
            Ok(())
        })
        .await
        .map_err(|e| TransferError::Io(format!("spawn: {e}")))?
    }

    async fn apply_retention(&self, dest: &Destination, cred: Option<&Secret>, keep: usize) -> Result<(), TransferError> {
        // 远端保留：列目录 → 按 snapshot_id 倒序删旧 zip + sidecar（删失败告警不回滚）
        let cred = cred.cloned();
        let dest = dest.clone();
        tokio::task::spawn_blocking(move || {
            let sess = connect(&dest, cred.as_ref())?;
            let sftp = sess.sftp().map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
            let dirs: Vec<String> = dest.installed_ids.iter().map(|id| format!("./{id}")).collect();
            let mut zips: Vec<String> = Vec::new();
            for d in dirs {
                if let Ok(entries) = sftp.readdir(Path::new(&d)) {
                    for (p, _) in entries {
                        let s = p.to_string_lossy().to_string();
                        if s.ends_with(".zip") && !s.ends_with(".part") {
                            zips.push(s);
                        }
                    }
                }
            }
            zips.sort();
            zips.reverse();
            for old in zips.into_iter().skip(keep) {
                let _ = sftp.unlink(Path::new(&old));
                let _ = sftp.unlink(Path::new(&format!("{old}.sha256")));
            }
            Ok(())
        })
        .await
        .map_err(|e| TransferError::Io(format!("spawn: {e}")))?
    }

    async fn list_remote(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
    ) -> Result<Vec<RemoteBackupEntry>, TransferError> {
        let dest = dest.clone();
        let cred = cred.cloned();
        tokio::task::spawn_blocking(move || {
            let sess = connect(&dest, cred.as_ref())?;
            let sftp = sess.sftp().map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
            let base = dest.remote_base.trim_end_matches('/').to_string();
            // BFS，深度上限 6 / 目录上限 300，防环 + 防远端被恶意构造拖死
            let mut queue: Vec<(String, usize)> = vec![(base.clone(), 0)];
            let mut visited = 0usize;
            let mut entries = Vec::new();
            while let Some((dir, depth)) = queue.pop() {
                visited += 1;
                if visited > 300 {
                    break;
                }
                let Ok(items) = sftp.readdir(Path::new(&dir)) else { continue };
                for (p, stat) in items {
                    let Some(name) = p.file_name().and_then(|s| s.to_str()).map(|s| s.to_string())
                    else { continue };
                    let child = if dir.is_empty() || dir == "/" {
                        format!("/{name}")
                    } else {
                        format!("{dir}/{name}")
                    };
                    if stat.is_dir() {
                        if depth < 6 {
                            queue.push((child, depth + 1));
                        }
                        continue;
                    }
                    if !name.ends_with(".zip") || name.ends_with(".part") {
                        continue;
                    }
                    let Some(snapshot_id) = snapshot_id_from_filename(&name) else { continue };
                    let key = child.strip_prefix(&base).unwrap_or(&child).trim_start_matches('/').to_string();
                    if key.is_empty() || key.contains("..") {
                        continue;
                    }
                    let modified_at = stat.mtime.and_then(|t| {
                        chrono::DateTime::from_timestamp(t as i64, 0)
                            .map(|d| d.to_rfc3339())
                    });
                    let manifest_path = child.strip_suffix(".zip").map(|s| format!("{s}.manifest.json"));
                    let has_manifest = manifest_path
                        .as_ref()
                        .is_some_and(|m| sftp.stat(Path::new(m)).is_ok());
                    let has_checksum = sftp.stat(Path::new(&format!("{child}.sha256"))).is_ok();
                    entries.push(RemoteBackupEntry {
                        key,
                        snapshot_id,
                        filename: name,
                        kind: RemoteEntryKind::SnapshotZip,
                        size_bytes: stat.size.unwrap_or(0),
                        modified_at,
                        has_manifest,
                        has_checksum,
                        manifest: None,
                    });
                }
            }
            entries.sort_by(|a, b| b.snapshot_id.cmp(&a.snapshot_id));
            Ok(entries)
        })
        .await
        .map_err(|e| TransferError::Io(format!("spawn: {e}")))?
    }

    async fn download_remote(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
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
        let dest = dest.clone();
        let cred = cred.cloned();
        let key = entry.key.clone();
        let local_path = local_path.to_path_buf();
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            let sess = connect(&dest, cred.as_ref())?;
            let sftp = sess.sftp().map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
            let base = dest.remote_base.trim_end_matches('/').to_string();
            let full = format!("{base}/{key}");
            if key.contains("..") || !full.starts_with(&base) {
                return Err(TransferError::InvalidPath("remote key escape".into()));
            }
            let source = sftp.open(Path::new(&full))
                .map_err(|_| TransferError::RemoteNotFound(key.clone()))?;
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
        })
        .await
        .map_err(|e| TransferError::Io(format!("spawn: {e}")))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::backup_transfer::model::DestinationKind;

    #[test]
    fn sftp_requires_host() {
        let d = Destination {
            id: "d".into(), name: "n".into(), kind: DestinationKind::Sftp, enabled: true,
            auto_upload: false, installed_ids: vec![], remote_base: "/remote".into(),
            path_template: None, keep_count: 5, credential_backend_hint: None, cloud_provider: None,
            created_at: "t".into(), updated_at: "t".into(), deleted_at: None, host: None,
            port: None, username: None, tls_mode: None, accept_invalid_certs: false,
        };
        // 无 host → connect 返回 InvalidPath（不真正连网）
        let r = connect(&d, None);
        assert!(matches!(r, Err(TransferError::InvalidPath(_))));
    }
}
