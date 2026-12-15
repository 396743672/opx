import { computed, onMounted, onUnmounted } from 'vue'
import { storeToRefs } from 'pinia'
import { getTransport, listen, type UnlistenFn } from '@/utils/transport'
import { useSpringBootStore } from '@/modules/springboot-manager/stores/springboot'
import { useLifecycleStore } from '@/modules/software-manager/stores/lifecycle'
import { SoftwareStatus } from '@/models/software'
import { AppStatus } from '@/models/springboot'

/// 运行中的软件与应用：系统监控页与监控中心页共用。
/// 全局生命周期仓库负责软件事件与重连同步，页面挂载时补拉一次完整列表。
export function useRunningSoftware() {
  const sbStore = useSpringBootStore()
  const lifecycleStore = useLifecycleStore()

  const { installedSoftware } = storeToRefs(lifecycleStore)
  const runningApps = computed(() => sbStore.apps.filter((a) => a.status === AppStatus.Running))
  let unlistenSb: UnlistenFn | null = null
  // WS 重连补偿（D4）：重连后重拉应用列表（桌面模式恒不触发）
  let offResync: UnlistenFn | null = null
  let unmounted = false

  const runningSoftware = computed(() =>
    installedSoftware.value.flatMap((s) => {
      const st = lifecycleStore.getStatus(s.id)
      const status = st !== SoftwareStatus.Unknown ? st : s.status
      if (status !== SoftwareStatus.Running) return []
      return [{ ...s, status, pid: lifecycleStore.getPid(s.id, s.pid) }]
    })
  )

  function refreshApps() {
    return sbStore.fetchApps().catch((error) => console.error('Failed to refresh apps:', error))
  }

  onMounted(async () => {
    void lifecycleStore.refreshInstalled()
    offResync = getTransport().onResync(refreshApps)
    void refreshApps()
    const unlisten = await listen('springboot-status-changed', refreshApps)
    // 卸载发生在 await 期间时立即注销，否则监听器泄漏（两页共用后暴露面翻倍）
    if (unmounted) unlisten()
    else unlistenSb = unlisten
  })

  onUnmounted(() => {
    unmounted = true
    unlistenSb?.()
    offResync?.()
    offResync = null
  })

  return { installedSoftware, runningSoftware, runningApps }
}
