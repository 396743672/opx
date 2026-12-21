// 整机快照命令层：6 条命令统一从 @/utils/ipc 的 invoke 走（i18n 错误转译唯一入口）。
// 组件不直接 invoke；进度事件走 @/utils/transport 订阅（见 BackupSyncTab.vue）。
// Tauri 参数约定：Rust snake_case → JS camelCase（snapshotId / destIds / remoteKey）。
// 全部桌面独占（HTTP 通道 409 desktop_only），UI 侧统一 v-if="isDesktop" 门控。
import { invoke } from '@/utils/ipc'
import type { TransferJob } from '@/models/backupTransfer'
import type {
  FullMachineRestoreResult,
  FullMachineSchedule,
  FullMachineSnapshotMeta,
} from '@/models/fullmachine'

export function createFullMachineSnapshot(name?: string, note?: string, includeLogs?: boolean, stopRunning?: boolean): Promise<FullMachineSnapshotMeta> {
  return invoke<FullMachineSnapshotMeta>('create_fullmachine_snapshot', {
    name: name ?? null,
    note: note ?? null,
    // Tauri camelCase → Rust snake_case；布尔必须显式给值，避免 undefined 序列化成 null
    includeLogs: includeLogs ?? false,
    stopRunning: stopRunning ?? false,
  })
}

export function listFullMachineSnapshots(): Promise<FullMachineSnapshotMeta[]> {
  return invoke<FullMachineSnapshotMeta[]>('list_fullmachine_snapshots')
}

export function uploadFullMachineSnapshot(snapshotId: string, destIds: string[]): Promise<TransferJob[]> {
  return invoke<TransferJob[]>('upload_fullmachine_snapshot', { snapshotId, destIds })
}

export function deleteFullMachineSnapshot(snapshotId: string): Promise<void> {
  return invoke<void>('delete_fullmachine_snapshot', { snapshotId })
}

export function downloadAndRestoreFullMachine(destId: string, remoteKey: string, allowRuntimeConfig?: boolean): Promise<FullMachineRestoreResult> {
  return invoke<FullMachineRestoreResult>('download_and_restore_fullmachine', {
    destId,
    remoteKey,
    // Tauri camelCase → Rust snake_case；布尔必须显式给值，避免 undefined 序列化成 null
    allowRuntimeConfig: allowRuntimeConfig ?? false,
  })
}

export function getFullMachineSchedule(): Promise<FullMachineSchedule> {
  return invoke<FullMachineSchedule>('get_fullmachine_schedule')
}

export function setFullMachineSchedule(schedule: FullMachineSchedule): Promise<FullMachineSchedule> {
  return invoke<FullMachineSchedule>('set_fullmachine_schedule', { schedule })
}
