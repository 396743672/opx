//! WebDAV 后端（reqwest 手写 REST，§8.4）：PROPFIND / MKCOL / PUT / DELETE。
//!
//! - WebDAV 没有通用追加语义：一次流式 PUT 写入 .part，读回校验后 MOVE。
//! - TLS：默认强制校验；`accept_invalid_certs=true` 仅在用户显式勾选后出现（§8.3）。
//! - SSRF：协议白名单 + 拒绝内网元数据地址（§8.2）。

use std::collections::HashSet;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;
use crate::event::EventSink;
use super::super::event_degrade::{emit_progress, ProgressPayload};
use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use reqwest::Method;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::backend::TransferBackend;
use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::integrity::hex;
use crate::services::backup_transfer::model::{
    snapshot_id_from_filename, validate_remote_key, Destination, DownloadedFile, RemoteBackupEntry,
    RemoteEntryKind, RemoteManifestSidecar, Secret, TestResult, TransferJob,
};

#[derive(Default)]
pub struct WebdavBackend {
    sink: Option<Arc<dyn EventSink>>,
}

impl WebdavBackend {
    pub fn new() -> Result<Self, TransferError> {
        Ok(Self::default())
    }

    pub(crate) fn with_sink(sink: Arc<dyn EventSink>) -> Self {
        Self { sink: Some(sink) }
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

    /// 所有阶段共用同一认证策略，客户端只访问已配置目的地，不使用服务端返回的 URL 发请求。
    fn client_for(dest: &Destination, cred: Option<&Secret>) -> Result<reqwest::Client, TransferError> {
        use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
        let mut b = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60));
        if dest.accept_invalid_certs {
            b = b.danger_accept_invalid_certs(true);
        }
        if let Some(c) = cred {
            // 兼容旧配置：未单独设置用户名时，凭据为完整的 user:password。
            let pair = match dest.username.as_deref().filter(|s| !s.is_empty()) {
                Some(user) => format!("{user}:{}", c.as_str()),
                None => c.as_str().to_owned(),
            };
            let mut auth = HeaderValue::from_str(&format!("Basic {}", base64_encode(&pair)))
                .map_err(|_| TransferError::AuthRequired)?;
            auth.set_sensitive(true);
            let mut headers = HeaderMap::new();
            headers.insert(AUTHORIZATION, auth);
            b = b.default_headers(headers);
        }
        b.build().map_err(|e| TransferError::Io(format!("http client: {e}")))
    }

    async fn put_file(
        &self, dest: &Destination, cred: Option<&Secret>, job: &TransferJob,
        path: &Path, cancel: &CancellationToken,
    ) -> Result<u64, TransferError> {
        let client = Self::client_for(dest, cred)?;
        let url = Self::join_url(dest, job, true)?;
        let mut dir = Self::guard_url(dest)?;
        let rp = job.remote_path.as_ref().ok_or_else(|| TransferError::InvalidPath("remote_path missing".into()))?;
        for part in rp.dir.split('/').filter(|p| !p.is_empty()) {
            dir.push('/');
            dir.push_str(part);
            let res = client.request(Method::from_bytes(b"MKCOL").unwrap(), &dir).send().await?;
            if !res.status().is_success() && res.status().as_u16() != 405 {
                return Err(TransferError::Io(format!("webdav MKCOL: {}", res.status())));
            }
        }
        let file = tokio::fs::File::open(path).await
            .map_err(|e| TransferError::Io(format!("open webdav source: {e}")))?;
        let total = job.bytes_total;
        let sink = self.sink.clone();
        let job = job.clone();
        let mut sent = 0u64;
        let mut last = 0;
        let stream = ReaderStream::with_capacity(file, 256 * 1024).inspect(move |item| {
            if let (Ok(chunk), Some(sink)) = (item, &sink) {
                sent += chunk.len() as u64;
                let percent = (sent.saturating_mul(100) / total.max(1)).min(99) as u8;
                if percent > last {
                    last = percent;
                    emit_progress(sink.as_ref(), &ProgressPayload {
                        job_id: job.id.clone(), snapshot_id: job.snapshot_id.clone(),
                        destination_id: job.destination_id.clone(), bytes_sent: sent,
                        bytes_total: total, percent, phase: "uploading".into(),
                    });
                }
            }
        });
        let req = client.put(url).header("Content-Type", "application/octet-stream")
            .header("Content-Length", total).body(reqwest::Body::wrap_stream(stream));
        let res = tokio::select! {
            _ = cancel.cancelled() => return Err(TransferError::Cancelled),
            res = req.send() => res?,
        };
        if !res.status().is_success() {
            return Err(TransferError::Io(format!("webdav PUT: {}", res.status())));
        }
        Ok(total)
    }

    /// 成功响应不等于完整写入。流式读回临时对象，禁止把残缺包发布并触发本地清理。
    async fn verify_part(
        client: &reqwest::Client, url: &str, job: &TransferJob, expected: &str,
    ) -> Result<(), TransferError> {
        let res = client.get(url).send().await?.error_for_status()?;
        let mut stream = res.bytes_stream();
        let mut hasher = Sha256::new();
        let mut total = 0;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            total += chunk.len() as u64;
            hasher.update(&chunk);
        }
        if total != job.bytes_total || !hex(&hasher.finalize()).eq_ignore_ascii_case(expected) {
            return Err(TransferError::IntegrityMismatch {
                dest_id: job.destination_id.clone(), snapshot_id: job.snapshot_id.clone(),
            });
        }
        Ok(())
    }
}

#[async_trait]
impl TransferBackend for WebdavBackend {
    fn kind(&self) -> &'static str {
        "webdav"
    }

    async fn test(&self, dest: &Destination, cred: Option<&Secret>) -> Result<TestResult, TransferError> {
        let start = std::time::Instant::now();
        let url = Self::guard_url(dest)?;
        let client = Self::client_for(dest, cred)?;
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
        _chunk: &[u8],
        cancel: &CancellationToken,
    ) -> Result<u64, TransferError> {
        if cancel.is_cancelled() {
            return Err(TransferError::Cancelled);
        }
        if offset != 0 {
            return Err(TransferError::InvalidState("webdav requires a complete PUT".into()));
        }
        // 和百度后端一样直接使用 job 对应的源文件；返回整文件长度，runner 不再分片 PUT。
        let path = super::super::service::job_zip_path(job);
        self.put_file(dest, cred, job, &path, cancel).await
    }

    async fn remote_size(
        &self,
        _dest: &Destination,
        _cred: Option<&Secret>,
        _job: &TransferJob,
    ) -> Result<Option<u64>, TransferError> {
        Ok(None) // 不支持安全续写，重试始终从头覆盖 .part。
    }

    async fn finalize(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
        sha256_hex: &str,
        manifest: &RemoteManifestSidecar,
    ) -> Result<(), TransferError> {
        let part_url = Self::join_url(dest, job, true)?;
        let final_url = Self::join_url(dest, job, false)?;
        let client = Self::client_for(dest, cred)?;
        Self::verify_part(&client, &part_url, job, sha256_hex).await?;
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
        // 两个 sidecar 在同一次 finalize 内写，避免中间态
        let sidecar_url = format!("{final_url}.sha256");
        let resp = client
            .put(&sidecar_url)
            .body(sha256_hex.to_string())
            .send()
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
        if !resp.status().is_success() {
            return Err(TransferError::Io("webdav checksum sidecar PUT failed".into()));
        }
        let manifest_url = format!(
            "{}.manifest.json",
            final_url.strip_suffix(".zip").unwrap_or(&final_url)
        );
        let body = serde_json::to_vec_pretty(manifest)
            .map_err(|e| TransferError::Io(format!("serialize manifest sidecar: {e}")))?;
        let resp = client
            .put(&manifest_url)
            .body(body)
            .send()
            .await
            .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
        if !resp.status().is_success() {
            return Err(TransferError::Io("webdav manifest sidecar PUT failed".into()));
        }
        Ok(())
    }

    async fn apply_retention(&self, dest: &Destination, cred: Option<&Secret>, keep: usize) -> Result<(), TransferError> {
        let base = Self::guard_url(dest)?;
        let client = Self::client_for(dest, cred)?;
        let entries = self.list_remote(dest, cred).await?;
        for old in entries.into_iter().skip(keep) {
            // 只从本目的地拼接已校验的相对路径，不能将认证头转发给外部 href。
            validate_remote_key(&old.key)?;
            for key in [&old.key, &old.checksum_entry().key, &old.manifest_entry().key] {
                let res = client.delete(format!("{base}/{key}")).send().await?;
                if !res.status().is_success() && res.status().as_u16() != 404 {
                    return Err(TransferError::RetentionFailed(format!("webdav DELETE: {}", res.status())));
                }
            }
        }
        Ok(())
    }

    async fn list_remote(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
    ) -> Result<Vec<RemoteBackupEntry>, TransferError> {
        let base = Self::guard_url(dest)?;
        let client = Self::client_for(dest, cred)?;
        let req = client
            .request(Method::from_bytes(b"PROPFIND").unwrap(), &base)
            .header("Depth", "infinity");
        let resp = tokio::time::timeout(Duration::from_secs(15), req.send())
            .await
            .map_err(|_| TransferError::Timeout)?
            .map_err(|_| TransferError::Unreachable { dest_id: dest.id.clone() })?;
        if resp.status().as_u16() == 404 {
            return Ok(vec![]);
        }
        if !resp.status().is_success() && resp.status().as_u16() != 207 {
            return Err(TransferError::Unreachable { dest_id: dest.id.clone() });
        }
        let body = resp.text().await.map_err(|e| TransferError::Io(format!("propfind body: {e}")))?;
        let hrefs = parse_propfind_hrefs(&body);
        let sizes = parse_propfind_sizes(&body);
        let all: HashSet<String> = hrefs
            .iter()
            .filter_map(|h| relative_key(h, &base))
            .collect();
        let mut entries = Vec::new();
        for href in &hrefs {
            let Some(key) = relative_key(href, &base) else { continue };
            let filename = key.rsplit('/').next().unwrap_or("").to_string();
            if !filename.ends_with(".zip") || filename.ends_with(".part") {
                continue;
            }
            let Some(snapshot_id) = snapshot_id_from_filename(&filename) else { continue };
            let manifest_key = key.strip_suffix(".zip").map(|s| format!("{s}.manifest.json"));
            let checksum_key = format!("{key}.sha256");
            entries.push(RemoteBackupEntry {
                key,
                snapshot_id,
                filename,
                kind: RemoteEntryKind::SnapshotZip,
                size_bytes: sizes.get(href).copied().unwrap_or(0),
                modified_at: None, // WebDAV 服务端最后修改时间格式各异，MVP 不强求
                has_manifest: manifest_key.is_some_and(|k| all.contains(&k)),
                has_checksum: all.contains(&checksum_key),
                manifest: None,
            });
        }
        entries.sort_by(|a, b| b.snapshot_id.cmp(&a.snapshot_id));
        Ok(entries)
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
        let base = Self::guard_url(dest)?;
        let url = format!("{base}/{}", entry.key);
        let client = Self::client_for(dest, cred)?;
        let req = client.get(&url);
        let resp = tokio::time::timeout(Duration::from_secs(60), req.send())
            .await
            .map_err(|_| TransferError::Timeout)?
            .map_err(|e| TransferError::Io(format!("webdav GET: {}", e.without_url())))?;
        if resp.status().as_u16() == 404 {
            return Err(TransferError::RemoteNotFound(entry.key.clone()));
        }
        if !resp.status().is_success() {
            return Err(TransferError::Unreachable { dest_id: dest.id.clone() });
        }
        if let Some(parent) = local_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| TransferError::Io(format!("mkdir staging: {e}")))?;
        }
        let mut out = tokio::fs::File::create(local_path).await
            .map_err(|e| TransferError::Io(format!("create staging file: {e}")))?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            if cancel.is_cancelled() {
                return Err(TransferError::Cancelled);
            }
            let chunk = chunk.map_err(|e| TransferError::Io(format!("webdav stream: {}", e.without_url())))?;
            out.write_all(&chunk).await
                .map_err(|e| TransferError::Io(format!("download write: {e}")))?;
            hasher.update(&chunk);
            total += chunk.len() as u64;
        }
        out.flush().await.map_err(|e| TransferError::Io(format!("download flush: {e}")))?;
        Ok(DownloadedFile {
            local_path: local_path.to_path_buf(),
            bytes_written: total,
            sha256_hex: hex(&hasher.finalize()),
        })
    }
}

/// PROPFIND href（可能是绝对 URL 或路径）→ 相对 remote_base 的 key。
fn relative_key(href: &str, base: &str) -> Option<String> {
    let decoded = percent_decode(href);
    let mut stripped = decoded.as_str();
    if let Some(rest) = stripped.strip_prefix(base) {
        stripped = rest;
    } else if let Some((_, path)) = base.split_once("://").and_then(|(_, rest)| rest.split_once('/')) {
        let origin_path = format!("/{path}");
        if let Some(rest) = stripped.strip_prefix(&origin_path) {
            stripped = rest;
        }
    }
    let key = stripped.trim_start_matches('/');
    if key.is_empty() || key.contains("..") {
        return None;
    }
    Some(key.to_string())
}

/// 只解 `%XX`，避免引入新依赖；非法序列原样保留。
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 按 `<response>` 分段解析 Content-Length；与 `parse_propfind_content_length` 同一套标签口径。
fn parse_propfind_sizes(xml: &str) -> std::collections::HashMap<String, u64> {
    let lower = xml.to_ascii_lowercase();
    let mut starts = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("response") {
        let idx = from + rel;
        // 跳过 `</D:response>` 结束标签
        if idx == 0 || lower.as_bytes()[idx - 1] != b'/' {
            starts.push(idx);
        }
        from = idx + "response".len();
    }
    let mut out = std::collections::HashMap::new();
    for (i, start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(xml.len());
        let section = &xml[*start..end];
        let hrefs = parse_propfind_hrefs(section);
        if let (Some(href), Some(size)) = (
            hrefs.first(),
            parse_propfind_content_length(section),
        ) {
            out.insert(href.clone(), size);
        }
    }
    out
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
#[path = "webdav_tests.rs"]
mod transfer_tests;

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

    #[test]
    fn relative_key_and_propfind_sizes() {
        let base = "https://nas.example.com/dav";
        assert_eq!(
            relative_key("https://nas.example.com/dav/2026/12/17/20261217_093104.zip", base),
            Some("2026/12/17/20261217_093104.zip".into())
        );
        assert_eq!(
            relative_key("/dav/2026/12/17/20261217_093104.zip", base),
            Some("2026/12/17/20261217_093104.zip".into())
        );
        assert_eq!(relative_key("/dav/../etc/passwd", base), None);
        let xml = r#"<D:multistatus><D:response><D:href>/dav/a.zip</D:href><D:getcontentlength>12</D:getcontentlength></D:response><D:response><D:href>/dav/b.zip</D:href><D:getcontentlength>34</D:getcontentlength></D:response></D:multistatus>"#;
        let sizes = parse_propfind_sizes(xml);
        assert_eq!(sizes.get("/dav/a.zip"), Some(&12));
        assert_eq!(sizes.get("/dav/b.zip"), Some(&34));
    }
    use crate::services::backup_transfer::model::DestinationKind;
}
