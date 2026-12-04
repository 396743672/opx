import { defineStore } from 'pinia'
import { ref, computed, watch } from 'vue'
import { invoke } from '@/utils/ipc'
import type { ProcessSample } from '@/models/process'
import type { NetworkInterfaceInfo, ChartPoint, SystemInfo } from '@/models/system'
import { useSettingsStore } from '@/stores/settings'

const DEFAULT_COLLECT_INTERVAL_MS = 1000
const DEFAULT_BACKGROUND_INTERVAL_MS = 5000
const MAX_LIVE_SAMPLES = 20_000

type NetworkCounters = {
  sent: number
  recv: number
  timestamp: number
  interfaces: Record<string, Pick<NetworkInterfaceInfo, 'bytes_sent' | 'bytes_recv'>>
}

type NetworkRate = { sent: number; recv: number }

function normalizeSystemInfo(raw: SystemInfo): SystemInfo {
  return {
    ...raw,
    sampled_at: raw.sampled_at || Date.now(),
    gpus: raw.gpus ?? [],
    gpu_availability: raw.gpu_availability ?? {
      state: 'unavailable',
      reason: 'GPU telemetry is unavailable',
    },
    availability: raw.availability ?? { state: 'available' },
    network: {
      ...raw.network,
      interfaces: raw.network?.interfaces ?? [],
      availability: raw.network?.availability ?? { state: 'available' },
    },
    disks: (raw.disks ?? []).map((disk) => ({
      ...disk,
      id: disk.id || `disk:${disk.mount_point}`,
      name: disk.name ?? '',
      file_system: disk.file_system ?? '',
      availability: disk.availability ?? { state: 'available' },
      read_bytes_per_sec: disk.read_bytes_per_sec ?? null,
      write_bytes_per_sec: disk.write_bytes_per_sec ?? null,
      io_availability: disk.io_availability ?? {
        state: 'unavailable',
        reason: 'Disk I/O telemetry is unavailable',
      },
    })),
  }
}

function positiveCounterDelta(previous: number, current: number, elapsedMs: number): number | null {
  if (!Number.isFinite(elapsedMs) || elapsedMs <= 0 || current < previous) return null
  return ((current - previous) * 1000) / elapsedMs
}

export const useSystemStore = defineStore('system', () => {
  const settingsStore = useSettingsStore()
  const systemInfo = ref<SystemInfo | null>(null)
  const liveHistory = ref<SystemInfo[]>([])
  const loading = ref(false)
  const lastUpdated = ref<number>(0)
  const memTotal = ref(0)
  const netSentRate = ref(0)
  const netRecvRate = ref(0)
  const networkRates = ref<Record<string, NetworkRate>>({})
  const processSamples = ref<Record<string, ProcessSample>>({})
  /** 单进程运行期内存环形缓存（键为 pid 字符串）；不落盘，仅覆盖当前历史窗口 */
  const processHistory = ref<Record<string, ChartPoint[]>>({})

  const registeredProcessPids = new Set<number>()
  let previousNetwork: NetworkCounters | null = null
  let timer: number | null = null
  let running = false
  let inFlight: Promise<void> | null = null

  const cpuUsage = computed(() => systemInfo.value?.cpu_usage ?? 0)
  const memoryUsage = computed(() => systemInfo.value?.memory_usage ?? 0)
  const diskUsage = computed(() => {
    const disks = systemInfo.value?.disks
    if (!disks || disks.length === 0) return 0
    return disks.reduce((sum, disk) => sum + disk.usage, 0) / disks.length
  })

  function foregroundInterval(): number {
    const configured = settingsStore.settings?.monitor_collect_interval_ms
    return [250, 500, 1000, 2000, 5000].includes(configured ?? -1)
      ? configured as number
      : DEFAULT_COLLECT_INTERVAL_MS
  }

  function effectiveInterval(): number {
    const hidden = typeof document !== 'undefined' && document.visibilityState === 'hidden'
    const reduce = settingsStore.settings?.monitor_reduce_when_hidden ?? true
    if (!hidden || !reduce) return foregroundInterval()
    const configured = settingsStore.settings?.monitor_background_interval_ms
    return [1000, 2000, 5000, 10000, 30000].includes(configured ?? -1)
      ? configured as number
      : DEFAULT_BACKGROUND_INTERVAL_MS
  }

  // A live chart shows a fixed window of CHART_SAMPLES samples; its right
  // edge lags the wall clock by (2 intervals + 250 ms), and the raster keeps
  // two extra samples of overscan beyond the left edge. History must cover all
  // of it, otherwise the left edge periodically walks past the oldest sample
  // and the curve blinks in and out there — the "falling back" effect.
  // These mirror useScrollClock.ts so the store and the chart agree.
  const CHART_SAMPLES = 60
  const CHART_LAG_INTERVALS = 2
  const CHART_LAG_SLACK_MS = 250
  const CHART_OVERSCAN_INTERVALS = 3

  function chartWindowMs(intervalMs: number): number {
    return intervalMs * (CHART_SAMPLES - 1 + CHART_LAG_INTERVALS + CHART_OVERSCAN_INTERVALS)
      + CHART_LAG_SLACK_MS
  }

  function historyWindowMs(): number {
    const seconds = settingsStore.settings?.monitor_history_window_secs
    const configured = ([60, 300, 900, 3600] as number[]).includes(seconds ?? -1)
      ? (seconds as number) * 1000
      : 60_000
    // Use the foreground interval: the chart's span never changes when the
    // window is hidden, so widening history here would only make the cutoff
    // jump around on every visibility change.
    return Math.max(configured, chartWindowMs(foregroundInterval()))
  }

  function recordLiveSample(info: SystemInfo) {
    const cutoff = info.sampled_at - historyWindowMs()
    const next = [...liveHistory.value, info].filter((sample) => sample.sampled_at >= cutoff)
    if (next.length > MAX_LIVE_SAMPLES) next.splice(0, next.length - MAX_LIVE_SAMPLES)
    liveHistory.value = next
  }

  function updateNetworkRates(info: SystemInfo) {
    const timestamp = info.sampled_at || Date.now()
    const interfaces = info.network?.interfaces ?? []
    const nextRates: Record<string, NetworkRate> = {}

    if (previousNetwork) {
      const elapsedMs = timestamp - previousNetwork.timestamp
      if (interfaces.length > 0 || Object.keys(previousNetwork.interfaces).length > 0) {
        for (const current of interfaces) {
          const previous = previousNetwork.interfaces[current.id]
          if (!previous) continue
          const sent = positiveCounterDelta(previous.bytes_sent, current.bytes_sent, elapsedMs)
          const recv = positiveCounterDelta(previous.bytes_recv, current.bytes_recv, elapsedMs)
          if (sent !== null || recv !== null) {
            nextRates[current.id] = { sent: sent ?? 0, recv: recv ?? 0 }
          }
        }
      } else {
        const sent = positiveCounterDelta(previousNetwork.sent, info.network.bytes_sent, elapsedMs)
        const recv = positiveCounterDelta(previousNetwork.recv, info.network.bytes_recv, elapsedMs)
        netSentRate.value = sent ?? 0
        netRecvRate.value = recv ?? 0
      }
    }

    if (interfaces.length > 0 || Object.keys(nextRates).length > 0) {
      netSentRate.value = Object.values(nextRates).reduce((sum, rate) => sum + rate.sent, 0)
      netRecvRate.value = Object.values(nextRates).reduce((sum, rate) => sum + rate.recv, 0)
    }
    networkRates.value = nextRates
    previousNetwork = {
      sent: info.network.bytes_sent,
      recv: info.network.bytes_recv,
      timestamp,
      interfaces: Object.fromEntries(
        interfaces.map((item) => [item.id, { bytes_sent: item.bytes_sent, bytes_recv: item.bytes_recv }]),
      ),
    }
  }

  async function sampleProcesses(pids: number[]): Promise<ProcessSample[]> {
    if (pids.length === 0) return []
    try {
      const samples = await invoke<ProcessSample[]>('sample_process_resources', { pids })
      const next = { ...processSamples.value }
      const at = Date.now()
      const cutoff = at - historyWindowMs()
      const history = { ...processHistory.value }
      const total = memTotal.value
      for (const sample of samples) {
        const key = String(sample.pid)
        next[key] = sample
        const point: ChartPoint = {
          sampled_at: at,
          cpu_usage: sample.cpu_usage,
          memory_usage: total > 0 ? (sample.mem_bytes / total) * 100 : 0,
        }
        history[key] = [...(history[key] ?? []), point].filter((item) => item.sampled_at >= cutoff)
      }
      processSamples.value = next
      processHistory.value = history
      return samples
    } catch (error) {
      console.error('process sample failed:', error)
      return []
    }
  }

  function setProcessPids(pids: number[]) {
    const valid = pids.filter((pid) => Number.isInteger(pid) && pid > 0)
    // 采样每秒触发一次，PID 集合未变时直接返回，避免滚动缓存被反复换引用
    if (
      valid.length === registeredProcessPids.size &&
      valid.every((pid) => registeredProcessPids.has(pid))
    ) {
      return
    }
    registeredProcessPids.clear()
    const kept = new Set<string>()
    for (const pid of valid) {
      registeredProcessPids.add(pid)
      kept.add(String(pid))
    }
    const history: Record<string, ChartPoint[]> = {}
    for (const [key, points] of Object.entries(processHistory.value)) {
      if (kept.has(key)) history[key] = points
    }
    processHistory.value = history
  }

  async function fetchAll(): Promise<void> {
    if (inFlight) return inFlight
    const request = (async () => {
      loading.value = true
      try {
        const raw = await invoke<SystemInfo>('system_info')
        const info = normalizeSystemInfo(raw)
        systemInfo.value = info
        if (info.memory_total > 0) memTotal.value = info.memory_total
        updateNetworkRates(info)
        recordLiveSample(info)
        lastUpdated.value = info.sampled_at || Date.now()

        const pids = [...registeredProcessPids]
        if (pids.length > 0) await sampleProcesses(pids)
      } catch (error) {
        // Keep the last valid snapshot on transport/permission failures; the
        // UI can continue to show the last-update timestamp instead of zeros.
        console.error('system sample failed:', error)
      } finally {
        loading.value = false
      }
    })()
    const tracked = request.finally(() => {
      if (inFlight === tracked) inFlight = null
    })
    inFlight = tracked
    return tracked
  }

  function scheduleNext() {
    if (!running) return
    if (timer !== null) window.clearTimeout(timer)
    timer = window.setTimeout(async () => {
      timer = null
      await fetchAll()
      scheduleNext()
    }, effectiveInterval())
  }

  function onVisibilityChange() {
    if (running) scheduleNext()
  }

  function startPolling() {
    if (running) return
    running = true
    document.addEventListener('visibilitychange', onVisibilityChange)
    void fetchAll().finally(scheduleNext)
  }

  function stopPolling() {
    running = false
    if (timer !== null) {
      window.clearTimeout(timer)
      timer = null
    }
    document.removeEventListener('visibilitychange', onVisibilityChange)
  }

  watch(
    () => [
      settingsStore.settings?.monitor_collect_interval_ms,
      settingsStore.settings?.monitor_background_interval_ms,
      settingsStore.settings?.monitor_reduce_when_hidden,
      settingsStore.settings?.monitor_history_window_secs,
    ],
    () => {
      if (running) scheduleNext()
      if (systemInfo.value) recordLiveSample(systemInfo.value)
    },
  )

  return {
    systemInfo,
    liveHistory,
    loading,
    lastUpdated,
    netSentRate,
    netRecvRate,
    networkRates,
    processSamples,
    processHistory,
    cpuUsage,
    memoryUsage,
    diskUsage,
    memTotal,
    fetchAll,
    startPolling,
    stopPolling,
    sampleProcesses,
    setProcessPids,
  }
})
