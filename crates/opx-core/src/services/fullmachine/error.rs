//! 整机快照统一错误（公共接口只暴露一种：`FullMachineError`）。
//!
//! 脱敏红线：错误串/detail 只带 snapshot_id / dest_id / 冲突路径名 / 字段名，
//! 绝不携带任何敏感字段的**值**（§8.2）。错误码走 `i18n:fullmachine<Xxx>`。

use std::fmt;

use super::model::FullMachinePhase;

/// 整机快照统一错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FullMachineError {
    /// 空快照（apps/data/config/settings.json 全缺或空）
    EmptySnapshot,
    /// 打包 IO 失败
    PackFailed(String),
    /// 快照不存在（manifest 查不到）
    SnapshotNotFound(String),
    /// 没有可用目的地
    NoDestination,
    /// 超过百度 4GiB 单文件上限
    PackageTooLarge,
    /// 还原目标资产根非空（记录冲突路径名，不含内容）
    TargetNotEmpty(String),
    /// 整机包损坏 / zip slip / CRC 破坏
    ZipInvalid(String),
    /// 基线 OPX 版本与当前不兼容
    VersionMismatch { expected: String, actual: String },
    /// 远端 key 非法（无 `..` / 反斜杠 / 绝对路径）
    InvalidPath(String),
    /// sha256 校验不符（不可重试）
    IntegrityMismatch { snapshot_id: String },
    /// 缺少 `.zip.sha256` 校验 sidecar
    ChecksumMissing { snapshot_id: String },
    /// 远端不可达（可重试）
    Unreachable { dest_id: String },
    /// 超时（可重试）
    Timeout,
    /// 底层 IO / 序列化
    Io(String),
    /// 定时配置越界（启动加载即失败）
    InvalidPolicy(String),
    /// 该基线有上传任务在途（Queued/Running），暂不能删除
    InUse(String),
    /// 创建整机基线前检测到托管软件仍在运行（只带软件名，不含任何敏感值）。
    /// 前端按 `i18n:fullmachineSoftwareRunning|名字A,名字B` 的 `|` 拆出名字数组。
    SoftwareRunning(Vec<String>),
    /// 还原目标存在运行时可再生的配置文件（免安装版启动自动生成，非用户数据）。
    /// 前端按 `i18n:fullmachineTargetRuntimeConfig|路径A,路径B` 拆出路径数组；
    /// 只带相对路径名，绝不带文件内容（脱敏红线 §8.2）。
    TargetRuntimeConfig(Vec<String>),
}

impl FullMachineError {
    /// 公共接口唯一的错误串表示（运行时防御：多种失败形态在此归一化，调用方不猜）。
    pub fn to_i18n_key(&self) -> String {
        match self {
            // 契约：单个 `|` + 逗号分隔名字（无空格、无后缀），前端 startsWith 精确匹配
            FullMachineError::SoftwareRunning(names)
            | FullMachineError::TargetRuntimeConfig(names) => {
                format!("i18n:{}|{}", self.i18n_name(), names.join(","))
            }
            _ => format!("i18n:{}", self.i18n_name()),
        }
    }

    /// i18n key 名字部分（不带 `i18n:` 前缀），与 §4.7 + 错误码 key 双份词条对齐。
    pub fn i18n_name(&self) -> &'static str {
        match self {
            FullMachineError::EmptySnapshot => "fullmachineEmptySnapshot",
            FullMachineError::PackFailed(_) => "fullmachinePackFailed",
            FullMachineError::SnapshotNotFound(_) => "fullmachineSnapshotNotFound",
            FullMachineError::NoDestination => "fullmachineNoDestination",
            FullMachineError::PackageTooLarge => "fullmachinePackageTooLarge",
            FullMachineError::TargetNotEmpty(_) => "fullmachineTargetNotEmpty",
            FullMachineError::ZipInvalid(_) => "fullmachineZipInvalid",
            FullMachineError::VersionMismatch { .. } => "fullmachineVersionMismatch",
            FullMachineError::InvalidPath(_) => "fullmachineInvalidPath",
            FullMachineError::IntegrityMismatch { .. } => "fullmachineIntegrityMismatch",
            FullMachineError::ChecksumMissing { .. } => "fullmachineChecksumMissing",
            FullMachineError::Unreachable { .. } => "fullmachineUnreachable",
            FullMachineError::Timeout => "fullmachineUnreachable",
            FullMachineError::Io(_) => "fullmachineIo",
            FullMachineError::InvalidPolicy(_) => "fullmachineInvalidPolicy",
            FullMachineError::InUse(_) => "fullmachineInUse",
            FullMachineError::SoftwareRunning(_) => "fullmachineSoftwareRunning",
            FullMachineError::TargetRuntimeConfig(_) => "fullmachineTargetRuntimeConfig",
        }
    }

    /// 重试矩阵（§4.7 / §8.4）：Unreachable / Timeout 可重试，其余不可。
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            FullMachineError::Unreachable { .. } | FullMachineError::Timeout
        )
    }

    /// 错误描述（不含 secret；仅用于 tracing / 审计，错误码仍走 i18n key）。
    pub fn detail(&self) -> String {
        match self {
            FullMachineError::EmptySnapshot => "empty snapshot".into(),
            FullMachineError::PackFailed(s) => format!("pack failed: {s}"),
            FullMachineError::SnapshotNotFound(s) => format!("snapshot not found: {s}"),
            FullMachineError::NoDestination => "no destination".into(),
            FullMachineError::PackageTooLarge => "package too large".into(),
            FullMachineError::TargetNotEmpty(p) => format!("target not empty: {p}"),
            FullMachineError::ZipInvalid(s) => format!("zip invalid: {s}"),
            FullMachineError::VersionMismatch { expected, actual } => {
                format!("version mismatch: expected={expected} actual={actual}")
            }
            FullMachineError::InvalidPath(s) => format!("invalid path: {s}"),
            FullMachineError::IntegrityMismatch { snapshot_id } => {
                format!("integrity mismatch snapshot={snapshot_id}")
            }
            FullMachineError::ChecksumMissing { snapshot_id } => {
                format!("checksum missing snapshot={snapshot_id}")
            }
            FullMachineError::Unreachable { dest_id } => format!("unreachable dest={dest_id}"),
            FullMachineError::Timeout => "timeout".into(),
            FullMachineError::Io(s) => format!("io: {s}"),
            FullMachineError::InvalidPolicy(s) => format!("invalid policy: {s}"),
            FullMachineError::InUse(s) => format!("baseline in use: {s}"),
            FullMachineError::SoftwareRunning(names) => {
                format!("running software: {}", names.join(","))
            }
            // detail 只列相对路径名，绝不携带这些文件的字节内容（脱敏红线）
            FullMachineError::TargetRuntimeConfig(paths) => {
                format!("runtime config: {}", paths.join(","))
            }
        }
    }
}

impl fmt::Display for FullMachineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.detail())
    }
}

impl std::error::Error for FullMachineError {}

impl From<anyhow::Error> for FullMachineError {
    fn from(e: anyhow::Error) -> Self {
        FullMachineError::Io(format!("{e:#}"))
    }
}

impl From<std::io::Error> for FullMachineError {
    fn from(e: std::io::Error) -> Self {
        FullMachineError::Io(format!("{e}"))
    }
}

impl From<serde_json::Error> for FullMachineError {
    fn from(e: serde_json::Error) -> Self {
        FullMachineError::Io(format!("serde: {e}"))
    }
}

/// 把传输层错误归一化进整机错误（公共接口单一表示的边界转换）。
pub fn from_transfer(e: &crate::services::backup_transfer::TransferError) -> FullMachineError {
    use crate::services::backup_transfer::TransferError as T;
    match e {
        T::IntegrityMismatch { snapshot_id, .. } => FullMachineError::IntegrityMismatch {
            snapshot_id: snapshot_id.clone(),
        },
        T::ChecksumMissing { snapshot_id } => FullMachineError::ChecksumMissing {
            snapshot_id: snapshot_id.clone(),
        },
        T::InvalidPath(s) => FullMachineError::InvalidPath(s.clone()),
        T::NoDestination => FullMachineError::NoDestination,
        T::SnapshotNotFound(s) => FullMachineError::SnapshotNotFound(s.clone()),
        T::Unreachable { dest_id } => FullMachineError::Unreachable {
            dest_id: dest_id.clone(),
        },
        T::Timeout => FullMachineError::Timeout,
        T::RemoteNotFound(k) => FullMachineError::SnapshotNotFound(k.clone()),
        other => FullMachineError::Io(other.detail()),
    }
}

/// 构造终态事件负载（§4.5，精简版，无 needs_refill）。
pub fn completed_payload(
    status: &str,
    operation: &str,
    snapshot_id: Option<String>,
    error_code: Option<String>,
) -> super::model::FullMachineCompleted {
    super::model::FullMachineCompleted {
        status: status.to_string(),
        operation: operation.to_string(),
        snapshot_id,
        error_code,
    }
}

/// 阶段事件负载（§4.5）。
pub fn progress_payload(
    phase: FullMachinePhase,
    bytes_done: u64,
    bytes_total: u64,
    snapshot_id: Option<String>,
) -> super::model::FullMachineProgress {
    let percent = if bytes_total == 0 {
        0
    } else {
        ((bytes_done * 100 / bytes_total).min(100)) as u8
    };
    super::model::FullMachineProgress {
        phase,
        bytes_done,
        bytes_total,
        percent,
        snapshot_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i18n_key_shape_and_no_secret() {
        let e = FullMachineError::TargetNotEmpty("apps/.hidden".into());
        assert_eq!(e.to_i18n_key(), "i18n:fullmachineTargetNotEmpty");
        assert!(!e.detail().contains("secret"));
    }

    #[test]
    fn retryable_matrix() {
        let cases: Vec<(FullMachineError, bool)> = vec![
            (FullMachineError::EmptySnapshot, false),
            (FullMachineError::PackFailed("io".into()), false),
            (FullMachineError::SnapshotNotFound("s".into()), false),
            (FullMachineError::NoDestination, false),
            (FullMachineError::PackageTooLarge, false),
            (FullMachineError::TargetNotEmpty("apps".into()), false),
            (FullMachineError::ZipInvalid("crc".into()), false),
            (
                FullMachineError::VersionMismatch {
                    expected: "1".into(),
                    actual: "2".into(),
                },
                false,
            ),
            (FullMachineError::InvalidPath("../x".into()), false),
            (
                FullMachineError::IntegrityMismatch {
                    snapshot_id: "s".into(),
                },
                false,
            ),
            (
                FullMachineError::ChecksumMissing {
                    snapshot_id: "s".into(),
                },
                false,
            ),
            (FullMachineError::Unreachable { dest_id: "d".into() }, true),
            (FullMachineError::Timeout, true),
            (FullMachineError::Io("x".into()), false),
            (FullMachineError::InvalidPolicy("x".into()), false),
            (FullMachineError::InUse("s".into()), false),
            (FullMachineError::SoftwareRunning(vec!["Nginx".into()]), false),
            (
                FullMachineError::TargetRuntimeConfig(vec!["config/dns-accounts.json".into()]),
                false,
            ),
        ];
        assert_eq!(cases.len(), 18);
        for (e, expected) in cases {
            assert_eq!(e.is_retryable(), expected, "case: {}", e.i18n_name());
        }
    }

    #[test]
    fn all_error_i18n_keys_have_fullmachine_prefix() {
        let names = [
            FullMachineError::EmptySnapshot.i18n_name(),
            FullMachineError::PackFailed("".into()).i18n_name(),
            FullMachineError::SnapshotNotFound("".into()).i18n_name(),
            FullMachineError::NoDestination.i18n_name(),
            FullMachineError::PackageTooLarge.i18n_name(),
            FullMachineError::TargetNotEmpty("".into()).i18n_name(),
            FullMachineError::ZipInvalid("".into()).i18n_name(),
            FullMachineError::VersionMismatch {
                expected: "".into(),
                actual: "".into(),
            }
            .i18n_name(),
            FullMachineError::InvalidPath("".into()).i18n_name(),
            FullMachineError::IntegrityMismatch {
                snapshot_id: "".into()
            }
            .i18n_name(),
            FullMachineError::ChecksumMissing {
                snapshot_id: "".into()
            }
            .i18n_name(),
            FullMachineError::Unreachable { dest_id: "".into() }.i18n_name(),
            FullMachineError::Timeout.i18n_name(),
            FullMachineError::Io("".into()).i18n_name(),
            FullMachineError::InvalidPolicy("".into()).i18n_name(),
            FullMachineError::InUse("".into()).i18n_name(),
            FullMachineError::SoftwareRunning(vec![]).i18n_name(),
            FullMachineError::TargetRuntimeConfig(vec![]).i18n_name(),
        ];
        for n in names {
            assert!(n.starts_with("fullmachine"), "bad key: {n}");
        }
    }

    /// 契约回归：错误串严格 `i18n:fullmachineSoftwareRunning|名字A,名字B`
    /// （单竖线 + 逗号分隔 + 无空格），前端按 `|` 拆名字，格式漂移即弹窗失效。
    #[test]
    fn software_running_i18n_key_is_exact_contract() {
        let one = FullMachineError::SoftwareRunning(vec!["Nginx".into()]);
        assert_eq!(one.i18n_name(), "fullmachineSoftwareRunning");
        assert_eq!(one.to_i18n_key(), "i18n:fullmachineSoftwareRunning|Nginx");

        let many = FullMachineError::SoftwareRunning(vec![
            "Nginx".into(),
            "MySQL".into(),
            "Nacos".into(),
        ]);
        assert_eq!(
            many.to_i18n_key(),
            "i18n:fullmachineSoftwareRunning|Nginx,MySQL,Nacos"
        );
        // detail 只含名字，不得携带 pid/路径/凭据等敏感值
        let detail = many.detail();
        assert_eq!(detail, "running software: Nginx,MySQL,Nacos");
        assert!(!detail.contains("secret") && !detail.contains("pid"));
    }

    /// 契约回归：错误串严格 `i18n:fullmachineTargetRuntimeConfig|路径A,路径B`
    /// （单竖线 + 逗号分隔 + 无空格），前端按 `|` 拆路径数组，格式漂移即弹窗失效。
    #[test]
    fn target_runtime_config_i18n_key_is_exact_contract() {
        let e = FullMachineError::TargetRuntimeConfig(vec![
            "config/dns-accounts.json".into(),
            "data/backup_transfer/destinations.json".into(),
        ]);
        assert_eq!(e.i18n_name(), "fullmachineTargetRuntimeConfig");
        assert_eq!(
            e.to_i18n_key(),
            "i18n:fullmachineTargetRuntimeConfig|config/dns-accounts.json,data/backup_transfer/destinations.json"
        );
        // detail 只含路径名，不得携带文件内容（[] / {} 是这两个文件的典型内容形态）
        let detail = e.detail();
        assert_eq!(
            detail,
            "runtime config: config/dns-accounts.json,data/backup_transfer/destinations.json"
        );
        assert!(!detail.contains('[') && !detail.contains('{'));
        // 覆盖是破坏性操作，零自动重试
        assert!(!e.is_retryable());
    }

    #[test]
    fn progress_percent_is_bounded() {
        let p = progress_payload(FullMachinePhase::Downloading, 200, 100, None);
        assert_eq!(p.percent, 100);
        let p = progress_payload(FullMachinePhase::Listing, 0, 0, None);
        assert_eq!(p.percent, 0);
    }
}
