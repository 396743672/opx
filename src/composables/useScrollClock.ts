import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useSettingsStore } from '@/stores/settings'
import { chartLagMs, chartWindow, collectIntervalMs } from '@/utils/liveChart'
import { appBooting } from '@/composables/appBooting'

type ClockMode = 'fluid' | 'balanced' | 'pixel' | 'off'

/**
 * Continuous chart clock, ported from Argus `motion::Clock`.
 *
 * `end` is the timestamp at the chart's right edge. It advances one
 * millisecond per millisecond of wall time, but stays `lag` behind the newest
 * sample so a new reading slides in from the right instead of popping in.
 * rAF only decides when the value is painted; it never drives the timeline.
 */
export function useScrollClock() {
  const settingsStore = useSettingsStore()
  const end = ref(0)
  const intervalSetting = computed(() =>
    collectIntervalMs(settingsStore.settings?.monitor_collect_interval_ms),
  )
  const range = computed(() => chartWindow(settingsStore.settings?.monitor_history_window_secs))
  const spanMs = computed(() => range.value.spanMs)
  const windowLabel = computed(() => range.value.label)

  let source = 0
  let anchor = 0
  let latest = 0
  let frameId: number | null = null
  let lastPaint = 0
  let disposed = false
  // 后台标签页 / 最小化窗口不跑 rAF：Tauri 内置 webview 不会像浏览器标签页那样
  // 可靠地自动降频，常驻 rAF 会和白屏拖动争抢主线程。
  let hidden = typeof document !== 'undefined' && document.visibilityState === 'hidden'

  function mode(): ClockMode {
    const value = settingsStore.settings?.monitor_animation_mode ?? 'balanced'
    if (value === 'off') return 'off'
    if (value === 'power_saver') return 'pixel'
    if (value === 'balanced') return 'balanced'
    return 'fluid'
  }

  function refreshHz(): number {
    const value = settingsStore.settings?.monitor_chart_fps
    const requested = value === 'display' || value == null ? 60 : Number(value)
    const fps = Number.isFinite(requested) && requested > 0 ? requested : 60
    if (mode() === 'off') return 0
    if (mode() === 'pixel') return Math.min(15, fps)
    if (mode() === 'balanced') return Math.min(60, fps)
    return Math.min(120, fps)
  }

  function clockEnd(nowMs: number): number {
    if (!latest || !anchor) return 0
    if (mode() === 'off') return latest
    const lag = chartLagMs(intervalSetting.value)
    return Math.min(source + Math.max(0, nowMs - anchor), latest + lag) - lag
  }

  /**
   * 右沿时间戳只允许前进。
   *
   * `clockEnd` 在新采样到达时会比上一帧更小（`min(接收时刻, 最新+lag) - lag` 减去
   * lag 后落后于上一帧已被钳制到的 `latest`），直接发布就会让整条曲线每秒往回
   * 缩一下——观感就是“滑动一顿一顿、末端像被截断”。这里把倒退吃掉。
   */
  function publish(value: number) {
    if (value <= 0) return
    if (value > end.value) end.value = value
  }

  function schedule() {
    // 遮罩期、不可见、无数据都早返回，避免启动空转与后台常驻刷新。
    if (disposed || appBooting.value || hidden || frameId !== null || refreshHz() <= 0 || !latest)
      return
    frameId = window.requestAnimationFrame(tick)
  }

  function tick(nowMs: number) {
    frameId = null
    if (disposed) return
    const period = 1000 / refreshHz()
    if (nowMs - lastPaint >= period - 1) {
      lastPaint = nowMs
      publish(clockEnd(nowMs))
    }
    schedule()
  }

  /** Call once per newly arrived sample (timestamp in epoch milliseconds). */
  function accept(timestamp: number) {
    if (!Number.isFinite(timestamp) || timestamp <= 0) return
    if (source !== 0 && timestamp === latest) return
    // Argus: source is the wall-clock receipt time, while the sample
    // timestamp is only the cap (`latest`). Using the sample time here would
    // make `end` jump backwards by the IPC delivery delay on each arrival.
    source = Date.now()
    latest = timestamp
    anchor = performance.now()
    publish(clockEnd(anchor))
    lastPaint = anchor
    schedule()
  }

  watch(
    () => [
      settingsStore.settings?.monitor_animation_mode,
      settingsStore.settings?.monitor_chart_fps,
      settingsStore.settings?.monitor_collect_interval_ms,
    ],
    () => {
      if (refreshHz() <= 0) {
        if (frameId !== null) window.cancelAnimationFrame(frameId)
        frameId = null
      }
      publish(clockEnd(performance.now()))
      schedule()
    },
  )

  function onVisibilityChange() {
    hidden = document.visibilityState === 'hidden'
    if (hidden) {
      // 隐藏：取消在途帧，彻底停掉循环，而不是等浏览器偶然降频。
      if (frameId !== null) {
        window.cancelAnimationFrame(frameId)
        frameId = null
      }
      return
    }
    // 恢复可见：把右沿补到当前时刻后重新排帧（新采样到达时 accept 也会补一帧）。
    publish(clockEnd(performance.now()))
    schedule()
  }

  // 启动遮罩升降：盖上时取消在途帧，撤下时把右沿补到当前时刻并立即重新排帧。
  // sync 刷新确保遮罩解除当帧就续上时钟，不依赖调度器下一拍。
  watch(
    appBooting,
    (value) => {
      if (value) {
        if (frameId !== null) {
          window.cancelAnimationFrame(frameId)
          frameId = null
        }
        return
      }
      publish(clockEnd(performance.now()))
      schedule()
    },
    { flush: 'sync' },
  )

  // setup 阶段同步注册即可（组件 setup 一定同步执行）；不依赖 onMounted 的时机，
  // 既保证 mounted 前就收到可见性变化，也让 composable 脱离组件可被独立验证。
  if (typeof document !== 'undefined') {
    document.addEventListener('visibilitychange', onVisibilityChange)
  }

  onMounted(schedule)
  onUnmounted(() => {
    disposed = true
    if (typeof document !== 'undefined') {
      document.removeEventListener('visibilitychange', onVisibilityChange)
    }
    if (frameId !== null) {
      window.cancelAnimationFrame(frameId)
      frameId = null
    }
  })

  return { end, intervalSetting, spanMs, windowLabel, accept }
}
