<template>
  <Teleport to="body">
    <div class="overlay" @keydown.esc="$emit('close')">
      <div class="dialog" role="dialog" aria-modal="true" :aria-label="$t('selectTargets')">
        <div class="dialog-head">
          <div class="dialog-title"><Icon icon="mdi:cloud-upload-outline" /> {{ $t('uploadTo') }}</div>
          <button class="dialog-close" :aria-label="$t('close')" @click="$emit('close')"><Icon icon="mdi:close" /></button>
        </div>

        <div class="snapshot-context">
          <span class="mono">{{ snapshot.id }}</span>
          <span>{{ formatTime(snapshot.created_at) }}</span>
          <span>{{ formatBytes(snapshot.size_bytes) }}</span>
        </div>

        <div v-if="loading" class="skeleton-list" aria-hidden="true">
          <div v-for="n in 3" :key="n" class="skeleton-row"><span class="sk-check" /><span class="sk-lines" /></div>
        </div>
        <div v-else-if="error" class="inline-error">
          <Icon icon="mdi:alert-circle-outline" /> {{ error }}
        </div>
        <div v-else-if="targets.length === 0" class="empty-state">
          <p>{{ $t('noDestinationsAvailable') }}</p>
          <button class="btn primary" @click="manage"><Icon icon="mdi:cog-outline" /> {{ $t('manageDestinations') }}</button>
        </div>
        <div v-else class="target-list">
          <label v-for="d in targets" :key="d.dest.id" class="target-row" :class="{ blocked: missingCredential(d) }">
            <input v-model="selected" type="checkbox" :value="d.dest.id" :disabled="missingCredential(d)" />
            <span class="target-main">
              <span class="target-name">{{ d.dest.name }}</span>
              <span class="kind-chip">{{ $t(kindLabelKey(d.dest.kind)) }}</span>
              <span class="target-state" :class="stateClass(d)">{{ stateLabel(d) }}</span>
              <span v-if="d.alreadyUploaded" class="hint-line">{{ $t('skippedHint') }}</span>
              <span v-else-if="unreachable(d)" class="hint-line warn">{{ $t('backupTransferMayUnreachable') }}</span>
            </span>
            <button v-if="missingCredential(d)" class="btn btn-sm" @click.prevent="manage">{{ $t('setCredential') }}</button>
          </label>
        </div>

        <div class="dialog-footer">
          <span v-if="error && targets.length" class="inline-error compact">{{ error }}</span>
          <span class="spacer" />
          <button class="btn" @click="$emit('close')">{{ $t('cancel') }}</button>
          <button class="btn primary" :disabled="uploading || selected.length === 0" @click="submit">
            <Icon v-if="uploading" icon="mdi:refresh" class="spinning" />
            <Icon v-else icon="mdi:cloud-upload-outline" />
            {{ $t('uploadTo') }}（{{ selected.length }}）
          </button>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { toast } from '@/composables/useToast'
import { formatBytes } from '@/utils/format'
import { translateError } from '@/utils/i18nError'
import { i18n } from '@/utils/i18n'
import { listDestinations, getCredentialStatus, testDestination, listTransferJobs, uploadSnapshot } from '@/api/backupTransfer'
import type { SnapshotMeta } from '@/models/software'
import type { CredentialStatus, Destination, DestinationKind, TestResult } from '@/models/backupTransfer'

const props = defineProps<{ snapshot: SnapshotMeta; installedId: string }>()
const emit = defineEmits<{ close: []; queued: [] }>()
const { t } = useI18n()
const router = useRouter()

interface TargetRow {
  dest: Destination
  credential: CredentialStatus | null
  test: TestResult | null
  alreadyUploaded: boolean
}
const targets = ref<TargetRow[]>([])
const selected = ref<string[]>([])
const loading = ref(true)
const uploading = ref(false)
const error = ref('')

function translate(code: string | null | undefined): string {
  return translateError(code, t, i18n.global.te as (k: string) => boolean)
}
function formatTime(rfc: string): string {
  const d = new Date(rfc)
  return isNaN(d.getTime()) ? rfc : d.toLocaleString()
}
function kindLabelKey(kind: DestinationKind): string {
  return `backupTransferKind${kind === 'local_dir' ? 'LocalDir' : kind === 'cloud_api' ? 'CloudApi' : kind.charAt(0).toUpperCase() + kind.slice(1)}`
}
function missingCredential(row: TargetRow): boolean {
  return !row.credential?.has_secret
}
function unreachable(row: TargetRow): boolean {
  return row.test != null && !row.test.ok && !missingCredential(row)
}
function stateClass(row: TargetRow): string {
  if (missingCredential(row)) return 'bad'
  if (unreachable(row)) return 'warn'
  return 'good'
}
function stateLabel(row: TargetRow): string {
  if (missingCredential(row)) return t('credentialMissing')
  if (unreachable(row)) return t('backupTransferStatusFailed')
  return row.credential?.backend === 'LocalEncrypted' ? t('credentialLocalEncrypted') : t('credentialOsKeyring')
}

async function load() {
  loading.value = true
  error.value = ''
  try {
    const [dests, jobs] = await Promise.all([
      listDestinations(),
      listTransferJobs(props.installedId).catch(() => []),
    ])
    const done = new Set(
      jobs
        .filter((j) => j.snapshot_id === props.snapshot.id && (j.status === 'Succeeded' || j.status === 'Skipped'))
        .map((j) => j.destination_id),
    )
    const rows: TargetRow[] = []
    for (const dest of dests.filter((d) => d.enabled && !d.deleted_at)) {
      const credential = await getCredentialStatus(dest.id).catch(() => null)
      const test = await testDestination(dest.id).catch(() => null)
      rows.push({ dest, credential, test, alreadyUploaded: done.has(dest.id) })
    }
    targets.value = rows
    // 默认全选”可上传”目标（凭证已设、未成功上传过）；不可达仍可选，允许重试
    selected.value = rows
      .filter((r) => !missingCredential(r) && !r.alreadyUploaded)
      .map((r) => r.dest.id)
  } catch (e) {
    error.value = translate(String(e))
  } finally {
    loading.value = false
  }
}

function manage() {
  emit('close')
  void router.push({ path: '/settings', query: { tab: 'backupDestinations' } })
}

async function submit() {
  if (uploading.value || selected.value.length === 0) return
  uploading.value = true
  try {
    await uploadSnapshot(props.installedId, props.snapshot.id, selected.value)
    emit('close')
    toast(t('uploadQueued'), 'ok', 5000)
    emit('queued')
  } catch (e) {
    error.value = translate(String(e))
  } finally {
    uploading.value = false
  }
}

onMounted(load)
</script>

<style scoped>
.overlay {
  position: fixed; inset: 0; z-index: 60;
  display: flex; align-items: center; justify-content: center;
  background: oklch(0 0 0 / 0.5);
}
.dialog {
  width: 640px; max-width: 96vw; max-height: 90vh;
  display: flex; flex-direction: column; gap: 12px;
  padding: 20px; border: 0; border-radius: var(--radius-lg);
  background: var(--color-popover); box-shadow: var(--shadow-popover);
}
.dialog-head { display: flex; align-items: center; justify-content: space-between; flex: none; }
.dialog-title { display: flex; align-items: center; gap: 8px; font-size: 15px; font-weight: 500; }
.dialog-title svg { width: 16px; height: 16px; color: var(--color-primary); }
.snapshot-context { display: flex; gap: 12px; flex-wrap: wrap; font-size: 11px; color: var(--color-muted-foreground); }
.target-list { flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 4px; }
.target-row { display: flex; align-items: center; gap: 12px; padding: 8px 12px; min-height: 44px; border-radius: var(--radius-md); cursor: pointer; }
.target-row:hover { background: var(--color-muted); }
.target-row.blocked { cursor: default; }
.target-row input[type='checkbox'] { width: 16px; height: 16px; flex: none; accent-color: var(--color-primary); }
.target-main { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; flex: 1; min-width: 0; }
.target-name { font-size: 13px; color: var(--color-foreground); }
.kind-chip { font-size: 11px; padding: 2px 8px; border-radius: var(--radius-sm); background: color-mix(in oklch, var(--color-primary) 12%, transparent); color: var(--color-primary); }
.target-state { font-size: 11px; }
.target-state.good { color: var(--color-success); }
.target-state.warn { color: var(--color-warning); }
.target-state.bad { color: var(--color-destructive); }
.hint-line { width: 100%; font-size: 11px; color: var(--color-muted-foreground); }
.hint-line.warn { color: var(--color-warning); }
.empty-state, .inline-error { display: flex; flex-direction: column; align-items: center; gap: 12px; padding: 24px 0; font-size: 13px; color: var(--color-muted-foreground); text-align: center; }
.inline-error { color: var(--color-destructive); flex-direction: row; overflow-wrap: anywhere; }
.inline-error.compact { font-size: 11px; padding: 0; }
.skeleton-list { display: flex; flex-direction: column; }
.skeleton-row { display: flex; align-items: center; gap: 12px; padding: 12px; }
.sk-check, .sk-lines { display: block; background: var(--color-muted); border-radius: var(--radius-sm); animation: pulse 1.2s ease-in-out infinite; }
.sk-check { width: 16px; height: 16px; }
.sk-lines { width: 60%; height: 20px; }
@keyframes pulse { 50% { opacity: 0.5; } }
.dialog-footer { display: flex; align-items: center; gap: 8px; flex: none; padding-top: 12px; border-top: 1px solid var(--color-border); }
.spacer { flex: 1; }
@media (prefers-reduced-motion: reduce) { .sk-check, .sk-lines { animation: none; } }
</style>
