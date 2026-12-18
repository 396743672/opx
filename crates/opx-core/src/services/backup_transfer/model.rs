//! 备份传输数据模型（逐字段照抄技术方案 §3.2，契约不可改）。
//!
//! `path_template` 的 `None` 是兼容锚点：旧配置缺字段反序列化即 `None`，
//! 远端路径与旧版逐字节一致（§3.4）。

use serde::{Deserialize, Serialize};

use super::error::TransferError;

/// 目的地类型。`Ftps` / `Smb` / `CloudApi` 保留枚举但不实现 backend、不注册；
/// 未知值反序列化直接失败（大声失败，不 `unwrap_or_default`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    LocalDir,
    Sftp,
    Webdav,
    Ftps,
    Smb,
    CloudApi,
}

impl DestinationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DestinationKind::LocalDir => "local_dir",
            DestinationKind::Sftp => "sftp",
            DestinationKind::Webdav => "webdav",
            DestinationKind::Ftps => "ftps",
            DestinationKind::Smb => "smb",
            DestinationKind::CloudApi => "cloud_api",
        }
    }
}

/// 凭证实际落点（持久化到 destination 的 `credential_backend_hint`）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    OsKeyring,
    LocalEncrypted,
}

/// 凭证值。`Debug` 手动实现为脱敏，禁止 secret 进日志。
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl Secret {
    pub fn new(s: impl Into<String>) -> Self {
        Secret(s.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// 归零内存副本（best-effort；Rust String 无法保证编译器不复制）。
    pub fn zeroize(&mut self) {
        // SAFETY: 立即用 0 覆盖每一个字节，不改变 UTF-8 有效性（全 0 是合法 UTF-8）。
        for b in unsafe { self.0.as_mut_vec() }.iter_mut() {
            *b = 0;
        }
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// 一条目的地配置（不含凭证，凭证只存引用 id）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Destination {
    pub id: String,
    pub name: String,
    pub kind: DestinationKind,
    pub enabled: bool,
    pub auto_upload: bool,
    /// 空 = 对所有实例生效
    pub installed_ids: Vec<String>,
    pub remote_base: String,
    /// 远端相对目录模板；`None`/缺省 = `{source_key}/{installed_id}/`（旧配置零影响）。
    #[serde(default)]
    pub path_template: Option<String>,
    #[serde(default = "default_keep_count")]
    pub keep_count: usize,
    #[serde(default)]
    pub credential_backend_hint: Option<BackendKind>,
    #[serde(default)]
    pub cloud_provider: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub deleted_at: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub tls_mode: Option<String>,
    #[serde(default)]
    pub accept_invalid_certs: bool,
}

fn default_keep_count() -> usize {
    5
}

/// job 状态。`Skipped` 用于幂等命中（重复上传返回既有 job 记录）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Skipped,
}

/// 路径模板渲染结果（相对 `remote_base` 的目录 + 文件名）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemotePath {
    /// 生效的模板字符串（预设展开后的值）
    pub template: String,
    /// 渲染后的相对目录，如 `2026/12/17/PostgreSQL-16.2/`
    pub dir: String,
    /// 恒为 `<snapshot_id>.zip`
    pub filename: String,
}

/// 渲染上下文（enqueue 时从 SnapshotMeta + manager 解析一次，冻结进 job）。
///
/// 实现注记（不改 §3.2 契约字段）：`snapshot_id` / `source_version` 为**实现期追加的两个字段**，
/// 原因：`render_remote_path` 需产出 `RemotePath.filename = <snapshot_id>.zip`（§3.5.4.5），
/// 而 §3.2 的 `PathRenderContext` 五字段不含 snapshot_id；`{name_version}` 的 version 兜底
/// 需 `SnapshotMeta.source_version`（§3.5.4.3）。两字段均为借用、不序列化，不进 job 契约。
pub struct PathRenderContext<'a> {
    pub source_key: &'a str,
    pub installed_id: &'a str,
    pub software_name: &'a str,
    pub software_version: &'a str,
    pub snapshot_created_at: &'a str,
    pub snapshot_id: &'a str,
    pub source_version: &'a str,
}

/// 传输任务。`remote_path` 为 enqueue 冻结的渲染结果，续传/重试直接读，不重渲染。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferJob {
    pub id: String,
    pub snapshot_id: String,
    pub installed_id: String,
    pub destination_id: String,
    pub source_key: String,
    /// 已装实例显示名（来自 manager，非 SnapshotMeta.name）
    pub software_name: String,
    /// 已装实例版本
    pub software_version: String,
    /// = SnapshotMeta.created_at（快照生成时间，非上传时间）
    pub snapshot_created_at: String,
    #[serde(default)]
    pub remote_path: Option<RemotePath>,
    pub status: JobStatus,
    pub bytes_total: u64,
    pub bytes_sent: u64,
    pub sha256: Option<String>,
    /// i18n:key，绝不写 secret
    pub error_code: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

/// 连通性测试结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestResult {
    pub ok: bool,
    pub latency_ms: u64,
    #[serde(default)]
    pub error_code: Option<String>,
}

/// 凭证状态（不返回 secret 本身）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialStatus {
    pub backend: BackendKind,
    pub has_secret: bool,
}

/// 百度网盘设备码授权信息（`baidu_auth_start` 返回；device_code 不离开后端）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaiduDeviceCode {
    pub user_code: String,
    pub verification_url: String,
    #[serde(default)]
    pub qrcode_url: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// 百度网盘设备码轮询结果。`status`: pending / slow_down / ok / expired / error。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaiduAuthPoll {
    pub status: String,
    #[serde(default)]
    pub error_code: Option<String>,
}

/// 分页信封（列表接口默认分页，禁止全量返回）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
    pub page: usize,
    pub limit: usize,
}

/// 传输历史记录（只追加，写 history.jsonl）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferRecord {
    pub id: String,
    pub job_id: String,
    pub snapshot_id: String,
    pub installed_id: String,
    pub destination_id: String,
    pub status: JobStatus,
    pub bytes_sent: u64,
    #[serde(default)]
    pub error_code: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

/// `destinations.json`：`{ version, backup_transfer_enabled, items }`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DestinationsConfig {
    pub version: u32,
    /// 全局灰度开关，默认 false（配置错误大声失败；缺字段按 false 兼容旧文件）
    #[serde(default)]
    pub backup_transfer_enabled: bool,
    pub items: Vec<Destination>,
}

impl DestinationsConfig {
    pub fn empty() -> Self {
        DestinationsConfig {
            version: 1,
            backup_transfer_enabled: false,
            items: Vec::new(),
        }
    }
}

/// 传输参数策略。`resolve` 显式给默认值，不藏在执行逻辑里（runtime-defensive）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TransferPolicy {
    #[serde(default = "default_chunk_size")]
    pub chunk_size: usize,
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout_secs: u64,
    #[serde(default = "default_chunk_timeout")]
    pub chunk_timeout_secs: u64,
    #[serde(default = "default_job_budget")]
    pub job_budget_secs: u64,
    #[serde(default = "default_keep_count")]
    pub keep_count: usize,
    #[serde(default = "default_history_ttl")]
    pub history_ttl_days: u64,
}

fn default_chunk_size() -> usize {
    8 * 1024 * 1024
}
fn default_concurrency() -> usize {
    2
}
fn default_max_retries() -> u32 {
    3
}
fn default_connect_timeout() -> u64 {
    15
}
fn default_chunk_timeout() -> u64 {
    60
}
fn default_job_budget() -> u64 {
    600
}
fn default_history_ttl() -> u64 {
    90
}

impl Default for TransferPolicy {
    fn default() -> Self {
        TransferPolicy {
            chunk_size: default_chunk_size(),
            concurrency: default_concurrency(),
            max_retries: default_max_retries(),
            connect_timeout_secs: default_connect_timeout(),
            chunk_timeout_secs: default_chunk_timeout(),
            job_budget_secs: default_job_budget(),
            keep_count: default_keep_count(),
            history_ttl_days: default_history_ttl(),
        }
    }
}

impl TransferPolicy {
    /// 校验取值范围；越界报 `InvalidPolicy`，不静默兜底。
    pub fn validate(&self) -> Result<(), TransferError> {
        if self.chunk_size < 64 * 1024 || self.chunk_size > 64 * 1024 * 1024 {
            return Err(TransferError::InvalidPolicy("chunk_size".into()));
        }
        if self.concurrency == 0 || self.concurrency > 8 {
            return Err(TransferError::InvalidPolicy("concurrency".into()));
        }
        if self.max_retries > 5 {
            return Err(TransferError::InvalidPolicy("max_retries".into()));
        }
        if self.connect_timeout_secs == 0 || self.connect_timeout_secs > 120 {
            return Err(TransferError::InvalidPolicy("connect_timeout_secs".into()));
        }
        if self.chunk_timeout_secs == 0 || self.chunk_timeout_secs > 600 {
            return Err(TransferError::InvalidPolicy("chunk_timeout_secs".into()));
        }
        if self.job_budget_secs < self.connect_timeout_secs || self.job_budget_secs > 86400 {
            return Err(TransferError::InvalidPolicy("job_budget_secs".into()));
        }
        if self.keep_count == 0 || self.keep_count > 100 {
            return Err(TransferError::InvalidPolicy("keep_count".into()));
        }
        if self.history_ttl_days < 1 || self.history_ttl_days > 3650 {
            return Err(TransferError::InvalidPolicy("history_ttl_days".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_serde_roundtrip() {
        let d = Destination {
            id: "d1".into(),
            name: "NAS".into(),
            kind: DestinationKind::Webdav,
            enabled: true,
            auto_upload: false,
            installed_ids: vec![],
            remote_base: "https://nas/dav".into(),
            path_template: None,
            keep_count: 5,
            credential_backend_hint: None,
            cloud_provider: None,
            created_at: "2026-12-17T00:00:00+08:00".into(),
            updated_at: "2026-12-17T00:00:00+08:00".into(),
            deleted_at: None,
            host: None,
            port: Some(443),
            username: Some("u".into()),
            tls_mode: None,
            accept_invalid_certs: false,
        };
        let s = serde_json::to_string(&d).unwrap();
        let back: Destination = serde_json::from_str(&s).unwrap();
        assert_eq!(back.kind, DestinationKind::Webdav);
        assert_eq!(back.path_template, None);
        assert_eq!(back.keep_count, 5);
    }

    #[test]
    fn unknown_kind_deserialize_fails() {
        let raw = r#"{"id":"d1","name":"x","kind":"telnet","enabled":true,"auto_upload":false,"installed_ids":[],"remote_base":"/x","created_at":"t","updated_at":"t"}"#;
        assert!(serde_json::from_str::<Destination>(raw).is_err());
    }

    #[test]
    fn old_json_missing_new_fields_readable() {
        let raw = r#"{"id":"d1","name":"x","kind":"local_dir","enabled":true,"auto_upload":false,"installed_ids":[],"remote_base":"/x","created_at":"t","updated_at":"t"}"#;
        let d: Destination = serde_json::from_str(raw).unwrap();
        assert_eq!(d.path_template, None, "缺字段走默认预设，旧数据零影响");
        assert_eq!(d.keep_count, 5);
        assert!(!d.accept_invalid_certs);
        assert_eq!(d.deleted_at, None);
    }

    #[test]
    fn secret_debug_is_redacted() {
        let s = Secret::new("super-secret-password");
        assert!(!format!("{:?}", s).contains("super-secret"));
    }

    #[test]
    fn policy_defaults_and_validate() {
        let p = TransferPolicy::default();
        assert_eq!(p.chunk_size, 8 * 1024 * 1024);
        assert_eq!(p.concurrency, 2);
        assert_eq!(p.keep_count, 5);
        assert!(p.validate().is_ok());
        let mut bad = p;
        bad.concurrency = 0;
        assert!(matches!(bad.validate(), Err(TransferError::InvalidPolicy(_))));
    }
}
