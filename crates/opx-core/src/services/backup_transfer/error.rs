//! 备份传输错误类型：公共接口只暴露一种错误表示（`TransferError`），
//! 归一化在公共接口处完成（对齐 runtime-defensive §三.2）。
//!
//! 脱敏红线：错误串绝不携带 secret / token / 密码，只带 dest_id、kind、
//! 错误码等可公开标识（对齐 security-baseline §六）。

use std::fmt;

/// 备份传输统一错误。`to_i18n_key()` 产出 `i18n:backupTransfer<Xxx>` 供前端转译。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    /// 无法连接远端（含重试耗尽）
    Unreachable { dest_id: String },
    /// 凭证缺失
    CredentialMissing { dest_id: String },
    /// 本地加密凭证损坏/解密失败
    CredentialCorrupt { dest_id: String },
    /// sha256 校验不匹配（不可重试）
    IntegrityMismatch { dest_id: String, snapshot_id: String },
    /// 远端路径非法（`..` / 绝对路径 / 反斜杠伪装 / 超长 / 非法字符）
    InvalidPath(String),
    /// 未知目标类型（加载即报错，不静默降级）
    UnknownKind(String),
    /// 配置文件版本不认识
    ConfigVersion(u32),
    /// 快照不存在
    SnapshotNotFound(String),
    /// 无可用目标
    NoDestination,
    /// job 不存在
    JobNotFound(String),
    /// 状态不允许该操作（重试/取消）
    InvalidState(String),
    /// 传输参数越界
    InvalidPolicy(String),
    /// 路径模板非法：未知变量 / 空模板 / 超长 / 非法字符（含点名的细节）
    InvalidTemplate(String),
    /// manager 查不到已装实例，无法确定 name/version
    SoftwareNotFound(String),
    /// 单一目标测试/上传在 15s 内未连通
    Timeout,
    /// 底层 IO / 序列化 / 协议错误（detail 已脱敏）
    Io(String),
    /// 用户取消
    Cancelled,
    /// 远端保留策略删除失败（上传已成功，告警不回滚）
    RetentionFailed(String),
    /// 全局灰度开关关闭（destinations.json 顶层 backup_transfer_enabled=false）
    FeatureDisabled,
    /// 尚未授权（OAuth 网盘：未完成设备码授权 / 无 token）
    AuthRequired,
    /// 授权失败（设备码/刷新 token 被拒、凭据损坏等）
    AuthFailed(String),
    /// 远端 key 不存在（下载/列目录 404）
    RemoteNotFound(String),
    /// 远端缺少 `.zip.sha256` 校验基线
    ChecksumMissing { snapshot_id: String },
    /// manifest sidecar 格式坏 / schema_version 未知
    ManifestInvalid(String),
}

impl TransferError {
    /// 生成前端可直接转译的 i18n key（`i18n:backupTransfer<Xxx>`）。
    pub fn to_i18n_key(&self) -> String {
        format!("i18n:{}", self.i18n_name())
    }

    /// i18n key 的名字部分（不带 `i18n:backupTransfer` 前缀），日志/事件用。
    pub fn i18n_name(&self) -> &'static str {
        match self {
            TransferError::Unreachable { .. } => "backupTransferUnreachable",
            TransferError::CredentialMissing { .. } => "backupTransferCredentialMissing",
            TransferError::CredentialCorrupt { .. } => "backupTransferCredentialCorrupt",
            TransferError::IntegrityMismatch { .. } => "backupTransferIntegrityMismatch",
            TransferError::InvalidPath(_) => "backupTransferInvalidPath",
            TransferError::UnknownKind(_) => "backupTransferUnknownKind",
            TransferError::ConfigVersion(_) => "backupTransferConfigVersion",
            TransferError::SnapshotNotFound(_) => "backupTransferSnapshotNotFound",
            TransferError::NoDestination => "backupTransferNoDestination",
            TransferError::JobNotFound(_) => "backupTransferJobNotFound",
            TransferError::InvalidState(_) => "backupTransferInvalidState",
            TransferError::InvalidPolicy(_) => "backupTransferInvalidPolicy",
            TransferError::InvalidTemplate(_) => "backupTransferInvalidTemplate",
            TransferError::SoftwareNotFound(_) => "backupTransferSoftwareNotFound",
            TransferError::Timeout => "backupTransferUnreachable",
            TransferError::Io(_) => "backupTransferUnreachable",
            TransferError::Cancelled => "backupTransferCancelled",
            TransferError::RetentionFailed(_) => "backupTransferRetentionFailed",
            TransferError::FeatureDisabled => "backupTransferDisabled",
            TransferError::AuthRequired => "backupTransferAuthRequired",
            TransferError::AuthFailed(_) => "backupTransferAuthFailed",
            TransferError::RemoteNotFound(_) => "backupTransferRemoteNotFound",
            TransferError::ChecksumMissing { .. } => "backupTransferChecksumMissing",
            TransferError::ManifestInvalid(_) => "backupTransferManifestInvalid",
        }
    }

    /// 是否可自动重试：4xx（除 429）、凭证错误、IntegrityMismatch、模板/路径/配置错误一律不重试。
    /// 连接失败 / 超时 / 5xx / 429 属可重试。
    pub fn is_retryable(&self) -> bool {
        match self {
            TransferError::Unreachable { .. } | TransferError::Timeout => true,
            // 远端恢复三类新错误：基线缺失/格式错误/对象不存在，重试不会改变结果
            TransferError::RemoteNotFound(_)
            | TransferError::ChecksumMissing { .. }
            | TransferError::ManifestInvalid(_) => false,
            // Io 是否可重试由产生方在包装时决定：这里保守不可重试，
            // 连接类错误统一归一化为 Unreachable（对齐 reliability §三）。
            _ => false,
        }
    }

    /// 错误描述（不含 secret；仅用于 tracing，错误码仍走 i18n key）。
    pub fn detail(&self) -> String {
        match self {
            TransferError::Unreachable { dest_id } => format!("unreachable dest={dest_id}"),
            TransferError::CredentialMissing { dest_id } => format!("credential missing dest={dest_id}"),
            TransferError::CredentialCorrupt { dest_id } => format!("credential corrupt dest={dest_id}"),
            TransferError::IntegrityMismatch { dest_id, snapshot_id } => {
                format!("integrity mismatch dest={dest_id} snapshot={snapshot_id}")
            }
            TransferError::InvalidPath(s) => format!("invalid path: {s}"),
            TransferError::UnknownKind(k) => format!("unknown kind: {k}"),
            TransferError::ConfigVersion(v) => format!("config version: {v}"),
            TransferError::SnapshotNotFound(s) => format!("snapshot not found: {s}"),
            TransferError::NoDestination => "no destination".into(),
            TransferError::JobNotFound(j) => format!("job not found: {j}"),
            TransferError::InvalidState(s) => format!("invalid state: {s}"),
            TransferError::InvalidPolicy(s) => format!("invalid policy: {s}"),
            TransferError::InvalidTemplate(s) => format!("invalid template: {s}"),
            TransferError::SoftwareNotFound(s) => format!("software not found: {s}"),
            TransferError::Timeout => "timeout".into(),
            TransferError::Io(s) => format!("io: {s}"),
            TransferError::Cancelled => "cancelled".into(),
            TransferError::RetentionFailed(s) => format!("retention failed: {s}"),
            TransferError::FeatureDisabled => "backup transfer disabled".into(),
            TransferError::AuthRequired => "auth required".into(),
            TransferError::AuthFailed(s) => format!("auth failed: {s}"),
            TransferError::RemoteNotFound(s) => format!("remote not found: {s}"),
            TransferError::ChecksumMissing { snapshot_id } => {
                format!("checksum sidecar missing snapshot={snapshot_id}")
            }
            TransferError::ManifestInvalid(s) => format!("manifest invalid: {s}"),
        }
    }
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.detail())
    }
}

impl std::error::Error for TransferError {}

// 允许 `?` 直接转换底层错误（归一化在公共接口处，这里只做机械映射，detail 脱敏）。
impl From<anyhow::Error> for TransferError {
    fn from(e: anyhow::Error) -> Self {
        TransferError::Io(format!("{e:#}"))
    }
}

impl From<reqwest::Error> for TransferError {
    fn from(e: reqwest::Error) -> Self {
        TransferError::Io(format!("http: {e}"))
    }
}

/// CredentialStore 的独立错误（凭证层内部用，公共接口处归一化为 TransferError）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredError {
    /// 系统凭据库不可用（触发降级）
    StoreUnavailable,
    /// 无条目（正常：未设置凭证）
    NoEntry,
    /// 本地密文解密失败
    Corrupt,
    /// 写入失败
    WriteFailed,
}

impl fmt::Display for CredError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            CredError::StoreUnavailable => "credential store unavailable",
            CredError::NoEntry => "no credential entry",
            CredError::Corrupt => "credential ciphertext corrupt",
            CredError::WriteFailed => "credential write failed",
        };
        write!(f, "{s}")
    }
}

impl std::error::Error for CredError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i18n_key_shape_and_no_secret() {
        let e = TransferError::CredentialMissing {
            dest_id: "d1".into(),
        };
        assert_eq!(e.to_i18n_key(), "i18n:backupTransferCredentialMissing");
        assert!(!e.detail().contains("secret"));
    }

    #[test]
    fn retryable_matrix() {
        assert!(TransferError::Unreachable { dest_id: "d".into() }.is_retryable());
        assert!(TransferError::Timeout.is_retryable());
        assert!(!TransferError::IntegrityMismatch {
            dest_id: "d".into(),
            snapshot_id: "s".into()
        }
        .is_retryable());
        assert!(!TransferError::InvalidTemplate("x".into()).is_retryable());
        assert!(!TransferError::CredentialCorrupt { dest_id: "d".into() }.is_retryable());
        assert!(!TransferError::RemoteNotFound("k".into()).is_retryable());
        assert!(!TransferError::ChecksumMissing { snapshot_id: "s".into() }.is_retryable());
        assert!(!TransferError::ManifestInvalid("schema".into()).is_retryable());
    }

    #[test]
    fn remote_restore_error_i18n_keys() {
        assert_eq!(
            TransferError::RemoteNotFound("k".into()).to_i18n_key(),
            "i18n:backupTransferRemoteNotFound"
        );
        assert_eq!(
            TransferError::ChecksumMissing { snapshot_id: "s".into() }.to_i18n_key(),
            "i18n:backupTransferChecksumMissing"
        );
        assert_eq!(
            TransferError::ManifestInvalid("v".into()).to_i18n_key(),
            "i18n:backupTransferManifestInvalid"
        );
    }
}
