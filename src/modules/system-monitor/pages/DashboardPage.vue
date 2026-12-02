<template>
  <div class="animate-fade-in">
    <!-- 批次 4.7：页头（图标/标题/副标题/主机名）已并入顶部导航栏；
         主机名在下方「系统信息」卡仍有展示，此处不再重复 -->

    <!-- 数据未就绪时显示骨架屏 -->
    <div v-if="!systemInfo" class="grid grid-cols-2 lg:grid-cols-4 gap-4 mb-4">
      <div
        v-for="i in 4"
        :key="i"
        class="rounded-lg border border-border bg-card p-4 shadow-card h-[110px] animate-pulse"
      >
        <div class="h-3 w-20 bg-muted rounded mb-3"></div>
        <div class="h-7 w-24 bg-muted rounded"></div>
      </div>
    </div>

    <!-- 概览 StatCard 行 -->
    <div v-else class="grid grid-cols-2 lg:grid-cols-4 gap-4 mb-4">
      <StatCard
        :label="$t('cpuUsage')"
        :value="systemStore.cpuUsage.toFixed(0)"
        unit="%"
        icon="mdi:cpu-64-bit"
        accent="primary"
        :progress="systemStore.cpuUsage"
      />
      <StatCard
        :label="$t('memoryUsage')"
        :value="systemStore.memoryUsage.toFixed(0)"
        unit="%"
        :sub="`${formatBytes(systemInfo.memory_used)} / ${formatBytes(systemInfo.memory_total)}`"
        icon="mdi:memory"
        accent="chart-2"
        :progress="systemStore.memoryUsage"
      />
      <StatCard
        :label="$t('diskUsage')"
        :value="systemStore.diskUsage.toFixed(0)"
        unit="%"
        :sub="`${systemInfo.disks.length} ${$t('volumes')}`"
        icon="mdi:harddisk"
        accent="chart-3"
        :progress="systemStore.diskUsage"
      />
      <StatCard
        :label="$t('networkTraffic')"
        :value="formatRate(systemStore.netRecvRate)"
        :sub="`${$t('networkUp')}: ${formatRate(systemStore.netSentRate)}`"
        icon="mdi:lan"
        accent="chart-4"
      />
    </div>

    <!-- 趋势图 -->
    <div class="grid grid-cols-1 lg:grid-cols-2 gap-4 mb-4">
      <div class="rounded-lg border border-border bg-card p-4 shadow-card">
        <CardHeader :title="$t('cpuUsage')" :subtitle="$t('liveTrendHint')" hide-refresh />
        <LiveMetricChart metric="cpu" :points="systemStore.liveHistory" color-var="--color-chart-1" />
      </div>
      <div class="rounded-lg border border-border bg-card p-4 shadow-card">
        <CardHeader :title="$t('memoryUsage')" :subtitle="$t('liveTrendHint')" hide-refresh />
        <LiveMetricChart metric="memory" :points="systemStore.liveHistory" color-var="--color-chart-2" />
      </div>
    </div>

    <!-- GPU 能力明确显示，不把不支持的传感器伪装成 0 -->
    <div class="rounded-lg border border-border bg-card p-4 shadow-card mb-4">
      <CardHeader :title="$t('gpu')" hide-refresh />
      <div v-if="visibleGpus.length" class="grid grid-cols-1 md:grid-cols-2 gap-3">
        <div v-for="gpu in visibleGpus" :key="gpu.id" class="flex items-center justify-between gap-3 text-sm">
          <span class="flex min-w-0 items-center gap-2"><Icon icon="mdi:expansion-card" class="text-primary" /><span class="truncate">{{ gpu.name }}</span></span>
          <span class="text-xs text-muted-foreground tnum">{{ gpu.utilization_percent == null ? $t('unavailable') : String(gpu.utilization_percent.toFixed(0)) + '%' }}</span>
        </div>
      </div>
      <div v-else class="flex items-start gap-2 text-sm text-muted-foreground">
        <Icon icon="mdi:information-outline" class="mt-0.5 shrink-0" />
        <span>{{ systemInfo?.gpu_availability?.reason || $t('gpuTelemetryUnavailable') }}</span>
      </div>
    </div>

    <!-- 信息行：系统信息 / 磁盘 / 网络 -->
    <div class="grid grid-cols-1 lg:grid-cols-3 gap-4 mb-4">
      <!-- 系统信息 -->
      <div class="rounded-lg border border-border bg-card p-4 shadow-card">
        <CardHeader :title="$t('systemInfo')" hide-refresh />
        <dl class="space-y-2.5 text-sm">
          <div class="flex justify-between gap-2">
            <dt class="text-muted-foreground">{{ $t('processor') }}</dt>
            <dd class="max-w-[65%] text-right truncate" :title="systemInfo?.cpu_model">
              {{ systemInfo?.cpu_model || $t('unavailable') }} · {{ systemInfo?.cpu_count || 0 }} {{ $t('cores') }}
            </dd>
          </div>
          <div class="flex justify-between gap-2">
            <dt class="text-muted-foreground">{{ $t('os') }}</dt>
            <dd class="text-right truncate">{{ systemInfo?.os_name }} {{ systemInfo?.os_version }}</dd>
          </div>
          <div class="flex justify-between gap-2">
            <dt class="text-muted-foreground">{{ $t('hostname') }}</dt>
            <dd class="text-right truncate">{{ systemInfo?.hostname }}</dd>
          </div>
          <div class="flex justify-between gap-2">
            <dt class="text-muted-foreground">{{ $t('bootTime') }}</dt>
            <dd class="text-right truncate">{{ bootTimeStr }}</dd>
          </div>
          <div class="flex justify-between gap-2">
            <dt class="text-muted-foreground">{{ $t('uptime') }}</dt>
            <dd class="text-right tnum">{{ uptime }}</dd>
          </div>
        </dl>
      </div>

      <!-- 磁盘 -->
      <div class="rounded-lg border border-border bg-card p-4 shadow-card">
        <CardHeader :title="$t('diskUsage')" hide-refresh />
        <div class="space-y-3">
          <div v-for="disk in systemInfo?.disks" :key="disk.id || disk.mount_point">
            <ProgressBar
              :label="disk.mount_point"
              :value="disk.usage"
            />
            <div class="mt-1 text-xs text-muted-foreground tnum text-right">
              {{ formatBytes(disk.used) }} / {{ formatBytes(disk.total) }}
            </div>
          </div>
          <div v-if="!systemInfo?.disks.length" class="text-xs text-muted-foreground py-4 text-center">
            {{ $t('noData') }}
          </div>
        </div>
      </div>

      <!-- 网络 -->
      <div class="rounded-lg border border-border bg-card p-4 shadow-card">
        <CardHeader :title="$t('networkTraffic')" hide-refresh />
        <div class="space-y-3 text-sm">
          <div class="flex items-center justify-between">
            <span class="flex items-center gap-2 text-muted-foreground">
              <Icon icon="mdi:arrow-up-bold" class="text-success" />{{ $t('networkUp') }}
            </span>
            <span class="tnum">{{ formatRate(systemStore.netSentRate) }}</span>
          </div>
          <div class="flex items-center justify-between">
            <span class="flex items-center gap-2 text-muted-foreground">
              <Icon icon="mdi:arrow-down-bold" class="text-info" />{{ $t('networkDown') }}
            </span>
            <span class="tnum">{{ formatRate(systemStore.netRecvRate) }}</span>
          </div>
          <div v-if="systemInfo?.network.interfaces?.length" class="border-t border-border pt-3 space-y-2 text-xs">
            <div v-for="network in systemInfo.network.interfaces" :key="network.id" class="flex items-center justify-between gap-2">
              <span class="flex min-w-0 items-center gap-1.5 text-muted-foreground">
                <Icon icon="mdi:ethernet" class="shrink-0" />
                <span class="truncate">{{ network.name }}</span>
              </span>
              <span class="tnum shrink-0 text-muted-foreground">
                {{ formatRate(systemStore.networkRates[network.id]?.recv ?? 0) }} ↓
                {{ formatRate(systemStore.networkRates[network.id]?.sent ?? 0) }} ↑
              </span>
            </div>
          </div>
          <div class="border-t border-border pt-3 space-y-2 text-xs text-muted-foreground">
            <div class="flex justify-between">
              <span>{{ $t('totalSent') }}</span>
              <span class="tnum">{{ formatBytes(systemInfo?.network.bytes_sent || 0) }}</span>
            </div>
            <div class="flex justify-between">
              <span>{{ $t('totalRecv') }}</span>
              <span class="tnum">{{ formatBytes(systemInfo?.network.bytes_recv || 0) }}</span>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- 运行中服务与应用：默认收起，避免首页被软件列表占满 -->
    <div class="rounded-lg border border-border bg-card p-4 shadow-card">
      <button
        class="w-full flex items-center justify-between cursor-pointer text-left"
        :aria-expanded="showRunningList"
        @click="showRunningList = !showRunningList"
      >
        <span class="flex items-center gap-2 text-sm font-semibold tracking-tight">
          <Icon icon="mdi:server-network" class="text-muted-foreground" />
          {{ $t('runningServicesAndApps') }} ({{ runningTotal }})
        </span>
        <Icon
          :icon="showRunningList ? 'mdi:chevron-up' : 'mdi:chevron-down'"
          class="text-muted-foreground"
        />
      </button>
      <div v-if="showRunningList" class="mt-4">
        <div
          v-if="runningTotal === 0"
          class="py-3 text-sm text-muted-foreground"
        >
          {{ $t('noRunningServicesOrApps') }}
        </div>
        <div v-else class="grid grid-cols-1 md:grid-cols-2 gap-4">
          <div>
            <div class="text-xs text-muted-foreground mb-2">{{ $t('runningServices') }}</div>
            <div class="space-y-1">
              <div
                v-for="s in runningSoftware"
                :key="s.id"
                class="flex items-center justify-between text-sm border border-border rounded-md px-3 py-2"
              >
                <span class="flex items-center gap-2 min-w-0">
                  <span class="w-1.5 h-1.5 rounded-full bg-success shrink-0"></span>
                  <span class="truncate">{{ s.name }}</span>
                </span>
                <span class="text-xs text-muted-foreground shrink-0">{{ s.version }}</span>
              </div>
            </div>
          </div>
          <div>
            <div class="text-xs text-muted-foreground mb-2">{{ $t('runningApps') }}</div>
            <div class="space-y-1">
              <div
                v-for="app in runningApps"
                :key="app.id"
                class="flex items-center justify-between text-sm border border-border rounded-md px-3 py-2"
              >
                <span class="flex items-center gap-2 min-w-0">
                  <span class="w-1.5 h-1.5 rounded-full bg-info shrink-0"></span>
                  <span class="truncate">{{ app.name }}</span>
                </span>
                <span class="text-xs text-muted-foreground tnum shrink-0">:{{ app.port }}</span>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- 最近一次启动报告：开机统一启动编排的逐项结果（失败聚焦） -->
    <div class="rounded-lg border border-border bg-card p-4 shadow-card mb-4">
      <CardHeader
        :title="$t('lastRunReport')"
        :subtitle="reportSubtitle"
        hide-refresh
      />
      <div v-if="!startupItems.length" class="py-3 text-sm text-muted-foreground">
        {{ $t('startupReportEmpty') }}
      </div>
      <template v-else>
        <div
          v-if="startupReport?.rolled_back"
          class="mb-3 flex items-center gap-2 text-xs text-[var(--color-danger,red)]"
        >
          <Icon icon="mdi:backup-restore" />
          {{ $t('startupRolledBack') }}
        </div>
        <div class="space-y-1.5">
          <div
            v-for="item in startupItems"
            :key="item.kind + ':' + item.id"
            class="flex items-center gap-3 text-sm border border-border rounded-md px-3 py-2"
            :class="item.status === 'failed' ? 'border-[var(--color-danger,red)]' : ''"
          >
            <Icon :icon="statusIcon(item.status)" :class="statusClass(item.status)" />
            <span class="text-xs text-muted-foreground shrink-0 w-14">
              {{ kindLabel(item.kind) }}
            </span>
            <span class="truncate flex-1">{{ item.name }}</span>
            <span
              v-if="item.status === 'skipped'"
              class="text-xs text-muted-foreground shrink-0"
            >
              {{ $t('startupSkipped') }}
            </span>
            <span
              v-if="item.message"
              class="text-xs shrink-0 max-w-[40%] truncate"
              :class="
                item.status === 'failed'
                  ? 'text-[var(--color-danger,red)]'
                  : 'text-muted-foreground'
              "
            >
              {{ item.message }}
            </span>
            <span class="text-xs text-muted-foreground tnum shrink-0">
              {{ fmtMs(item.elapsed_ms) }}
            </span>
          </div>
        </div>
      </template>
    </div>

  </div>
</template>

<script setup lang="ts">
import { computed, ref, onMounted, onUnmounted } from 'vue'
import { invoke } from '@/utils/ipc'
import { listen, type UnlistenFn } from '@/utils/transport'
import { useSystemStore } from '@/stores/system'
import { useRunningSoftware } from '@/composables/useRunningSoftware'
import type { StartupItemReport, StartupItemStatus, StartupReport } from '@/models/startup'
import { useI18n } from 'vue-i18n'
import StatCard from '@/components/StatCard.vue'
import CardHeader from '@/components/CardHeader.vue'
import LiveMetricChart from '@/components/LiveMetricChart.vue'
import ProgressBar from '@/components/ProgressBar.vue'
import { Icon } from '@iconify/vue'
import { formatBytes, formatRate, formatUptime, formatBootTime } from '@/utils/format'
import { visibleGpuAdapters } from '@/models/system'

const { t } = useI18n()
const systemStore = useSystemStore()
const { runningSoftware, runningApps } = useRunningSoftware()

const showRunningList = ref(false)
const runningTotal = computed(() => runningSoftware.value.length + runningApps.value.length)

const systemInfo = computed(() => systemStore.systemInfo)
const visibleGpus = computed(() => visibleGpuAdapters(systemInfo.value?.gpus ?? []))

// ===== 最近一次启动报告（开机统一启动编排的结果）=====
// 后端已把报告落盘（startup_report.json），这里读回显；启动尚未结束时靠
// startup-progress 事件逐项增量补齐，保证用户看到实时进度而非空白。
const startupReport = ref<StartupReport | null>(null)
const startupItems = computed<StartupItemReport[]>(() => startupReport.value?.items ?? [])
let unlistenStartupProgress: UnlistenFn | null = null

const reportSubtitle = computed(() => {
  const r = startupReport.value
  if (!r || !r.items.length) return undefined
  const at = r.started_at ? r.started_at.replace('T', ' ').slice(0, 19) : ''
  return `${at} · ${t('startupTotalElapsed')}: ${fmtMs(r.total_elapsed_ms)}`
})

async function loadStartupReport() {
  try {
    startupReport.value = await invoke<StartupReport | null>('get_last_startup_report')
  } catch {
    // 无报告或读取失败：保持空态
    startupReport.value = null
  }
}

/** 增量合并单项：同 kind+id 覆盖（回滚/跳过状态会随后端纠正），否则追加 */
function mergeStartupItem(item: StartupItemReport) {
  const current = startupReport.value ?? {
    started_at: '',
    total_elapsed_ms: 0,
    items: [],
    rolled_back: false,
  }
  const idx = current.items.findIndex((i) => i.kind === item.kind && i.id === item.id)
  const items = [...current.items]
  if (idx >= 0) items[idx] = item
  else items.push(item)
  startupReport.value = {
    ...current,
    started_at: current.started_at || new Date().toISOString(),
    items,
  }
}

function kindLabel(kind: string): string {
  const map: Record<string, string> = {
    software: t('startupKindSoftware'),
    node: t('startupKindNode'),
    stack: t('startupKindStack'),
  }
  return map[kind] ?? kind
}

function statusIcon(status: StartupItemStatus): string {
  if (status === 'failed') return 'mdi:alert-circle'
  if (status === 'skipped') return 'mdi:minus-circle-outline'
  return 'mdi:check-circle'
}

function statusClass(status: StartupItemStatus): string {
  if (status === 'failed') return 'text-[var(--color-danger,red)] shrink-0'
  if (status === 'skipped') return 'text-muted-foreground shrink-0'
  return 'text-success shrink-0'
}

function fmtMs(ms: number): string {
  return ms >= 1000 ? (ms / 1000).toFixed(1) + 's' : ms + 'ms'
}

const bootTimeStr = computed(() =>
  systemInfo.value ? formatBootTime(systemInfo.value.boot_time) : '-'
)

/* 运行时长 */
const nowTick = ref(Date.now())
let tickTimer: number | null = null
const uptime = computed(() => {
  const boot = systemInfo.value?.boot_time
  if (!boot) return '-'
  return formatUptime(Math.floor(nowTick.value / 1000) - boot)
})

onMounted(() => {
  tickTimer = window.setInterval(() => {
    nowTick.value = Date.now()
  }, 1000)
  // 启动报告：先读落盘结果，再订阅实时进度（应用刚启动时报告可能仍在生成）
  loadStartupReport()
  listen<StartupItemReport>('startup-progress', (event) => {
    mergeStartupItem(event.payload)
  })
    .then((un) => {
      unlistenStartupProgress = un
      // 订阅建立前可能已错过若干进度事件，补读一次落盘报告兜底
      return loadStartupReport()
    })
    .catch(() => {
      // 事件订阅失败（如非 Tauri 环境）不影响落盘报告展示
    })
})

onUnmounted(() => {
  if (tickTimer) clearInterval(tickTimer)
  unlistenStartupProgress?.()
})
</script>
