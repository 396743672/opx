<template>
  <div class="backup-dest-tab">
    <!-- 显式保存心智：目的地配置只在本 tab 可写，软件备份/整机备份只读引用（不共用全局 settings watch） -->
    <div class="save-hint">
      <Icon icon="mdi:information-outline" />
      <span>{{ $t('backupDestinationsSaveHint') }}</span>
    </div>

    <div v-if="degraded" class="warn-banner">
      <Icon icon="mdi:alert-outline" />
      <span>{{ $t('credentialDegradedBanner') }}</span>
    </div>

    <div class="section-head">
      <div>
        <h3 class="section-title">{{ $t('backupDestinations') }}</h3>
        <p class="section-desc">{{ $t('backupDestinationsDesc') }}</p>
      </div>
      <button v-if="isDesktop" class="btn primary" @click="openAdd">
        <Icon icon="mdi:plus" /> {{ $t('addDestination') }}
      </button>
      <span v-else class="desktop-only">{{ $t('backupTransferDesktopOnly') }}</span>
    </div>

    <div v-if="loading" class="skeleton-list" aria-hidden="true">
      <div v-for="n in 3" :key="n" class="skeleton-row">
        <span class="sk-badge" /><span class="sk-lines" /><span class="sk-switch" />
      </div>
    </div>
    <div v-else-if="loadError" class="error-state">
      <Icon icon="mdi:alert-circle-outline" />
      <span>{{ loadError }}</span>
      <button class="btn" @click="load"><Icon icon="mdi:refresh" /> {{ $t('backupTransferRefresh') }}</button>
    </div>
    <div v-else-if="destinations.length === 0" class="empty-state">
      <p>{{ $t('noDestinations') }}</p>
      <button v-if="isDesktop" class="btn primary" @click="openAdd"><Icon icon="mdi:plus" /> {{ $t('addDestination') }}</button>
    </div>
    <div v-else class="dest-list divide-y divide-border">
      <div v-for="d in destinations" :key="d.id" class="dest-row" :class="{ dimmed: !d.enabled }">
        <div class="dest-main">
          <div class="dest-title">
            <span class="dest-name">{{ d.name }}</span>
            <span class="kind-chip">{{ $t(kindLabelKey(d.kind)) }}</span>
            <span v-if="d.cloud_provider" class="kind-chip">{{ d.cloud_provider === 'baidu' ? $t('backupTransferKindBaidu') : d.cloud_provider }}</span>
          </div>
          <div class="dest-meta">
            <span class="mono address" :title="addressOf(d)">{{ addressOf(d) }}</span>
            <span class="instances" :title="instanceNames(d)">{{ instanceSummary(d) }}</span>
            <span>{{ $t('keepCount', { n: d.keep_count }) }}</span>
          </div>
        </div>

        <div class="dest-side">
          <div class="status-line">
            <span class="dot" :class="credClass(d)" />
            <span>{{ $t(credLabelKey(d)) }}</span>
            <span class="sep">·</span>
            <span class="dot" :class="testClass(d)" />
            <span>{{ testLabel(d) }}</span>
          </div>
          <div v-if="testError(d)" class="test-error">{{ testError(d) }}</div>
          <div class="row-actions">
            <label class="auto-switch">
              <SwitchBtn v-if="isDesktop" :model-value="d.auto_upload" @update:model-value="(v) => onAutoUpload(d, v)" />
              <span class="readonly-switch" :class="{ on: d.auto_upload }" aria-hidden="true" v-else />
              <span>{{ d.auto_upload ? $t('autoUpload') : $t('manualOnly') }}</span>
            </label>
            <button v-if="isDesktop" class="btn btn-sm" :disabled="!!testing[d.id]" @click="runTest(d)">
              <Icon v-if="!testing[d.id]" icon="mdi:link-variant" />
              <Icon v-else icon="mdi:refresh" class="spinning" />
              {{ $t('testConnection') }}
            </button>
            <button v-if="isDesktop" class="btn btn-sm" @click="openEdit(d)"><Icon icon="mdi:pencil" /> {{ $t('editDestination') }}</button>
            <button v-if="isDesktop" class="btn btn-sm danger" @click="remove(d)"><Icon icon="mdi:delete-outline" /> {{ $t('deleteDestination') }}</button>
          </div>
        </div>
      </div>
    </div>

    <details class="policy">
      <summary>{{ $t('backupTransferPolicy') }}</summary>
      <div v-if="policy" class="policy-grid">
        <div v-for="p in policyRows" :key="p.key"><span>{{ p.key }}</span><code>{{ p.value }}</code></div>
      </div>
    </details>

    <div v-if="isDesktop" class="save-bar">
      <span v-if="dirtyIds.length" class="unsaved"><Icon icon="mdi:circle-outline" /> {{ $t('backupDestinationsUnsaved') }}</span>
      <span class="spacer" />
      <button class="btn primary" :disabled="saving || dirtyIds.length === 0" @click="saveAll">
        <Icon v-if="saving" icon="mdi:refresh" class="spinning" />
        {{ $t('backupDestinationsSave') }}
      </button>
    </div>

    <DestinationWizard
      v-if="wizardVisible"
      :dest="editingDest"
      :instances="instances"
      :degraded="degraded"
      :has-credential="!!(editingDest && credStatus[editingDest.id]?.has_secret)"
      @close="wizardVisible = false"
      @saved="onWizardSaved"
      @persisted="onWizardPersisted"
      @degraded="onCredentialDegraded"
    />
  </div>
</template>

<script setup lang="ts">
import { onDataRefresh } from '@/composables/useDataRefresh'
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import SwitchBtn from '@/components/SwitchBtn.vue'
import DestinationWizard from './DestinationWizard.vue'
import { kindLabelKey } from './destinationKind'
import { invoke } from '@/utils/ipc'
import { listen, isDesktop, type UnlistenFn } from '@/utils/transport'
import { translateError } from '@/utils/i18nError'
import { i18n } from '@/utils/i18n'
import { confirmAsync } from '@/composables/useConfirm'
import { toast } from '@/composables/useToast'
import {
  deleteDestination, getCredentialStatus, getTransferPolicy, listDestinations,
  saveDestination, setAutoUpload, testDestination,
} from '@/api/backupTransfer'
import type { InstalledSoftware } from '@/models/software'
import type {
  BackendKind, CredentialDegradedEvent, CredentialStatus, Destination,
  TestResult, TransferPolicy,
} from '@/models/backupTransfer'

const { t } = useI18n()
const destinations = ref<Destination[]>([])
const credStatus = reactive<Record<string, CredentialStatus>>({})
const originalAutoUpload = reactive<Record<string, boolean>>({})
const testResults = reactive<Record<string, TestResult>>({})
const testing = reactive<Record<string, boolean>>({})
const dirtyIds = ref<string[]>([])
const loading = ref(false)
const loadError = ref('')
const saving = ref(false)
const degraded = ref(false)
const wizardVisible = ref(false)
const editingDest = ref<Destination | null>(null)
const instances = ref<InstalledSoftware[]>([])
const policy = ref<TransferPolicy | null>(null)
let unlistenDegraded: UnlistenFn | null = null

function translate(code: string | null | undefined): string {
  return translateError(code, t, i18n.global.te as (k: string) => boolean)
}

function addressOf(d: Destination): string {
  if (d.kind === 'local_dir') return d.remote_base
  if (d.kind === 'sftp' || d.kind === 'ftps') return `${d.host ?? ''}${d.port ? `:${d.port}` : ''} · ${d.remote_base}`
  return d.remote_base
}
function credClass(d: Destination): string {
  const s = credStatus[d.id]
  if (!s?.has_secret) return 'muted'
  return s.backend === 'OsKeyring' ? 'good' : 'warn'
}
function credLabelKey(d: Destination): string {
  const s = credStatus[d.id]
  if (!s?.has_secret) return 'credentialMissing'
  return s.backend === 'OsKeyring' ? 'credentialOsKeyring' : 'credentialLocalEncrypted'
}
function testClass(d: Destination): string {
  const r = testResults[d.id]
  return !r ? 'muted' : r.ok ? 'good' : 'bad'
}
function testLabel(d: Destination): string {
  const r = testResults[d.id]
  return !r ? t('notTested') : r.ok ? t('connected', { ms: r.latency_ms }) : t('backupTransferStatusFailed')
}
function testError(d: Destination): string {
  const r = testResults[d.id]
  return r && !r.ok ? translate(r.error_code) : ''
}
function instanceNames(d: Destination): string {
  const sep = i18n.global.locale.value === 'zh-CN' ? '、' : ', '
  return d.installed_ids.length
    ? d.installed_ids.map((id) => instances.value.find((i) => i.id === id)?.name ?? id).join(sep)
    : t('allInstances')
}
function instanceSummary(d: Destination): string {
  if (!d.installed_ids.length) return t('allInstances')
  const sep = i18n.global.locale.value === 'zh-CN' ? '：' : ': '
  return `${t('backupTransferInstanceCount', { n: d.installed_ids.length })}${sep}${instanceNames(d)}`
}

const policyRows = computed(() => policy.value
  ? Object.entries(policy.value).map(([key, value]) => ({ key, value: String(value) }))
  : [])

function markDirty(id: string) {
  if (!dirtyIds.value.includes(id)) dirtyIds.value = [...dirtyIds.value, id]
}

async function load() {
  loading.value = true
  loadError.value = ''
  try {
    // 后端 list_destinations 返回含软删除项（deleted_at 非空），列表只显示未删除的目的地
    destinations.value = (await listDestinations()).filter((d) => !d.deleted_at)
    for (const d of destinations.value) {
      if (!d.id) continue
      originalAutoUpload[d.id] = d.auto_upload
      try {
        credStatus[d.id] = await getCredentialStatus(d.id)
        if (credStatus[d.id].backend === 'LocalEncrypted') degraded.value = true
      } catch {
        credStatus[d.id] = { backend: null, has_secret: false }
      }
    }
  } catch (e) {
    loadError.value = translate(String(e))
    // 失败保留旧数据，不清空列表
  } finally {
    loading.value = false
  }
}

function onCredentialDegraded(backend: BackendKind) {
  degraded.value = true
  if (backend === 'LocalEncrypted') {
    for (const d of destinations.value) {
      if (credStatus[d.id]) credStatus[d.id] = { ...credStatus[d.id], backend: 'LocalEncrypted' }
    }
  }
}

function openAdd() {
  editingDest.value = null
  wizardVisible.value = true
}
function openEdit(d: Destination) {
  editingDest.value = d
  wizardVisible.value = true
}
function onWizardSaved(dest: Destination, backend: BackendKind | null) {
  const idx = destinations.value.findIndex((x) => x.id === dest.id)
  if (idx >= 0) destinations.value.splice(idx, 1, dest)
  else destinations.value = [...destinations.value, dest]
  dirtyIds.value = dirtyIds.value.filter((id) => id !== dest.id)
  if (dest.id) credStatus[dest.id] = {
    backend: backend ?? dest.credential_backend_hint,
    has_secret: credStatus[dest.id]?.has_secret ?? false,
  }
  wizardVisible.value = false
  toast(t('backupTransferDestSaved'), 'ok')
}

// 向导里点「测试连接」会先把草稿落盘（test 命令只认已保存配置）：
// 同步进列表，避免测完直接关掉向导后列表与磁盘不一致。
function onWizardPersisted(dest: Destination) {
  const idx = destinations.value.findIndex((x) => x.id === dest.id)
  if (idx >= 0) destinations.value.splice(idx, 1, dest)
  else destinations.value = [...destinations.value, dest]
}

function onAutoUpload(d: Destination, enabled: boolean) {
  d.auto_upload = enabled
  markDirty(d.id)
}

async function runTest(d: Destination) {
  testing[d.id] = true
  try {
    testResults[d.id] = await testDestination(d.id)
  } catch (e) {
    testResults[d.id] = { ok: false, latency_ms: 0, error_code: String(e) }
  } finally {
    testing[d.id] = false
  }
}

async function remove(d: Destination) {
  if (!(await confirmAsync(t('deleteDestinationConfirm', { name: d.name }), { danger: true }))) return
  try {
    await deleteDestination(d.id)
    destinations.value = destinations.value.filter((x) => x.id !== d.id)
    dirtyIds.value = dirtyIds.value.filter((id) => id !== d.id)
    toast(t('backupTransferDestDeleted'), 'ok')
  } catch (e) {
    // 失败时该行保留（ui-judgment §二）
    toast(translate(String(e)), 'err')
  }
}

async function saveAll() {
  if (saving.value || dirtyIds.value.length === 0) return
  saving.value = true
  const failed: string[] = []
  for (const id of dirtyIds.value.slice()) {
    const d = destinations.value.find((x) => x.id === id)
    if (!d) continue
    // 自动上传目标必须带显式实例集（后端按成员语义 disable）：空集保存前展开为当前全部实例
    if (d.auto_upload && d.installed_ids.length === 0) {
      const all = instances.value.map((i) => i.id)
      if (!all.length) {
        failed.push(t('backupTransferAutoUploadNeedsInstances'))
        continue
      }
      d.installed_ids = all
    }
    try {
      await saveDestination({ ...d })
      // 自动上传是 Destination 字段，显式保存时才写入；按实例下发用 §7 set_auto_upload
      if (d.auto_upload !== originalAutoUpload[id]) {
        for (const installedId of d.installed_ids) {
          await setAutoUpload(installedId, [d.id], d.auto_upload)
        }
        originalAutoUpload[id] = d.auto_upload
      }
      dirtyIds.value = dirtyIds.value.filter((x) => x !== id)
    } catch (e) {
      failed.push(translate(String(e)))
      // 保留未保存项与表单内容，不静默回滚
    }
  }
  saving.value = false
  if (failed.length) toast(failed.join(' · '), 'err')
  else toast(t('backupDestinationsSaved'), 'ok')
}

onMounted(async () => {
  unlistenDegraded = await listen<CredentialDegradedEvent>('backup-credential-degraded', (e) => {
    degraded.value = true
    const d = destinations.value.find((x) => x.id === e.payload.destination_id)
    if (d) {
      credStatus[d.id] = { ...(credStatus[d.id] ?? { has_secret: true }), backend: e.payload.backend }
      testResults[d.id] = { ok: false, latency_ms: 0, error_code: e.payload.reason }
    }
  })
  await refreshBackupData()
})

onDataRefresh(async () => {
  dirtyIds.value = []
  editingDest.value = null
  wizardVisible.value = false
  for (const id of Object.keys(testResults)) delete testResults[id]
  await refreshBackupData()
})

async function refreshBackupData() {
  await load()
  try {
    instances.value = await invoke<InstalledSoftware[]>('list_installed_software')
  } catch {
    instances.value = []
  }
  try {
    policy.value = await getTransferPolicy()
  } catch {
    policy.value = null
  }
}

onUnmounted(() => {
  unlistenDegraded?.()
  unlistenDegraded = null
})
</script>

<style scoped>
.backup-dest-tab { display: flex; flex-direction: column; gap: 12px; padding: 12px 20px 20px; container-type: inline-size; }
.save-hint { display: flex; align-items: center; gap: 8px; padding: 8px 12px; font-size: 12px; border-radius: var(--radius-md); background: var(--color-muted); color: var(--color-muted-foreground); }
.save-hint svg { width: 14px; height: 14px; flex: none; }
.warn-banner { display: flex; align-items: flex-start; gap: 8px; padding: 8px 12px; font-size: 12px; line-height: 1.5; border-radius: var(--radius-md); background: color-mix(in oklch, var(--color-warning) 12%, transparent); color: var(--color-warning); }
.warn-banner svg { width: 16px; height: 16px; flex: none; }
.section-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; }
.section-title { font-size: 15px; font-weight: 500; color: var(--color-foreground); }
.section-desc { font-size: 12px; color: var(--color-muted-foreground); margin-top: 2px; }
.desktop-only { font-size: 12px; color: var(--color-muted-foreground); }
.dest-row { display: flex; flex-wrap: wrap; gap: 10px 16px; align-items: flex-start; padding: 12px 0; min-height: 44px; }
.dest-row.dimmed { opacity: 0.82; }
.dest-main { flex: 1 1 280px; min-width: 0; }
.dest-title { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.dest-name { font-size: 13px; color: var(--color-foreground); }
.kind-chip { font-size: 11px; padding: 2px 8px; border-radius: var(--radius-sm); background: color-mix(in oklch, var(--color-primary) 12%, transparent); color: var(--color-primary); white-space: nowrap; }
.dest-meta { display: flex; gap: 4px 12px; flex-wrap: wrap; margin-top: 4px; font-size: 11px; color: var(--color-muted-foreground); }
.dest-meta > span { min-width: 0; }
.address { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.instances { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.dest-side { display: flex; flex-direction: column; gap: 8px; align-items: flex-end; flex: 0 1 auto; min-width: 0; max-width: 100%; }
.status-line { display: flex; align-items: center; justify-content: flex-end; flex-wrap: wrap; gap: 4px 8px; font-size: 11px; color: var(--color-muted-foreground); }
.dot { width: 7px; height: 7px; border-radius: 50%; background: var(--color-border); }
.dot.good { background: var(--color-success); }
.dot.warn { background: var(--color-warning); }
.dot.bad { background: var(--color-destructive); }
.sep { color: var(--color-border); }
.test-error { font-size: 11px; color: var(--color-destructive); overflow-wrap: anywhere; max-width: 280px; }
.row-actions { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; justify-content: flex-end; }
.auto-switch { display: inline-flex; align-items: center; gap: 8px; font-size: 11px; color: var(--color-muted-foreground); }
.readonly-switch { width: 36px; height: 20px; border-radius: 999px; background: var(--color-border); }
.readonly-switch.on { background: var(--color-primary); }
.btn-sm { height: 28px; padding: 0 8px; font-size: 12px; }
.empty-state, .error-state { display: flex; flex-direction: column; align-items: center; gap: 12px; padding: 24px 0; font-size: 13px; color: var(--color-muted-foreground); text-align: center; }
.error-state { color: var(--color-destructive); }
.error-state svg { width: 20px; height: 20px; }
.skeleton-list { display: flex; flex-direction: column; }
.skeleton-row { display: flex; align-items: center; gap: 12px; padding: 12px 0; border-bottom: 1px solid var(--color-border); }
.sk-badge, .sk-lines, .sk-switch { display: block; background: var(--color-muted); border-radius: var(--radius-sm); animation: pulse 1.2s ease-in-out infinite; }
.sk-badge { width: 48px; height: 16px; }
.sk-lines { width: 55%; height: 28px; }
.sk-switch { margin-left: auto; width: 36px; height: 20px; border-radius: 999px; }
@keyframes pulse { 50% { opacity: 0.5; } }
.policy { font-size: 12px; color: var(--color-muted-foreground); }
.policy summary { cursor: pointer; }
.policy-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 4px 16px; margin-top: 8px; }
.policy-grid > div { display: flex; justify-content: space-between; gap: 8px; }
.policy-grid code { font-family: var(--font-mono); color: var(--color-foreground); }
.save-bar { display: flex; align-items: center; gap: 12px; padding-top: 12px; border-top: 1px solid var(--color-border); }
.unsaved { display: inline-flex; align-items: center; gap: 8px; font-size: 12px; color: var(--color-warning); }
.unsaved svg { width: 12px; height: 12px; }
.spacer { flex: 1; }
/* 窄容器（含英文长文案）下右侧操作区换行到下方并左对齐，避免状态与按钮被裁切 */
@container (max-width: 760px) {
  .dest-side { align-items: flex-start; }
  .status-line, .row-actions { justify-content: flex-start; }
  .test-error { max-width: 100%; }
}
@media (prefers-reduced-motion: reduce) {
  .sk-badge, .sk-lines, .sk-switch { animation: none; }
}
</style>
