//! 备份传输数据模型（逐字段照抄技术方案 §3.2，契约不可改）。
//!
//! `path_template` 的 `None` 是兼容锚点：旧配置缺字段反序列化即 `None`，
//! 远端路径与旧版逐字节一致（§3.4）。

use std::path::Path;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::models::software::SnapshotMeta;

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
    #[serde(default = "default_keep_count", deserialize_with = "destination_keep")]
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

impl Destination {
    /// 不因名称、自动上传开关等非位置设置的变化而失去幂等性。
    pub(crate) fn location_key(&self) -> Result<String, TransferError> {
        let bytes = serde_json::to_vec(&(
            self.kind.as_str(),
            &self.remote_base,
            &self.path_template,
            &self.host,
            self.port,
            &self.username,
            &self.cloud_provider,
        ))
        .map_err(|e| TransferError::Io(e.to_string()))?;
        super::integrity::sha256_reader(bytes.as_slice())
    }
}

// 手改配置中的负数、小数或非数值不能让整个目的地列表无法加载。
// 用非法值 0 隔离这条记录；保存和上传入口均会拒绝它。
fn destination_keep<'de, D: serde::Deserializer<'de>>(de: D) -> Result<usize, D::Error> {
    let value = serde_json::Value::deserialize(de)?;
    Ok(value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0))
}

fn default_keep_count() -> usize {
    5
}

/// 包类型（整机复用上传通道，§5.1）：`Instance` 为既有实例 data_dirs 快照，
/// `FullMachine` 为整机基线包。`#[serde(default)]` 兼容旧 state.json（缺字段按 Instance）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    #[default]
    Instance,
    FullMachine,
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
    /// 旧记录不含位置，不能作为当前目的地已有副本的证据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_key: Option<String>,
    pub status: JobStatus,
    /// 缺字段兼容旧 job（默认 Instance，§5.1）
    #[serde(default)]
    pub package_kind: PackageKind,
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

// ---------------- 远程恢复增量模型（04-remote-restore-spec §1.2 / §2.1） ----------------

/// 远端条目类型。与 TS `RemoteEntryKind` 经 `serde(rename_all = "snake_case")` 对齐。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteEntryKind {
    SnapshotZip,
    ManifestSidecar,
    ChecksumSidecar,
    Unknown,
}

/// 远端列举结果（对前端不透明 `key`；本地落点从不含 remote_key）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteBackupEntry {
    pub key: String,
    pub snapshot_id: String,
    pub filename: String,
    pub kind: RemoteEntryKind,
    pub size_bytes: u64,
    /// RFC3339（尽力），解析不了为 None
    pub modified_at: Option<String>,
    pub has_manifest: bool,
    pub has_checksum: bool,
    /// sidecar 解析成功才有；`has_manifest == true` 且本字段为 None = 「有文件但读不出」。
    /// 加法变更：旧 JSON 缺该字段反序列化为 `None`（IA-fix §1.2）。
    #[serde(default)]
    pub manifest: Option<RemoteManifestSummary>,
}

/// 从 `<snapshot_id>.manifest.json` sidecar 读出的最小摘要（供列表展示与实例匹配）。
/// 仅展示/分类用：**绝不参与本地落点**（落点永远只由已校验的 snapshot_id 构造）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteManifestSummary {
    /// sidecar 的 schema_version（产出本结构前已校验 == 1）
    pub schema_version: u32,
    /// 上传时的来源实例 id；整机包恒为 `__fullmachine__`。仅溯源/分类，不参与落点
    pub installed_id: String,
    /// 来源软件 key（整机包恒为 `fullmachine`）；与 InstalledSoftware.key 同源，用于匹配
    pub source_key: String,
    /// 来源软件版本（与快照 source_version 逐字一致）
    pub source_version: String,
    /// 由 source_version 解析的主版本号；解析不出为 None
    pub major_version: Option<u32>,
    /// 快照创建时间（RFC3339，来自 sidecar，**优先于文件 mtime**）
    pub created_at: String,
    /// 快照名（用户命名，可空）
    pub name: Option<String>,
    /// 备注（可空）
    pub note: Option<String>,
    /// 派生分类：installed_id == "__fullmachine__" 或 source_key == "fullmachine"
    pub is_fullmachine: bool,
}

impl RemoteBackupEntry {
    /// zip 条目 → 其校验 sidecar 条目（同目录、`<id>.zip.sha256`）。
    pub fn checksum_entry(&self) -> Self {
        let mut e = self.clone();
        e.key = sidecar_key(&self.key, "zip.sha256");
        e.filename = file_name_of(&e.key);
        e.kind = RemoteEntryKind::ChecksumSidecar;
        e.size_bytes = 0;
        e.has_manifest = false;
        e.has_checksum = false;
        // 派生条目 clone 自父条目：显式清零，避免「sidecar 条目也声称有 manifest」
        e.manifest = None;
        e
    }

    /// zip 条目 → 其元数据 sidecar 条目（同目录、`<id>.manifest.json`）。
    pub fn manifest_entry(&self) -> Self {
        let mut e = self.clone();
        e.key = sidecar_key(&self.key, "manifest.json");
        e.filename = file_name_of(&e.key);
        e.kind = RemoteEntryKind::ManifestSidecar;
        e.size_bytes = 0;
        e.has_manifest = false;
        e.has_checksum = false;
        // 派生条目 clone 自父条目：显式清零（同上）
        e.manifest = None;
        e
    }
}

/// 内部类型：`download_remote` 的返回，不暴露给命令层前端。
#[derive(Debug, Clone)]
pub struct DownloadedFile {
    pub local_path: std::path::PathBuf,
    pub bytes_written: u64,
    /// 下载流实时计算的 sha256（小写 hex）
    pub sha256_hex: String,
}

/// 命令返回（成功态 DTO；不返回本地绝对路径给前端）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadResult {
    pub snapshot_id: String,
    pub installed_id: String,
    pub destination_id: String,
    pub size_bytes: u64,
    pub sha256_hex: String,
    pub manifest_source: ManifestSource,
    /// i18n:key（失败态走命令 Err，故成功态恒 None）
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ManifestSource {
    Sidecar,
    Manual,
    None,
}

/// 旧备份（无 sidecar）手动补录的输入（§4.4）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualSnapshotMeta {
    pub source_key: String,
    pub source_version: String,
    pub created_at: String,
    pub name: Option<String>,
    pub note: Option<String>,
}

/// 上传侧 finalize 写入的 manifest sidecar（`schema_version` 未知须大声失败）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteManifestSidecar {
    pub schema_version: u32,
    /// 上传时的来源实例 id，仅溯源，不参与恢复落点
    pub installed_id: String,
    pub snapshot: SnapshotMeta,
    #[serde(default)]
    pub cloud: Option<CloudMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloudMeta {
    pub provider: String,
    pub remote_base: String,
    pub uploaded_at: String,
}

pub const SIDECAR_SCHEMA_VERSION: u32 = 1;

/// `<snapshot_id>.zip` → 同目录同 basename 的 `<extension>` 文件（不引入跨段）。
fn sidecar_key(zip_key: &str, extension: &str) -> String {
    Path::new(zip_key)
        .with_extension(extension)
        .to_string_lossy()
        .replace('\\', "/")
}

fn file_name_of(key: &str) -> String {
    key.rsplit('/').next().unwrap_or(key).to_string()
}

/// 从文件名解析 snapshot_id（三种 suffix 都指向同一个 8_6 段）。
pub fn snapshot_id_from_filename(filename: &str) -> Option<String> {
    let stem = filename
        .strip_suffix(".zip.sha256")
        .or_else(|| filename.strip_suffix(".manifest.json"))
        .or_else(|| filename.strip_suffix(".zip"))?;
    if snapshot_id_pattern().is_match(stem) {
        Some(stem.to_string())
    } else {
        None
    }
}

fn snapshot_id_pattern() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{8}_\d{6}(-\d+)?$").expect("snapshot id regex"))
}

fn remote_key_pattern() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^[\w\-./]+\.(?:zip|manifest\.json|zip\.sha256)$").expect("remote key regex")
    })
}

/// 远端 key 是跨进程不可信输入：命令层与 core 边界共用这一处校验（§6.1）。
/// 返回 `(snapshot_id, kind)`；本地落点只由 snapshot_id 构造，绝不用原始 key 拼路径。
pub fn validate_remote_key(key: &str) -> Result<(String, RemoteEntryKind), TransferError> {
    if key.is_empty() || key.len() > 1024 {
        return Err(TransferError::InvalidPath("remote key length".into()));
    }
    if key.contains('\\')
        || key.contains(':')
        || key.starts_with('/')
        || key.starts_with('~')
        || key.chars().any(|c| c.is_control())
    {
        return Err(TransferError::InvalidPath("remote key shape".into()));
    }
    if key.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return Err(TransferError::InvalidPath("remote key traversal".into()));
    }
    if !remote_key_pattern().is_match(key) {
        return Err(TransferError::InvalidPath("remote key pattern".into()));
    }
    let filename = file_name_of(key);
    let snapshot_id = snapshot_id_from_filename(&filename)
        .ok_or_else(|| TransferError::InvalidPath("snapshot id in remote key".into()))?;
    let kind = if filename.ends_with(".zip.sha256") {
        RemoteEntryKind::ChecksumSidecar
    } else if filename.ends_with(".manifest.json") {
        RemoteEntryKind::ManifestSidecar
    } else if filename.ends_with(".zip") {
        RemoteEntryKind::SnapshotZip
    } else {
        RemoteEntryKind::Unknown
    };
    Ok((snapshot_id, kind))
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
    fn old_job_json_without_package_kind_defaults_to_instance() {
        // 旧 state.json 缺 package_kind 字段 → 按 Instance 兼容（§5.1，零迁移）
        let raw = r#"{"id":"j","snapshot_id":"20261217_093104","installed_id":"i","destination_id":"d","source_key":"nginx","software_name":"nginx","software_version":"1.24","snapshot_created_at":"2026-12-17T09:31:04+08:00","status":"Queued","bytes_total":0,"bytes_sent":0,"sha256":null,"error_code":null,"created_at":"t","finished_at":null}"#;
        let job: TransferJob = serde_json::from_str(raw).unwrap();
        assert_eq!(job.package_kind, PackageKind::Instance);
        let json = serde_json::to_string(&job).unwrap();
        assert!(json.contains("\"package_kind\":\"instance\""));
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

    #[test]
    fn remote_key_accepts_nested_snapshot_and_sidecars() {
        for (key, kind) in [
            ("2026/12/17/20261217_093104.zip", RemoteEntryKind::SnapshotZip),
            (
                "2026/12/17/20261217_093104.zip.sha256",
                RemoteEntryKind::ChecksumSidecar,
            ),
            (
                "2026/12/17/20261217_093104-1.manifest.json",
                RemoteEntryKind::ManifestSidecar,
            ),
        ] {
            let (id, got) = validate_remote_key(key).unwrap();
            assert_eq!(got, kind);
            assert!(id.starts_with("20261217_093104"));
        }
    }

    #[test]
    fn remote_key_rejects_escape_and_windows_paths() {
        for bad in [
            "../../etc/passwd",
            "foo/../20261217_093104.zip",
            "C:\\x\\y.zip",
            "/abs/20261217_093104.zip",
            "a//20261217_093104.zip",
            "not-a-snapshot.zip",
            "20261217_093104.zip.exe",
            "20261217_093104.part",
        ] {
            assert!(
                validate_remote_key(bad).is_err(),
                "应拒绝 remote_key: {bad}"
            );
        }
    }

    #[test]
    fn sidecar_entries_stay_in_same_directory() {
        let e = RemoteBackupEntry {
            key: "2026/12/17/20261217_093104.zip".into(),
            snapshot_id: "20261217_093104".into(),
            filename: "20261217_093104.zip".into(),
            kind: RemoteEntryKind::SnapshotZip,
            size_bytes: 10,
            modified_at: None,
            has_manifest: true,
            has_checksum: true,
            manifest: None,
        };
        assert_eq!(
            e.checksum_entry().key,
            "2026/12/17/20261217_093104.zip.sha256"
        );
        assert_eq!(
            e.manifest_entry().key,
            "2026/12/17/20261217_093104.manifest.json"
        );
        assert_eq!(
            validate_remote_key(&e.manifest_entry().key).unwrap().1,
            RemoteEntryKind::ManifestSidecar
        );
    }

    #[test]
    fn sidecar_entries_drop_parent_manifest() {
        // 派生条目 clone 自父条目：必须显式清零 manifest，否则「sidecar 条目也声称有 manifest」
        let mut e = RemoteBackupEntry {
            key: "2026/12/17/20261217_093104.zip".into(),
            snapshot_id: "20261217_093104".into(),
            filename: "20261217_093104.zip".into(),
            kind: RemoteEntryKind::SnapshotZip,
            size_bytes: 10,
            modified_at: None,
            has_manifest: true,
            has_checksum: true,
            manifest: None,
        };
        e.manifest = Some(RemoteManifestSummary {
            schema_version: 1,
            installed_id: "inst-1".into(),
            source_key: "nginx".into(),
            source_version: "1.24".into(),
            major_version: Some(1),
            created_at: "2026-12-17T09:31:04+08:00".into(),
            name: None,
            note: None,
            is_fullmachine: false,
        });
        assert!(e.checksum_entry().manifest.is_none());
        assert!(e.manifest_entry().manifest.is_none());
        // 父条目本身不受影响（clone，不是移动）
        assert!(e.manifest.is_some());
    }

    #[test]
    fn old_json_without_manifest_field_deserializes_to_none() {
        // 旧 JSON 夹具无 manifest 字段 → 按 None 兼容（§1.2 序列化兼容性，T-12）
        let raw = r#"{"key":"2026/12/17/20261217_093104.zip","snapshot_id":"20261217_093104","filename":"20261217_093104.zip","kind":"snapshot_zip","size_bytes":10,"modified_at":null,"has_manifest":true,"has_checksum":true}"#;
        let e: RemoteBackupEntry = serde_json::from_str(raw).unwrap();
        assert!(e.manifest.is_none());
        assert_eq!(e.snapshot_id, "20261217_093104");
        assert!(e.has_manifest);
    }

    #[test]
    fn manifest_summary_serde_uses_contract_field_names() {
        let s = RemoteManifestSummary {
            schema_version: 1,
            installed_id: "inst-1".into(),
            source_key: "mysql".into(),
            source_version: "8.4.11".into(),
            major_version: Some(8),
            created_at: "2026-12-17T09:31:04+08:00".into(),
            name: Some("before upgrade".into()),
            note: None,
            is_fullmachine: false,
        };
        let v: serde_json::Value = serde_json::to_value(&s).unwrap();
        for k in [
            "schema_version",
            "installed_id",
            "source_key",
            "source_version",
            "major_version",
            "created_at",
            "name",
            "note",
            "is_fullmachine",
        ] {
            assert!(v.get(k).is_some(), "契约字段缺失: {k}");
        }
        assert_eq!(v.as_object().unwrap().len(), 9, "字段数必须与契约一致");
        assert_eq!(serde_json::from_value::<RemoteManifestSummary>(v).unwrap(), s);
    }
}
