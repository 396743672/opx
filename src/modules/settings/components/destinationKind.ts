import type { DestinationKind } from '@/models/backupTransfer'

/** 目的地 kind → i18n key（值与原 BackupSyncTab.kindLabelKey 逐字一致，不新增 key）。
 *  两个消费者：BackupDestinationsTab（目的地行）与 FullmachineTab（复选行 chip）。 */
export function kindLabelKey(kind: DestinationKind): string {
  return `backupTransferKind${kind === 'local_dir' ? 'LocalDir' : kind === 'cloud_api' ? 'CloudApi' : kind.charAt(0).toUpperCase() + kind.slice(1)}`
}
