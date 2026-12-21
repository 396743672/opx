// 备份传输命令层：14 条命令统一从 @/utils/ipc 的 invoke 走（i18n 错误转译唯一入口）。
// 组件不直接 invoke；事件订阅走 @/utils/transport（见各组件）。
// Tauri 参数约定：Rust snake_case → JS camelCase（与现有 get_backup_schedule({ installedId }) 一致）。
import { invoke } from '@/utils/ipc'
import type {
  BackendKind,
  BaiduAuthPoll,
  BaiduDeviceCode,
  CredentialStatus,
  Destination,
  DownloadResult,
  ManualSnapshotMeta,
  RemoteBackupEntry,
  SnapshotMeta,
  TestResult,
  TransferHistoryPage,
  TransferJob,
  TransferPolicy,
  TransferRecord,
} from '@/models/backupTransfer'

export function listDestinations(): Promise<Destination[]> {
  return invoke<Destination[]>('list_backup_destinations')
}

export function saveDestination(dest: Destination): Promise<Destination> {
  return invoke<Destination>('save_backup_destination', { dest })
}

export function deleteDestination(id: string): Promise<void> {
  return invoke<void>('delete_backup_destination', { id })
}

export function testDestination(id: string): Promise<TestResult> {
  return invoke<TestResult>('test_backup_destination', { id })
}

export function setDestinationCredential(destId: string, secret: string): Promise<BackendKind> {
  return invoke<BackendKind>('set_destination_credential', { destId, secret })
}

export function getCredentialStatus(destId: string): Promise<CredentialStatus> {
  return invoke<CredentialStatus>('get_destination_credential_status', { destId })
}

export function uploadSnapshot(
  installedId: string,
  snapshotId: string,
  destIds: string[],
): Promise<TransferJob[]> {
  return invoke<TransferJob[]>('upload_snapshot', { installedId, snapshotId, destIds })
}

export function listTransferJobs(installedId?: string): Promise<TransferJob[]> {
  return invoke<TransferJob[]>('list_transfer_jobs', installedId ? { installedId } : undefined)
}

export function getTransferJob(jobId: string): Promise<TransferJob> {
  return invoke<TransferJob>('get_transfer_job', { jobId })
}

export function retryTransferJob(jobId: string): Promise<TransferJob> {
  return invoke<TransferJob>('retry_transfer_job', { jobId })
}

export function cancelTransferJob(jobId: string): Promise<void> {
  return invoke<void>('cancel_transfer_job', { jobId })
}

export function setAutoUpload(installedId: string, destIds: string[], enabled: boolean): Promise<void> {
  return invoke<void>('set_auto_upload', { installedId, destIds, enabled })
}

export function getTransferPolicy(): Promise<TransferPolicy> {
  return invoke<TransferPolicy>('get_transfer_policy')
}

export function setTransferPolicy(policy: TransferPolicy): Promise<TransferPolicy> {
  return invoke<TransferPolicy>('set_transfer_policy', { policy })
}

/** 百度网盘设备码授权：发起（保存 AppKey/SecretKey，返回用户码/验证链接） */
export function baiduAuthStart(destId: string, appKey: string, secretKey: string): Promise<BaiduDeviceCode> {
  return invoke<BaiduDeviceCode>('baidu_auth_start', { destId, appKey, secretKey })
}

/** 百度网盘设备码授权：轮询一次（ok 时 token 已写回后端凭据库） */
export function baiduAuthPoll(destId: string): Promise<BaiduAuthPoll> {
  return invoke<BaiduAuthPoll>('baidu_auth_poll', { destId })
}

/**
 * history 响应归一化：跨进程 JSON 是外部不可信边界，字段名以契约 items 为准，
 * 兼容后端历史实现可能用的 data/records（归一化只发生在此处，组件内信任类型）。
 */
export async function listTransferHistory(
  installedId: string,
  page: number,
  limit: number,
): Promise<TransferHistoryPage> {
  const raw = await invoke<unknown>('list_transfer_history', { installedId, page, limit })
  const obj = raw && typeof raw === 'object' ? (raw as Record<string, unknown>) : {}
  const rows = Array.isArray(obj.items) ? obj.items : Array.isArray(obj.data) ? obj.data : obj.records
  return {
    items: (Array.isArray(rows) ? rows : []) as TransferRecord[],
    total: typeof obj.total === 'number' ? obj.total : 0,
    page: typeof obj.page === 'number' ? obj.page : page,
    limit: typeof obj.limit === 'number' ? obj.limit : limit,
  }
}

// ---------------- 远程恢复三条新命令（04 Spec §3.1 / §5.2） ----------------
// 全部桌面独占（HTTP 通道 409 desktop_only）；invoke 仍走 @/utils/ipc 单一入口，
// 错误 i18n 由该入口统一转译；进度事件由组件走 @/utils/transport 订阅。

/** 列出远端备份（含日期分层目录里的旧备份）；key 对前端不透明。 */
export function listRemoteBackups(destId: string): Promise<RemoteBackupEntry[]> {
  return invoke<RemoteBackupEntry[]>('list_remote_backups', { destId })
}

/** 下载 + 校验 + 落地 + 重建 manifest；命令 await 完成，进度由事件驱动。 */
export function downloadRemoteBackup(
  destId: string,
  remoteKey: string,
  targetInstalledId: string,
): Promise<DownloadResult> {
  return invoke<DownloadResult>('download_remote_backup', { destId, remoteKey, targetInstalledId })
}

/** 旧备份（manifest_source=none）手动补录元数据；zip 须已由 download 落地。 */
export function importRemoteManifest(
  destId: string,
  remoteKey: string,
  targetInstalledId: string,
  manual: ManualSnapshotMeta,
): Promise<SnapshotMeta> {
  return invoke<SnapshotMeta>('import_remote_manifest', { destId, remoteKey, targetInstalledId, manual })
}
