<template>
  <div class="animate-fade-in">
    <PageHeader icon="mdi:chart-timeline-variant" :title="$t('monitorCenter')">
      <template #actions>
        <input
          v-model="searchKeyword"
          class="h-8 px-2 w-48 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary"
          :placeholder="$t('searchProcessPlaceholder')"
        />
      </template>
    </PageHeader>

    <!-- KPI -->
    <div class="grid grid-cols-1 md:grid-cols-3 gap-4 mb-4">
      <StatCard
        :label="$t('kpiRunningProcesses')"
        :value="processRows.length"
        icon="mdi:server"
        accent="primary"
      />
      <StatCard
        :label="$t('kpiCpuAlerting')"
        :value="alertingCpu"
        icon="mdi:alert-circle-outline"
        :accent="alertingCpu > 0 ? 'destructive' : 'chart-2'"
      />
      <StatCard
        :label="$t('kpiMemAlerting')"
        :value="alertingMem"
        icon="mdi:alert-circle-outline"
        :accent="alertingMem > 0 ? 'destructive' : 'chart-2'"
      />
    </div>

    <!-- 进程列表 -->
    <div class="rounded-lg border border-border bg-card p-4 shadow-card">
      <CardHeader icon="mdi:chart-timeline-variant" :title="$t('processMonitor')" hide-refresh />
      <!-- 告警机制提示：说明采样/阈值/触发条件，避免「改了阈值却没记录」的困惑 -->
      <div class="text-xs text-muted-foreground mb-2" style="overflow-wrap: anywhere">
        {{ $t('alertHintLine', alertHintParams) }}
        <span v-if="processRows.length === 0"> · {{ $t('alertNoRunning') }}</span>
      </div>
      <div v-if="processRows.length === 0" class="py-3 text-sm text-muted-foreground">
        {{ $t('noRunningProcess') }}
      </div>
      <div v-else-if="filteredRows.length === 0" class="py-3 text-sm text-muted-foreground">
        {{ $t('noMatchingProcess') }}
      </div>
      <div v-else class="space-y-1">
        <div v-for="row in filteredRows" :key="row.pid" class="border border-border rounded-md">
          <div class="flex items-center justify-between px-3 py-2 text-sm">
            <span class="flex items-center gap-2 min-w-0">
              <Icon
                :icon="row.type === 'springboot' ? 'mdi:leaf' : 'mdi:server'"
                :class="row.type === 'springboot' ? 'text-green-500' : 'text-info'"
              />
              <span class="truncate">{{ row.name }}</span>
              <span class="text-xs text-muted-foreground tnum">({{ row.pid }})</span>
            </span>
            <span class="flex items-center gap-4 shrink-0">
              <span
                class="text-xs tnum flex items-center gap-1"
                :class="row.cpu >= thresholds.cpu ? 'text-destructive' : ''"
              >
                <Icon v-if="row.cpu >= thresholds.cpu" icon="mdi:alert" />
                CPU {{ row.cpu.toFixed(1) }}%
              </span>
              <span
                class="text-xs tnum flex items-center gap-1"
                :class="row.memPct >= thresholds.mem ? 'text-destructive' : ''"
              >
                <Icon v-if="row.memPct >= thresholds.mem" icon="mdi:alert" />
                {{ $t('memory') }} {{ formatBytes(row.memBytes) }}
              </span>
            </span>
          </div>
        </div>
      </div>
    </div>

    <!-- 完整系统进程列表：只读，不为任意系统进程提供结束操作 -->
    <div class="mt-4 rounded-lg border border-border bg-card p-4 shadow-card">
      <CardHeader icon="mdi:format-list-bulleted" :title="$t('systemProcessList')" hide-refresh />
      <div class="mb-2 text-xs text-muted-foreground">{{ $t('systemProcessReadonlyHint') }}</div>
      <div v-if="!filteredSystemProcesses.length" class="py-4 text-sm text-muted-foreground">{{ $t('noData') }}</div>
      <div v-else class="overflow-x-auto">
        <table class="w-full min-w-[640px] text-left text-xs">
          <thead class="border-b border-border text-muted-foreground">
            <tr>
              <th class="px-2 py-2 font-medium">{{ $t('processName') }}</th>
              <th class="px-2 py-2 font-medium">PID</th>
              <th class="px-2 py-2 font-medium">{{ $t('parentPid') }}</th>
              <th class="px-2 py-2 font-medium">CPU</th>
              <th class="px-2 py-2 font-medium">{{ $t('memory') }}</th>
              <th class="px-2 py-2 font-medium">{{ $t('processStatus') }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="process in filteredSystemProcesses" :key="process.pid" class="border-b border-border/60 last:border-0">
              <td class="max-w-[300px] truncate px-2 py-2" :title="process.executable || process.name">{{ process.name }}</td>
              <td class="px-2 py-2 tnum">{{ process.pid }}</td>
              <td class="px-2 py-2 tnum">{{ process.parent_pid ?? '-' }}</td>
              <td class="px-2 py-2 tnum">{{ process.cpu_usage.toFixed(1) }}%</td>
              <td class="px-2 py-2 tnum">{{ formatBytes(process.mem_bytes) }}</td>
              <td class="px-2 py-2 text-muted-foreground">{{ process.status }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useSettingsStore } from '@/stores/settings'
import { useSystemStore } from '@/stores/system'
import { useRunningSoftware } from '@/composables/useRunningSoftware'
import PageHeader from '@/components/PageHeader.vue'
import StatCard from '@/components/StatCard.vue'
import CardHeader from '@/components/CardHeader.vue'
import { Icon } from '@iconify/vue'
import { formatBytes } from '@/utils/format'

const systemStore = useSystemStore()
const settingsStore = useSettingsStore()
const { runningSoftware, runningApps } = useRunningSoftware()

const searchKeyword = ref('')

interface ProcRow {
  name: string
  type: 'software' | 'springboot'
  pid: number
  cpu: number
  memBytes: number
  memPct: number
}

const processRows = computed<ProcRow[]>(() => {
  const rows: ProcRow[] = []
  for (const s of runningSoftware.value) {
    if (s.pid == null) continue
    const smp = systemStore.processSamples[String(s.pid)]
    const memPct = systemStore.memTotal > 0 ? ((smp?.mem_bytes ?? 0) / systemStore.memTotal) * 100 : 0
    rows.push({ name: s.name, type: 'software', pid: s.pid, cpu: smp?.cpu_usage ?? 0, memBytes: smp?.mem_bytes ?? 0, memPct })
  }
  for (const a of runningApps.value) {
    if (a.pid == null) continue
    const smp = systemStore.processSamples[String(a.pid)]
    const memPct = systemStore.memTotal > 0 ? ((smp?.mem_bytes ?? 0) / systemStore.memTotal) * 100 : 0
    rows.push({ name: a.name, type: 'springboot', pid: a.pid, cpu: smp?.cpu_usage ?? 0, memBytes: smp?.mem_bytes ?? 0, memPct })
  }
  return rows
})

/** 搜索只过滤列表展示，不影响 KPI 计数 */
const filteredSystemProcesses = computed(() => {
  const k = searchKeyword.value.trim().toLowerCase()
  return systemStore.systemProcesses
    .filter((process) => !k || process.name.toLowerCase().includes(k) || String(process.pid).includes(k))
    .slice()
    .sort((a, b) => b.cpu_usage - a.cpu_usage)
})

const filteredRows = computed(() => {
  const k = searchKeyword.value.trim().toLowerCase()
  if (!k) return processRows.value
  return processRows.value.filter(
    (r) => r.name.toLowerCase().includes(k) || String(r.pid).includes(k)
  )
})

const thresholds = computed(() => ({
  cpu: settingsStore.settings?.alert_process_cpu ?? 90,
  mem: settingsStore.settings?.alert_process_mem ?? 90,
}))

// 告警机制提示：阈值取自设置（后端每 30s 采样时读取）
const alertHintParams = computed(() => {
  const s = settingsStore.settings
  return {
    sc: s?.alert_system_cpu ?? 90,
    sm: s?.alert_system_mem ?? 90,
    pc: s?.alert_process_cpu ?? 90,
    pm: s?.alert_process_mem ?? 90,
  }
})

const alertingCpu = computed(() => processRows.value.filter((r) => r.cpu >= thresholds.value.cpu).length)
const alertingMem = computed(() => processRows.value.filter((r) => r.memPct >= thresholds.value.mem).length)


// 进程实时采样由全局系统协调器统一调度，页面只登记当前需要的 PID。
watch(
  processRows,
  (rows) => systemStore.setProcessPids(rows.map((row) => row.pid)),
  { immediate: true },
)

onMounted(() => {
  systemStore.setProcessListEnabled(true)
})

onUnmounted(() => {
  systemStore.setProcessPids([])
  systemStore.setProcessListEnabled(false)
})
</script>
