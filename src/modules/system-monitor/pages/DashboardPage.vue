<template>
  <div class="animate-fade-in">
    <!-- 批次 4.7：页头（图标/标题/副标题/主机名）已并入顶部导航栏；
         主机名改在下方「本机配置」标题行展示，此处不再重复 -->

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
        <LiveMetricChart metric="cpu" :points="systemStore.liveHistory" color-var="--color-chart-1" :max="100" />
      </div>
      <div class="rounded-lg border border-border bg-card p-4 shadow-card">
        <CardHeader :title="$t('memoryUsage')" :subtitle="$t('liveTrendHint')" hide-refresh />
        <LiveMetricChart metric="memory" :points="systemStore.liveHistory" color-var="--color-chart-2" />
      </div>
    </div>

    <!-- 本机配置：统一承载处理器/内存/存储/GPU/网络，取代原「GPU / 系统信息 / 磁盘使用率 / 网络流量」四张卡 -->
    <section class="machine rounded-lg border border-border bg-card p-4 shadow-card mb-4">
      <header class="machine-head">
        <span class="machine-title">
          <Icon icon="mdi:desktop-tower-monitor" />
          <h2>{{ $t('machineConfiguration') }}</h2>
        </span>
        <p class="machine-meta">
          <span class="tnum">{{ systemInfo?.hostname || '—' }}</span>
          <i>·</i>
          <span>{{ systemInfo?.os_name }} {{ systemInfo?.os_version }}</span>
          <i>·</i>
          <span>{{ $t('uptime') }} <b class="tnum">{{ uptime }}</b></span>
          <i>·</i>
          <span>{{ $t('bootTime') }} <b class="tnum">{{ bootTimeStr }}</b></span>
        </p>
      </header>

      <div class="machine-grid">
        <section class="mcard">
          <h3><Icon icon="mdi:cpu-64-bit" />{{ $t('processor') }}</h3>
          <p class="m-main" :title="systemInfo?.cpu_model">
            {{ systemInfo?.cpu_model || $t('unavailable') }}
          </p>
          <p class="m-sub">{{ systemInfo?.cpu_count || 0 }} {{ $t('coresAndThreads') }}</p>
        </section>

        <section class="mcard">
          <h3><Icon icon="mdi:memory" />{{ $t('memory') }}</h3>
          <p class="m-main tnum">
            {{ formatBytes(systemInfo?.memory_used || 0) }}
            <small>/ {{ formatBytes(systemInfo?.memory_total || 0) }}</small>
          </p>
          <div class="m-bar" role="presentation">
            <span
              :style="{
                width: `${Math.min(100, Math.max(0, systemStore.memoryUsage))}%`,
                background: overTone(systemStore.memoryUsage) || 'var(--color-chart-2)',
              }"
            />
          </div>
          <p class="m-sub tnum">{{ systemStore.memoryUsage.toFixed(1) }}% {{ $t('usedCapacity') }}</p>
        </section>

        <section class="mcard">
          <h3>
            <Icon icon="mdi:harddisk" />{{ $t('storageDevices') }}
            <em>{{ systemInfo?.disks?.length ?? 0 }}</em>
          </h3>
          <div
            v-for="disk in systemInfo?.disks"
            :key="disk.id || disk.mount_point"
            class="m-disk"
          >
            <div class="m-item">
              <div class="m-item-copy">
                <b :title="disk.name">{{ disk.mount_point || disk.name }}</b>
                <small>{{ disk.name || disk.file_system || $t('diskUsage') }}</small>
              </div>
              <span class="tnum">{{ disk.usage.toFixed(0) }}%</span>
            </div>
            <div class="m-bar thin" role="presentation">
              <span
                :style="{
                  width: `${Math.min(100, Math.max(0, disk.usage))}%`,
                  background: overTone(disk.usage) || 'var(--color-chart-3)',
                }"
              />
            </div>
          </div>
          <p v-if="!systemInfo?.disks?.length" class="m-sub">{{ $t('noData') }}</p>
        </section>

        <section class="mcard">
          <h3>
            <Icon icon="mdi:expansion-card" />{{ $t('gpu') }}
            <em>{{ visibleGpus.length }}</em>
          </h3>
          <template v-if="visibleGpus.length">
            <div v-for="gpu in visibleGpus" :key="gpu.id" class="m-disk">
              <div class="m-item">
                <div class="m-item-copy">
                  <b :title="gpu.name">{{ gpu.name }}</b>
                  <small>
                    {{
                      gpu.memory_total
                        ? `${formatBytes(gpu.memory_used || 0)} / ${formatBytes(gpu.memory_total)}`
                        : $t('gpuMemory')
                    }}
                  </small>
                </div>
                <span class="tnum">
                  {{ gpu.utilization_percent == null ? '—' : gpu.utilization_percent.toFixed(0) + '%' }}
                </span>
              </div>
              <div v-if="gpu.utilization_percent != null" class="m-bar thin" role="presentation">
                <span
                  :style="{
                    width: `${Math.min(100, Math.max(0, gpu.utilization_percent))}%`,
                    background: overTone(gpu.utilization_percent) || 'var(--color-chart-5)',
                  }"
                />
              </div>
            </div>
          </template>
          <p v-else class="m-sub">
            {{ systemInfo?.gpu_availability?.reason || $t('gpuTelemetryUnavailable') }}
          </p>
        </section>

        <section class="mcard wide">
          <h3>
            <Icon icon="mdi:lan" />{{ $t('networkAdapters') }}
            <em>{{ systemInfo?.network?.interfaces?.length ?? 0 }}</em>
            <small class="m-total tnum">
              ↓ {{ formatBytes(systemInfo?.network?.bytes_recv || 0) }} · ↑
              {{ formatBytes(systemInfo?.network?.bytes_sent || 0) }}
            </small>
          </h3>
          <div class="m-nets">
            <div
              v-for="network in systemInfo?.network?.interfaces"
              :key="network.id"
              class="m-net"
            >
              <b :title="network.name">{{ network.name }}</b>
              <span class="tnum">
                ↓ {{ formatRate(systemStore.networkRates[network.id]?.recv ?? 0) }}
                ↑ {{ formatRate(systemStore.networkRates[network.id]?.sent ?? 0) }}
              </span>
            </div>
            <p v-if="!systemInfo?.network?.interfaces?.length" class="m-sub">{{ $t('noData') }}</p>
          </div>
        </section>
      </div>
    </section>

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

/** 用量接近打满时给进度条换警示色，其余保留各自分类色 */
function overTone(pct: number): string {
  // 主题里没有 --color-danger，警示色用 --color-destructive
  return pct >= 90 ? 'var(--color-destructive)' : ''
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

<style scoped>
/* 本机配置：标题行 + 12 栏网格；宽屏 4 卡一行、网络整行，窄屏逐级降为 2 栏 / 1 栏 */
.machine-head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 6px 14px;
  margin-bottom: 12px;
}
.machine-title {
  display: inline-flex;
  align-items: center;
  gap: 7px;
}
.machine-title svg {
  flex: none;
  color: var(--color-primary);
  font-size: 17px;
}
.machine-title h2 {
  font-size: 14px;
  font-weight: 600;
  letter-spacing: -0.01em;
}
.machine-meta {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 6px;
  color: var(--color-muted-foreground);
  font-size: 12px;
}
.machine-meta i {
  font-style: normal;
  opacity: 0.45;
}
.machine-meta b {
  font-weight: 500;
  color: var(--color-foreground);
}

.machine-grid {
  display: grid;
  grid-template-columns: repeat(12, minmax(0, 1fr));
  gap: 10px;
}
.mcard {
  grid-column: span 3;
  min-width: 0;
  padding: 11px 13px 12px;
  border: 1px solid var(--color-border);
  border-radius: 8px;
  background: color-mix(in srgb, var(--color-muted) 22%, var(--color-card));
}
.mcard.wide {
  grid-column: span 12;
}
.mcard h3 {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  font-weight: 600;
  color: var(--color-muted-foreground);
}
.mcard h3 svg {
  flex: none;
  color: var(--color-primary);
  font-size: 15px;
}
.mcard h3 em {
  margin-left: auto;
  padding: 0 6px;
  border-radius: 9px;
  background: var(--color-muted);
  color: var(--color-muted-foreground);
  font-size: 11px;
  font-style: normal;
  font-weight: 500;
}
.mcard h3 .m-total {
  margin-left: auto;
  font-size: 11px;
  font-weight: 400;
  color: var(--color-muted-foreground);
}
.mcard h3 em + .m-total {
  margin-left: 8px;
}

.m-main {
  margin-top: 7px;
  font-size: 13px;
  font-weight: 500;
  color: var(--color-foreground);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.m-main small {
  font-size: 12px;
  font-weight: 400;
  color: var(--color-muted-foreground);
}
.m-sub {
  margin-top: 5px;
  font-size: 12px;
  color: var(--color-muted-foreground);
  overflow-wrap: anywhere;
}
.m-bar {
  margin-top: 8px;
  height: 4px;
  border-radius: 2px;
  background: var(--color-muted);
  overflow: hidden;
}
.m-bar span {
  display: block;
  height: 100%;
  border-radius: 2px;
  background: var(--color-chart-2);
  transition: width 0.4s ease;
}
.m-bar.thin {
  height: 3px;
  margin-top: 5px;
}
.m-disk {
  padding-top: 8px;
}
.m-disk .m-item {
  padding-top: 0;
}
.m-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding-top: 7px;
}
.m-item-copy {
  min-width: 0;
}
.m-item-copy b {
  display: block;
  overflow: hidden;
  font-size: 12px;
  font-weight: 500;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.m-item-copy small {
  display: block;
  margin-top: 2px;
  overflow: hidden;
  color: var(--color-muted-foreground);
  font-size: 11px;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.m-item > span {
  flex: none;
  font-size: 12px;
  color: var(--color-foreground);
}

.m-nets {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: 8px;
  margin-top: 8px;
}
.m-net {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 7px 9px;
  border: 1px solid var(--color-border);
  border-radius: 6px;
  background: var(--color-card);
}
.m-net b {
  min-width: 0;
  overflow: hidden;
  font-size: 12px;
  font-weight: 500;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.m-net span {
  flex: none;
  color: var(--color-muted-foreground);
  font-size: 11px;
}

@media (max-width: 1180px) {
  .mcard {
    grid-column: span 6;
  }
  .mcard.wide {
    grid-column: span 12;
  }
}
@media (max-width: 720px) {
  .mcard {
    grid-column: span 12;
  }
  .machine-meta {
    font-size: 11px;
  }
}
</style>
