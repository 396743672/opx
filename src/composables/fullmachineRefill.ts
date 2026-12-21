// needs_refill 完成横幅的模块级单例状态（照搬 useConfirm / useToast 的写法）。
// 为什么单例：SettingsPage.vue 用 v-if 挂 BackupSyncTab，切 tab 整块卸载；横幅若画在
// BackupSyncTab 内，用户跳去 monitor/dns 填字段时横幅就消失了（01-spec §7.3 / 02-ui-design §1.2）。
// 宿主在 SettingsPage 根节点、CategoryTabs 之上，状态由本 composable 持有，不随列表刷新清空。
import { ref } from 'vue'
import type { FullMachineRestoreResult } from '@/models/fullmachine'

const result = ref<FullMachineRestoreResult | null>(null)
const visible = ref(false)

/** 命令返回 FullMachineRestoreResult 后写入（事件仅终态信号，不作为数据源）。 */
export function showFullmachineRefill(res: FullMachineRestoreResult) {
  result.value = res
  visible.value = true
}

/** 用户手动关闭；再次还原会重新出现。 */
export function dismissFullmachineRefill() {
  visible.value = false
}

export function clearFullmachineRefill() {
  visible.value = false
  result.value = null
}

export function useFullmachineRefill() {
  return { result, visible, show: showFullmachineRefill, dismiss: dismissFullmachineRefill, clear: clearFullmachineRefill }
}
