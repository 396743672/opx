<template>
  <div
    class="relative w-full overflow-hidden"
    :style="{ height: `${height}px` }"
    role="img"
    :aria-label="ariaLabel"
  >
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" class="h-full w-full" aria-hidden="true">
      <line v-for="y in gridLines" :key="y" x1="0" :y1="y" x2="100" :y2="y" class="chart-grid" />
      <path v-if="areaPath" :d="areaPath" class="chart-area" :style="{ fill: color }" />
      <path v-if="linePath" :d="linePath" class="chart-line" :style="{ stroke: color }" />
    </svg>
    <div v-if="!props.points.length" class="absolute inset-0 flex items-center justify-center text-xs text-muted-foreground">
      {{ $t('noData') }}
    </div>
    <div v-else class="absolute right-1 top-1 text-[10px] text-muted-foreground tnum">
      {{ latestValue.toFixed(0) }}%
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useSettingsStore } from '@/stores/settings'
import type { SystemInfo } from '@/models/system'

const { t } = useI18n()
const settingsStore = useSettingsStore()

interface Props {
  points: SystemInfo[]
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

const frame = ref(0)
const transitionStartedAt = ref(0)
const fromValue = ref<number | null>(null)
const toValue = ref<number | null>(null)
// Snapshots of the whole trace: every sample glides toward its new value,
// not just the newest one at the right edge.
const fromValues = ref<number[]>([])
const toValues = ref<number[]>([])
let animationFrame: number | null = null
let lastFrameAt = 0

const gridLines = [25, 50, 75]
const color = computed(() => {
  if (typeof document === 'undefined') return '#3b82f6'
  return getComputedStyle(document.documentElement).getPropertyValue(props.colorVar).trim() || '#3b82f6'
})

function valueFor(point: SystemInfo): number {
  return Math.max(0, Math.min(props.max, props.metric === 'cpu' ? point.cpu_usage : point.memory_usage))
}

function fps(): number {
  const value = settingsStore.settings?.monitor_chart_fps
  return value === '15' ? 15 : value === '30' ? 30 : 60
}

function animationDuration(): number {
  const mode = settingsStore.settings?.monitor_animation_mode ?? 'balanced'
  if (mode === 'smooth') return 1000
  if (mode === 'power_saver') return 220
  if (mode === 'off') return 0
  return 450
}

const animatedValues = computed(() => {
  const target = toValues.value
  if (!target.length) return []
  const start = fromValues.value
  const duration = animationDuration()
  if (start.length !== target.length || duration <= 0) return target
  const progress = Math.max(0, Math.min(1, (frame.value - transitionStartedAt.value) / duration))
  if (progress >= 1) return target
  return target.map((value, index) => {
    // The rightmost sample keeps using the scalar endpoints so the readout
    // and the curve tip stay in lockstep.
    const from = index === target.length - 1 && fromValue.value !== null && toValue.value !== null
      ? fromValue.value
      : start[index]!
    return from + (value - from) * progress
  })
})

interface Point {
  x: number
  y: number
}

// Fritsch–Carlson tangents (harmonic mean where slopes share a sign, zero at
// extrema): the interpolant never overshoots its samples, so the curve stays
// inside the 0–100 box and cannot invent impossible utilization values.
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

const clampY = (y: number) => Math.max(0, Math.min(100, y))

const curvePoints = computed<Point[]>(() => {
  const values = animatedValues.value
  const denominator = Math.max(1, values.length - 1)
  return values.map((value, index) => ({
    x: (index / denominator) * 100,
    y: clampY(100 - (value / props.max) * 100),
  }))
})

const linePath = computed(() => {
  const points = curvePoints.value
  if (!points.length) return ''
  if (points.length === 1) {
    const y = points[0]!.y.toFixed(2)
    return `M 0 ${y} L 100 ${y}`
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
  return `${linePath.value} L 100 100 L 0 100 Z`
})

const latestValue = computed(() => {
  const values = animatedValues.value
  return values.length ? values[values.length - 1]! : 0
})

const ariaLabel = computed(() => `${t(props.metric === 'cpu' ? 'cpuUsage' : 'memoryUsage')}: ${latestValue.value.toFixed(0)}%`)

function startAnimation() {
  if (animationFrame !== null) return
  const tick = (timestamp: number) => {
    animationFrame = null
    const duration = animationDuration()
    const elapsed = transitionStartedAt.value > 0 ? timestamp - transitionStartedAt.value : duration
    const interval = 1000 / fps()
    if (timestamp - lastFrameAt >= interval || (duration > 0 && elapsed >= duration)) {
      lastFrameAt = timestamp
      // Land exactly on progress 1 so a paused loop never leaves the curve
      // a fraction short of the newest sample.
      frame.value = duration > 0 && elapsed >= duration
        ? transitionStartedAt.value + duration
        : timestamp
    }
    if (duration > 0 && transitionStartedAt.value > 0 && elapsed < duration) {
      animationFrame = window.requestAnimationFrame(tick)
    }
  }
  animationFrame = window.requestAnimationFrame(tick)
}

function beginTransition() {
  const values = props.points.map(valueFor)
  // Read the snapshot before switching targets: at this instant the computed
  // still holds exactly what is on screen, even though props.points changed.
  const rendered = animatedValues.value.slice()
  fromValues.value = rendered.length === values.length ? rendered : values.slice()
  toValues.value = values
  const next = values[values.length - 1]
  if (next !== undefined) {
    fromValue.value = rendered.length ? rendered[rendered.length - 1]! : next
    toValue.value = next
  }
  transitionStartedAt.value = performance.now()
  frame.value = transitionStartedAt.value
  if (animationDuration() > 0) startAnimation()
}

watch(() => props.points, beginTransition, { deep: true })
watch(() => [props.max, props.metric], beginTransition)
watch(
  () => [settingsStore.settings?.monitor_animation_mode, settingsStore.settings?.monitor_chart_fps],
  () => {
    if (animationDuration() > 0) startAnimation()
  },
)

onMounted(() => {
  beginTransition()
  if (typeof window !== 'undefined') startAnimation()
})

onUnmounted(() => {
  if (animationFrame !== null) window.cancelAnimationFrame(animationFrame)
})
</script>

<style scoped>
.chart-grid {
  stroke: var(--color-border);
  stroke-width: 0.35;
  vector-effect: non-scaling-stroke;
  opacity: 0.7;
}
.chart-line {
  fill: none;
  stroke-width: 2;
  vector-effect: non-scaling-stroke;
  stroke-linecap: round;
  stroke-linejoin: round;
}
.chart-area {
  opacity: 0.1;
}
</style>
