//! 备份远程传输命令薄壳（§7 契约：15 个函数 / 14 行命令表）。
//!
//! 只做参数校验 + 调 core + 错误转 i18n:key，不含业务逻辑（§2.1）。
//! 全部 `pub async fn`，返回 `Result<T, String>`；错误串 `i18n:backupTransfer<Xxx>`。

use std::sync::Arc;
use tauri::State;

use opx_core::models::software::SnapshotMeta;
use opx_core::services::backup_transfer::model::{
    validate_remote_key, BaiduAuthPoll, BaiduDeviceCode, CredentialStatus, Destination,
    DownloadResult, ManualSnapshotMeta, Page, RemoteBackupEntry, TestResult, TransferJob,
    TransferPolicy, TransferRecord,
};
use opx_core::services::backup_transfer::{TransferError, TransferService};

fn err<T>(r: Result<T, TransferError>) -> Result<T, String> {
    r.map_err(|e| e.to_i18n_key())
}

#[tauri::command]
pub async fn list_backup_destinations(
    svc: State<'_, Arc<TransferService>>,
) -> Result<Vec<Destination>, String> {
    Ok(svc.list_destinations().await)
}

#[tauri::command]
pub async fn save_backup_destination(
    dest: Destination,
    svc: State<'_, Arc<TransferService>>,
) -> Result<Destination, String> {
    err(svc.save_destination(dest).await)
}

#[tauri::command]
pub async fn delete_backup_destination(
    id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<(), String> {
    err(svc.delete_destination(&id).await)
}

#[tauri::command]
pub async fn test_backup_destination(
    id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<TestResult, String> {
    err(svc.test_destination(&id).await)
}

#[tauri::command]
pub async fn set_destination_credential(
    dest_id: String,
    secret: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<opx_core::services::backup_transfer::model::BackendKind, String> {
    err(svc.set_credential(&dest_id, &secret))
}

#[tauri::command]
pub async fn get_destination_credential_status(
    dest_id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<CredentialStatus, String> {
    err(svc.credential_status(&dest_id))
}

#[tauri::command]
pub async fn upload_snapshot(
    installed_id: String,
    snapshot_id: String,
    dest_ids: Vec<String>,
    svc: State<'_, Arc<TransferService>>,
) -> Result<Vec<TransferJob>, String> {
    err(svc.enqueue(&installed_id, &snapshot_id, &dest_ids).await)
}

#[tauri::command]
pub async fn list_transfer_jobs(
    installed_id: Option<String>,
    svc: State<'_, Arc<TransferService>>,
) -> Result<Vec<TransferJob>, String> {
    Ok(svc.list_jobs(installed_id.as_deref()).await)
}

#[tauri::command]
pub async fn get_transfer_job(
    job_id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<TransferJob, String> {
    err(svc.get_job(&job_id).await)
}

#[tauri::command]
pub async fn retry_transfer_job(
    job_id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<TransferJob, String> {
    err(svc.retry_job(&job_id).await)
}

#[tauri::command]
pub async fn cancel_transfer_job(
    job_id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<(), String> {
    err(svc.cancel_job(&job_id).await)
}

#[tauri::command]
pub async fn list_transfer_history(
    installed_id: String,
    page: usize,
    limit: usize,
    svc: State<'_, Arc<TransferService>>,
) -> Result<Page<TransferRecord>, String> {
    err(svc.list_history(&installed_id, page, limit).await)
}

#[tauri::command]
pub async fn set_auto_upload(
    installed_id: String,
    dest_ids: Vec<String>,
    enabled: bool,
    svc: State<'_, Arc<TransferService>>,
) -> Result<(), String> {
    err(svc.set_auto_upload(&installed_id, &dest_ids, enabled).await)
}

#[tauri::command]
pub async fn get_transfer_policy(
    svc: State<'_, Arc<TransferService>>,
) -> Result<TransferPolicy, String> {
    Ok(svc.policy())
}

#[tauri::command]
pub async fn set_transfer_policy(
    policy: TransferPolicy,
    svc: State<'_, Arc<TransferService>>,
) -> Result<TransferPolicy, String> {
    err(svc.set_policy(policy))
}

/// 百度网盘设备码授权：发起（存 AppKey/SecretKey，返回 user_code/验证链接）。
#[tauri::command]
pub async fn baidu_auth_start(
    dest_id: String,
    app_key: String,
    secret_key: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<BaiduDeviceCode, String> {
    err(svc.baidu_auth_start(&dest_id, &app_key, &secret_key).await)
}

/// 百度网盘设备码授权：轮询一次（成功时写回 token）。
#[tauri::command]
pub async fn baidu_auth_poll(
    dest_id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<BaiduAuthPoll, String> {
    err(svc.baidu_auth_poll(&dest_id).await)
}

// ---------------- 远程恢复（04-remote-restore-spec §3，桌面独占） ----------------

#[tauri::command]
pub async fn list_remote_backups(
    dest_id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<Vec<RemoteBackupEntry>, String> {
    err(svc.list_remote_backups(&dest_id).await)
}

#[tauri::command]
pub async fn download_remote_backup(
    dest_id: String,
    remote_key: String,
    target_installed_id: String,
    svc: State<'_, Arc<TransferService>>,
) -> Result<DownloadResult, String> {
    // 跨进程不可信输入：命令层先校验，core 边界再校验一次（§6.1）
    if let Err(e) = validate_remote_key(&remote_key) {
        return Err(e.to_i18n_key());
    }
    err(svc
        .download_remote_backup(&dest_id, &remote_key, &target_installed_id)
        .await)
}

#[tauri::command]
pub async fn import_remote_manifest(
    dest_id: String,
    remote_key: String,
    target_installed_id: String,
    manual: ManualSnapshotMeta,
    svc: State<'_, Arc<TransferService>>,
) -> Result<SnapshotMeta, String> {
    if let Err(e) = validate_remote_key(&remote_key) {
        return Err(e.to_i18n_key());
    }
    err(svc
        .import_remote_manifest(&dest_id, &remote_key, &target_installed_id, manual)
        .await)
}
