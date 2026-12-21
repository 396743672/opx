//! 整机快照命令薄壳（§4.1：4 条主命令 + 2 条定时辅助命令，桌面独占）。
//!
//! 只做参数校验 + 调 core + 错误转 i18n:key，不含业务逻辑（§2.1）。
//! 全部 `pub async fn`，返回 `Result<T, String>`；错误串 `i18n:fullmachine<Xxx>`。
//! web token 重生在此层完成（core 不依赖 opx-http），单一事实源保留在 opx-http。

use std::sync::Arc;
use tauri::State;

use chrono::Local;
use opx_core::event::EventSink;
use opx_core::models::software::{InstalledSoftware, SoftwareStatus};
use opx_core::services::backup_transfer::model::{validate_remote_key, TransferJob};
use opx_core::services::backup_transfer::TransferService;
use opx_core::services::fullmachine::error::{from_transfer, FullMachineError};
use opx_core::services::fullmachine::model::{
    FullMachineRestoreResult, FullMachineSchedule, FullMachineSnapshotMeta,
};
use opx_core::services::fullmachine::{manifest, pack, restore, schedule, upload};
use opx_core::services::software_manager::{health_check, lifecycle, SoftwareManager};
use opx_http::AppContext;

fn err<T>(r: Result<T, FullMachineError>) -> Result<T, String> {
    r.map_err(|e| e.to_i18n_key())
}

/// 生成端 OPX 版本（与 tauri.conf.json / Cargo.toml 的 0.5.12 对齐）。
fn opx_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// 状态命中 Running/Starting 的托管软件（纯函数，便于单测）。
fn in_running_status(s: &InstalledSoftware) -> bool {
    matches!(s.status, SoftwareStatus::Running | SoftwareStatus::Starting)
}

/// 真正仍在运行的托管软件：状态命中且进程存活。
/// 复用 `health_check::is_process_alive`（zombie 视为已死），避免把「状态残留 Running
/// 但进程早已退出」的实例误报给用户，导致弹窗拦住打包。
fn running_alive_software(installed: &[InstalledSoftware]) -> Vec<InstalledSoftware> {
    installed
        .iter()
        .filter(|s| in_running_status(s))
        .filter(|s| s.pid.map(health_check::is_process_alive).unwrap_or(false))
        .cloned()
        .collect()
}

/// 按契约逐个停服：与 `software_manager/backup.rs` 的 StopAndBackup 分支同构——
/// 停进程 → 更新 manager 状态 → 通过 sink 发 status-changed，任一失败即整条失败。
fn stop_running_software(
    manager: &SoftwareManager,
    sink: &Arc<dyn EventSink>,
    running: &[InstalledSoftware],
) -> Result<(), FullMachineError> {
    for sw in running {
        let pid = match sw.pid {
            Some(pid) => pid,
            // running_alive_software 已过滤无 pid 的记录；此处仅作防御，绝不静默跳过存活实例。
            None => {
                return Err(FullMachineError::PackFailed(format!(
                    "stop software {} failed: missing pid",
                    sw.name
                )))
            }
        };
        let (stopped, status) = lifecycle::stop_one(pid);
        if !stopped {
            return Err(FullMachineError::PackFailed(format!(
                "stop software {} failed: {}",
                sw.name, status
            )));
        }
        manager
            .update_runtime_fields(
                &sw.id,
                SoftwareStatus::Stopped,
                None,
                None,
                Some(Local::now().naive_local()),
                None,
            )
            .map_err(|e| {
                FullMachineError::PackFailed(format!("update software {} status: {e}", sw.name))
            })?;
        lifecycle::emit_status_changed(sink, &sw.id, SoftwareStatus::Stopped, None, None);
    }
    Ok(())
}

/// 创建整机基线（名/备注可选；长任务，进度走事件，命令 await 完成）。
///
/// `include_logs=false`（默认）排除 apps 下日志/缓存/临时目录；`stop_running=true`
/// 时先停掉仍在运行的托管软件再打包，否则有运行实例即返回 SoftwareRunning 错误串。
#[tauri::command]
pub async fn create_fullmachine_snapshot(
    ctx: State<'_, AppContext>,
    name: Option<String>,
    note: Option<String>,
    include_logs: Option<bool>,
    stop_running: Option<bool>,
) -> Result<FullMachineSnapshotMeta, String> {
    let running = running_alive_software(&ctx.software.get_installed());
    if !running.is_empty() && stop_running != Some(true) {
        let names = running.iter().map(|s| s.name.clone()).collect();
        return Err(FullMachineError::SoftwareRunning(names).to_i18n_key());
    }
    if stop_running == Some(true) {
        err(stop_running_software(ctx.software.as_ref(), &ctx.sink, &running))?;
    }
    err(pack::create_snapshot(
        ctx.sink.as_ref(),
        opx_version(),
        name,
        note,
        include_logs.unwrap_or(false),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opx_core::models::software::InstallSource;

    fn installed(id: &str, name: &str, status: SoftwareStatus) -> InstalledSoftware {
        InstalledSoftware {
            id: id.into(),
            key: "custom".into(),
            version: "1.0".into(),
            name: name.into(),
            install_path: "apps/custom/1.0".into(),
            install_time: chrono::NaiveDate::from_ymd_opt(2024, 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap(),
            status,
            port: 0,
            config: serde_json::json!({}),
            is_custom: true,
            auto_start_on_app_start: false,
            startup_order: 0,
            source: InstallSource::Builtin {
                version: "1.0".into(),
            },
            pid: None,
            last_started_at: None,
            last_stopped_at: None,
            last_error: None,
            custom_start_command: None,
            icon: String::new(),
            category: None,
            depends_on: vec![],
            auto_restart: false,
        }
    }

    #[test]
    fn running_status_filter_only_matches_running_and_starting() {
        for st in [SoftwareStatus::Running, SoftwareStatus::Starting] {
            assert!(in_running_status(&installed("id", "n", st)));
        }
        for st in [
            SoftwareStatus::Stopped,
            SoftwareStatus::Stopping,
            SoftwareStatus::Error,
            SoftwareStatus::Unknown,
            SoftwareStatus::Initializing,
        ] {
            assert!(!in_running_status(&installed("id", "n", st)));
        }
    }

    /// 无 pid 的运行态记录不得进入运行列表——否则会误报 SoftwareRunning 或停服失败。
    #[test]
    fn no_pid_software_is_not_treated_as_running() {
        let list = vec![
            installed("a", "Nginx", SoftwareStatus::Running),
            installed("b", "MySQL", SoftwareStatus::Stopped),
        ];
        assert!(running_alive_software(&list).is_empty());
    }
}

/// 列出全部整机基线（manifest 损坏 → 空列表 + warn，非错误）。
#[tauri::command]
pub async fn list_fullmachine_snapshots() -> Result<Vec<FullMachineSnapshotMeta>, String> {
    Ok(manifest::read_manifest())
}

/// 上传整机基线到目的地（入队即返回，复用 5 后端分片/断点续传）。
#[tauri::command]
pub async fn upload_fullmachine_snapshot(
    snapshot_id: String,
    dest_ids: Vec<String>,
    svc: State<'_, Arc<TransferService>>,
) -> Result<Vec<TransferJob>, String> {
    // 跨进程不可信输入：命令层先校验 snapshot_id 形状（正则同 snapshot_id）
    if !is_snapshot_id_shape(&snapshot_id) {
        return Err(FullMachineError::SnapshotNotFound(snapshot_id).to_i18n_key());
    }
    err(upload::enqueue_upload(&svc, &snapshot_id, &dest_ids).await)
}

/// 删除整机基线（本地 zip + manifest 条目；已上传到远端的备份不受影响）。
#[tauri::command]
pub async fn delete_fullmachine_snapshot(
    snapshot_id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<(), String> {
    if !is_snapshot_id_shape(&snapshot_id) {
        return Err(FullMachineError::SnapshotNotFound(snapshot_id).to_i18n_key());
    }
    err(upload::delete_snapshot(&svc, &snapshot_id).await)
}

/// 下载并还原整机（长任务，后台执行，进度走事件，命令 await 完成）。
#[tauri::command]
pub async fn download_and_restore_fullmachine(
    dest_id: String,
    remote_key: String,
    allow_runtime_config: Option<bool>,
    svc: State<'_, Arc<TransferService>>,
) -> Result<FullMachineRestoreResult, String> {
    // 跨进程不可信输入：命令层先校验，core 边界再校验一次（§4.2）
    if let Err(e) = validate_remote_key(&remote_key) {
        return Err(from_transfer(&e).to_i18n_key());
    }
    // 省略视为 false：默认不覆盖运行时配置，只有弹窗确认后才放行。
    let allow_runtime_config = allow_runtime_config.unwrap_or(false);
    let mut result = err(restore::download_and_restore(
        &svc,
        &dest_id,
        &remote_key,
        opx_version(),
        allow_runtime_config,
    )
    .await)?;

    // core 落地成功 → 触发 web token 重生（写文件走 write_file_restricted，单一事实源）
    match opx_http::token::load_or_generate() {
        Ok(_) => result.web_token_regenerated = true,
        Err(e) => {
            tracing::error!(error = %e, "整机还原后 web token 重生失败");
            return Err(FullMachineError::Io(format!("web token regen: {e}")).to_i18n_key());
        }
    }
    Ok(result)
}

/// 读取整机定时配置（缺省 = enabled:false）。
#[tauri::command]
pub async fn get_fullmachine_schedule() -> Result<FullMachineSchedule, String> {
    err(schedule::load())
}

/// 保存整机定时配置（越界大声失败）。
#[tauri::command]
pub async fn set_fullmachine_schedule(
    schedule: FullMachineSchedule,
) -> Result<FullMachineSchedule, String> {
    err(schedule::save(&schedule))
}

/// snapshot_id 形状：^\d{8}_\d{6}(-\d+)?$（与 validate_remote_key 内 regex 一致）。
fn is_snapshot_id_shape(id: &str) -> bool {
    let head = match id.split_once('-') {
        Some((h, s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return false,
        None => id,
    };
    head.len() == 15
        && head.as_bytes()[8] == b'_'
        && head.bytes().enumerate().all(|(i, b)| b.is_ascii_digit() || i == 8)
}
