import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useSettingsStore } from '@/stores/settings'
import { chartLagMs, chartWindow, collectIntervalMs } from '@/utils/liveChart'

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
    if (disposed || frameId !== null || refreshHz() <= 0) return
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

  onMounted(schedule)
  onUnmounted(() => {
    disposed = true
    if (frameId !== null) window.cancelAnimationFrame(frameId)
    frameId = null
  })

  return { end, intervalSetting, spanMs, windowLabel, accept }
}
