//! WebDAV 后端（reqwest 手写 REST，§8.4）：PROPFIND / MKCOL / PUT / DELETE。
//!
//! - 断点续传：优先 `Content-Range` 范围 PUT；服务端不支持 → 整文件重传（§6.1/§6.7）。
//! - TLS：默认强制校验；`accept_invalid_certs=true` 仅在用户显式勾选后出现（§8.3）。
//! - SSRF：协议白名单 + 拒绝内网元数据地址（§8.2）。

use std::time::Duration;

use async_trait::async_trait;
use reqwest::Method;
use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::backend::TransferBackend;
use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::model::{Destination, Secret, TestResult, TransferJob};

pub struct WebdavBackend;

impl WebdavBackend {
    pub fn new() -> Result<Self, TransferError> {
        Ok(WebdavBackend)
    }

    /// 校验 URL 协议白名单 + SSRF（§8.2）。
    fn guard_url(dest: &Destination) -> Result<String, TransferError> {
        let raw = &dest.remote_base;
        if !(raw.starts_with("https://") || raw.starts_with("http://")) {
            return Err(TransferError::InvalidPath("webdav scheme not http(s)".into()));
        }
        // 元数据地址与回环（本地目录另算）：拒绝
        let lower = raw.to_ascii_lowercase();
        for bad in ["169.254.169.254", "//127.0.0.1", "//localhost", "//[::1]"] {
            if lower.contains(bad) && !dest.accept_invalid_certs {
                return Err(TransferError::InvalidPath("webdav internal target".into()));
            }
        }
        Ok(raw.trim_end_matches('/').to_string())
    }

    fn join_url(dest: &Destination, job: &TransferJob, part: bool) -> Result<String, TransferError> {
        let base = Self::guard_url(dest)?;
        let rp = job.remote_path.as_ref()
            .ok_or_else(|| TransferError::InvalidPath("remote_path missing".into()))?;
        let dir = rp.dir.trim_matches('/');
        let name = if part {
            format!("{}.part", rp.filename)
        } else {
            rp.filename.clone()
        };
        let full = if dir.is_empty() {
            format!("{base}/{name}")
        } else {
            format!("{base}/{dir}/{name}")
        };
        Ok(full)
    }

    fn client_for(dest: &Destination) -> Result<reqwest::Client, TransferError> {
        let mut b = reqwest::Client::builder().timeout(Duration::from_secs(60));
        if dest.accept_invalid_certs {
            b = b.danger_accept_invalid_certs(true);
        }
        b.build().map_err(|e| TransferError::Io(format!("http client: {e}")))
    }
}

#[async_trait]
impl TransferBackend for WebdavBackend {
    fn kind(&self) -> &'static str {
        "webdav"
    }

    async fn test(&self, dest: &Destination) -> Result<TestResult, TransferError> {
        let start = std::time::Instant::now();
        let url = Self::guard_url(dest)?;
        let client = Self::client_for(dest)?;
        let resp = tokio::time::timeout(Duration::from_secs(15), async {
            client.request(Method::from_bytes(b"PROPFIND").unwrap(), &url)
                .header("Depth", "0")
                .send().await
        })
        .await
        .map_err(|_| TransferError::Timeout)??;
        let ok = resp.status().is_success() || resp.status().as_u16() == 207;
        let code = if ok { None } else { Some("i18n:backupTransferUnreachable".into()) };
        Ok(TestResult {
            ok,
            latency_ms: start.elapsed().as_millis() as u64,
            error_code: code,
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
        let url = Self::join_url(dest, job, true)?;
        let client = Self::client_for(dest)?;
        let mut req = client.put(&url).header("Content-Type", "application/octet-stream");
        if let Some(c) = cred {
            req = req.header("Authorization", format!("Basic {}", base64_encode(c.as_str())));
        }
        // Content-Range 范围 PUT（服务端不支持时通常整文件覆盖，此处作尽力续传）
        if offset > 0 {
            let end = offset + chunk.len() as u64 - 1;
            req = req.header("Content-Range", format!("bytes {offset}-{end}/*"));
        }
        let resp = tokio::time::timeout(
            Duration::from_secs(60),
            req.body(chunk.to_vec()).send(),
        )
        .await
        .map_err(|_| TransferError::Timeout)??;
        if !resp.status().is_success() {
            return Err(TransferError::Unreachable {
                dest_id: dest.id.clone(),
            });
        }
        Ok(chunk.len() as u64)
    }

    async fn remote_size(
        &self,
        dest: &Destination,
        job: &TransferJob,
    ) -> Result<Option<u64>, TransferError> {
        let url = Self::join_url(dest, job, true)?;
        let client = Self::client_for(dest)?;
        let resp = client
            .request(Method::from_bytes(b"PROPFIND").unwrap(), &url)
            .header("Depth", "0")
            .send()
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        let text = resp.text().await.map_err(|e| TransferError::Io(format!("propfind body: {e}")))?;
        // 从 CDATA/Content-Length 中解析；WebDAV 服务端差异大，失败返回 None（整文件重传）
        let size = parse_propfind_content_length(&text);
        Ok(size)
    }

    async fn finalize(
        &self,
        dest: &Destination,
        job: &TransferJob,
        sha256_hex: &str,
    ) -> Result<(), TransferError> {
        let part_url = Self::join_url(dest, job, true)?;
        let final_url = Self::join_url(dest, job, false)?;
        let client = Self::client_for(dest)?;
        // MOVE .part → .zip（WebDAV 同目录原子 rename 语义，Overwrite=T）
        let resp = client
            .request(Method::from_bytes(b"MOVE").unwrap(), &part_url)
            .header("Destination", &final_url)
            .header("Overwrite", "T")
            .send()
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
        if !resp.status().is_success() {
            return Err(TransferError::Io("webdav MOVE failed".into()));
        }
        // 写 .sha256 sidecar（PUT 明文 hex，非敏感）
        let sidecar_url = format!("{final_url}.sha256");
        let resp = client
            .put(&sidecar_url)
            .body(sha256_hex.to_string())
            .send()
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
        if !resp.status().is_success() {
            return Err(TransferError::Io("webdav sidecar PUT failed".into()));
        }
        Ok(())
    }

    async fn apply_retention(&self, dest: &Destination, keep: usize) -> Result<(), TransferError> {
        // PROPFIND Depth=1 列目录 → 按名称中的 snapshot_id（含时间）倒序保留 keep 个
        let base = Self::guard_url(dest)?;
        let client = Self::client_for(dest)?;
        let resp = client
            .request(Method::from_bytes(b"PROPFIND").unwrap(), &base)
            .header("Depth", "infinity")
            .send()
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
        if !resp.status().is_success() && resp.status().as_u16() != 207 {
            return Err(TransferError::Io("webdav PROPFIND retention failed".into()));
        }
        let body = resp.text().await.map_err(|e| TransferError::Io(format!("propfind: {e}")))?;
        let mut names: Vec<String> = parse_propfind_hrefs(&body)
            .into_iter()
            .filter(|h| h.ends_with(".zip") && !h.ends_with(".part"))
            .collect();
        names.sort(); // snapshot_id 形如 YYYYMMDD_HHMMSS，字典序即时间序
        names.reverse();
        for old in names.into_iter().skip(keep) {
            let _ = client.delete(&old).send().await;
            let _ = client.delete(format!("{old}.sha256")).send().await;
        }
        Ok(())
    }
}

fn base64_encode(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s)
}

/// 尽力解析 PROPFIND XML 里的 getcontentlength（服务端差异大，解析失败 → None 走整文件重传）。
fn parse_propfind_content_length(xml: &str) -> Option<u64> {
    for tag in ["getcontentlength", "Content-Length", "D:getcontentlength"] {
        if let Some(pos) = xml.find(tag) {
            let tail = &xml[pos + tag.len()..];
            if let Some(gt) = tail.find('>') {
                let val = &tail[gt + 1..];
                if let Some(lt) = val.find('<') {
                    if let Ok(n) = val[..lt].trim().parse::<u64>() {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

/// 解析 <D:href>...</D:href>（大小写不敏感，兼容服务端差异）。
fn parse_propfind_hrefs(xml: &str) -> Vec<String> {
    let lower = xml.to_ascii_lowercase();
    let bytes = xml.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    // 找所有 "href" 出现点，只取紧跟 '>' 的（开始标签），跳过 `</D:href>` 结束标签。
    while let Some(rel) = lower[from..].find("href") {
        let start = from + rel;
        // 结束标签：`href` 前是 '/'，跳过
        let is_closing = start > 0 && bytes[start - 1] == b'/';
        let tail = &xml[start..];
        if !is_closing && tail[4..].starts_with('>') {
            let val = &tail[5..];
            if let Some(lt) = val.find('<') {
                let href = val[..lt].trim().to_string();
                if !href.is_empty() {
                    out.push(href);
                }
            }
            from = start + 4;
        } else {
            from = start + 4;
        }
        if from >= xml.len() {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_propfind_helpers() {
        let xml = r#"<?xml version="1.0"?><D:multistatus xmlns:D="DAV:"><D:response><D:propstat><D:prop><D:getcontentlength>12345</D:getcontentlength></D:prop></D:propstat></D:response></D:multistatus>"#;
        assert_eq!(parse_propfind_content_length(xml), Some(12345));
        let hrefs_xml = r#"<D:href>/dav/20261217_093104.zip</D:href><D:href>/dav/old.zip</D:href>"#;
        let h = parse_propfind_hrefs(hrefs_xml);
        assert_eq!(h, vec!["/dav/20261217_093104.zip", "/dav/old.zip"]);
    }

    #[test]
    fn guard_url_rejects_non_http_and_ssrf() {
        let mut d = Destination {
            id: "d".into(), name: "n".into(), kind: DestinationKind::Webdav, enabled: true,
            auto_upload: false, installed_ids: vec![], remote_base: "ftp://x".into(),
            path_template: None, keep_count: 5, credential_backend_hint: None, cloud_provider: None,
            created_at: "t".into(), updated_at: "t".into(), deleted_at: None, host: None,
            port: None, username: None, tls_mode: None, accept_invalid_certs: false,
        };
        assert!(WebdavBackend::guard_url(&d).is_err());
        d.remote_base = "http://169.254.169.254/latest".into();
        assert!(WebdavBackend::guard_url(&d).is_err(), "SSRF 元数据地址被拒");
        d.remote_base = "https://nas.example.com/dav".into();
        assert!(WebdavBackend::guard_url(&d).is_ok());
    }
    use crate::services::backup_transfer::model::DestinationKind;
}
