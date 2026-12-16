import { computed, onMounted, onUnmounted } from 'vue'
import { storeToRefs } from 'pinia'
import { getTransport, listen, type UnlistenFn } from '@/utils/transport'
import { useSpringBootStore } from '@/modules/springboot-manager/stores/springboot'
import { useLifecycleStore } from '@/modules/software-manager/stores/lifecycle'
import { SoftwareStatus } from '@/models/software'
import { AppStatus } from '@/models/springboot'

/** `attachRunningSoftware` 的依赖注入点：生产不传（走 transport），测试可注入。 */
export interface RunningSoftwareAttachDeps {
  /** 重新拉取 Spring Boot 应用列表 */
  refreshApps: () => unknown
  /** 重连补偿注册；默认 `getTransport().onResync` */
  onResync?: (handler: () => unknown) => UnlistenFn
  /** 事件监听注册；默认 `listen` */
  listen?: (event: string, handler: () => unknown) => Promise<UnlistenFn>
}

/**
 * 注册「运行中的软件/应用」依赖的外部监听（WS 重连补偿 + `springboot-status-changed`），
 * 返回注销函数 `detach()`。
 *
 * 抽成纯函数是为了能直接测（SSR 不跑 onMounted/onUnmounted）。这里要处理的关键竞态：
 * `listen` 是异步的，卸载可能发生在它 resolve 之前——此时 detach 已经调用过，
 * 等 listen 回来必须立刻注销，否则监听器泄漏（两个页面共用后暴露面翻倍）。
 */
export function attachRunningSoftware(deps: RunningSoftwareAttachDeps): () => void {
  const { refreshApps } = deps
  const onResync = deps.onResync ?? ((handler: () => unknown) => getTransport().onResync(handler))
  const listenEvent =
    deps.listen ?? ((event: string, handler: () => unknown) => listen(event, handler))
  const onEvent = () => {
    refreshApps()
  }
  let detached = false
  let unlisten: UnlistenFn | null = null
  const offResync = onResync(onEvent)
  void listenEvent('springboot-status-changed', onEvent).then(
    (off) => {
      // 卸载发生在 await listen 期间：立即注销，避免泄漏
      if (detached) off()
      else unlisten = off
    },
    (error) => console.error('Failed to listen for springboot status:', error),
  )
  return () => {
    if (detached) return
    detached = true
    offResync()
    unlisten?.()
    unlisten = null
  }
}

/// 运行中的软件与应用：系统监控页与监控中心页共用。
/// 全局生命周期仓库负责软件事件与重连同步，页面挂载时补拉一次完整列表。
export function useRunningSoftware() {
  const sbStore = useSpringBootStore()
  const lifecycleStore = useLifecycleStore()

  const { installedSoftware } = storeToRefs(lifecycleStore)
  const runningApps = computed(() => sbStore.apps.filter((a) => a.status === AppStatus.Running))
  let detachListeners: (() => void) | null = null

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

  onMounted(() => {
    void lifecycleStore.refreshInstalled()
    detachListeners = attachRunningSoftware({ refreshApps })
    void refreshApps()
  })

  onUnmounted(() => {
    detachListeners?.()
    detachListeners = null
  })

  return { installedSoftware, runningSoftware, runningApps }
}
