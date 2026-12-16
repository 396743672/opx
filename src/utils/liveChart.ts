const WINDOWS = new Map([
  [60, { spanMs: 60_000, label: 'monitorWindow60s' }],
  [300, { spanMs: 300_000, label: 'monitorWindow5m' }],
  [900, { spanMs: 900_000, label: 'monitorWindow15m' }],
  [3600, { spanMs: 3_600_000, label: 'monitorWindow1h' }],
])

export function chartWindow(seconds?: number | null) {
  return WINDOWS.get(seconds ?? 60) ?? WINDOWS.get(60)!
}

export function collectIntervalMs(value?: number | null): number {
  return value != null && [250, 500, 1000, 2000, 5000].includes(value) ? value : 1000
}

export function chartLagMs(intervalMs: number): number {
  return 2 * intervalMs + 250
}

// Keep one sample beyond the two extra intervals drawn at the left edge.
export function historyWindowMs(seconds: number | null | undefined, intervalMs: number): number {
  return chartWindow(seconds).spanMs + chartLagMs(intervalMs) + 3 * intervalMs
}

type Sample = { sampled_at: number }
const MAX_LIVE_SAMPLES = 20_000 // 1 hour at 250 ms takes 14,401 points plus overscan.

export function appendChartSample<T extends Sample>(history: T[], point: T, cutoff: number): T[] {
  let end = history.length
  // Settings changes can replay the last sample. Keep timestamps strictly ordered.
  while (end && history[end - 1]!.sampled_at >= point.sampled_at) end--
  let start = Math.max(0, end + 1 - MAX_LIVE_SAMPLES)
  while (start < end && history[start]!.sampled_at < cutoff) start++
  const next = history.slice(start, end)
  next.push(point)
  return next
}

/** Last sample at or before the pointer time, or -1 in the empty part of a new chart. */
export function sampleIndexAt(points: Sample[], at: number): number {
  let lo = 0
  let hi = points.length
  while (lo < hi) {
    const mid = Math.floor((lo + hi) / 2)
    if (points[mid]!.sampled_at <= at) lo = mid + 1
    else hi = mid
  }
  return lo - 1
}

export function visibleSamples<T extends Sample>(points: T[], spanMs: number, intervalMs: number): T[] {
  if (!points.length) return []
  const cutoff = points[points.length - 1]!.sampled_at - spanMs - chartLagMs(intervalMs) - 2 * intervalMs
  const start = sampleIndexAt(points, cutoff)
  return start > 0 ? points.slice(start) : points
}

/** Process CPU usage counts each busy logical core as another 100%. */
export function cpuScaleMax(points: { cpu_usage: number }[]): number {
  let peak = 100
  for (const point of points) {
    if (Number.isFinite(point.cpu_usage)) peak = Math.max(peak, point.cpu_usage)
  }
  return Math.ceil(peak / 100) * 100
}

/**
 * 序列最大值（忽略 null / 非有限值）。
 *
 * 1 小时窗口 + 250ms 采样是 14,401 点，`Math.max(...values)` 会把上万个参数摊开到
 * 调用栈上（V8 有上限，超出即 RangeError: too many arguments），逐项比较才安全。
 */
export function maxValue(values: (number | null | undefined)[], fallback = 0): number {
  let peak = fallback
  for (const value of values) {
    if (value != null && Number.isFinite(value) && value > peak) peak = value
  }
  return peak
}

type Point = { x: number; y: number }

// Keep both extremes of each pixel column in time order. Hover still uses the raw samples.
export function compactChartPoints(points: Point[]): Point[] {
  if (points.length < 3 || points.length <= points[points.length - 1]!.x - points[0]!.x) return points
  const drawn = [points[0]!]
  const last = points.length - 1
  for (let i = 1; i < last;) {
    const column = Math.floor(points[i]!.x)
    let min = i
    let max = i
    do {
      if (points[i]!.y < points[min]!.y) min = i
      if (points[i]!.y > points[max]!.y) max = i
      i++
    } while (i < last && Math.floor(points[i]!.x) === column)
    drawn.push(points[Math.min(min, max)]!)
    if (min !== max) drawn.push(points[Math.max(min, max)]!)
  }
  drawn.push(points[last]!)
  return drawn
}
