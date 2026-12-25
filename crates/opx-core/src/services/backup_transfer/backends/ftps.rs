//! FTPS 后端（suppaftp 13.1.0，tokio 异步 + native-tls，Phase 2）。
//!
//! - 显式 TLS（默认，21 端口，`into_secure` 在 login 前，AUTH TLS）与隐式 TLS（990 端口）。
//! - 明文 FTP 明确拒绝（`tls_mode=none` → InvalidPath），不静默降级。
//! - `accept_invalid_certs` 仅在用户显式勾选时放开证书校验。
//! - 续传：首片 `STOR` 覆盖 `.part`，续传片 `APPE` 追加；续传前核对远端 `.part` 大小。
//! - `.part` → `.zip` rename + `.sha256` sidecar。

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use suppaftp::async_native_tls::TlsConnector;
use suppaftp::tokio::{AsyncNativeTlsConnector, AsyncNativeTlsFtpStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::backend::TransferBackend;
use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::integrity::hex;
use crate::services::backup_transfer::model::{
    snapshot_id_from_filename, validate_remote_key, Destination, DownloadedFile, RemoteBackupEntry,
    RemoteEntryKind, RemoteManifestSidecar, Secret, TestResult, TransferJob,
};

pub struct FtpsBackend;

impl FtpsBackend {
    pub fn new() -> Self {
        FtpsBackend
    }

    /// TLS 模式：explicit（默认）/ implicit；`none` 或未知值拒绝（默认禁用明文 FTP）。
    fn tls_mode(dest: &Destination) -> Result<&'static str, TransferError> {
        match dest.tls_mode.as_deref() {
            None | Some("") | Some("explicit") => Ok("explicit"),
            Some("implicit") => Ok("implicit"),
            Some("none") => Err(TransferError::InvalidPath(
                "plain FTP is disabled; use explicit or implicit FTPS".into(),
            )),
            Some(other) => Err(TransferError::InvalidPath(format!(
                "unsupported ftps tls_mode: {other}"
            ))),
        }
    }

    fn endpoint(dest: &Destination) -> Result<(String, u16), TransferError> {
        let host = dest.host.as_deref().unwrap_or("").trim().to_string();
        if host.is_empty() {
            return Err(TransferError::InvalidPath("ftps host missing".into()));
        }
        let mode = Self::tls_mode(dest)?;
        let port = dest.port.unwrap_or(if mode == "implicit" { 990 } else { 21 });
        Ok((host, port))
    }

    fn connector(dest: &Destination) -> AsyncNativeTlsConnector {
        let mut connector = TlsConnector::new();
        if dest.accept_invalid_certs {
            connector = connector.danger_accept_invalid_certs(true);
        }
        AsyncNativeTlsConnector::from(connector)
    }

    /// 建连 + TLS 握手（后续登录由 connect 统一完成）。
    async fn connect_tls(dest: &Destination) -> Result<AsyncNativeTlsFtpStream, TransferError> {
        let (host, port) = Self::endpoint(dest)?;
        let addr = format!("{host}:{port}");
        let connector = Self::connector(dest);
        let unreachable = || TransferError::Unreachable {
            dest_id: dest.id.clone(),
        };
        match Self::tls_mode(dest)? {
            "implicit" => AsyncNativeTlsFtpStream::connect_secure_implicit(addr, connector, &host)
                .await
                .map_err(|_| unreachable()),
            _ => {
                let plain = AsyncNativeTlsFtpStream::connect(&addr)
                    .await
                    .map_err(|_| unreachable())?;
                plain
                    .into_secure(connector, &host)
                    .await
                    .map_err(|_| unreachable())
            }
        }
    }

    /// 建连 + TLS + 登录。
    async fn connect(
        dest: &Destination,
        cred: Option<&Secret>,
    ) -> Result<AsyncNativeTlsFtpStream, TransferError> {
        let mut stream = Self::connect_tls(dest).await?;
        let user = dest.username.as_deref().unwrap_or("anonymous");
        let pass = cred.map(|c| c.as_str()).unwrap_or("");
        stream.login(user, pass).await.map_err(|_| TransferError::Unreachable {
            dest_id: dest.id.clone(),
        })?;
        Ok(stream)
    }

    fn base_dir(dest: &Destination) -> String {
        let b = dest.remote_base.trim();
        if b.is_empty() {
            "/".to_string()
        } else if b.starts_with('/') {
            b.trim_end_matches('/').to_string()
        } else {
            format!("/{}", b.trim_end_matches('/'))
        }
    }

    /// 远端绝对路径（`base/dir/filename`，已由模板渲染校验过段安全）。
    fn full_path(dest: &Destination, job: &TransferJob, suffix: &str) -> Result<String, TransferError> {
        let rp = job
            .remote_path
            .as_ref()
            .ok_or_else(|| TransferError::InvalidPath("remote_path missing".into()))?;
        let base = Self::base_dir(dest);
        let dir = rp.dir.trim_matches('/');
        let name = format!("{}{}", rp.filename, suffix);
        if dir.is_empty() {
            Ok(format!("{base}/{name}"))
        } else {
            Ok(format!("{base}/{dir}/{name}"))
        }
    }

    /// 逐级 MKD（已存在则忽略，FTP 无 -p）。
    async fn mkdirs(stream: &mut AsyncNativeTlsFtpStream, dir: &str) -> Result<(), TransferError> {
        let mut acc = String::new();
        for seg in dir.split('/').filter(|s| !s.is_empty()) {
            acc.push('/');
            acc.push_str(seg);
            let _ = stream.mkdir(&acc).await;
        }
        Ok(())
    }

    /// 把一段字节写入远端文件：首片 STOR 覆盖，续传片 APPE 追加。
    async fn put_bytes(
        stream: &mut AsyncNativeTlsFtpStream,
        path: &str,
        offset: u64,
        chunk: &[u8],
    ) -> Result<(), TransferError> {
        if offset > 0 {
            let remote = stream.size(path).await.ok().map(|n| n as u64);
            if remote != Some(offset) {
                return Err(TransferError::Unreachable {
                    dest_id: "ftps".into(),
                });
            }
        }
        let mut data = if offset == 0 {
            stream
                .put_with_stream(path)
                .await
                .map_err(|_| TransferError::Unreachable { dest_id: "ftps".into() })?
        } else {
            stream
                .append_with_stream(path)
                .await
                .map_err(|_| TransferError::Unreachable { dest_id: "ftps".into() })?
        };
        data.write_all(chunk)
            .await
            .map_err(|e| TransferError::Io(format!("ftps write: {e}")))?;
        data.finish()
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: "ftps".into() })?;
        Ok(())
    }

    async fn upload_sidecar(
        stream: &mut AsyncNativeTlsFtpStream,
        path: &str,
        content: &[u8],
    ) -> Result<(), TransferError> {
        let mut data = stream
            .put_with_stream(path)
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: "ftps".into() })?;
        data.write_all(content)
            .await
            .map_err(|e| TransferError::Io(format!("ftps sidecar write: {e}")))?;
        data.finish()
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: "ftps".into() })?;
        Ok(())
    }
}

#[async_trait]
impl TransferBackend for FtpsBackend {
    fn kind(&self) -> &'static str {
        "ftps"
    }

    async fn test(&self, dest: &Destination, cred: Option<&Secret>) -> Result<TestResult, TransferError> {
        let start = std::time::Instant::now();
        tokio::time::timeout(Duration::from_secs(15), Self::connect(dest, cred))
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
        let full = Self::full_path(dest, job, ".part")?;
        let dir = full.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        let res = tokio::time::timeout(Duration::from_secs(60), async {
            let mut stream = Self::connect(dest, cred).await?;
            Self::mkdirs(&mut stream, &dir).await?;
            Self::put_bytes(&mut stream, &full, offset, chunk).await?;
            let _ = stream.quit().await;
            Ok::<(), TransferError>(())
        })
        .await
        .map_err(|_| TransferError::Timeout)?;
        res?;
        Ok(chunk.len() as u64)
    }

    async fn remote_size(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
    ) -> Result<Option<u64>, TransferError> {
        let full = Self::full_path(dest, job, ".part")?;
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut stream = Self::connect(dest, cred).await?;
            let size = stream.size(&full).await.ok().map(|n| n as u64);
            let _ = stream.quit().await;
            Ok(size)
        })
        .await
        .map_err(|_| TransferError::Timeout)?
    }

    async fn finalize(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
        sha256_hex: &str,
        manifest: &RemoteManifestSidecar,
    ) -> Result<(), TransferError> {
        let part = Self::full_path(dest, job, ".part")?;
        let full = Self::full_path(dest, job, "")?;
        let sidecar = format!("{full}.sha256");
        let manifest_path = format!("{}.manifest.json", full.strip_suffix(".zip").unwrap_or(&full));
        let manifest_json = serde_json::to_vec_pretty(manifest)
            .map_err(|e| TransferError::Io(format!("serialize manifest sidecar: {e}")))?;
        tokio::time::timeout(Duration::from_secs(60), async {
            let mut stream = Self::connect(dest, cred).await?;
            stream
                .rename(&part, &full)
                .await
                .map_err(|e| TransferError::Io(format!("ftps rename: {e}")))?;
            Self::upload_sidecar(&mut stream, &sidecar, sha256_hex.as_bytes()).await?;
            Self::upload_sidecar(&mut stream, &manifest_path, &manifest_json).await?;
            let _ = stream.quit().await;
            Ok::<(), TransferError>(())
        })
        .await
        .map_err(|_| TransferError::Timeout)?
    }

    async fn apply_retention(&self, dest: &Destination, cred: Option<&Secret>, keep: usize) -> Result<(), TransferError> {
        let base = Self::base_dir(dest);
        let _ = tokio::time::timeout(Duration::from_secs(30), async {
            let mut stream = match Self::connect(dest, cred).await {
                Ok(s) => s,
                Err(_) => return Ok::<(), TransferError>(()),
            };
            let mut names: Vec<String> = match stream.nlst(Some(&base)).await {
                Ok(list) => list
                    .into_iter()
                    .filter(|n| n.ends_with(".zip") && !n.ends_with(".part"))
                    .collect(),
                Err(_) => Vec::new(),
            };
            names.sort();
            names.reverse();
            for old in names.into_iter().skip(keep) {
                let full = if old.starts_with('/') {
                    old.clone()
                } else {
                    format!("{base}/{old}")
                };
                let _ = stream.rm(&full).await;
                let _ = stream.rm(format!("{full}.sha256")).await;
            }
            let _ = stream.quit().await;
            Ok(())
        })
        .await;
        Ok(())
    }

    async fn list_remote(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
    ) -> Result<Vec<RemoteBackupEntry>, TransferError> {
        let base = Self::base_dir(dest);
        tokio::time::timeout(Duration::from_secs(60), async {
            let mut stream = Self::connect(dest, cred).await?;
            let mut queue: Vec<(String, usize)> = vec![(base.clone(), 0)];
            let mut visited = 0usize;
            let mut entries = Vec::new();
            while let Some((dir, depth)) = queue.pop() {
                visited += 1;
                if visited > 300 {
                    break;
                }
                if stream.cwd(&dir).await.is_err() {
                    continue;
                }
                let Ok(names) = stream.nlst(None).await else { continue };
                for raw in names {
                    let name = raw
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or(&raw)
                        .to_string();
                    if name.is_empty() || name == "." || name == ".." {
                        continue;
                    }
                    let child = format!("{dir}/{name}");
                    if stream.cwd(&child).await.is_ok() {
                        if depth < 6 {
                            queue.push((child, depth + 1));
                        }
                        let _ = stream.cwd(&dir).await;
                        continue;
                    }
                    if !name.ends_with(".zip") || name.ends_with(".part") {
                        continue;
                    }
                    let Some(snapshot_id) = snapshot_id_from_filename(&name) else { continue };
                    let key = child
                        .strip_prefix(&base)
                        .unwrap_or(&child)
                        .trim_start_matches('/')
                        .to_string();
                    if key.is_empty() || key.contains("..") {
                        continue;
                    }
                    let size_bytes = stream.size(&child).await.unwrap_or(0) as u64;
                    let has_checksum = stream.size(&format!("{child}.sha256")).await.is_ok();
                    let manifest_path = format!(
                        "{}.manifest.json",
                        child.strip_suffix(".zip").unwrap_or(&child)
                    );
                    let has_manifest = stream.size(&manifest_path).await.is_ok();
                    entries.push(RemoteBackupEntry {
                        key,
                        snapshot_id,
                        filename: name,
                        kind: RemoteEntryKind::SnapshotZip,
                        size_bytes,
                        modified_at: None, // NLST 不提供时间，MVP 不强求
                        has_manifest,
                        has_checksum,
                        manifest: None,
                    });
                    let _ = stream.cwd(&dir).await;
                }
            }
            let _ = stream.quit().await;
            entries.sort_by(|a, b| b.snapshot_id.cmp(&a.snapshot_id));
            Ok::<Vec<RemoteBackupEntry>, TransferError>(entries)
        })
        .await
        .map_err(|_| TransferError::Timeout)?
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
        let base = Self::base_dir(dest);
        let full = format!("{base}/{}", entry.key);
        if entry.key.contains("..") || !full.starts_with(&base) {
            return Err(TransferError::InvalidPath("remote key escape".into()));
        }
        tokio::time::timeout(Duration::from_secs(60), async {
            let mut stream = Self::connect(dest, cred).await?;
            // suppaftp 13.1.0 核对：`retr_as_stream(path) -> TransferStream` (AsyncRead)，
            // 读完必须 `finish()` 收尾；等价 `retr` 回调式 API 也可，但这里用流更省内存。
            let mut source = stream
                .retr_as_stream(&full)
                .await
                .map_err(|_| TransferError::RemoteNotFound(entry.key.clone()))?;
            if let Some(parent) = local_path.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| TransferError::Io(format!("mkdir staging: {e}")))?;
            }
            let mut out = tokio::fs::File::create(local_path)
                .await
                .map_err(|e| TransferError::Io(format!("create staging file: {e}")))?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            let mut total = 0u64;
            loop {
                if cancel.is_cancelled() {
                    // 丢弃未 finish 的 TransferStream；连接随 stream 离开作用域关闭（应用关停场景）
                    drop(source);
                    return Err(TransferError::Cancelled);
                }
                let n = source
                    .read(&mut buf)
                    .await
                    .map_err(|e| TransferError::Io(format!("ftps download read: {e}")))?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])
                    .await
                    .map_err(|e| TransferError::Io(format!("download write: {e}")))?;
                hasher.update(&buf[..n]);
                total += n as u64;
            }
            source
                .finish()
                .await
                .map_err(|e| TransferError::Io(format!("ftps finish: {e}")))?;
            out.flush()
                .await
                .map_err(|e| TransferError::Io(format!("download flush: {e}")))?;
            let _ = stream.quit().await;
            Ok::<DownloadedFile, TransferError>(DownloadedFile {
                local_path: local_path.to_path_buf(),
                bytes_written: total,
                sha256_hex: hex(&hasher.finalize()),
            })
        })
        .await
        .map_err(|_| TransferError::Timeout)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::backup_transfer::model::DestinationKind;

    fn dest(kind: DestinationKind) -> Destination {
        Destination {
            id: "d".into(),
            name: "n".into(),
            kind,
            enabled: true,
            auto_upload: false,
            installed_ids: vec![],
            remote_base: "/backup".into(),
            path_template: None,
            keep_count: 5,
            credential_backend_hint: None,
            cloud_provider: None,
            created_at: "t".into(),
            updated_at: "t".into(),
            deleted_at: None,
            host: None,
            port: None,
            username: None,
            tls_mode: None,
            accept_invalid_certs: false,
        }
    }

    #[test]
    fn plain_ftp_is_rejected() {
        let mut d = dest(DestinationKind::Ftps);
        d.host = Some("ftp.example.com".into());
        d.tls_mode = Some("none".into());
        assert!(matches!(FtpsBackend::endpoint(&d), Err(TransferError::InvalidPath(_))));
    }

    #[test]
    fn default_ports_by_tls_mode() {
        let mut d = dest(DestinationKind::Ftps);
        d.host = Some("ftp.example.com".into());
        assert_eq!(FtpsBackend::endpoint(&d).unwrap().1, 21);
        d.tls_mode = Some("implicit".into());
        assert_eq!(FtpsBackend::endpoint(&d).unwrap().1, 990);
        d.port = Some(2121);
        assert_eq!(FtpsBackend::endpoint(&d).unwrap().1, 2121);
    }

    #[test]
    fn path_normalization() {
        let d = dest(DestinationKind::Ftps);
        let job = TransferJob {
            id: "j".into(),
            snapshot_id: "20261218_120000".into(),
            installed_id: "i".into(),
            destination_id: "d".into(),
            source_key: "mysql".into(),
            software_name: "MySQL".into(),
            software_version: "8.4".into(),
            snapshot_created_at: "2026-12-18T12:00:00+08:00".into(),
            location_key: None,
            remote_path: Some(crate::services::backup_transfer::model::RemotePath {
                template: "x".into(),
                dir: "2026/12/18/MySQL-8.4/".into(),
                filename: "20261218_120000.zip".into(),
            }),
            status: crate::services::backup_transfer::model::JobStatus::Queued,
            package_kind: Default::default(),
            bytes_total: 0,
            bytes_sent: 0,
            sha256: None,
            error_code: None,
            created_at: "t".into(),
            finished_at: None,
        };
        assert_eq!(
            FtpsBackend::full_path(&d, &job, ".part").unwrap(),
            "/backup/2026/12/18/MySQL-8.4/20261218_120000.zip.part"
        );
    }
}
