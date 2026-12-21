//! 整机快照命令薄壳（§4.1：4 条主命令 + 2 条定时辅助命令，桌面独占）。
//!
//! 只做参数校验 + 调 core + 错误转 i18n:key，不含业务逻辑（§2.1）。
//! 全部 `pub async fn`，返回 `Result<T, String>`；错误串 `i18n:fullmachine<Xxx>`。
//! web token 重生在此层完成（core 不依赖 opx-http），单一事实源保留在 opx-http。

use std::sync::Arc;
use tauri::State;

use opx_core::services::backup_transfer::model::{validate_remote_key, TransferJob};
use opx_core::services::backup_transfer::TransferService;
use opx_core::services::fullmachine::error::{from_transfer, FullMachineError};
use opx_core::services::fullmachine::model::{
    FullMachineRestoreResult, FullMachineSchedule, FullMachineSnapshotMeta,
};
use opx_core::services::fullmachine::{manifest, pack, restore, schedule, upload};
use opx_http::AppContext;

fn err<T>(r: Result<T, FullMachineError>) -> Result<T, String> {
    r.map_err(|e| e.to_i18n_key())
}

/// 生成端 OPX 版本（与 tauri.conf.json / Cargo.toml 的 0.5.12 对齐）。
fn opx_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// 创建整机基线（名/备注可选；长任务，进度走事件，命令 await 完成）。
#[tauri::command]
pub async fn create_fullmachine_snapshot(
    ctx: State<'_, AppContext>,
    name: Option<String>,
    note: Option<String>,
) -> Result<FullMachineSnapshotMeta, String> {
    err(pack::create_snapshot(ctx.sink.as_ref(), opx_version(), name, note))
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
    svc: State<'_, Arc<TransferService>>,
) -> Result<FullMachineRestoreResult, String> {
    // 跨进程不可信输入：命令层先校验，core 边界再校验一次（§4.2）
    if let Err(e) = validate_remote_key(&remote_key) {
        return Err(from_transfer(&e).to_i18n_key());
    }
    let mut result = err(restore::download_and_restore(&svc, &dest_id, &remote_key, opx_version()).await)?;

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
