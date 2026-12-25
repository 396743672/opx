//! 百度网盘后端（开放平台 xpan API，Phase 3）：OAuth 设备码 + 4 MiB 分片上传。
//!
//! - 授权：设备码模式（`device/code` → 用户浏览器输入 user_code → `token?grant_type=device_token` 轮询），
//!   access_token 30 天有效，过期/失效时用 refresh_token 自动刷新并写回凭据库。
//! - 上传：precreate（block_list=每 4 MiB 分片 MD5）→ superfile2 逐片上传 → create 合并；
//!   `return_type=2` 秒传直接完成。切片按 runner 已交付偏移增量上传（进度由 runner 按 chunk 回报）。
//! - 目录：个人开发者应用只能操作 `/apps/<应用名>/` 下，保存目的地时即校验。
//! - 脱敏：access_token / client_secret 只出现在请求参数里，所有错误经 `without_url()` 脱敏，不进日志。

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::services::backup_transfer::backend::TransferBackend;
use crate::services::backup_transfer::credential::{cred_error, CredentialStore};
use crate::services::backup_transfer::error::TransferError;
use crate::services::backup_transfer::model::{
    snapshot_id_from_filename, validate_remote_key, BaiduDeviceCode, Destination, DownloadedFile,
    RemoteBackupEntry, RemoteEntryKind, RemoteManifestSidecar, Secret, TestResult, TransferJob,
};
use crate::services::backup_transfer::service::job_zip_path;

pub const BAIDU_PROVIDER: &str = "baidu";

const OAUTH_BASE: &str = "https://openapi.baidu.com/oauth/2.0";
const PAN_API: &str = "https://pan.baidu.com/rest/2.0/xpan/file";
const UPLOAD_API: &str = "https://d.pcs.baidu.com/rest/2.0/pcs/superfile2";
/// 普通用户分片固定 4 MiB（会员可用更大；4 MiB 对普通用户也合法）。
const SLICE: usize = 4 * 1024 * 1024;

/// 凭据库中存的百度凭据 JSON（`opx.backup.<dest_id>`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BaiduCred {
    #[serde(default)]
    pub app_key: String,
    #[serde(default)]
    pub secret_key: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    /// unix 秒；0 = 未知（视为需要刷新）
    #[serde(default)]
    pub expires_at: i64,
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent("pan.baidu.com")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn sanitize(e: reqwest::Error) -> TransferError {
    TransferError::Io(format!("baidu http: {}", e.without_url()))
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn md5_hex(bytes: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(bytes);
    hex(&h.finalize())
}

/// 每 4 MiB 一片的 MD5 列表（最后一片可不足 4 MiB）。
fn compute_block_md5s(path: &Path) -> Result<Vec<String>, TransferError> {
    let mut f = std::fs::File::open(path).map_err(|e| TransferError::Io(format!("open zip: {e}")))?;
    let mut buf = vec![0u8; SLICE];
    let mut out = Vec::new();
    loop {
        let mut filled = 0usize;
        while filled < SLICE {
            let n = f
                .read(&mut buf[filled..])
                .map_err(|e| TransferError::Io(format!("read zip: {e}")))?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        out.push(md5_hex(&buf[..filled]));
        if filled < SLICE {
            break;
        }
    }
    Ok(out)
}

// ---------------- OAuth 设备码流程 ----------------

/// `device_code_start` 的返回：`device_code` 内部保留（service 轮询用），`info` 下发前端。
pub struct DeviceCodeRaw {
    pub device_code: String,
    pub info: BaiduDeviceCode,
}

pub async fn device_code_start(
    http: &reqwest::Client,
    app_key: &str,
) -> Result<DeviceCodeRaw, TransferError> {
    let resp = http
        .get(format!("{OAUTH_BASE}/device/code"))
        .query(&[
            ("response_type", "device_code"),
            ("client_id", app_key),
            ("scope", "basic,netdisk"),
        ])
        .send()
        .await
        .map_err(sanitize)?;
    let v: Value = resp.json().await.map_err(sanitize)?;
    if let Some(err) = v.get("error").and_then(|x| x.as_str()) {
        return Err(TransferError::AuthFailed(format!("device/code: {err}")));
    }
    let device_code = v
        .get("device_code")
        .and_then(|x| x.as_str())
        .ok_or_else(|| TransferError::AuthFailed("device/code: missing device_code".into()))?
        .to_string();
    let info = BaiduDeviceCode {
        user_code: v.get("user_code").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        verification_url: v
            .get("verification_url")
            .and_then(|x| x.as_str())
            .unwrap_or("https://openapi.baidu.com/device")
            .to_string(),
        qrcode_url: v.get("qrcode_url").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        expires_in: v.get("expires_in").and_then(|x| x.as_u64()).unwrap_or(300),
        interval: v.get("interval").and_then(|x| x.as_u64()).unwrap_or(5),
    };
    Ok(DeviceCodeRaw { device_code, info })
}

/// 设备码轮询结果。
pub enum DevicePoll {
    Pending,
    SlowDown,
    Expired,
    Token {
        access_token: String,
        refresh_token: String,
        expires_in: i64,
    },
}

pub async fn device_token_poll(
    http: &reqwest::Client,
    app_key: &str,
    secret_key: &str,
    device_code: &str,
) -> Result<DevicePoll, TransferError> {
    let resp = http
        .get(format!("{OAUTH_BASE}/token"))
        .query(&[
            ("grant_type", "device_token"),
            ("code", device_code),
            ("client_id", app_key),
            ("client_secret", secret_key),
        ])
        .send()
        .await
        .map_err(sanitize)?;
    let v: Value = resp.json().await.map_err(sanitize)?;
    if let Some(tok) = v.get("access_token").and_then(|x| x.as_str()) {
        return Ok(DevicePoll::Token {
            access_token: tok.to_string(),
            refresh_token: v.get("refresh_token").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            expires_in: v.get("expires_in").and_then(|x| x.as_i64()).unwrap_or(2592000),
        });
    }
    let err = v
        .get("error")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("error_code").and_then(|x| x.as_str()))
        .unwrap_or("");
    match err {
        "authorization_pending" => Ok(DevicePoll::Pending),
        "slow_down" => Ok(DevicePoll::SlowDown),
        "expired_token" => Ok(DevicePoll::Expired),
        other => Err(TransferError::AuthFailed(format!("device token: {other}"))),
    }
}

/// 用 refresh_token 刷新 access_token（原地更新 cred）。
pub async fn refresh_token(http: &reqwest::Client, cred: &mut BaiduCred) -> Result<(), TransferError> {
    if cred.refresh_token.is_empty() {
        return Err(TransferError::AuthRequired);
    }
    let resp = http
        .get(format!("{OAUTH_BASE}/token"))
        .query(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", cred.refresh_token.as_str()),
            ("client_id", cred.app_key.as_str()),
            ("client_secret", cred.secret_key.as_str()),
        ])
        .send()
        .await
        .map_err(sanitize)?;
    let v: Value = resp.json().await.map_err(sanitize)?;
    let tok = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| {
            TransferError::AuthFailed(format!(
                "refresh: {}",
                v.get("error").and_then(|x| x.as_str()).unwrap_or("no access_token")
            ))
        })?;
    cred.access_token = tok.to_string();
    if let Some(rt) = v.get("refresh_token").and_then(|x| x.as_str()) {
        if !rt.is_empty() {
            cred.refresh_token = rt.to_string();
        }
    }
    let expires_in = v.get("expires_in").and_then(|x| x.as_i64()).unwrap_or(2592000);
    cred.expires_at = now_secs() + expires_in;
    Ok(())
}

// ---------------- xpan API 基础调用 ----------------

#[derive(Debug)]
enum ApiErr {
    /// token 失效（errno 111 / -6）→ 刷新后重试
    Auth,
    Errno(i64, String),
    Http(String),
}

impl From<reqwest::Error> for ApiErr {
    fn from(e: reqwest::Error) -> Self {
        ApiErr::Http(e.without_url().to_string())
    }
}

fn api_err_to_transfer(e: ApiErr) -> TransferError {
    match e {
        ApiErr::Auth => TransferError::AuthRequired,
        ApiErr::Errno(code, msg) => {
            // 31034 = 命中接口频控；其余业务错误直接带 errno（不含敏感信息）
            if code == 31034 {
                TransferError::Unreachable { dest_id: "baidu".into() }
            } else {
                TransferError::Io(format!("baidu errno {code}: {msg}"))
            }
        }
        ApiErr::Http(s) => TransferError::Io(format!("baidu http: {s}")),
    }
}

fn check_json(v: &Value) -> Result<(), ApiErr> {
    if let Some(code) = v.get("errno").and_then(|x| x.as_i64()) {
        if code != 0 {
            return Err(if code == 111 || code == -6 {
                ApiErr::Auth
            } else {
                ApiErr::Errno(code, v.get("errmsg").and_then(|s| s.as_str()).unwrap_or("").to_string())
            });
        }
    }
    if let Some(code) = v.get("error_code").and_then(|x| x.as_i64()) {
        if code != 0 {
            return Err(if code == 111 || code == -6 {
                ApiErr::Auth
            } else {
                ApiErr::Errno(
                    code,
                    v.get("error_msg").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                )
            });
        }
    }
    Ok(())
}

async fn api_get(http: &reqwest::Client, params: &[(&str, String)]) -> Result<Value, ApiErr> {
    let resp = http.get(PAN_API).query(params).send().await?;
    let v: Value = resp.json().await?;
    check_json(&v)?;
    Ok(v)
}

async fn api_post_form(
    http: &reqwest::Client,
    params: &[(&str, String)],
    form: &[(&str, String)],
) -> Result<Value, ApiErr> {
    let resp = http.post(PAN_API).query(params).form(form).send().await?;
    let v: Value = resp.json().await?;
    check_json(&v)?;
    Ok(v)
}

async fn precreate(
    http: &reqwest::Client,
    token: &str,
    path: &str,
    size: u64,
    block_md5s: &[String],
) -> Result<Value, ApiErr> {
    let blocks = serde_json::to_string(block_md5s).unwrap_or_else(|_| "[]".into());
    let params = vec![("method", "precreate".to_string()), ("access_token", token.to_string())];
    let form = vec![
        ("path", path.to_string()),
        ("size", size.to_string()),
        ("isdir", "0".to_string()),
        ("autoinit", "1".to_string()),
        ("rtype", "1".to_string()),
        ("block_list", blocks),
    ];
    api_post_form(http, &params, &form).await
}

async fn upload_slice(
    http: &reqwest::Client,
    token: &str,
    path: &str,
    uploadid: &str,
    partseq: usize,
    data: Vec<u8>,
) -> Result<(), ApiErr> {
    let part = reqwest::multipart::Part::bytes(data).file_name("blob");
    let form = reqwest::multipart::Form::new().part("file", part);
    let resp = http
        .post(UPLOAD_API)
        .query(&[
            ("method", "upload"),
            ("access_token", token),
            ("type", "tmpfile"),
            ("path", path),
            ("uploadid", uploadid),
            ("partseq", &partseq.to_string()),
        ])
        .multipart(form)
        .send()
        .await?;
    let v: Value = resp.json().await?;
    check_json(&v)?;
    Ok(())
}

async fn create_file(
    http: &reqwest::Client,
    token: &str,
    path: &str,
    size: u64,
    uploadid: &str,
    block_md5s: &[String],
) -> Result<Value, ApiErr> {
    let blocks = serde_json::to_string(block_md5s).unwrap_or_else(|_| "[]".into());
    let params = vec![("method", "create".to_string()), ("access_token", token.to_string())];
    let form = vec![
        ("path", path.to_string()),
        ("size", size.to_string()),
        ("isdir", "0".to_string()),
        ("rtype", "1".to_string()),
        ("uploadid", uploadid.to_string()),
        ("block_list", blocks),
    ];
    api_post_form(http, &params, &form).await
}

/// 创建目录（已存在视为成功：errno -8）。
async fn mkdir(http: &reqwest::Client, token: &str, path: &str) -> Result<(), ApiErr> {
    let params = vec![("method", "create".to_string()), ("access_token", token.to_string())];
    let form = vec![
        ("path", path.to_string()),
        ("size", "0".to_string()),
        ("isdir", "1".to_string()),
    ];
    match api_post_form(http, &params, &form).await {
        Ok(_) => Ok(()),
        Err(ApiErr::Errno(-8, _)) => Ok(()),
        Err(e) => Err(e),
    }
}

async fn list_dir(http: &reqwest::Client, token: &str, dir: &str) -> Result<Value, ApiErr> {
    let params = vec![
        ("method", "list".to_string()),
        ("access_token", token.to_string()),
        ("dir", dir.to_string()),
        ("start", "0".to_string()),
        ("limit", "1000".to_string()),
    ];
    api_get(http, &params).await
}

/// xpan 单文件下载：取 dlink（access_token 仅在 query，错误经 without_url 脱敏）。
async fn download_link(http: &reqwest::Client, token: &str, path: &str) -> Result<String, ApiErr> {
    let params = vec![
        ("method", "download".to_string()),
        ("access_token", token.to_string()),
        ("path", path.to_string()),
    ];
    let v = api_get(http, &params).await?;
    v.get("list")
        .and_then(|x| x.as_array())
        .and_then(|a| a.first())
        .and_then(|x| x.get("dlink"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| ApiErr::Http("download dlink missing".into()))
}

async fn delete_files(http: &reqwest::Client, token: &str, paths: &[String]) -> Result<(), ApiErr> {
    let filelist = serde_json::to_string(paths).unwrap_or_else(|_| "[]".into());
    let params = vec![
        ("method", "filemanager".to_string()),
        ("opera", "delete".to_string()),
        ("access_token", token.to_string()),
    ];
    let form = vec![("async", "0".to_string()), ("filelist", filelist)];
    api_post_form(http, &params, &form).await?;
    Ok(())
}

/// 小文件（sha256 sidecar）上传：单分片走完整 precreate → upload → create。
async fn upload_small_file(
    http: &reqwest::Client,
    token: &str,
    remote_path: &str,
    data: &[u8],
) -> Result<(), ApiErr> {
    let md5s = vec![md5_hex(data)];
    let pre = precreate(http, token, remote_path, data.len() as u64, &md5s).await?;
    if pre.get("return_type").and_then(|x| x.as_i64()) == Some(2) {
        return Ok(());
    }
    let uploadid = pre
        .get("uploadid")
        .and_then(|x| x.as_str())
        .ok_or_else(|| ApiErr::Http("precreate missing uploadid".into()))?
        .to_string();
    upload_slice(http, token, remote_path, &uploadid, 0, data.to_vec()).await?;
    create_file(http, token, remote_path, data.len() as u64, &uploadid, &md5s).await?;
    Ok(())
}

// ---------------- 上传会话（按 job 记录 precreate 结果） ----------------

struct UploadSession {
    remote_path: String,
    total: u64,
    block_md5s: Vec<String>,
    /// None = 秒传（return_type=2），无需上传分片与 create
    uploadid: Option<String>,
    next_slice: usize,
}

pub struct BaiduBackend {
    creds: Arc<dyn CredentialStore>,
    http: reqwest::Client,
    sessions: Mutex<HashMap<String, UploadSession>>,
}

impl BaiduBackend {
    pub fn new(creds: Arc<dyn CredentialStore>) -> Self {
        BaiduBackend {
            creds,
            http: http_client(),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn load_cred(&self, dest_id: &str) -> Result<BaiduCred, TransferError> {
        let secret = self
            .creds
            .get(dest_id)
            .map_err(|e| cred_error(dest_id, e))?
            .ok_or(TransferError::AuthRequired)?;
        serde_json::from_str::<BaiduCred>(secret.as_str())
            .map_err(|_| TransferError::AuthFailed("credential blob corrupt".into()))
    }

    pub fn save_cred(&self, dest_id: &str, cred: &BaiduCred) -> Result<(), TransferError> {
        let json = serde_json::to_string(cred)
            .map_err(|e| TransferError::Io(format!("serialize baidu cred: {e}")))?;
        let mut secret = Secret::new(json);
        let res = self.creds.set(dest_id, &secret).map_err(|e| cred_error(dest_id, e));
        secret.zeroize();
        res.map(|_| ())
    }

    /// 有效 access_token：缺失 → AuthRequired；将过期 → 刷新并写回。
    async fn token(&self, dest_id: &str) -> Result<String, TransferError> {
        let mut cred = self.load_cred(dest_id)?;
        if cred.access_token.is_empty() {
            return Err(TransferError::AuthRequired);
        }
        if cred.expires_at > now_secs() + 120 {
            return Ok(cred.access_token);
        }
        refresh_token(&self.http, &mut cred).await?;
        self.save_cred(dest_id, &cred)?;
        Ok(cred.access_token.clone())
    }

    /// 强制刷新（服务端判 token 失效时用）。
    async fn force_refresh(&self, dest_id: &str) -> Result<(), TransferError> {
        let mut cred = self.load_cred(dest_id)?;
        refresh_token(&self.http, &mut cred).await?;
        self.save_cred(dest_id, &cred)?;
        Ok(())
    }
}

/// 远端完整路径（`<remote_base>/<dir>/<filename>`，全部正斜杠）。
fn remote_full_path(dest: &Destination, job: &TransferJob) -> Result<String, TransferError> {
    let rp = job
        .remote_path
        .as_ref()
        .ok_or_else(|| TransferError::InvalidPath("remote_path missing".into()))?;
    let base = dest.remote_base.trim().trim_end_matches('/');
    let dir = rp.dir.trim_matches('/');
    if dir.is_empty() {
        Ok(format!("{base}/{}", rp.filename))
    } else {
        Ok(format!("{base}/{dir}/{}", rp.filename))
    }
}

#[async_trait]
impl TransferBackend for BaiduBackend {
    fn kind(&self) -> &'static str {
        "cloud_api"
    }

    async fn test(&self, dest: &Destination, _cred: Option<&Secret>) -> Result<TestResult, TransferError> {
        let start = std::time::Instant::now();
        let token = self.token(&dest.id).await?;
        let base = dest.remote_base.trim().trim_end_matches('/').to_string();
        match list_dir(&self.http, &token, &base).await {
            Ok(_) => Ok(TestResult { ok: true, latency_ms: start.elapsed().as_millis() as u64, error_code: None }),
            // 目录尚未创建（首次上传时才建）：token 有效即视为连通
            Err(ApiErr::Errno(-9, _)) => Ok(TestResult {
                ok: true,
                latency_ms: start.elapsed().as_millis() as u64,
                error_code: None,
            }),
            Err(ApiErr::Auth) => Err(TransferError::AuthRequired),
            Err(e) => Ok(TestResult {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                error_code: Some(api_err_to_transfer(e).to_i18n_key()),
            }),
        }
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
        let dest_id = dest.id.clone();
        let local = job_zip_path(job);
        let total = std::fs::metadata(&local)
            .map_err(|e| TransferError::Io(format!("stat zip: {e}")))?
            .len();
        let remote_path = remote_full_path(dest, job)?;

        // 服务端判 token 失效时强制刷新重试一次
        let res = self
            .upload_chunk_inner(&dest_id, &job.id, &local, &remote_path, total, offset, chunk.len() as u64, cancel)
            .await;
        match res {
            Err(TransferError::AuthRequired) => {
                self.force_refresh(&dest_id).await?;
                self.upload_chunk_inner(&dest_id, &job.id, &local, &remote_path, total, offset, chunk.len() as u64, cancel)
                    .await
            }
            other => other,
        }
    }

    async fn remote_size(
        &self,
        _dest: &Destination,
        _cred: Option<&Secret>,
        _job: &TransferJob,
    ) -> Result<Option<u64>, TransferError> {
        // 百度按 block 上传、无远端 .part 追加语义：重试整文件重传（秒传会跳过已有内容）
        Ok(None)
    }

    async fn finalize(
        &self,
        dest: &Destination,
        _cred: Option<&Secret>,
        job: &TransferJob,
        sha256_hex: &str,
        manifest: &RemoteManifestSidecar,
    ) -> Result<(), TransferError> {
        let dest_id = dest.id.clone();
        let remote_path = remote_full_path(dest, job)?;
        let manifest_json = serde_json::to_vec(manifest)
            .map_err(|e| TransferError::Io(format!("serialize manifest sidecar: {e}")))?;
        let res = self
            .finalize_inner(&dest_id, &job.id, &remote_path, sha256_hex, &manifest_json)
            .await;
        match res {
            Err(TransferError::AuthRequired) => {
                self.force_refresh(&dest_id).await?;
                self.finalize_inner(&dest_id, &job.id, &remote_path, sha256_hex, &manifest_json)
                    .await
            }
            other => other,
        }
    }

    async fn apply_retention(&self, dest: &Destination, _cred: Option<&Secret>, keep: usize) -> Result<(), TransferError> {
        let dest_id = dest.id.clone();
        let token = self.token(&dest_id).await?;
        let base = dest.remote_base.trim().trim_end_matches('/').to_string();
        // 递归收集（路径模板会分层到 yyyy/MM/dd/name_version），深度上限 6、目录上限 300
        let mut queue: Vec<(String, usize)> = vec![(base, 0)];
        let mut files: Vec<(String, i64)> = Vec::new();
        let mut visited = 0usize;
        while let Some((dir, depth)) = queue.pop() {
            visited += 1;
            if visited > 300 {
                break;
            }
            let Ok(v) = list_dir(&self.http, &token, &dir).await else { continue };
            let Some(items) = v.get("list").and_then(|x| x.as_array()) else { continue };
            for item in items {
                let isdir = item.get("isdir").and_then(|x| x.as_i64()).unwrap_or(0) == 1;
                let path = item.get("path").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if path.is_empty() {
                    continue;
                }
                if isdir {
                    if depth < 6 {
                        queue.push((path, depth + 1));
                    }
                } else if path.ends_with(".zip") {
                    let mtime = item.get("server_mtime").and_then(|x| x.as_i64()).unwrap_or(0);
                    files.push((path, mtime));
                }
            }
        }
        files.sort_by(|a, b| b.1.cmp(&a.1));
        let mut to_delete: Vec<String> = Vec::new();
        for (path, _) in files.into_iter().skip(keep) {
            to_delete.push(format!("{path}.sha256"));
            to_delete.push(path);
        }
        if !to_delete.is_empty() {
            let _ = delete_files(&self.http, &token, &to_delete).await;
        }
        Ok(())
    }

    async fn list_remote(
        &self,
        dest: &Destination,
        _cred: Option<&Secret>,
    ) -> Result<Vec<RemoteBackupEntry>, TransferError> {
        let dest_id = dest.id.clone();
        let base = dest.remote_base.trim().trim_end_matches('/').to_string();
        let res = self.list_remote_inner(&dest_id, &base).await;
        match res {
            Err(TransferError::AuthRequired) => {
                self.force_refresh(&dest_id).await?;
                self.list_remote_inner(&dest_id, &base).await
            }
            other => other,
        }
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
        let dest_id = dest.id.clone();
        let res = self
            .download_remote_inner(&dest_id, entry, local_path, cancel)
            .await;
        match res {
            Err(TransferError::AuthRequired) => {
                self.force_refresh(&dest_id).await?;
                self.download_remote_inner(&dest_id, entry, local_path, cancel)
                    .await
            }
            other => other,
        }
    }
}

impl BaiduBackend {
    #[allow(clippy::too_many_arguments)]
    async fn upload_chunk_inner(
        &self,
        dest_id: &str,
        job_id: &str,
        local: &Path,
        remote_path: &str,
        total: u64,
        offset: u64,
        chunk_len: u64,
        cancel: &CancellationToken,
    ) -> Result<u64, TransferError> {
        let token = self.token(dest_id).await?;
        // 会话缺失（首次 / 重试从 0 开始）：precreate 建会话
        let need_new = offset == 0 || !self.sessions.lock().unwrap().contains_key(job_id);
        if need_new {
            let path = local.to_owned();
            let block_md5s = tokio::task::spawn_blocking(move || compute_block_md5s(&path))
                .await.map_err(|e| TransferError::Io(format!("block hash worker: {e}")))??;
            // 目录必须先建：precreate 要求父目录已存在（/apps/<app>/... 逐级 mkdir；已存在忽略）
            // /apps 是系统目录（errno 102 无权限），从 /apps/<应用名> 起建。
            let dir = remote_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let mut acc = String::new();
            for seg in dir.split('/').filter(|s| !s.is_empty()) {
                acc.push('/');
                acc.push_str(seg);
                if acc == "/apps" {
                    continue;
                }
                mkdir(&self.http, &token, &acc).await.map_err(api_err_to_transfer)?;
            }
            let pre = precreate(&self.http, &token, remote_path, total, &block_md5s)
                .await
                .map_err(api_err_to_transfer)?;
            let rapid = pre.get("return_type").and_then(|x| x.as_i64()) == Some(2);
            let uploadid = if rapid {
                None
            } else {
                Some(
                    pre.get("uploadid")
                        .and_then(|x| x.as_str())
                        .ok_or_else(|| TransferError::Io("baidu precreate: missing uploadid".into()))?
                        .to_string(),
                )
            };
            let mut sessions = self.sessions.lock().unwrap();
            sessions.insert(
                job_id.to_string(),
                UploadSession {
                    remote_path: remote_path.to_string(),
                    total,
                    block_md5s,
                    uploadid,
                    next_slice: 0,
                },
            );
        }

        // 已由 runner 交付的字节上界：本片结束后 offset+chunk_len
        let end = (offset + chunk_len).min(total);
        let mut to_upload: Vec<(usize, usize, usize)> = Vec::new();
        {
            let mut sessions = self.sessions.lock().unwrap();
            let Some(sess) = sessions.get_mut(job_id) else {
                return Err(TransferError::Io("baidu upload session lost".into()));
            };
            if sess.uploadid.is_some() {
                let n = sess.block_md5s.len();
                while sess.next_slice < n {
                    let s = sess.next_slice;
                    let slice_end = ((s + 1) * SLICE) as u64;
                    // 末片可能不足 SLICE：按 total 判定；其余片必须整片已交付
                    let complete = slice_end <= end || (s + 1 == n && end >= sess.total);
                    if !complete {
                        break;
                    }
                    let start = s * SLICE;
                    let len = ((slice_end.min(sess.total)) as usize).saturating_sub(start);
                    to_upload.push((s, start, len));
                    sess.next_slice += 1;
                }
            }
        }
        if !to_upload.is_empty() {
            let mut file =
                std::fs::File::open(local).map_err(|e| TransferError::Io(format!("open zip: {e}")))?;
            let uploadid = {
                let sessions = self.sessions.lock().unwrap();
                sessions.get(job_id).and_then(|s| s.uploadid.clone()).unwrap_or_default()
            };
            for (partseq, start, len) in to_upload {
                if cancel.is_cancelled() {
                    self.sessions.lock().unwrap().remove(job_id);
                    return Err(TransferError::Cancelled);
                }
                let mut buf = vec![0u8; len];
                file.seek(SeekFrom::Start(start as u64))
                    .map_err(|e| TransferError::Io(format!("seek zip: {e}")))?;
                file.read_exact(&mut buf)
                    .map_err(|e| TransferError::Io(format!("read zip: {e}")))?;
                if let Err(e) = upload_slice(&self.http, &token, remote_path, &uploadid, partseq, buf).await {
                    self.sessions.lock().unwrap().remove(job_id);
                    return Err(api_err_to_transfer(e));
                }
            }
        }
        Ok(chunk_len)
    }

    async fn finalize_inner(
        &self,
        dest_id: &str,
        job_id: &str,
        remote_path: &str,
        sha256_hex: &str,
        manifest_json: &[u8],
    ) -> Result<(), TransferError> {
        let token = self.token(dest_id).await?;
        // guard 必须在 await 前释放，否则 async future 非 Send
        let sess = { self.sessions.lock().unwrap().remove(job_id) };
        if let Some(s) = sess {
            if let Some(uploadid) = &s.uploadid {
                create_file(&self.http, &token, &s.remote_path, s.total, uploadid, &s.block_md5s)
                    .await
                    .map_err(api_err_to_transfer)?;
            }
        }
        // 两个 sidecar 同批写；即使会话缺失（秒传）也必须写，避免中间态
        let sidecar = format!("{remote_path}.sha256");
        upload_small_file(&self.http, &token, &sidecar, sha256_hex.as_bytes())
            .await
            .map_err(api_err_to_transfer)?;
        let manifest_path = format!(
            "{}.manifest.json",
            remote_path.strip_suffix(".zip").unwrap_or(remote_path)
        );
        upload_small_file(&self.http, &token, &manifest_path, manifest_json)
            .await
            .map_err(api_err_to_transfer)?;
        Ok(())
    }

    async fn list_remote_inner(
        &self,
        dest_id: &str,
        base: &str,
    ) -> Result<Vec<RemoteBackupEntry>, TransferError> {
        let token = self.token(dest_id).await?;
        let mut queue: Vec<(String, usize)> = vec![(base.to_string(), 0)];
        let mut visited = 0usize;
        let mut all: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut files: Vec<(String, serde_json::Value)> = Vec::new();
        while let Some((dir, depth)) = queue.pop() {
            visited += 1;
            if visited > 300 {
                break;
            }
            let v = match list_dir(&self.http, &token, &dir).await {
                Ok(v) => v,
                Err(ApiErr::Errno(-9, _)) => continue, // 目录不存在
                Err(e) => return Err(api_err_to_transfer(e)),
            };
            let Some(items) = v.get("list").and_then(|x| x.as_array()) else { continue };
            for item in items {
                let Some(path) = item.get("path").and_then(|x| x.as_str()).map(|s| s.to_string())
                else { continue };
                if path.is_empty() || path.contains("..") {
                    continue;
                }
                if item.get("isdir").and_then(|x| x.as_i64()).unwrap_or(0) == 1 {
                    if depth < 6 {
                        queue.push((path, depth + 1));
                    }
                    continue;
                }
                all.insert(path.clone());
                if path.ends_with(".zip") && !path.ends_with(".part") {
                    files.push((path, item.clone()));
                }
            }
        }
        let mut entries = Vec::new();
        for (path, item) in files {
            let Some(filename) = path.rsplit('/').next() else { continue };
            let Some(snapshot_id) = snapshot_id_from_filename(filename) else { continue };
            let key = path.strip_prefix(base).unwrap_or(&path).trim_start_matches('/').to_string();
            if key.is_empty() {
                continue;
            }
            let manifest_path = format!("{}.manifest.json", path.strip_suffix(".zip").unwrap_or(&path));
            let checksum_path = format!("{path}.sha256");
            let modified_at = item
                .get("server_mtime")
                .and_then(|x| x.as_i64())
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0).map(|d| d.to_rfc3339()));
            entries.push(RemoteBackupEntry {
                key,
                snapshot_id,
                filename: filename.to_string(),
                kind: RemoteEntryKind::SnapshotZip,
                size_bytes: item.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                modified_at,
                has_manifest: all.contains(&manifest_path),
                has_checksum: all.contains(&checksum_path),
                manifest: None,
            });
        }
        entries.sort_by(|a, b| b.snapshot_id.cmp(&a.snapshot_id));
        Ok(entries)
    }

    async fn download_remote_inner(
        &self,
        dest_id: &str,
        entry: &RemoteBackupEntry,
        local_path: &Path,
        cancel: &CancellationToken,
    ) -> Result<DownloadedFile, TransferError> {
        let token = self.token(dest_id).await?;
        let remote_path = entry.key.clone();
        let dlink = download_link(&self.http, &token, &remote_path)
            .await
            .map_err(api_err_to_transfer)?;
        let resp = self.http.get(&dlink).send().await.map_err(sanitize)?;
        if resp.status().as_u16() == 404 {
            return Err(TransferError::RemoteNotFound(entry.key.clone()));
        }
        if !resp.status().is_success() {
            return Err(TransferError::Unreachable {
                dest_id: dest_id.to_string(),
            });
        }
        if let Some(parent) = local_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| TransferError::Io(format!("mkdir staging: {e}")))?;
        }
        let mut out = std::fs::File::create(local_path)
            .map_err(|e| TransferError::Io(format!("create staging file: {e}")))?;
        use std::io::Write;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            if cancel.is_cancelled() {
                return Err(TransferError::Cancelled);
            }
            let chunk = chunk.map_err(|e| TransferError::Io(format!("baidu stream: {}", e.without_url())))?;
            out.write_all(&chunk)
                .map_err(|e| TransferError::Io(format!("download write: {e}")))?;
            hasher.update(&chunk);
            total += chunk.len() as u64;
        }
        out.flush().map_err(|e| TransferError::Io(format!("download flush: {e}")))?;
        Ok(DownloadedFile {
            local_path: local_path.to_path_buf(),
            bytes_written: total,
            sha256_hex: crate::services::backup_transfer::integrity::hex(&hasher.finalize()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_hex_and_block_split() {
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        let p = std::env::temp_dir().join(format!("opx-baidu-md5-{}.bin", std::process::id()));
        // 4 MiB + 3 字节 → 2 片
        let data = vec![7u8; SLICE + 3];
        std::fs::write(&p, &data).unwrap();
        let md5s = compute_block_md5s(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        assert_eq!(md5s.len(), 2);
        assert_eq!(md5s[0], md5_hex(&vec![7u8; SLICE]));
        assert_eq!(md5s[1], md5_hex(&[7u8, 7, 7]));
    }
}
