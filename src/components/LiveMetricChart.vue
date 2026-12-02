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
      <polyline v-if="linePoints" :points="linePoints" class="chart-line" :style="{ stroke: color }" />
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
  const values = props.points.map(valueFor)
  if (!values.length) return []
  const from = fromValue.value
  const to = toValue.value
  if (from === null || to === null || from === to) return values
  const duration = animationDuration()
  if (duration <= 0) return values
  const progress = Math.max(0, Math.min(1, (frame.value - transitionStartedAt.value) / duration))
  return [...values.slice(0, -1), from + (to - from) * progress]
})

const linePoints = computed(() => {
  const values = animatedValues.value
  if (!values.length) return ''
  const denominator = Math.max(1, values.length - 1)
  return values
    .map((value, index) => `${(index / denominator) * 100},${100 - (value / props.max) * 100}`)
    .join(' ')
})

const areaPath = computed(() => {
  if (!linePoints.value) return ''
  return `M ${linePoints.value} L 100 100 L 0 100 Z`
})

const latestValue = computed(() => {
  const values = animatedValues.value
  return values.length ? values[values.length - 1] : 0
})

const ariaLabel = computed(() => `${t(props.metric === 'cpu' ? 'cpuUsage' : 'memoryUsage')}: ${latestValue.value.toFixed(0)}%`)

function startAnimation() {
  if (animationFrame !== null) return
  const tick = (timestamp: number) => {
    animationFrame = null
    const interval = 1000 / fps()
    if (timestamp - lastFrameAt >= interval) {
      lastFrameAt = timestamp
      frame.value = timestamp
    }
    const duration = animationDuration()
    if (duration > 0 && transitionStartedAt.value > 0 && timestamp - transitionStartedAt.value < duration) {
      animationFrame = window.requestAnimationFrame(tick)
    }
  }
  animationFrame = window.requestAnimationFrame(tick)
}

function beginTransition() {
  const values = props.points.map(valueFor)
  const next = values[values.length - 1]
  if (next === undefined) return
  fromValue.value = toValue.value
  toValue.value = next
  transitionStartedAt.value = performance.now()
  frame.value = transitionStartedAt.value
  if (animationDuration() > 0) startAnimation()
}

watch(() => props.points, beginTransition, { deep: true })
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
