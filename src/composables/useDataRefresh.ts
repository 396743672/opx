import { onUnmounted } from 'vue'

/**
 * 整机还原成功后由 App.vue 派发的跨模块刷新信号。
 *
 * 为什么用 DOM CustomEvent：数据页面在 setup 期订阅、卸载即退订；
 * 还原发生在设置页，其余模块当时并未挂载，它们下次挂载时本来就会重读数据。
 * 只有「事件到达时恰好挂载着」的页面才需要收到这个信号，不需要 remount 路由。
 */
export const DATA_REFRESH_EVENT = 'opx:data-refresh'

export type DataRefreshHandler = () => void | Promise<void>

/**
 * 注册一个刷新订阅，返回退订函数。抽成纯函数便于直接测。
 *
 * 每个订阅者独立兜底：一个模块的 load 抛错或 Promise reject，
 * 不能让后面的订阅者收不到刷新（派发器不替任何订阅者背锅）。
 */
export function attachDataRefresh(handler: DataRefreshHandler): () => void {
  const onRefresh = () => {
    void Promise.resolve()
      .then(handler)
      .catch((err) => console.error('[opx:data-refresh] refresh failed:', err))
  }
  window.addEventListener(DATA_REFRESH_EVENT, onRefresh)
  return () => window.removeEventListener(DATA_REFRESH_EVENT, onRefresh)
}

/** 在组件 setup 期调用：挂载期间订阅，卸载自动退订。 */
export function onDataRefresh(handler: DataRefreshHandler): void {
  const detach = attachDataRefresh(handler)
  onUnmounted(detach)
}

/** 每次调用只派发一个事件；过滤条件由调用方（App.vue）负责。 */
export function dispatchDataRefresh(): void {
  window.dispatchEvent(new CustomEvent(DATA_REFRESH_EVENT))
}
