//! 整机定时配置（§6）：`<data_dir>/fullmachine_schedule.json`，默认关闭。
//!
//! 与 `backup_schedules.json`（per-installed_id 增量）独立；复用 `run_scheduler`
//! 的 60s tick，配置独立。越界配置**加载即大声失败**（runtime-defensive），
//! 不静默兜底；唯一例外是文件缺失 = 显式默认（enabled:false）。

use std::path::PathBuf;

use super::error::FullMachineError;
use super::model::FullMachineSchedule;
use crate::utils::paths;

pub const SCHEDULE_VERSION: u32 = 1;
const SCHEDULE_FILE: &str = "fullmachine_schedule.json";

pub fn schedule_path() -> PathBuf {
    paths::data_dir().join(SCHEDULE_FILE)
}

/// 校验取值范围；越界报 `InvalidPolicy`。
///
/// - version 必须为 1（未知大声失败）
/// - enabled=true 时 interval_hours 必须 1..=720；enabled=false 时 0 视为关闭（允许）
/// - keep_count 必须 > 0
pub fn validate(s: &FullMachineSchedule) -> Result<(), FullMachineError> {
    if s.version != SCHEDULE_VERSION {
        return Err(FullMachineError::InvalidPolicy(format!(
            "version {}",
            s.version
        )));
    }
    if s.enabled && (s.interval_hours == 0 || s.interval_hours > 720) {
        return Err(FullMachineError::InvalidPolicy(format!(
            "interval_hours {}",
            s.interval_hours
        )));
    }
    if !s.enabled && s.interval_hours > 720 {
        return Err(FullMachineError::InvalidPolicy(format!(
            "interval_hours {}",
            s.interval_hours
        )));
    }
    if s.keep_count == 0 {
        return Err(FullMachineError::InvalidPolicy("keep_count 0".into()));
    }
    Ok(())
}

/// 加载配置：文件缺失 → 显式默认；损坏/版本未知/越界 → 大声失败。
pub fn load() -> Result<FullMachineSchedule, FullMachineError> {
    let p = schedule_path();
    if !p.exists() {
        return Ok(FullMachineSchedule::default());
    }
    let content = std::fs::read_to_string(&p)
        .map_err(|e| FullMachineError::Io(format!("read schedule: {e}")))?;
    let s: FullMachineSchedule = serde_json::from_str(&content)
        .map_err(|e| FullMachineError::InvalidPolicy(format!("parse: {e}")))?;
    validate(&s)?;
    Ok(s)
}

/// 保存配置（普通权限，非 secret；走受限写盘统一口径）。
pub fn save(s: &FullMachineSchedule) -> Result<FullMachineSchedule, FullMachineError> {
    validate(s)?;
    let p = schedule_path();
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| FullMachineError::Io(format!("mkdir schedule dir: {e}")))?;
    }
    let content = serde_json::to_string_pretty(s)
        .map_err(|e| FullMachineError::Io(format!("serialize schedule: {e}")))?;
    paths::write_file_restricted(&p, content.as_bytes())
        .map_err(|e| FullMachineError::Io(format!("write schedule: {e}")))?;
    Ok(s.clone())
}

/// 判断"是否到期"：无基线立即触发；否则 now - latest >= interval_hours（§6.2）。
pub fn should_run(latest_created_at: Option<&str>, interval_hours: u64, now: chrono::DateTime<chrono::Utc>) -> bool {
    if interval_hours == 0 {
        return false;
    }
    let Some(latest) = latest_created_at else {
        return true;
    };
    let Ok(created) = chrono::DateTime::parse_from_rfc3339(latest) else {
        return true; // 基线时间无法解析 → 立即触发（不静默跳过）
    };
    let elapsed_hours = (now - created.with_timezone(&chrono::Utc)).num_hours();
    elapsed_hours >= interval_hours as i64
}

/// 每个调度 tick 最多执行一次；没有用户确认时绝不自动停止正在运行的服务。
pub async fn run_due(
    transfer: &crate::services::backup_transfer::TransferService,
    opx_version: &'static str,
) -> Result<(), FullMachineError> {
    let schedule = load()?;
    if !schedule.enabled { return Ok(()); }
    let uploaded = transfer.inner.state.lock().await.latest_uploaded_baseline();
    let local = super::manifest::read_manifest().iter()
        .filter_map(|meta| chrono::DateTime::parse_from_rfc3339(&meta.created_at).ok())
        .max().map(|date| date.with_timezone(&chrono::Utc));
    let latest = local.max(uploaded).map(|date| date.to_rfc3339());
    if !should_run(latest.as_deref(), schedule.interval_hours, chrono::Utc::now()) {
        return Ok(());
    }
    let guard = super::try_acquire("scheduled")?;
    let manager = transfer.inner.manager.clone();
    let sink = transfer.inner.sink.clone();
    let created = tokio::task::spawn_blocking(move || {
        use crate::models::software::SoftwareStatus;
        use crate::services::software_manager::health_check::is_process_alive;
        let _guard = guard;
        if manager.get_installed().iter().any(|sw| {
            matches!(sw.status, SoftwareStatus::Running | SoftwareStatus::Starting)
                && sw.pid.is_some_and(is_process_alive)
        }) {
            tracing::info!("托管软件运行中，推迟定时整机备份");
            return Ok(None);
        }
        super::pack::create_snapshot(
            sink.as_ref(), opx_version, None, None, false, Some(schedule.keep_count),
        ).map(Some)
    }).await.map_err(|e| FullMachineError::PackFailed(format!("schedule worker: {e}")))??;
    if let Some(meta) = created {
        tracing::info!(snapshot_id = %meta.id, "定时整机备份完成");
        if !schedule.dest_ids.is_empty() {
            super::upload::enqueue_upload(transfer, &meta.id, &schedule.dest_ids).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_valid_and_disabled() {
        let s = FullMachineSchedule::default();
        assert!(validate(&s).is_ok());
        assert!(!s.enabled);
    }

    #[test]
    fn enabled_zero_interval_is_rejected() {
        let mut s = FullMachineSchedule::default();
        s.enabled = true;
        s.interval_hours = 0;
        assert!(matches!(validate(&s), Err(FullMachineError::InvalidPolicy(_))));
    }

    #[test]
    fn interval_above_720_rejected() {
        let mut s = FullMachineSchedule::default();
        s.interval_hours = 721;
        assert!(matches!(validate(&s), Err(FullMachineError::InvalidPolicy(_))));
    }

    #[test]
    fn keep_count_zero_rejected() {
        let mut s = FullMachineSchedule::default();
        s.keep_count = 0;
        assert!(matches!(validate(&s), Err(FullMachineError::InvalidPolicy(_))));
    }

    #[test]
    fn unknown_version_rejected() {
        let mut s = FullMachineSchedule::default();
        s.version = 2;
        assert!(matches!(validate(&s), Err(FullMachineError::InvalidPolicy(_))));
    }

    #[test]
    fn disabled_zero_interval_allowed_as_off() {
        let mut s = FullMachineSchedule::default();
        s.interval_hours = 0;
        assert!(validate(&s).is_ok());
    }

    #[test]
    fn should_run_logic() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-21T12:00:00+08:00")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert!(should_run(None, 1, now), "无基线立即触发");
        assert!(!should_run(Some("bad-time"), 0, now), "interval=0 关闭");
        assert!(should_run(
            Some("2026-12-21T10:00:00+08:00"),
            1,
            now
        ), "距离 2h >= 1h 触发");
        assert!(!should_run(
            Some("2026-12-21T11:30:00+08:00"),
            1,
            now
        ), "距离 30min < 1h 不触发");
    }
}
