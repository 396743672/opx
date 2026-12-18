<template>
  <div class="history-tab">
    <div class="history-head">
      <p class="section-desc">{{ $t('transferHistory') }}</p>
      <button class="btn btn-sm" :disabled="loading" @click="load">
        <Icon v-if="loading" icon="mdi:refresh" class="spinning" />
        <Icon v-else icon="mdi:refresh" />
        {{ $t('backupTransferRefresh') }}
      </button>
    </div>

    <div v-if="historyError || activeError" class="stale-banner">
      <Icon icon="mdi:alert-outline" /> {{ $t('staleHistory') }} · {{ historyError || activeError }}
    </div>

    <div class="section-label">{{ $t('backupTransferStatusRunning') }} / {{ $t('backupTransferStatusQueued') }}</div>
    <div v-if="loading" class="skeleton-list" aria-hidden="true">
      <div v-for="n in 2" :key="n" class="skeleton-row"><span class="sk-lines" /><span class="sk-bar" /></div>
    </div>
    <div v-else-if="activeJobs.length === 0" class="empty-inline">{{ $t('noTransferRecords') }}</div>
    <div v-else class="job-list">
      <div v-for="job in activeJobs" :key="job.id" class="job-row active">
        <TransferJobRow
          :job="job"
          :phase="progressMap[job.id]?.phase ?? null"
          :percent="progressMap[job.id]?.percent ?? progressPercent(job)"
          :dest-name="destName(job.destination_id)"
          @cancel="cancel(job)"
          @retry="retry(job)"
          @copy="copy"
        />
      </div>
    </div>

    <div class="section-label">{{ $t('transferHistory') }}</div>
    <div v-if="!loading && history.length === 0" class="empty-inline">{{ $t('noTransferRecords') }}</div>
    <div v-else class="job-list">
      <div v-for="job in history" :key="job.id" class="job-row">
        <TransferJobRow
          :job="job"
          :phase="null"
          :percent="progressPercent(job)"
          :dest-name="destName(job.destination_id)"
          @cancel="cancel(job)"
          @retry="retry(job)"
          @copy="copy"
        />
      </div>
    </div>

    <div v-if="total > limit" class="pager">
      <button class="btn btn-sm" :disabled="page <= 1 || loading" @click="goPage(page - 1)">{{ $t('backupTransferPrev') }}</button>
      <span class="page-text">{{ $t('backupTransferPage', { n: page, total: Math.max(1, Math.ceil(total / limit)) }) }}</span>
      <button class="btn btn-sm" :disabled="page >= Math.ceil(total / limit) || loading" @click="goPage(page + 1)">{{ $t('backupTransferNext') }}</button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, onUnmounted, reactive, ref } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import { toast } from '@/composables/useToast'
import { copyText } from '@/utils/clipboard'
import { translateError } from '@/utils/i18nError'
import { i18n } from '@/utils/i18n'
import { listen, type UnlistenFn } from '@/utils/transport'
import {
  cancelTransferJob, listDestinations, listTransferHistory, listTransferJobs, retryTransferJob,
} from '@/api/backupTransfer'
import TransferJobRow from './TransferJobRow.vue'
import type {
  Destination, TransferCompletedEvent, TransferJob, TransferPhase,
  TransferProgressEvent, TransferRecord,
} from '@/models/backupTransfer'

const props = defineProps<{ installedId: string }>()
const { t } = useI18n()
const activeJobs = ref<TransferJob[]>([])
const history = ref<TransferRecord[]>([])
const destinations = ref<Destination[]>([])
const progressMap = reactive<Record<string, { percent: number; phase: TransferPhase }>>({})
const loading = ref(false)
const activeError = ref('')
const historyError = ref('')
const page = ref(1)
const limit = 20
const total = ref(0)
let offProgress: UnlistenFn | null = null
let offCompleted: UnlistenFn | null = null

function destName(id: string): string {
  return destinations.value.find((d) => d.id === id)?.name ?? t('backupTransferRegionDeleted')
}
function progressPercent(job: TransferJob | TransferRecord): number {
  const total = 'bytes_total' in job ? job.bytes_total : 0
  return total > 0 ? Math.round((job.bytes_sent / total) * 100) : 0
}

async function load() {
  loading.value = true
  activeError.value = ''
  try {
    activeJobs.value = (await listTransferJobs(props.installedId))
      .filter((j) => j.status === 'Queued' || j.status === 'Running')
  } catch (e) {
    activeError.value = String(e)
    // 加载失败保留旧数据
  }
  try {
    const paged = await listTransferHistory(props.installedId, page.value, limit)
    history.value = paged.items.filter((j) => j.status !== 'Queued' && j.status !== 'Running')
    total.value = paged.total
    historyError.value = ''
  } catch (e) {
    historyError.value = String(e)
  } finally {
    loading.value = false
  }
}

function goPage(next: number) {
  page.value = next
  void load()
}

async function cancel(job: { id: string }) {
  try {
    await cancelTransferJob(job.id)
    await load()
  } catch (e) {
    toast(translateError(String(e), t, i18n.global.te as (k: string) => boolean), 'err')
  }
}
async function retry(job: { id: string }) {
  try {
    await retryTransferJob(job.id)
    await load()
  } catch (e) {
    toast(translateError(String(e), t, i18n.global.te as (k: string) => boolean), 'err')
  }
}
async function copy(text: string) {
  const ok = await copyText(text)
  toast(t(ok ? 'webCopyDone' : 'backupTransferCopyFailed'), ok ? 'ok' : 'err')
}

onMounted(async () => {
  offProgress = await listen<TransferProgressEvent>('backup-transfer-progress', (e) => {
    const payload = e.payload
    // phase/percent 只写独立事件 map，绝不塞进 TransferJob（§3.3 边界）
    progressMap[payload.job_id] = { percent: payload.percent, phase: payload.phase }
    const job = activeJobs.value.find((j) => j.id === payload.job_id)
    if (job) {
      job.bytes_sent = payload.bytes_sent
      job.bytes_total = payload.bytes_total
    }
  })
  offCompleted = await listen<TransferCompletedEvent>('backup-transfer-completed', (e) => {
    const payload = e.payload
    const job = activeJobs.value.find((j) => j.id === payload.job_id)
    if (job) {
      job.status = payload.status
      job.error_code = payload.error_code ?? null
      job.finished_at = new Date().toISOString()
    }
    delete progressMap[payload.job_id]
    void load() // 终态以服务端 history 为准；就地呈现，不弹 Toast
  })
  try {
    destinations.value = await listDestinations()
  } catch {
    destinations.value = []
  }
  await load()
})

onUnmounted(() => {
  offProgress?.()
  offCompleted?.()
  offProgress = null
  offCompleted = null
})
</script>

<style scoped>
.history-tab { display: flex; flex-direction: column; gap: 12px; }
.history-head { display: flex; align-items: center; justify-content: space-between; }
.section-desc, .section-label { font-size: 12px; color: var(--color-muted-foreground); }
.section-label { padding-top: 4px; }
.stale-banner { display: flex; align-items: center; gap: 8px; font-size: 12px; color: var(--color-warning); background: color-mix(in oklch, var(--color-warning) 12%, transparent); padding: 8px 12px; border-radius: var(--radius-md); }
.stale-banner svg { width: 14px; height: 14px; }
.empty-inline { font-size: 12px; color: var(--color-muted-foreground); padding: 12px 0; text-align: center; }
.job-list { display: flex; flex-direction: column; }
.job-row { padding: 8px 0; border-bottom: 1px solid var(--color-border); }
.job-row.active { background: color-mix(in oklch, var(--color-info) 8%, transparent); border-radius: var(--radius-md); padding: 8px 12px; }
.btn-sm { height: 28px; padding: 0 8px; font-size: 12px; }
.pager { display: flex; align-items: center; gap: 12px; justify-content: center; }
.page-text { font-size: 12px; color: var(--color-muted-foreground); }
.skeleton-list { display: flex; flex-direction: column; }
.skeleton-row { display: flex; flex-direction: column; gap: 8px; padding: 12px 0; border-bottom: 1px solid var(--color-border); }
.sk-lines, .sk-bar { display: block; background: var(--color-muted); border-radius: var(--radius-sm); animation: pulse 1.2s ease-in-out infinite; }
.sk-lines { width: 60%; height: 20px; }
.sk-bar { width: 100%; height: 4px; }
@keyframes pulse { 50% { opacity: 0.5; } }
@media (prefers-reduced-motion: reduce) { .sk-lines, .sk-bar { animation: none; } }
</style>
