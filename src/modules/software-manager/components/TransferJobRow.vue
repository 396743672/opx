<template>
  <div class="job-line">
    <div class="job-top">
      <button class="mono job-id" type="button" :title="$t('backupTransferSnapshotId')" @click="$emit('copy', job.snapshot_id)">
        {{ job.snapshot_id }} <Icon icon="mdi:content-copy" />
      </button>
      <span v-if="job.source_key" class="job-src">{{ job.source_key }}</span>
      <span class="status-chip" :class="job.status.toLowerCase()">{{ $t(`backupTransferStatus${job.status}`) }}</span>
      <span class="spacer" />
      <span class="job-time tnum">{{ formatTime(job.created_at) }}</span>
    </div>
    <div class="job-meta">
      <span>{{ $t('backupTransferDestination') }}：{{ destName }}</span>
      <span v-if="phase && isActive" class="phase">{{ $t('backupTransferPhase') }}：{{ $t(`phase${phase.charAt(0).toUpperCase()}${phase.slice(1)}`) }}</span>
      <button v-if="job.sha256" class="mono sha" type="button" :title="$t('backupTransferShaShort')" @click="$emit('copy', job.sha256 ?? '')">
        {{ job.sha256.slice(0, 12) }} <Icon icon="mdi:content-copy" />
      </button>
      <span v-else class="sha-none">—</span>
    </div>
    <div v-if="isActive && job.bytes_total !== undefined" class="progress-wrap">
      <div class="progress-track"><div class="progress-fill" :style="{ width: `${Math.min(100, Math.max(0, percent))}%` }" /></div>
      <span class="progress-text tnum">{{ $t('backupTransferProgressText', { sent: formatBytes(job.bytes_sent), total: formatBytes(job.bytes_total ?? 0), percent: Math.round(percent) }) }}</span>
    </div>
    <div v-if="errorText" class="job-error">{{ errorText }}</div>
    <div v-if="job.finished_at" class="job-finished tnum">{{ $t('backupTransferFinishedAt') }}：{{ formatTime(job.finished_at) }}</div>
    <div v-if="isActive || canRetry" class="job-actions">
      <button v-if="isActive" class="btn btn-sm danger" type="button" @click="$emit('cancel')">{{ $t('backupTransferCancel') }}</button>
      <button v-if="canRetry" class="btn btn-sm" type="button" @click="$emit('retry')">{{ $t('backupTransferRetry') }}</button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import { formatBytes } from '@/utils/format'
import { translateError } from '@/utils/i18nError'
import { i18n } from '@/utils/i18n'
import type { JobStatus, TransferPhase } from '@/models/backupTransfer'

/** UI 行的最小公共形状：TransferJob 与 TransferRecord 都能传入，缺字段就不显示（不凭空补值）。 */
interface TransferRowData {
  id: string
  snapshot_id: string
  destination_id: string
  status: JobStatus
  bytes_sent: number
  bytes_total?: number
  source_key?: string
  sha256?: string | null
  error_code: string | null
  created_at: string
  finished_at: string | null
}

const props = defineProps<{
  job: TransferRowData
  phase: TransferPhase | null
  percent: number
  destName: string
}>()
defineEmits<{ cancel: []; retry: []; copy: [text: string] }>()
const { t } = useI18n()
const isActive = computed(() => props.job.status === 'Queued' || props.job.status === 'Running')
const canRetry = computed(() => props.job.status === 'Failed' || props.job.status === 'Cancelled')
const errorText = computed(() => translateError(props.job.error_code, t, i18n.global.te as (k: string) => boolean))

function formatTime(rfc: string): string {
  const d = new Date(rfc)
  return isNaN(d.getTime()) ? rfc : d.toLocaleString()
}
</script>

<style scoped>
.job-line { display: flex; flex-direction: column; gap: 4px; }
.job-top, .job-meta { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.job-id, .sha { display: inline-flex; align-items: center; gap: 4px; font-size: 12px; border: 0; background: transparent; color: var(--color-foreground); cursor: pointer; padding: 0; }
.job-id svg, .sha svg { width: 12px; height: 12px; color: var(--color-muted-foreground); }
.job-src, .job-time, .job-meta > span { font-size: 11px; color: var(--color-muted-foreground); }
.status-chip { font-size: 11px; padding: 2px 8px; border-radius: var(--radius-sm); border: 1px solid var(--color-border); color: var(--color-muted-foreground); }
.status-chip.running { color: var(--color-info); border-color: var(--color-info); }
.status-chip.succeeded { color: var(--color-success); border-color: var(--color-success); }
.status-chip.failed { color: var(--color-destructive); border-color: var(--color-destructive); }
.spacer { flex: 1; }
.phase { color: var(--color-info); }
.progress-wrap { display: flex; align-items: center; gap: 8px; }
.progress-track { height: 4px; flex: 1; border-radius: 999px; background: var(--color-muted); overflow: hidden; }
.progress-fill { height: 100%; border-radius: 999px; background: var(--color-primary); transition: width 150ms ease; }
.progress-text, .job-finished { font-size: 11px; color: var(--color-muted-foreground); }
.job-error { font-size: 11px; color: var(--color-destructive); overflow-wrap: anywhere; }
.job-actions { display: flex; gap: 8px; }
.btn-sm { height: 28px; padding: 0 8px; font-size: 12px; }
@media (prefers-reduced-motion: reduce) { .progress-fill { transition: none; } }
</style>
