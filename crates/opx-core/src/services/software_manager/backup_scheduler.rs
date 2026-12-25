//! 定时自动备份调度器（Roadmap 2 · R1）
//!
//! 独立于手动快照，按实例配置的分钟间隔自动触发 `backup::create_snapshot`（Hot 模式，
//! 避免停机）。调度配置持久化于 `<app_data>/backup_schedules.json`：`{ installed_id: minutes }`，
//! `minutes` 为 0/缺失表示关闭。
//!
//! 判断"是否到期"复用已有 manifest 的最新快照时间（不做额外持久化状态）：
//! 距最新快照超过配置间隔即触发。

use std::collections::HashMap;
use std::path::PathBuf;

use tokio::time::Duration;

use crate::models::software::BackupMode;
use crate::services::software_manager::{backup, SoftwareManager};
use crate::utils::paths;

/// 调度配置文件名
const SCHEDULES_FILE: &str = "backup_schedules.json";

fn schedules_path() -> PathBuf {
    paths::data_dir().join(SCHEDULES_FILE)
}

/// 读取调度配置（installed_id → 分钟间隔；0 表示关闭）
fn read_schedules() -> anyhow::Result<HashMap<String, u64>> {
    let path = schedules_path();
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(e.into()),
    }
}

static SCHEDULE_WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 设置某实例的定时备份间隔（分钟；0 关闭），返回更新后的完整配置
pub fn set_schedule(installed_id: &str, minutes: u64) -> anyhow::Result<HashMap<String, u64>> {
    let _guard = SCHEDULE_WRITER.lock().unwrap();
    let mut schedules = read_schedules()?;
    if minutes == 0 {
        schedules.remove(installed_id);
    } else {
        schedules.insert(installed_id.to_string(), minutes);
    }
    paths::write_config_atomic(&schedules_path(), &serde_json::to_vec_pretty(&schedules)?)?;
    Ok(schedules)
}

/// 查询某实例的定时备份间隔（0 = 未启用）
pub fn get_schedule(installed_id: &str) -> anyhow::Result<u64> {
    Ok(read_schedules()?.get(installed_id).copied().unwrap_or(0))
}

/// 判断某实例是否距最新快照超期，应触发备份
fn should_backup(installed_id: &str, minutes: u64) -> anyhow::Result<bool> {
    if minutes == 0 {
        return Ok(false);
    }
    let latest = backup::list_snapshots(installed_id)?.pop();
    // 无任何快照 → 立即备份；否则按最新快照时间 + 间隔判断
    match latest {
        None => Ok(true),
        Some(meta) => {
            let created = chrono::DateTime::parse_from_rfc3339(&meta.created_at)
                .map(|d| d.naive_utc())
                .unwrap_or_else(|_| chrono::Utc::now().naive_utc());
            let elapsed_min = (chrono::Utc::now().naive_utc() - created).num_minutes();
            Ok(elapsed_min >= minutes as i64)
        }
    }
}

/// 后台调度主循环：每 `CHECK_INTERVAL_SECS` 检查一次所有已启用实例
///
/// `transfer`：备份成功后自动上传钩子（§5.2）。
/// 全局 flag / destination.auto_upload 的三级开关在 `enqueue_after_snapshot` 内判定。
pub async fn run_scheduler(
    manager: std::sync::Arc<SoftwareManager>,
    websites: std::sync::Arc<crate::services::website_manager::WebsiteManager>,
    sink: std::sync::Arc<dyn crate::event::EventSink>,
    transfer: std::sync::Arc<crate::services::backup_transfer::TransferService>,
    opx_version: &'static str,
) {
    const CHECK_INTERVAL_SECS: u64 = 60;
    let mut tick = tokio::time::interval(Duration::from_secs(CHECK_INTERVAL_SECS));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick.tick().await; // 消耗初始化 tick
    loop {
        tick.tick().await;
        let schedules = read_schedules().unwrap_or_else(|e| {
            tracing::error!(error = %e, "实例备份计划读取失败，跳过本轮实例调度");
            HashMap::new()
        });
        // 遍历已装软件，对启用了定时备份且到期的执行 Hot 备份
        for sw in manager.get_installed() {
            let minutes = schedules.get(&sw.id).copied().unwrap_or(0);
            if minutes == 0 {
                continue;
            }
            let due = match should_backup(&sw.id, minutes) {
                Ok(d) => d,
                Err(e) => {
                    tracing::warn!(installed_id = %sw.id, err = %e, "检查定时备份是否到期失败");
                    false
                }
            };
            if !due {
                continue;
            }
            // 直接指向 core：原先绕道 `crate::commands::config::read_settings`，
            // 而后者本身只是 `pub use opx_core::utils::settings::read_settings`（壳层 commands/config.rs:23），
            // 属纯重导出，改指后语义逐字节等价，少绕一层跨服务依赖。
            // （3.6 注：本模块已整体搬入 core，上文的 opx_core 路径即本 crate，见 git 历史。）
            let max_keep = crate::utils::settings::read_settings()
                .unwrap_or_default()
                .snapshot_keep
                .max(1) as usize;
            let (manager, websites, sink, id) = (manager.clone(), websites.clone(), sink.clone(), sw.id.clone());
            let result = tokio::task::spawn_blocking(move || {
                backup::create_snapshot(&manager, &websites, &sink, &id, BackupMode::Hot, None, None, max_keep)
            }).await.unwrap_or_else(|e| Err(anyhow::anyhow!("backup worker: {e}")));
            match result {
                Ok(meta) => {
                    crate::services::software_manager::audit::record_full(
                        "backup_auto",
                        format!("{} {}", sw.name, sw.version),
                        format!("snapshot={}", meta.id),
                        crate::services::software_manager::audit::RESULT_OK,
                        "",
                    );
                    tracing::info!(installed_id = %sw.id, snapshot = %meta.id, "定时备份完成");
                    // 自动上传 hook（§5.2）：三级开关与幂等去重在 enqueue_after_snapshot 内部判定。
                    // 失败不影响备份主流程，仅记日志（远端不可达有独立告警/事件）。
                    match transfer.enqueue_after_snapshot(&meta, &sw.id).await {
                        Ok(jobs) if !jobs.is_empty() => {
                            tracing::info!(installed_id = %sw.id, count = jobs.len(), "自动上传已入队");
                        }
                        Ok(_) => {} // 关闭/无目标/幂等跳过
                        Err(e) => {
                            tracing::warn!(installed_id = %sw.id, error = %e.detail(), "自动上传入队失败");
                        }
                    }
                }
                Err(e) => {
                    crate::services::software_manager::audit::record_full(
                        "backup_auto",
                        format!("{} {}", sw.name, sw.version),
                        "",
                        crate::services::software_manager::audit::RESULT_FAIL,
                        e.to_string(),
                    );
                    tracing::warn!(installed_id = %sw.id, err = %e, "定时备份失败");
                }
            }
        }
        // 整机定时任务与实例无关：即使没有任何已安装软件也要检查。
        if let Err(e) = crate::services::fullmachine::schedule::run_due(&transfer, opx_version).await {
            tracing::warn!(error = %e.detail(), "定时整机备份未完成");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 未启用（minutes=0）不应备份；启用但无快照应立即备份
    #[test]
    fn test_should_backup_off_and_empty() -> anyhow::Result<()> {
        // minutes=0 → false
        assert!(!should_backup("nonexistent-x", 0)?);
        // minutes>0 且无任何快照 → 应备份（list_snapshots 返回空 → pop()=None）
        // 用不存在的实例 id：manifest 缺失 → read_manifest 返回空 → pop()=None → true
        assert!(should_backup("nonexistent-x", 60)?);
        Ok(())
    }
}
