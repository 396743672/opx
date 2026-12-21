//! settings.json 脱敏（§2）：内存 `Value` 清空敏感字段 → tempfile → 打包器读副本。
//!
//! 不变量：原 `settings.json` 逐字节不变（AC-02 用 sha256 前后比对）。本模块只读
//! 原始字节，输出写在 `tmp_dir()` 的私有随机临时文件里，用完即删。
//!
//! `SENSITIVE_KEYS` 是脱敏字段的**唯一事实源**（contract-prose §三）：11 项 =
//! 契约 §2.1 的 10 项 + 交付总监裁决追加的 `alert_webhook_url`（webhook token
//! 内嵌在 URL query/path，保留等于明文上传密钥）。`needs_refill` 与之一一对应。

use std::io::Write;

use serde_json::{Map, Value};
use tempfile::NamedTempFile;

use crate::utils::paths;

use super::error::FullMachineError;
use super::model::{RefillItem, RefillKind};

/// 敏感字段清单：11 项（§2.1 + 裁决追加 alert_webhook_url）。
/// 事实单一家：`needs_refill` 生成、打包脱敏均读此处，避免两处漂移。
pub const SENSITIVE_KEYS: [&str; 11] = [
    "alert_webhook_secret",
    "alert_webhook_url",
    "smtp_user",
    "smtp_pass",
    "ddns_cloudflare_token",
    "ddns_aliyun_access_key_id",
    "ddns_aliyun_access_key_secret",
    "ddns_dnspod_secret_id",
    "ddns_dnspod_secret_key",
    "ddns_huawei_access_key",
    "ddns_huawei_secret_key",
];

/// dns-accounts.json 内的敏感字段（§1.2 条件脱敏）：账号结构与 settings 不同，
/// 单独一组，不进 SENSITIVE_KEYS / needs_refill（契约 §2.3 只覆盖 settings 字段）。
const DNS_ACCOUNT_SENSITIVE_KEYS: [&str; 3] = ["token", "access_key_id", "access_key_secret"];

/// 脱敏结果：pretty JSON 字节 + 原值非空的字段名（进 needs_refill）。
pub struct Redacted {
    pub bytes: Vec<u8>,
    pub cleared_fields: Vec<String>,
}

fn is_non_string_nonempty(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Bool(_) | Value::Number(_) => true,
    }
}

/// 在内存 `Value` 上清空 11 个敏感字段；只记录**原值非空**的字段。
///
/// 纯函数，便于单测（不碰磁盘、不碰原文件）。字段缺失跳过，不新增空键。
pub fn redact_settings_value(original: &[u8]) -> Result<Redacted, FullMachineError> {
    let mut value: Value = serde_json::from_slice(original)
        .map_err(|e| FullMachineError::PackFailed(format!("parse settings: {e}")))?;
    let Some(obj) = value.as_object_mut() else {
        return Err(FullMachineError::PackFailed(
            "settings.json is not an object".into(),
        ));
    };
    let mut cleared = Vec::new();
    for key in SENSITIVE_KEYS {
        if let Some(slot) = obj.get_mut(key) {
            if is_non_string_nonempty(slot) {
                cleared.push(key.to_string());
            }
            *slot = Value::String(String::new());
        }
    }
    let bytes = serde_json::to_vec_pretty(&value)
        .map_err(|e| FullMachineError::PackFailed(format!("serialize settings: {e}")))?;
    Ok(Redacted {
        bytes,
        cleared_fields: cleared,
    })
}

/// 写脱敏副本到 `tmp_dir()` 下的私有随机临时文件（用完由调用方删除）。
pub fn write_redacted_temp(bytes: &[u8]) -> Result<NamedTempFile, FullMachineError> {
    let dir = paths::tmp_dir();
    let mut temp = NamedTempFile::new_in(dir)
        .map_err(|e| FullMachineError::PackFailed(format!("create redact temp: {e}")))?;
    temp.write_all(bytes)
        .map_err(|e| FullMachineError::PackFailed(format!("write redact temp: {e}")))?;
    temp.flush()
        .map_err(|e| FullMachineError::PackFailed(format!("flush redact temp: {e}")))?;
    Ok(temp)
}

/// 脱敏 dns-accounts.json：清空每个账号的 token/access_key_id/access_key_secret，
/// 保留 id/name/provider/zones。返回的字节写进包内 `config/dns-accounts.json`。
pub fn redact_dns_accounts(original: &[u8]) -> Result<Vec<u8>, FullMachineError> {
    let mut value: Value = serde_json::from_slice(original)
        .map_err(|e| FullMachineError::PackFailed(format!("parse dns-accounts: {e}")))?;
    if let Value::Array(accounts) = &mut value {
        for account in accounts.iter_mut() {
            if let Value::Object(map) = account {
                clear_map_fields(map, &DNS_ACCOUNT_SENSITIVE_KEYS);
            }
        }
    }
    serde_json::to_vec_pretty(&value)
        .map_err(|e| FullMachineError::PackFailed(format!("serialize dns-accounts: {e}")))
}

fn clear_map_fields(map: &mut Map<String, Value>, keys: &[&str]) {
    for key in keys {
        if let Some(slot) = map.get_mut(*key) {
            *slot = Value::String(String::new());
        }
    }
}

/// 由脱敏字段名清单生成 `needs_refill`（§2.3）。
///
/// - `alert_webhook_secret` → webhook 项；`alert_webhook_url` → WebhookUrl 独立项；
/// - `smtp_user` / `smtp_pass` → 合并为一条 smtp 项（两者任一非空即提示）；
/// - 每个 DDNS provider 合并为一条 Ddns 项（带 provider），避免同 provider 多字段
///   产生多条提示。provider 取还原后 settings.json 的 `ddns_provider`。
pub fn needs_refill_items(cleared_fields: &[String], ddns_provider: &str) -> Vec<RefillItem> {
    let has = |key: &str| cleared_fields.iter().any(|f| f == key);
    let mut items = Vec::new();

    if has("alert_webhook_secret") {
        items.push(RefillItem {
            kind: RefillKind::Webhook,
            label_i18n: "i18n:fullmachineRefillWebhook".into(),
            provider: None,
        });
    }
    if has("alert_webhook_url") {
        items.push(RefillItem {
            kind: RefillKind::WebhookUrl,
            label_i18n: "i18n:fullmachineRefillWebhookUrl".into(),
            provider: None,
        });
    }
    if has("smtp_user") || has("smtp_pass") {
        items.push(RefillItem {
            kind: RefillKind::Smtp,
            label_i18n: "i18n:fullmachineRefillSmtp".into(),
            provider: None,
        });
    }

    let ddns_fields: [&str; 7] = [
        "ddns_cloudflare_token",
        "ddns_aliyun_access_key_id",
        "ddns_aliyun_access_key_secret",
        "ddns_dnspod_secret_id",
        "ddns_dnspod_secret_key",
        "ddns_huawei_access_key",
        "ddns_huawei_secret_key",
    ];
    if ddns_fields.iter().any(|k| has(k)) {
        items.push(RefillItem {
            kind: RefillKind::Ddns,
            label_i18n: "i18n:fullmachineRefillDdns".into(),
            provider: Some(if ddns_provider.is_empty() {
                "cloudflare".into()
            } else {
                ddns_provider.to_string()
            }),
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"{
        "theme":"auto","language":"zh-CN",
        "alert_webhook_url":"https://oapi.dingtalk.com/robot/send?access_token=SECRET123",
        "alert_webhook_secret":"sign-secret",
        "smtp_user":"ops@example.com","smtp_pass":"app-pass","smtp_host":"smtp.example.com",
        "ddns_enabled":true,"ddns_provider":"aliyun","ddns_domains":["home.example.com"],
        "ddns_cloudflare_token":"","ddns_aliyun_access_key_id":"LTAI_KEY",
        "ddns_aliyun_access_key_secret":"aliyun-secret",
        "ddns_dnspod_secret_id":"","ddns_dnspod_secret_key":"",
        "ddns_huawei_access_key":"","ddns_huawei_secret_key":""
    }"#;

    #[test]
    fn all_sensitive_fields_cleared_and_original_untouched() {
        let original = FULL.as_bytes().to_vec();
        let red = redact_settings_value(&original).unwrap();
        let value: Value = serde_json::from_slice(&red.bytes).unwrap();
        for key in SENSITIVE_KEYS {
            assert_eq!(value.get(key), Some(&Value::String(String::new())), "key={key}");
        }
        // 非敏感字段保留
        assert_eq!(value["smtp_host"], "smtp.example.com");
        assert_eq!(value["ddns_provider"], "aliyun");
        assert_eq!(value["ddns_domains"][0], "home.example.com");
        // 原字节不变
        assert_eq!(original, FULL.as_bytes());
        assert!(!red.bytes.windows(9).any(|w| w == b"SECRET123"));
    }

    #[test]
    fn needs_refill_only_lists_originally_nonempty_fields() {
        let red = redact_settings_value(FULL.as_bytes()).unwrap();
        let items = needs_refill_items(&red.cleared_fields, "aliyun");
        let kinds: Vec<RefillKind> = items.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            vec![
                RefillKind::Webhook,
                RefillKind::WebhookUrl,
                RefillKind::Smtp,
                RefillKind::Ddns,
            ]
        );
        let ddns = items.iter().find(|i| i.kind == RefillKind::Ddns).unwrap();
        assert_eq!(ddns.provider.as_deref(), Some("aliyun"));
        assert_eq!(
            ddns.label_i18n,
            "i18n:fullmachineRefillDdns"
        );
        // 原本为空的 CF/DNSPod/Huawei 字段不应各自产生条目
        assert_eq!(items.iter().filter(|i| i.kind == RefillKind::Ddns).count(), 1);
    }

    #[test]
    fn empty_sensitive_fields_do_not_enter_refill() {
        let red = redact_settings_value(br#"{"smtp_user":"","smtp_pass":"","alert_webhook_url":""}"#).unwrap();
        assert!(red.cleared_fields.is_empty());
        assert!(needs_refill_items(&red.cleared_fields, "cloudflare").is_empty());
    }

    #[test]
    fn dns_accounts_redaction_keeps_structure() {
        let raw = r#"[{"id":"a1","name":"公司CF","provider":"cloudflare","token":"cf-token","access_key_id":"k","access_key_secret":"s","zones":["example.com"]}]"#;
        let out = redact_dns_accounts(raw.as_bytes()).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        let acc = &v[0];
        assert_eq!(acc["token"], "");
        assert_eq!(acc["access_key_id"], "");
        assert_eq!(acc["access_key_secret"], "");
        assert_eq!(acc["name"], "公司CF");
        assert_eq!(acc["zones"][0], "example.com");
        assert!(!out.windows(8).any(|w| w == b"cf-token"));
    }

    #[test]
    fn missing_fields_are_not_added() {
        let red = redact_settings_value(br#"{"theme":"auto"}"#).unwrap();
        let v: Value = serde_json::from_slice(&red.bytes).unwrap();
        assert!(v.get("smtp_pass").is_none());
        assert!(red.cleared_fields.is_empty());
    }
}
