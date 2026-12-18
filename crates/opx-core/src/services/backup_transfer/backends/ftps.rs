//! FTPS 后端（suppaftp 13.1.0，tokio 异步 + native-tls，Phase 2）。
//!
//! - 显式 TLS（默认，21 端口，`into_secure` 在 login 前，AUTH TLS）与隐式 TLS（990 端口）。
//! - 明文 FTP 明确拒绝（`tls_mode=none` → InvalidPath），不静默降级。
//! - `accept_invalid_certs` 仅在用户显式勾选时放开证书校验。
//! - 续传：首片 `STOR` 覆盖 `.part`，续传片 `APPE` 追加；续传前核对远端 `.part` 大小。
//! - `.part` → `.zip` rename + `.sha256` sidecar。

use std::time::Duration;

use async_trait::async_trait;
use suppaftp::async_native_tls::TlsConnector;
use suppaftp::tokio::{AsyncNativeTlsConnector, AsyncNativeTlsFtpStream};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::backend::TransferBackend;
use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::model::{Destination, Secret, TestResult, TransferJob};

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

    /// 建连 + TLS 握手（不登录，连通性测试用）。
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

    async fn test(&self, dest: &Destination) -> Result<TestResult, TransferError> {
        let start = std::time::Instant::now();
        tokio::time::timeout(Duration::from_secs(15), Self::connect_tls(dest))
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
        job: &TransferJob,
    ) -> Result<Option<u64>, TransferError> {
        let full = Self::full_path(dest, job, ".part")?;
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut stream = Self::connect(dest, None).await?;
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
        job: &TransferJob,
        sha256_hex: &str,
    ) -> Result<(), TransferError> {
        let part = Self::full_path(dest, job, ".part")?;
        let full = Self::full_path(dest, job, "")?;
        let sidecar = format!("{full}.sha256");
        tokio::time::timeout(Duration::from_secs(60), async {
            let mut stream = Self::connect(dest, None).await?;
            stream
                .rename(&part, &full)
                .await
                .map_err(|e| TransferError::Io(format!("ftps rename: {e}")))?;
            Self::upload_sidecar(&mut stream, &sidecar, sha256_hex.as_bytes()).await?;
            let _ = stream.quit().await;
            Ok::<(), TransferError>(())
        })
        .await
        .map_err(|_| TransferError::Timeout)?
    }

    async fn apply_retention(&self, dest: &Destination, keep: usize) -> Result<(), TransferError> {
        let base = Self::base_dir(dest);
        let _ = tokio::time::timeout(Duration::from_secs(30), async {
            let mut stream = match Self::connect(dest, None).await {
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
            remote_path: Some(crate::services::backup_transfer::model::RemotePath {
                template: "x".into(),
                dir: "2026/12/18/MySQL-8.4/".into(),
                filename: "20261218_120000.zip".into(),
            }),
            status: crate::services::backup_transfer::model::JobStatus::Queued,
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
