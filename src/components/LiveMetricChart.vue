<template>
  <div class="w-full">
    <div
      ref="container"
      class="chart-frame relative w-full cursor-crosshair overflow-hidden"
      :style="{ height: `${height}px` }"
      role="img"
      :aria-label="ariaLabel"
      @mousemove="onChartMove"
      @mouseleave="onChartLeave"
    >
      <svg
        v-if="viewportWidth > 0"
        class="pointer-events-none absolute inset-0 h-full w-full"
        :viewBox="`0 0 ${viewportWidth} ${height}`"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        <line
          v-for="y in gridYs"
          :key="y"
          x1="0"
          :y1="y"
          :x2="viewportWidth"
          :y2="y"
          class="chart-grid"
        />
        <line
          v-if="hover"
          class="chart-crosshair"
          :x1="hover.x"
          y1="0"
          :x2="hover.x"
          :y2="height"
        />
      </svg>
      <div
        v-if="curveWidth > 0"
        class="pointer-events-none absolute inset-y-0 left-0"
        :style="{
          width: `${curveWidth}px`,
          transform: `translate3d(${offsetX.toFixed(2)}px, 0, 0)`,
          willChange: 'transform',
        }"
      >
        <svg
          class="block h-full"
          :width="curveWidth"
          :height="height"
          :viewBox="`0 0 ${curveWidth} ${height}`"
          preserveAspectRatio="none"
          aria-hidden="true"
        >
          <path v-if="areaPath" :d="areaPath" class="chart-area" :style="{ fill: color }" />
          <path v-if="linePath" :d="linePath" class="chart-line" :style="{ stroke: color }" />
        </svg>
      </div>
      <template v-if="hover">
        <div
          class="chart-hover-dot"
          :style="{ left: hover.dotX, top: hover.dotY, background: color }"
        />
        <div class="chart-hover-tip" :style="hover.tipStyle">
          <div class="chart-hover-head">{{ hover.ageLabel }}</div>
          <div class="chart-hover-row">
            <i :style="{ background: color }" />
            <span>{{ hover.seriesLabel }}</span>
            <b>{{ hover.valueLabel }}</b>
          </div>
        </div>
      </template>
      <div
        v-if="!props.points?.length"
        class="absolute inset-0 flex items-center justify-center text-xs text-muted-foreground"
      >
        {{ $t('noData') }}
      </div>
      <div v-else class="absolute right-1 top-1 text-[10px] text-muted-foreground tnum">
        {{ latestValue.toFixed(0) }}%
      </div>
    </div>
    <div class="chart-axis"><span>{{ windowLabel }}</span><span>{{ $t('liveNow') }}</span></div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useScrollClock } from '@/composables/useScrollClock'
import type { ChartPoint } from '@/models/system'

const { t } = useI18n()

interface Props {
  points: ChartPoint[]
  metric: 'cpu' | 'memory'
  colorVar?: string
  height?: number
  max?: number
}

const props = withDefaults(defineProps<Props>(), {
  colorVar: '--color-chart-1',
  height: 160,
  max: 100,
})

const { end, intervalSetting, lagMs, spanMs, accept } = useScrollClock()
const container = ref<HTMLElement | null>(null)
const viewportWidth = ref(0)
let observer: ResizeObserver | null = null

const gridYs = computed(() => [1, 3, 5, 7].map((n) => (n * props.height) / 8))
const windowLabel = computed(() => `${Math.round(spanMs.value / 1000)}s`)
const color = computed(() => {
  if (typeof document === 'undefined') return '#3b82f6'
  return getComputedStyle(document.documentElement).getPropertyValue(props.colorVar).trim() || '#3b82f6'
})

function valueFor(point: ChartPoint): number {
  return Math.max(0, Math.min(props.max, props.metric === 'cpu' ? point.cpu_usage : point.memory_usage))
}

// The prop is typed as an array, but the store that feeds it can be undefined
// for a tick (store re-initialisation / HMR). Every runtime read goes through
// this boundary guard instead of trusting the type.
function safePoints(): ChartPoint[] {
  return Array.isArray(props.points) ? props.points : []
}

// Keep the raster (the SVG path) just wider than the visible window plus the
// clock's lag. Old samples outside that window never enter the path again.
const visiblePoints = computed<ChartPoint[]>(() => {
  const points = safePoints()
  if (!points.length) return []
  const latest = points[points.length - 1]!.sampled_at
  const cutoff = latest - spanMs.value - lagMs.value - 2 * intervalSetting.value
  let start = points.findIndex((point) => point.sampled_at >= cutoff)
  if (start < 0 || start > points.length - 2) start = Math.max(0, points.length - 2)
  return points.slice(start)
})

const geometryStart = computed(() => visiblePoints.value[0]?.sampled_at ?? 0)
const pxPerMs = computed(() => viewportWidth.value / spanMs.value)
const curveWidth = computed(() => {
  const points = visiblePoints.value
  if (!points.length || viewportWidth.value <= 0) return 0
  const last = points[points.length - 1]!.sampled_at
  return Math.max(
    viewportWidth.value,
    (last - geometryStart.value + intervalSetting.value) * pxPerMs.value,
  )
})

interface Point {
  x: number
  y: number
}

const clampY = (y: number) => Math.max(0, Math.min(props.height, y))

// 0% 与 100% 各留 10px 余量：否则低值进程/整机曲线会压在容器底边被裁掉，
// 看起来像整块空白。与性能工作台的曲线共用同一纵向映射。
const CHART_INSET = 10
function yFor(value: number): number {
  const ratio = Math.max(0, Math.min(props.max, value)) / props.max
  return CHART_INSET + (props.height - CHART_INSET * 2) * (1 - ratio)
}

const curvePoints = computed<Point[]>(() => {
  const points = visiblePoints.value
  const start = geometryStart.value
  const scale = pxPerMs.value
  return points.map((point) => ({
    x: (point.sampled_at - start) * scale,
    y: yFor(valueFor(point)),
  }))
})

// Fritsch–Carlson tangents: the interpolant never overshoots its samples.
function curveTangents(points: Point[]): number[] {
  const n = points.length
  if (n < 2) return []
  const spans: number[] = []
  const slopes: number[] = []
  for (let i = 0; i < n - 1; i++) {
    const dx = Math.max(1e-6, points[i + 1]!.x - points[i]!.x)
    spans.push(dx)
    slopes.push((points[i + 1]!.y - points[i]!.y) / dx)
  }
  const tangent = new Array<number>(n).fill(0)
  tangent[0] = slopes[0]!
  tangent[n - 1] = slopes[n - 2]!
  for (let i = 1; i < n - 1; i++) {
    const leftSlope = slopes[i - 1]!
    const rightSlope = slopes[i]!
    if (leftSlope * rightSlope > 0) {
      const left = 2 * spans[i]! + spans[i - 1]!
      const right = spans[i]! + 2 * spans[i - 1]!
      tangent[i] = (left + right) / (left / leftSlope + right / rightSlope)
    }
  }
  return tangent
}

// Rebuilt only when samples arrive (or the viewport is resized); the rAF loop
// never touches this string, it only moves the wrapper holding this SVG.
const linePath = computed(() => {
  const points = curvePoints.value
  if (!points.length) return ''
  if (points.length === 1) {
    const y = points[0]!.y.toFixed(2)
    return `M 0 ${y} L ${curveWidth.value.toFixed(2)} ${y}`
  }
  const tangent = curveTangents(points)
  let path = `M ${points[0]!.x.toFixed(2)} ${points[0]!.y.toFixed(2)}`
  for (let i = 0; i < points.length - 1; i++) {
    const a = points[i]!
    const b = points[i + 1]!
    const third = (b.x - a.x) / 3
    const c1y = clampY(a.y + tangent[i]! * third)
    const c2y = clampY(b.y - tangent[i + 1]! * third)
    path += ` C ${(a.x + third).toFixed(2)} ${c1y.toFixed(2)}, ${(b.x - third).toFixed(2)} ${c2y.toFixed(2)}, ${b.x.toFixed(2)} ${b.y.toFixed(2)}`
  }
  return path
})

const areaPath = computed(() => {
  if (!linePath.value) return ''
  return `${linePath.value} L ${curveWidth.value.toFixed(2)} ${props.height} L 0 ${props.height} Z`
})

const offsetX = computed(() => {
  if (!visiblePoints.value.length || end.value <= 0) return 0
  return -(end.value - spanMs.value - geometryStart.value) * pxPerMs.value
})

const latestValue = computed(() => {
  const points = safePoints()
  return points.length ? valueFor(points[points.length - 1]!) : 0
})

const ariaLabel = computed(() => `${t(props.metric === 'cpu' ? 'cpuUsage' : 'memoryUsage')}: ${latestValue.value.toFixed(0)}%`)

watch(
  () => props.points,
  (points) => {
    if (!Array.isArray(points)) return
    const last = points[points.length - 1]
    if (last) accept(last.sampled_at)
  },
  { deep: true },
)

// Hover is resolved from the pointer's CSS x against the same continuous time
// axis as the curve, then re-resolved on every clock tick so the readout rides
// the moving line instead of drifting away from it.
const pointerX = ref<number | null>(null)

/** 在 at 时刻线性插值读数：光标不动、曲线在动时读数连续变化，不会在相邻采样之间跳 */
function valueAt(points: ChartPoint[], at: number): number | null {
  let lo = -1
  for (let i = 0; i < points.length; i++) {
    if ((points[i]!.sampled_at ?? 0) <= at) lo = i
    else break
  }
  const a = lo >= 0 ? valueFor(points[lo]!) : null
  const b = lo + 1 < points.length ? valueFor(points[lo + 1]!) : null
  if (a != null && b != null) {
    const t0 = points[lo]!.sampled_at ?? 0
    const t1 = points[lo + 1]!.sampled_at ?? 0
    const ratio = t1 > t0 ? Math.max(0, Math.min(1, (at - t0) / (t1 - t0))) : 0
    return a + (b - a) * ratio
  }
  return a ?? b
}

const hover = computed(() => {
  const x = pointerX.value
  const points = safePoints()
  if (x === null || !points.length) return null
  // 十字线和圆点都锁在指针 x 上；只有读数随时间变化，指针不动点就不会“飞”。
  const pointer = Math.max(0, Math.min(viewportWidth.value, x))
  const at = end.value - spanMs.value + pointer / pxPerMs.value
  const value = valueAt(points, at)
  if (value == null) return null
  const dotY = yFor(value)
  const age = Math.max(0, Math.round((Date.now() - at) / 1000))
  const flip = pointer > viewportWidth.value / 2
  return {
    x: pointer,
    dotX: `${pointer.toFixed(2)}px`,
    dotY: `${dotY.toFixed(2)}px`,
    ageLabel: age === 0 ? t('latestSample') : t('secondsAgo', { n: age }),
    seriesLabel: t(props.metric === 'cpu' ? 'cpuUsage' : 'memoryUsage'),
    valueLabel: `${value.toFixed(0)}%`,
    tipStyle: flip
      ? { right: `calc(${(viewportWidth.value - pointer).toFixed(2)}px + 12px)` }
      : { left: `calc(${pointer.toFixed(2)}px + 12px)` },
  }
})

function onChartMove(event: MouseEvent) {
  const element = container.value
  if (!element) return
  const rect = element.getBoundingClientRect()
  if (!rect.width) return
  pointerX.value = Math.max(0, Math.min(rect.width, event.clientX - rect.left))
}

function onChartLeave() {
  pointerX.value = null
}

onMounted(() => {
  const element = container.value
  if (element) {
    viewportWidth.value = Math.max(1, element.clientWidth)
    observer = new ResizeObserver((entries) => {
      const entry = entries[0]
      if (entry) viewportWidth.value = Math.max(1, entry.contentRect.width)
    })
    observer.observe(element)
  }
  const points = safePoints()
  const last = points[points.length - 1]
  if (last) accept(last.sampled_at)
})

onUnmounted(() => {
  observer?.disconnect()
  observer = null
})
</script>

<style scoped>
.chart-frame {
  border: 1px solid var(--color-border);
  border-radius: 6px;
  background: color-mix(in srgb, var(--color-muted) 20%, var(--color-card));
}
.chart-axis {
  display: flex;
  justify-content: space-between;
  margin-top: 2px;
  color: var(--color-muted-foreground);
  font-size: 10px;
}
.chart-grid {
  stroke: var(--color-border);
  stroke-width: 1;
  vector-effect: non-scaling-stroke;
}
.chart-line {
  fill: none;
  stroke-width: 2.4;
  vector-effect: non-scaling-stroke;
  stroke-linecap: round;
  stroke-linejoin: round;
}
.chart-area {
  opacity: 0.09;
}
.chart-crosshair {
  stroke: color-mix(in srgb, var(--color-foreground) 30%, transparent);
  stroke-width: 1;
  vector-effect: non-scaling-stroke;
  pointer-events: none;
}
.chart-hover-dot {
  position: absolute;
  width: 9px;
  height: 9px;
  border: 2px solid var(--color-card);
  border-radius: 50%;
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--color-foreground) 15%, transparent);
  transform: translate(-50%, -50%);
  pointer-events: none;
}
.chart-hover-tip {
  position: absolute;
  top: 8px;
  z-index: 2;
  min-width: 130px;
  padding: 7px 9px;
  border: 1px solid var(--color-border);
  border-radius: 7px;
  background: var(--color-card);
  box-shadow: 0 4px 12px color-mix(in srgb, var(--color-foreground) 8%, transparent);
  font-size: 11px;
  pointer-events: none;
}
.chart-hover-head {
  color: var(--color-muted-foreground);
}
.chart-hover-row {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-top: 4px;
  font-size: 12px;
}
.chart-hover-row i {
  width: 10px;
  height: 2px;
  flex: none;
}
.chart-hover-row span {
  color: var(--color-muted-foreground);
}
.chart-hover-row b {
  margin-left: auto;
  padding-left: 8px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}
</style>
