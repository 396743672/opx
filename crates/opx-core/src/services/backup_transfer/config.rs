//! `destinations.json` 与 `state.json` / `history.jsonl` 的持久化落点。
//!
//! config 独立成文件，不塞进 settings.json（SettingsPage 400ms watch 自动保存链路隔离，§3.1）。

use std::path::PathBuf;

use chrono::Local;

use super::error::TransferError;
use super::model::DestinationsConfig;

/// 传输模块数据目录：`<app_data>/backup_transfer/`
pub fn transfer_dir() -> PathBuf {
    super::super::super::utils::paths::data_dir().join("backup_transfer")
}

fn config_path() -> PathBuf {
    transfer_dir().join("destinations.json")
}

/// 读取目的地配置。文件不存在 → 建空 `{version:1, items:[]}` 且不写盘报错；
/// 未知大版本 → ConfigVersion 大声失败（不静默清零）。
pub fn load_config() -> Result<DestinationsConfig, TransferError> {
    let p = config_path();
    if !p.exists() {
        return Ok(DestinationsConfig::empty());
    }
    let content = std::fs::read_to_string(&p)
        .map_err(|e| TransferError::Io(format!("read destinations: {e}")))?;
    let mut cfg: DestinationsConfig = serde_json::from_str(&content)
        .map_err(|e| TransferError::Io(format!("parse destinations: {e}")))?;
    if cfg.version != 1 {
        return Err(TransferError::ConfigVersion(cfg.version));
    }
    // 仅隔离非法条目，保留原值让用户编辑修正，其它目标继续可用。
    for d in &mut cfg.items {
        if super::validate_keep(d.keep_count).is_err() {
            tracing::error!(dest_id = %d.id, keep = d.keep_count, "目的地保留数非法，已禁用");
            d.enabled = false;
        }
    }
    Ok(cfg)
}

/// 保存目的地配置（普通权限，不含凭证）。写失败以 Io 报错。
pub fn save_config(cfg: &DestinationsConfig) -> Result<(), TransferError> {
    std::fs::create_dir_all(transfer_dir())
        .map_err(|e| TransferError::Io(format!("mkdir transfer dir: {e}")))?;
    let content = serde_json::to_string_pretty(cfg)
        .map_err(|e| TransferError::Io(format!("serialize destinations: {e}")))?;
    crate::utils::paths::write_config_atomic(&config_path(), content.as_bytes())
        .map_err(|e| TransferError::Io(format!("write destinations: {e}")))
}

/// 当前 RFC3339 时间（唯一允许取 now() 的地方：created_at/updated_at 审计字段，
/// **不是**日期分层基准——分层只认 SnapshotMeta.created_at）。
pub fn now_rfc3339() -> String {
    Local::now().to_rfc3339()
}

/// NewID：uuid v4（与 utils::id 生成口径一致）。
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_id_is_uuid_v4() {
        let id = new_id();
        assert_eq!(id.len(), 36);
        let parsed = uuid::Uuid::parse_str(&id).unwrap();
        assert_eq!(parsed.get_version_num(), 4);
    }

    #[test]
    fn now_is_rfc3339() {
        let s = now_rfc3339();
        assert!(chrono::DateTime::parse_from_rfc3339(&s).is_ok());
    }
}
