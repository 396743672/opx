//! 整机快照数据模型（01-spec §3.1 / §4.1 / §4.5 / §6.1）。
//!
//! 字段与 TS `src/models/fullmachine.ts` 一一对应（serde snake_case）。
//! 例外：`RefillItem` 按 team-lead 裁决用 `kind/label_i18n/provider?`
//! （覆盖契约 §7.1 的 group/field/settings_tab），前端已确认同形状。

use serde::{Deserialize, Serialize};

/// 整机基线元数据（本地 `data/fullmachine/manifest.json` 的一条）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FullMachineSnapshotMeta {
    pub id: String,
    pub created_at: String,
    pub opx_version: String,
    pub size_bytes: u64,
    pub sha256_hex: String,
    pub included_roots: Vec<String>,
    pub redacted_fields: Vec<String>,
    pub name: Option<String>,
    pub note: Option<String>,
}

/// 内嵌进 zip 的元数据（`.opx-fullmachine/meta.json`，供还原读 `redacted_fields`
/// 与 `opx_version` —— 包内 settings.json 已脱敏，无法反推原值非空字段）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmbeddedMeta {
    pub schema_version: u32,
    pub snapshot: FullMachineSnapshotMeta,
}

pub const EMBEDDED_META_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_META_ENTRY: &str = ".opx-fullmachine/meta.json";

/// 待重填项种类（PascalCase 字符串序列化，与前端 `RefillKind` 对齐）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum RefillKind {
    Webhook,
    WebhookUrl,
    Smtp,
    Ddns,
}

/// 还原后待用户重填的一条敏感项（team-lead 裁决形状，无 settings_tab）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RefillItem {
    pub kind: RefillKind,
    /// `i18n:fullmachineRefill*`，前端 translateError 同款兜底。
    pub label_i18n: String,
    /// DDNS 项带 provider（cloudflare/aliyun/dnspod/huawei）；其余为 None。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// 还原命令返回（成功态；失败态走命令 Err，不返回半截对象）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FullMachineRestoreResult {
    pub snapshot_id: String,
    pub opx_version: String,
    pub restored_roots: Vec<String>,
    pub needs_refill: Vec<RefillItem>,
    pub web_token_regenerated: bool,
    pub applied_incrementals: Vec<String>,
    pub error_code: Option<String>,
}

/// 整机阶段码（8 个，与 §4.7 的 8 个 phase key 一一对应）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FullMachinePhase {
    Packing,
    Uploading,
    Listing,
    Downloading,
    VerifyingTarget,
    Extracting,
    Landing,
    Done,
}

impl FullMachinePhase {
    pub fn as_str(self) -> &'static str {
        match self {
            FullMachinePhase::Packing => "packing",
            FullMachinePhase::Uploading => "uploading",
            FullMachinePhase::Listing => "listing",
            FullMachinePhase::Downloading => "downloading",
            FullMachinePhase::VerifyingTarget => "verifying_target",
            FullMachinePhase::Extracting => "extracting",
            FullMachinePhase::Landing => "landing",
            FullMachinePhase::Done => "done",
        }
    }
}

/// `fullmachine-progress` 事件负载。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FullMachineProgress {
    pub phase: FullMachinePhase,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub percent: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
}

/// `fullmachine-completed` 事件负载（终态信号，不承载 needs_refill 等业务数据）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FullMachineCompleted {
    /// Succeeded | Failed
    pub status: String,
    /// Create | Restore
    pub operation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

/// 整机定时配置（§6.1）；缺省文件 = enabled:false。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FullMachineSchedule {
    pub version: u32,
    pub enabled: bool,
    pub interval_hours: u64,
    pub keep_count: usize,
    pub dest_ids: Vec<String>,
}

impl Default for FullMachineSchedule {
    fn default() -> Self {
        FullMachineSchedule {
            version: 1,
            enabled: false,
            interval_hours: 24,
            keep_count: 5,
            dest_ids: Vec::new(),
        }
    }
}

/// 百度网盘单文件上限 4GiB（§5.3）。
pub const FULLMACHINE_BAIDU_MAX: u64 = 4 * 1024 * 1024 * 1024;

/// 整机 job 的哨兵 installed_id / source_key（§5.1）。
pub const FULLMACHINE_SENTINEL_ID: &str = "__fullmachine__";
pub const FULLMACHINE_SOURCE_KEY: &str = "fullmachine";
pub const FULLMACHINE_SOFTWARE_NAME: &str = "整机基线";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refill_kind_serializes_pascal_case() {
        assert_eq!(serde_json::to_string(&RefillKind::Webhook).unwrap(), "\"Webhook\"");
        assert_eq!(
            serde_json::to_string(&RefillKind::WebhookUrl).unwrap(),
            "\"WebhookUrl\""
        );
        assert_eq!(serde_json::to_string(&RefillKind::Smtp).unwrap(), "\"Smtp\"");
        assert_eq!(serde_json::to_string(&RefillKind::Ddns).unwrap(), "\"Ddns\"");
    }

    #[test]
    fn refill_item_omits_none_provider() {
        let item = RefillItem {
            kind: RefillKind::Smtp,
            label_i18n: "i18n:fullmachineRefillSmtp".into(),
            provider: None,
        };
        let v = serde_json::to_value(&item).unwrap();
        assert!(v.get("provider").is_none());
        assert_eq!(v["kind"], "Smtp");
    }

    #[test]
    fn phase_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&FullMachinePhase::VerifyingTarget).unwrap(),
            "\"verifying_target\""
        );
        assert_eq!(FullMachinePhase::Done.as_str(), "done");
    }

    #[test]
    fn completed_event_has_no_needs_refill() {
        let payload = FullMachineCompleted {
            status: "Succeeded".into(),
            operation: "Restore".into(),
            snapshot_id: Some("20261221_090000".into()),
            error_code: None,
        };
        let v = serde_json::to_value(&payload).unwrap();
        assert!(v.get("needs_refill").is_none());
        assert!(v.get("web_token_regenerated").is_none());
        assert_eq!(v["status"], "Succeeded");
    }

    #[test]
    fn schedule_default_is_disabled() {
        let s = FullMachineSchedule::default();
        assert!(!s.enabled);
        assert_eq!(s.version, 1);
        assert_eq!(s.keep_count, 5);
        assert_eq!(s.interval_hours, 24);
        assert!(s.dest_ids.is_empty());
    }

    #[test]
    fn meta_roundtrip_through_json() {
        let m = FullMachineSnapshotMeta {
            id: "20261221_090000".into(),
            created_at: "2026-12-21T09:00:00+08:00".into(),
            opx_version: "0.5.12".into(),
            size_bytes: 4096,
            sha256_hex: "ab".repeat(32),
            included_roots: vec!["apps".into(), "data".into()],
            redacted_fields: vec!["smtp_pass".into()],
            name: None,
            note: Some("baseline".into()),
        };
        let json = serde_json::to_vec(&m).unwrap();
        let back: FullMachineSnapshotMeta = serde_json::from_slice(&json).unwrap();
        assert_eq!(back, m);
    }
}
