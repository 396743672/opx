<template>
  <div class="backup-sync-tab">
    <!-- 两套保存心智的视觉区分：本 tab 固定提示 + 底部保存按钮，字段不进全局 settings/watch -->
    <div class="save-hint">
      <Icon icon="mdi:information-outline" />
      <span>{{ $t('backupSyncSaveHint') }}</span>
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

    <!-- 从远端恢复（04 Spec D2）：整区桌面独占；下载是即时动作，不进 destinations.json、不进保存心智 -->
    <section v-if="isDesktop" class="remote-restore">
      <div class="section-head">
        <div>
          <h3 class="section-title">{{ $t('backupTransferRemoteRestoreTitle') }}</h3>
          <p class="section-desc">{{ $t('backupTransferRemoteRestoreDesc') }}</p>
        </div>
      </div>

      <div class="restore-selects">
        <label class="field">
          <span>{{ $t('backupTransferSelectDestination') }}</span>
          <select v-model="restoreDestId" :disabled="downloading" @change="onRestoreDestChange">
            <option value="">{{ $t('backupTransferSelectDestination') }}</option>
            <option v-for="d in destinations" :key="d.id" :value="d.id">{{ d.name }}</option>
          </select>
        </label>
        <label class="field">
          <span>{{ $t('backupTransferSelectRemoteBackup') }}</span>
          <select v-model="restoreRemoteKey" :disabled="downloading || remoteLoading || !restoreDestId">
            <option value="">{{ $t('backupTransferSelectRemoteBackup') }}</option>
            <option v-for="r in remoteRows" :key="r.key" :value="r.key">{{ r.filename }}</option>
          </select>
        </label>
        <label class="field">
          <span>{{ $t('backupTransferSelectTargetInstance') }}</span>
          <select v-model="targetInstalledId" :disabled="downloading">
            <option value="">{{ $t('backupTransferSelectTargetInstance') }}</option>
            <option v-for="i in instances" :key="i.id" :value="i.id">{{ i.name }} · {{ i.version }}</option>
          </select>
        </label>
      </div>

      <!-- 加载：骨架，形状对齐 .dest-row（一个页面一种加载处理） -->
      <div v-if="remoteLoading" class="skeleton-list" aria-hidden="true">
        <div v-for="n in 3" :key="n" class="skeleton-row">
          <span class="sk-badge" /><span class="sk-lines" /><span class="sk-switch" />
        </div>
      </div>

      <!-- 错误：就地保留已选项；仅可重试类（Unreachable/Timeout）给「重试」 -->
      <div v-else-if="remoteError" class="error-state">
        <Icon icon="mdi:alert-circle-outline" />
        <span>{{ remoteError }}</span>
        <button v-if="remoteRetryable" class="btn" @click="loadRemoteBackups">
          <Icon icon="mdi:refresh" /> {{ $t('backupTransferRetry') }}
        </button>
      </div>

      <!-- 未选目的地：不谎报「无备份」 -->
      <div v-else-if="!restoreDestId" class="empty-state">
        <p>{{ $t('backupTransferSelectDestination') }}</p>
      </div>

      <!-- 空：不显示裸空列表，主按钮禁用 -->
      <div v-else-if="remoteRows.length === 0" class="empty-state">
        <p>{{ $t('backupTransferRemoteNoBackup') }}</p>
        <button class="btn" @click="loadRemoteBackups"><Icon icon="mdi:refresh" /> {{ $t('backupTransferRefresh') }}</button>
      </div>

      <!-- 远端备份列表：只列 snapshot_zip；key 不透明，仅作命令入参 -->
      <div v-else class="dest-list divide-y divide-border">
        <label
          v-for="r in remoteRows"
          :key="r.key"
          class="dest-row remote-row"
          :class="{ selected: r.key === restoreRemoteKey }"
        >
          <input v-model="restoreRemoteKey" type="radio" name="remote-backup" :value="r.key" :disabled="downloading" />
          <div class="dest-main">
            <div class="dest-title">
              <span class="mono filename" :title="r.key">{{ r.filename }}</span>
              <span class="kind-chip">{{ r.has_manifest ? $t('backupTransferMetaSourceSidecar') : $t('backupTransferManualMetaTitle') }}</span>
            </div>
            <div class="dest-meta">
              <span class="mono">{{ r.snapshot_id }}</span>
              <span class="tnum">{{ r.timeLabel }}</span>
              <span class="tnum">{{ r.sizeLabel }}</span>
            </div>
            <div v-if="!r.has_checksum" class="test-error">{{ $t('backupTransferChecksumMissing') }}</div>
          </div>
        </label>
      </div>

      <!-- 下载中：进度条为唯一进度形态（不弹 Toast、不画取消按钮） -->
      <div v-if="progress && (downloading || restoreResult)" class="download-progress">
        <div class="progress-line">
          <span>{{ phaseLabel(progress.phase) }}</span>
          <span class="progress-text tnum">{{ progressText }}</span>
        </div>
        <div class="progress-track" role="progressbar" :aria-valuenow="progressWidth" aria-valuemin="0" aria-valuemax="100">
          <div class="progress-fill" :style="{ width: `${progressWidth}%` }" />
        </div>
      </div>

      <!-- 失败：就地中文原因；仅可重试类给「重试」，失败数据不消失 -->
      <div v-if="restoreError" class="error-state">
        <Icon icon="mdi:alert-circle-outline" />
        <span>{{ restoreError }}</span>
        <button v-if="restoreRetryable && !downloading" class="btn" @click="startDownload">
          <Icon icon="mdi:refresh" /> {{ $t('backupTransferRetry') }}
        </button>
      </div>

      <!-- 成功：就地 manifest_source 标记 + 下一步引导（瞬时 Toast 只报已完成） -->
      <div v-if="manifestApplied && !manualVisible" class="dest-row restore-result">
        <div class="dest-main">
          <div class="dest-title">
            <span class="kind-chip">{{ manifestSourceLabel(manifestApplied) }}</span>
            <span v-if="restoreResult" class="mono">{{ restoreResult.snapshot_id }}</span>
          </div>
          <div class="dest-meta"><span>{{ $t('backupTransferRemoteRestoreDesc') }}</span></div>
        </div>
      </div>

      <!-- 旧备份（manifest_source=none）：就地展开手动补录，不新建页面/弹层 -->
      <div v-if="manualVisible" class="manual-meta">
        <div class="dest-row">
          <div class="dest-main">
            <div class="dest-title"><span class="section-title">{{ $t('backupTransferManualMetaTitle') }}</span></div>
            <p class="section-desc">{{ $t('backupTransferManualMetaHint') }}</p>
            <div class="dest-meta">
              <span class="mono">{{ readonlyMeta.snapshot_id }}</span>
              <span>{{ $t('snapshotSize') }}：<span class="tnum">{{ formatSize(readonlyMeta.size_bytes) }}</span></span>
              <span>{{ $t('snapshotVersion') }}：<span class="tnum">{{ manualMajorVersion ?? '—' }}</span></span>
            </div>
          </div>
        </div>
        <div class="manual-fields">
          <label class="field">
            <span>{{ $t('backupTransferFieldSourceKey') }}</span>
            <input v-model="manualForm.source_key" list="manual-source-keys" autocomplete="off" :disabled="manualSaving" @blur="validateManualField('source_key')" />
            <datalist id="manual-source-keys">
              <option v-for="i in instances" :key="i.id" :value="i.key">{{ i.name }}</option>
            </datalist>
            <span v-if="manualErrors.source_key" class="field-error">{{ manualErrors.source_key }}</span>
          </label>
          <label class="field">
            <span>{{ $t('backupTransferFieldSourceVersion') }}</span>
            <input v-model="manualForm.source_version" autocomplete="off" :disabled="manualSaving" @blur="validateManualField('source_version')" />
            <span v-if="manualErrors.source_version" class="field-error">{{ manualErrors.source_version }}</span>
          </label>
          <label class="field">
            <span>{{ $t('backupTransferFieldCreatedAt') }}</span>
            <input v-model="manualForm.created_at" type="datetime-local" :disabled="manualSaving" @blur="validateManualField('created_at')" />
            <span v-if="manualErrors.created_at" class="field-error">{{ manualErrors.created_at }}</span>
          </label>
          <label class="field">
            <span>{{ $t('snapshotNamePlaceholder') }}</span>
            <input v-model="manualForm.name" autocomplete="off" :disabled="manualSaving" />
          </label>
          <label class="field">
            <span>{{ $t('snapshotNotePlaceholder') }}</span>
            <input v-model="manualForm.note" autocomplete="off" :disabled="manualSaving" />
          </label>
        </div>
        <div v-if="manualError" class="test-error manual-error">{{ manualError }}</div>
        <div class="restore-actions">
          <button
            class="btn primary"
            :disabled="manualSaving || !manualForm.source_key.trim() || !manualForm.source_version.trim() || !manualForm.created_at"
            @click="submitManual"
          >
            <Icon v-if="manualSaving" icon="mdi:refresh" class="spinning" />
            {{ $t('backupTransferMetaSourceManual') }}
          </button>
        </div>
      </div>

      <div class="restore-actions">
        <button
          class="btn primary"
          :disabled="!restoreDestId || !restoreRemoteKey || !targetInstalledId || downloading || manualVisible"
          @click="startDownload"
        >
          <Icon v-if="downloading" icon="mdi:refresh" class="spinning" />
          <Icon v-else icon="mdi:download" />
          {{ $t('backupTransferDownload') }}
        </button>
      </div>
    </section>

    <!-- 整机快照与灾难还原（桌面独占）：立即执行命令，不进 dirtyIds / 全局 settings watch / save-bar -->

    <div v-if="isDesktop" class="save-bar">
      <span v-if="dirtyIds.length" class="unsaved"><Icon icon="mdi:circle-outline" /> {{ $t('backupSyncUnsaved') }}</span>
      <span class="spacer" />
      <button class="btn primary" :disabled="saving || dirtyIds.length === 0" @click="saveAll">
        <Icon v-if="saving" icon="mdi:refresh" class="spinning" />
        {{ $t('backupSyncSave') }}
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
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import SwitchBtn from '@/components/SwitchBtn.vue'
import DestinationWizard from './DestinationWizard.vue'
import { invoke } from '@/utils/ipc'
import { listen, isDesktop, type UnlistenFn } from '@/utils/transport'
import { translateError } from '@/utils/i18nError'
import { formatBytes } from '@/utils/format'
import { i18n } from '@/utils/i18n'
import { confirmAsync } from '@/composables/useConfirm'
import { toast } from '@/composables/useToast'
import {
  deleteDestination, downloadRemoteBackup, getCredentialStatus, getTransferPolicy,
  importRemoteManifest, listDestinations, listRemoteBackups,
  saveDestination, setAutoUpload, testDestination,
} from '@/api/backupTransfer'
import type { InstalledSoftware } from '@/models/software'
import type {
  BackendKind, BackupRestoreCompletedEvent, BackupRestoreProgressEvent,
  CredentialDegradedEvent, CredentialStatus, Destination, DestinationKind,
  DownloadResult, ManifestSource, ManualSnapshotMeta, RemoteBackupEntry,
  RemoteBackupRow, RestorePhase, TestResult, TransferPolicy,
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

// ---------------- 从远端恢复（04 Spec §3.5 / §4.10） ----------------
const restoreDestId = ref('')
const restoreRemoteKey = ref('')
const targetInstalledId = ref('')
const remoteEntries = ref<RemoteBackupEntry[]>([])
const remoteLoading = ref(false)
const remoteError = ref('')
const remoteRetryable = ref(false)
const downloading = ref(false)
const progress = ref<BackupRestoreProgressEvent | null>(null)
const restoreResult = ref<DownloadResult | null>(null)
const restoreError = ref('')
const restoreRetryable = ref(false)
const manifestApplied = ref<ManifestSource | null>(null)
/** 只处理当前这次下载的事件，避免其它目的地/历史事件串进本区。 */
const activeRestore = ref<{ destId: string; snapshotId: string } | null>(null)
/** 事件 payload 的 error_code 是裸 i18n:key（不经过 ipc.ts 转译），保留它判定可重试性。 */
const completedEvent = ref<BackupRestoreCompletedEvent | null>(null)
const readonlyMeta = reactive({ snapshot_id: '', size_bytes: 0 })
const manualVisible = ref(false)
const manualSaving = ref(false)
const manualError = ref('')
const manualForm = reactive({ source_key: '', source_version: '', created_at: '', name: '', note: '' })
const manualErrors = reactive({ source_key: '', source_version: '', created_at: '' })
let unlistenProgress: UnlistenFn | null = null
let unlistenCompleted: UnlistenFn | null = null

// ---------------- 整机快照与灾难还原（01-spec §7.3 / 02-ui-design §3） ----------------

function translate(code: string | null | undefined): string {
  return translateError(code, t, i18n.global.te as (k: string) => boolean)
}

/** 5 个 phase 中只有 3 个有新 key；verifying/done 复用既有 key（交付总监裁决，契约仍 20 个 key）。 */
const PHASE_LABEL_KEYS: Record<RestorePhase, string> = {
  listing: 'backupTransferPhaseListing',
  downloading: 'backupTransferPhaseDownloading',
  verifying: 'phaseVerifying',
  landing: 'backupTransferPhaseLanding',
  done: 'phaseDone',
}
function phaseLabel(p: RestorePhase): string {
  return t(PHASE_LABEL_KEYS[p])
}
function manifestSourceLabel(s: ManifestSource): string {
  return s === 'sidecar' ? t('backupTransferMetaSourceSidecar') : t('backupTransferMetaSourceManual')
}
function formatTime(rfc: string): string {
  const d = new Date(rfc)
  return isNaN(d.getTime()) ? rfc : d.toLocaleString()
}
function formatSize(n: number): string {
  return n > 0 ? formatBytes(n) : '—'
}

function kindLabelKey(kind: DestinationKind): string {
  return `backupTransferKind${kind === 'local_dir' ? 'LocalDir' : kind === 'cloud_api' ? 'CloudApi' : kind.charAt(0).toUpperCase() + kind.slice(1)}`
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

/** 只列 snapshot_zip 行；sidecar 行由 has_manifest/has_checksum 表达，不单独渲染（§3.5）。 */
const remoteRows = computed<RemoteBackupRow[]>(() => remoteEntries.value
  .filter((e) => e.kind === 'snapshot_zip')
  .map((e) => ({
    ...e,
    sizeLabel: formatSize(e.size_bytes),
    timeLabel: e.modified_at ? formatTime(e.modified_at) : '—',
  })))

const progressWidth = computed(() => {
  const p = progress.value
  if (!p) return 0
  if (p.phase === 'done') return 100
  if (p.bytes_total > 0) {
    const pct = p.percent > 0 ? p.percent : (p.bytes_downloaded / p.bytes_total) * 100
    return Math.min(100, Math.max(0, Math.round(pct)))
  }
  // 总量未知（WebDAV/FTPS 常不报 size）：按已下载字节对数推进、封顶 95%，不谎报完成（AC-10）
  return Math.min(95, 10 + Math.round(10 * Math.log10(p.bytes_downloaded + 1)))
})

const progressText = computed(() => {
  const p = progress.value
  if (!p) return ''
  if (p.bytes_total > 0) {
    return t('backupTransferProgressText', {
      sent: formatBytes(p.bytes_downloaded),
      total: formatBytes(p.bytes_total),
      percent: progressWidth.value,
    })
  }
  return formatBytes(p.bytes_downloaded)
})

/** major_version 由 source_version 首数字段计算，只读展示（服务端填充，前端不传）。 */
const manualMajorVersion = computed(() => {
  const m = manualForm.source_version.match(/\d+/)
  return m ? Number(m[0]) : null
})

function markDirty(id: string) {
  if (!dirtyIds.value.includes(id)) dirtyIds.value = [...dirtyIds.value, id]
}

async function load() {
  loading.value = true
  loadError.value = ''
  try {
    destinations.value = await listDestinations()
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
  else toast(t('backupSyncSaved'), 'ok')
}

// ---------------- 从远端恢复：交互链路 ----------------

/** 经函数读取，避免 TS 把 ref.value 在 await 前收窄为 null（事件回调在别处赋值）。 */
function lastCompletedErrorCode(): string | null | undefined {
  return completedEvent.value?.error_code
}

/** 可重试仅 Unreachable/Timeout（error.rs 中二者共用 backupTransferUnreachable）；其余一律不重试。 */
function isRetryableCode(raw: string | null | undefined): boolean {
  if (!raw) return false
  const text = String(raw)
  const m = text.match(/i18n:([A-Za-z0-9_.-]+)/)
  if (m) return m[1] === 'backupTransferUnreachable'
  // 命令错误已被 ipc.ts 转译成文案，按译文反查（Io 兜底也落在该 key，按同策略处理）
  return text === t('backupTransferUnreachable')
}

async function loadRemoteBackups() {
  if (!restoreDestId.value) {
    remoteEntries.value = []
    remoteError.value = ''
    remoteRetryable.value = false
    return
  }
  remoteLoading.value = true
  remoteError.value = ''
  remoteRetryable.value = false
  try {
    remoteEntries.value = await listRemoteBackups(restoreDestId.value)
  } catch (e) {
    remoteError.value = translate(String(e))
    remoteRetryable.value = isRetryableCode(String(e))
    // 失败保留已选目的地/条目/实例，不清空（§3.5 错误态）
  } finally {
    remoteLoading.value = false
  }
}

function onRestoreDestChange() {
  restoreRemoteKey.value = ''
  remoteError.value = ''
  remoteRetryable.value = false
  restoreResult.value = null
  restoreError.value = ''
  restoreRetryable.value = false
  manifestApplied.value = null
  manualVisible.value = false
  progress.value = null
  void loadRemoteBackups()
}

async function startDownload() {
  if (!restoreDestId.value || !restoreRemoteKey.value || !targetInstalledId.value || downloading.value) return
  const row = remoteRows.value.find((r) => r.key === restoreRemoteKey.value)
  if (!row) return
  downloading.value = true
  restoreError.value = ''
  restoreRetryable.value = false
  restoreResult.value = null
  manifestApplied.value = null
  manualVisible.value = false
  manualError.value = ''
  progress.value = null
  completedEvent.value = null
  const destId = restoreDestId.value
  const remoteKey = restoreRemoteKey.value
  const installedId = targetInstalledId.value
  activeRestore.value = { destId, snapshotId: row.snapshot_id }
  try {
    const res = await downloadRemoteBackup(destId, remoteKey, installedId)
    restoreResult.value = res
    progress.value = {
      dest_id: destId,
      snapshot_id: res.snapshot_id,
      bytes_downloaded: res.size_bytes,
      bytes_total: res.size_bytes,
      percent: 100,
      phase: 'done',
    }
    if (res.manifest_source === 'none') {
      // zip 已落地，仅缺元数据：就地展开表单（不新建页面/弹层）
      readonlyMeta.snapshot_id = res.snapshot_id
      readonlyMeta.size_bytes = res.size_bytes
      resetManualForm()
      manualVisible.value = true
      toast(t('backupTransferManualMetaHint'), 'info')
    } else {
      manifestApplied.value = res.manifest_source
      toast(t('backupTransferStatusSucceeded'), 'ok')
    }
  } catch (e) {
    const raw = String(e)
    restoreError.value = translate(raw)
    // 事件 payload 的裸 i18n:key 优先；命令错误已被转译时按译文判定
    restoreRetryable.value = isRetryableCode(lastCompletedErrorCode() ?? raw)
    toast(restoreError.value, 'err')
  } finally {
    downloading.value = false
    activeRestore.value = null
  }
}

function resetManualForm() {
  const target = instances.value.find((i) => i.id === targetInstalledId.value)
  manualForm.source_key = ''
  manualForm.source_version = target?.version ?? '' // 可从目标实例版本带入（§3.5）
  manualForm.created_at = ''
  manualForm.name = ''
  manualForm.note = ''
  manualErrors.source_key = ''
  manualErrors.source_version = ''
  manualErrors.created_at = ''
  manualError.value = ''
}

/** datetime-local 无时区；补当前本机偏移成 RFC3339 再提交（后端 parse_from_rfc3339 要求带偏移）。 */
function toRfc3339(local: string): string {
  const m = local.match(/^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2})?)/)
  if (!m) return local
  const base = m[1].length === 16 ? `${m[1]}:00` : m[1]
  const offset = -new Date().getTimezoneOffset()
  const sign = offset >= 0 ? '+' : '-'
  const hh = String(Math.floor(Math.abs(offset) / 60)).padStart(2, '0')
  const mm = String(Math.abs(offset) % 60).padStart(2, '0')
  return `${base}${sign}${hh}:${mm}`
}

function manualFieldLabel(field: keyof typeof manualErrors): string {
  if (field === 'source_key') return t('backupTransferFieldSourceKey')
  if (field === 'source_version') return t('backupTransferFieldSourceVersion')
  return t('backupTransferFieldCreatedAt')
}

/** 字段级就地校验：错误贴近字段，不清空其他已填内容（§4.2 / §4.4）。 */
function validateManualField(field: keyof typeof manualErrors) {
  const value = manualForm[field]
  if (!value.trim()) {
    manualErrors[field] = t('configRequiredMissing', { field: manualFieldLabel(field) })
    return
  }
  if (field === 'created_at' && isNaN(new Date(toRfc3339(value)).getTime())) {
    manualErrors[field] = t('configRequiredMissing', { field: manualFieldLabel(field) })
    return
  }
  manualErrors[field] = ''
}

function validateManual(): boolean {
  const fields: (keyof typeof manualErrors)[] = ['source_key', 'source_version', 'created_at']
  fields.forEach(validateManualField)
  return fields.every((f) => !manualErrors[f])
}

async function submitManual() {
  if (manualSaving.value || !restoreDestId.value || !restoreRemoteKey.value || !targetInstalledId.value) return
  if (!validateManual()) return
  manualSaving.value = true
  manualError.value = ''
  const payload: ManualSnapshotMeta = {
    source_key: manualForm.source_key.trim(),
    source_version: manualForm.source_version.trim(),
    created_at: toRfc3339(manualForm.created_at),
    name: manualForm.name.trim() || null,
    note: manualForm.note.trim() || null,
  }
  try {
    await importRemoteManifest(restoreDestId.value, restoreRemoteKey.value, targetInstalledId.value, payload)
    manualVisible.value = false
    manifestApplied.value = 'manual'
    toast(t('backupTransferStatusSucceeded'), 'ok')
  } catch (e) {
    // 失败保留表单已填内容，仅就地提示原因（04 Spec §4.4）
    manualError.value = translate(String(e))
    toast(manualError.value, 'err')
  } finally {
    manualSaving.value = false
  }
}

// ---------------- 整机快照：清单 / 操作 / 进度 / 定时 ----------------


onMounted(async () => {
  unlistenDegraded = await listen<CredentialDegradedEvent>('backup-credential-degraded', (e) => {
    degraded.value = true
    const d = destinations.value.find((x) => x.id === e.payload.destination_id)
    if (d) {
      credStatus[d.id] = { ...(credStatus[d.id] ?? { has_secret: true }), backend: e.payload.backend }
      testResults[d.id] = { ok: false, latency_ms: 0, error_code: e.payload.reason }
    }
  })
  // 远程恢复事件走 @/utils/transport 的 listen；payload 不经过 ipc.ts 转译
  unlistenProgress = await listen<BackupRestoreProgressEvent>('backup-restore-progress', (e) => {
    const active = activeRestore.value
    if (!active || e.payload.dest_id !== active.destId || e.payload.snapshot_id !== active.snapshotId) return
    progress.value = e.payload
  })
  unlistenCompleted = await listen<BackupRestoreCompletedEvent>('backup-restore-completed', (e) => {
    const active = activeRestore.value
    if (!active || e.payload.dest_id !== active.destId || e.payload.snapshot_id !== active.snapshotId) return
    completedEvent.value = e.payload // 保留裸 i18n:key 供可重试判定
  })
  // 整机事件走 @/utils/transport；payload 不经过 ipc.ts 转译，错误码保留裸 i18n:key。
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
})

onUnmounted(() => {
  unlistenDegraded?.()
  unlistenDegraded = null
  unlistenProgress?.()
  unlistenProgress = null
  unlistenCompleted?.()
  unlistenCompleted = null
})
</script>

<style scoped>
.backup-sync-tab { display: flex; flex-direction: column; gap: 12px; padding: 12px 20px 20px; container-type: inline-size; }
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
/* 从远端恢复：布局/表单骨架复用既有语义类，零新增设计语言 */
.remote-restore { display: flex; flex-direction: column; gap: 12px; padding-top: 12px; border-top: 1px solid var(--color-border); }
.restore-selects { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
.field { display: flex; flex-direction: column; gap: 4px; min-width: 0; font-size: 12px; color: var(--color-muted-foreground); }
.field select, .field input { height: 32px; min-width: 0; padding: 0 8px; font-size: 13px; color: var(--color-foreground); background: var(--color-card); border: 1px solid var(--color-border); border-radius: var(--radius-md); }
.field input[type='datetime-local'] { padding-right: 4px; }
.remote-row { align-items: center; cursor: pointer; }
.remote-row.selected { background: color-mix(in oklch, var(--color-primary) 6%, transparent); border-radius: var(--radius-md); }
.remote-row input[type='radio'] { flex: none; width: 16px; height: 16px; accent-color: var(--color-primary); }
.filename { font-size: 13px; color: var(--color-foreground); overflow-wrap: anywhere; }
.download-progress { display: flex; flex-direction: column; gap: 8px; padding: 8px 12px; border-radius: var(--radius-md); background: var(--color-muted); }
.progress-line { display: flex; align-items: center; justify-content: space-between; gap: 12px; font-size: 12px; color: var(--color-muted-foreground); }
.progress-track { height: 4px; flex: 1; border-radius: 999px; background: var(--color-border); overflow: hidden; }
.progress-fill { height: 100%; border-radius: 999px; background: var(--color-primary); transition: width 150ms ease; }
.restore-result { align-items: center; }
.manual-meta { display: flex; flex-direction: column; gap: 12px; padding: 12px; border-radius: var(--radius-md); background: var(--color-muted); }
.manual-fields { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
.field-error { font-size: 11px; color: var(--color-destructive); overflow-wrap: anywhere; }
.manual-error { max-width: 100%; }
.restore-actions { display: flex; align-items: center; justify-content: flex-end; gap: 8px; }
.restore-actions svg { width: 14px; height: 14px; }
.save-bar { display: flex; align-items: center; gap: 12px; padding-top: 12px; border-top: 1px solid var(--color-border); }
.unsaved { display: inline-flex; align-items: center; gap: 8px; font-size: 12px; color: var(--color-warning); }
.unsaved svg { width: 12px; height: 12px; }
.spacer { flex: 1; }
/* 窄容器（含英文长文案）下右侧操作区换行到下方并左对齐，避免状态与按钮被裁切 */
@container (max-width: 760px) {
  .dest-side { align-items: flex-start; }
  .status-line, .row-actions { justify-content: flex-start; }
  .test-error { max-width: 100%; }
  .restore-selects, .manual-fields { grid-template-columns: 1fr; }
}
/* 整机快照：沿用屏 E 语义类与四组刻度，零新增 token */
</style>
