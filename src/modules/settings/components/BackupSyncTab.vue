<template>
  <div class="backup-sync-tab">
    <!-- 从远端恢复（04 Spec D2）：整区桌面独占；下载是即时动作，不进 destinations.json、不进保存心智 -->
    <section v-if="isDesktop" class="remote-restore">
      <div class="section-head">
        <div>
          <h3 class="section-title">{{ $t('backupTransferRemoteRestoreTitle') }}</h3>
          <p class="section-desc">{{ $t('backupTransferRemoteRestoreDesc') }}</p>
        </div>
      </div>

      <!-- 0 个目的地：指路「备份目的地」tab，不给空下拉 -->
      <div v-if="destinations.length === 0" class="empty-state">
        <p>{{ $t('fullmachineDestEmptyHint') }}</p>
        <button class="btn" type="button" @click="goBackupDestinations">{{ $t('addDestination') }}</button>
      </div>

      <template v-else>
        <div class="restore-field">
          <label class="field">
            <span>{{ $t('backupTransferRestoreSourceDest') }}</span>
            <select v-model="restoreDestId" :disabled="downloading" @change="onRestoreDestChange">
              <option value="">{{ $t('backupTransferSelectDestination') }}</option>
              <option v-for="d in destinations" :key="d.id" :value="d.id">{{ d.name }}</option>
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

        <!-- 远端备份列表：只列软件备份的 snapshot_zip（整机包由 isFullmachineEntry 隔离）；key 不透明，仅作命令入参 -->
        <div v-else class="dest-list divide-y divide-border">
          <label
            v-for="r in remoteRows"
            :key="r.key"
            class="dest-row remote-row"
            :class="{ selected: r.key === restoreRemoteKey }"
          >
            <input
              v-model="restoreRemoteKey"
              type="radio"
              name="remote-backup"
              :value="r.key"
              :disabled="downloading"
            />
            <div class="dest-main">
              <div class="dest-title">
                <!-- 主标题：有 manifest → 软件显示名 + 版本；无 manifest（旧备份）→ 退回文件名 -->
                <span v-if="r.manifest" class="dest-name">{{ softwareLabel(r, instances) }}</span>
                <span v-else class="mono filename" :title="r.key">{{ r.filename }}</span>

                <!-- 来源徽标（三态互斥）：「无法读取」≠「无元数据」 -->
                <span class="kind-chip" :class="{ 'chip-warn': !r.manifest }">
                  {{ r.manifest
                    ? $t('backupTransferMetaSourceSidecar')
                    : r.has_manifest
                      ? $t('backupTransferMetaSourceUnreadable')
                      : $t('backupTransferMetaSourceNone') }}
                </span>

                <!-- 可选 chip：用户自取的快照名（manifest.name 非空才有） -->
                <span v-if="r.manifest?.name" class="kind-chip" :title="r.manifest.name">{{ shortName(r.manifest.name) }}</span>
              </div>
              <div class="dest-meta">
                <span v-if="r.manifest" class="mono" :title="r.key">{{ r.filename }}</span>
                <span class="mono">{{ r.snapshot_id }}</span>
                <span class="tnum">{{ r.timeLabel }}</span>
                <span class="tnum">{{ r.sizeLabel }}</span>
              </div>
              <div v-if="!r.has_checksum" class="test-error">{{ $t('backupTransferChecksumMissing') }}</div>
            </div>
          </label>
        </div>

        <!-- 恢复到实例：承接选中行，自动匹配（仅 key+version 全等），手改后不再覆盖 -->
        <div class="restore-target">
          <label class="field">
            <span>{{ $t('backupTransferSelectTargetInstance') }}</span>
            <select v-model="targetInstalledId" :disabled="downloading" @change="onTargetChange">
              <option value="">{{ $t('backupTransferSelectTargetInstance') }}</option>
              <option v-for="i in instances" :key="i.id" :value="i.id">{{ i.name }} · {{ i.version }}</option>
            </select>
          </label>
          <p v-if="matchHint" class="match-hint" :class="matchHint.tone" role="status">
            <Icon :icon="matchHint.icon" />
            <span>{{ matchHint.text }}</span>
          </p>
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
      </template>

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
    </section>
  </div>
</template>

<script setup lang="ts">
import { onDataRefresh } from '@/composables/useDataRefresh'
import { computed, inject, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/utils/ipc'
import { listen, isDesktop, type UnlistenFn } from '@/utils/transport'
import { translateError } from '@/utils/i18nError'
import { formatBytes } from '@/utils/format'
import { i18n } from '@/utils/i18n'
import { toast } from '@/composables/useToast'
import {
  downloadRemoteBackup, importRemoteManifest, listDestinations, listRemoteBackups,
} from '@/api/backupTransfer'
import { isFullmachineEntry } from '@/models/backupTransfer'
import type { InstalledSoftware } from '@/models/software'
import type {
  BackupRestoreCompletedEvent, BackupRestoreProgressEvent, Destination,
  DownloadResult, ManifestSource, ManualSnapshotMeta, RemoteBackupEntry,
  RemoteBackupRow, RemoteManifestSummary, RestorePhase,
} from '@/models/backupTransfer'

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
/** 跨 tab 引导：SettingsPage provide 的 setTab；脱离父级（测试/独立挂载）时降级 router.push */
const settingsSetTab = inject<((key: string) => void) | null>('settingsSetTab', null)

const destinations = ref<Destination[]>([])
const instances = ref<InstalledSoftware[]>([])

// ---------------- 从远端恢复（04 Spec §3.5 / §4.10） ----------------
const restoreDestId = ref('')
const restoreRemoteKey = ref('')
const targetInstalledId = ref('')
/** 用户手动改过「恢复到实例」→ 不再被自动匹配覆盖（仅设备交互触发） */
const targetTouched = ref(false)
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

function translate(code: string | null | undefined): string {
  return translateError(code, t, i18n.global.te as (k: string) => boolean)
}

/** 跨 tab 跳「备份目的地」：优先父级注入的 setTab（同页切换同步 activeTab），否则改 URL query。 */
function goBackupDestinations() {
  if (settingsSetTab) {
    settingsSetTab('backupDestinations')
    return
  }
  void router.push({ path: '/settings', query: { ...route.query, tab: 'backupDestinations' } })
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

/** 已在装实例里同 key 的 name → 退回 source_key → 未知软件；整机包恒显「整机备份」。 */
function softwareDisplayName(m: RemoteManifestSummary | null, list: InstalledSoftware[]): string {
  if (!m) return ''
  if (m.is_fullmachine) return t('fullmachineTab')
  const same = list.find((i) => i.key === m.source_key)
  return same?.name ?? (m.source_key || t('backupTransferSoftwareUnknown'))
}

/** 行主标题：有 manifest 显示「软件名 版本」；无 manifest 退回文件名。 */
function softwareLabel(row: RemoteBackupRow, list: InstalledSoftware[]): string {
  const m = row.manifest
  if (!m) return row.filename
  const name = softwareDisplayName(m, list)
  return m.source_version ? `${name} ${m.source_version}` : name
}

/** 快照名最长 24 字省略号（title 保留全量）。 */
function shortName(name: string): string {
  return name.length > 24 ? `${name.slice(0, 24)}…` : name
}

/** 同 key + 同版本才算「确定是这个软件的这份快照」；多个同版本取 instances 数组第一个。 */
function pickAutoTarget(row: RemoteBackupRow | undefined, list: InstalledSoftware[]): string | null {
  const m = row?.manifest
  if (!m || m.is_fullmachine) return null
  const sameKey = list.filter((i) => i.key === m.source_key)
  const exact = sameKey.filter((i) => i.version === m.source_version)
  return exact.length ? exact[0].id : null
}

/** 同 key 有别的版本可装、但没有同版本 → 版本差异提示（不预选，不报错）。 */
function versionDiffHint(row: RemoteBackupRow | undefined, list: InstalledSoftware[]): string {
  const m = row?.manifest
  if (!m || m.is_fullmachine) return ''
  const sameKey = list.filter((i) => i.key === m.source_key)
  if (!sameKey.length || pickAutoTarget(row, list)) return ''
  return t('backupTransferVersionDiffHint', { name: sameKey[0].name, version: sameKey[0].version })
}

/** 只列软件备份的 snapshot_zip 行；整机包隔离；sidecar 行由 has_manifest/manifest 表达，不单独渲染。 */
const remoteRows = computed<RemoteBackupRow[]>(() => remoteEntries.value
  .filter((e) => e.kind === 'snapshot_zip')
  .filter((e) => !isFullmachineEntry(e))
  .map((e) => {
    const manifest = e.manifest ?? null // 旧后端/缺字段 → null（IPC 边界归一化）
    const at = manifest?.created_at ?? e.modified_at ?? null
    return {
      ...e,
      manifest,
      sizeLabel: e.size_bytes > 0 ? formatSize(e.size_bytes) : '—',
      timeLabel: at ? formatTime(at) : '—',
    }
  }))

const pickedRow = computed(() => remoteRows.value.find((r) => r.key === restoreRemoteKey.value))

/** 匹配提示：自动命中 → ok；同 key 异版本 → warn；其余不渲染（不用红色错误态）。 */
const matchHint = computed<{ tone: 'ok' | 'warn'; icon: string; text: string } | null>(() => {
  const row = pickedRow.value
  if (!row || targetTouched.value) return null
  if (pickAutoTarget(row, instances.value)) {
    return { tone: 'ok', icon: 'mdi:link-variant', text: t('backupTransferAutoMatched') }
  }
  const diff = versionDiffHint(row, instances.value)
  return diff ? { tone: 'warn', icon: 'mdi:alert-outline', text: diff } : null
})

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

// ---------------- 从远端恢复：交互链路 ----------------

/** 用户手动改「恢复到实例」→ 打上手动标记（程序赋值不会触发 change）。 */
function onTargetChange() {
  targetTouched.value = true
}

/** 用户换了一条远端备份行 → 新上下文：清手动标记 + 清空旧目标 + 重新自动匹配。 */
watch(
  () => restoreRemoteKey.value,
  () => {
    targetTouched.value = false
    targetInstalledId.value = ''
    applyAutoMatch()
  },
)

/** 列表/实例异步到达时补算，绝不覆盖用户手选（AC-08）。 */
watch(
  [() => remoteEntries.value, () => instances.value],
  () => {
    if (!targetTouched.value) applyAutoMatch()
  },
)

function applyAutoMatch() {
  const hit = pickAutoTarget(pickedRow.value, instances.value)
  if (hit) targetInstalledId.value = hit
  else if (!targetTouched.value) targetInstalledId.value = ''
}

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
  targetTouched.value = false
  targetInstalledId.value = ''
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

onMounted(async () => {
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
  await refreshBackupData()
})

onDataRefresh(async () => {
  restoreDestId.value = ''
  restoreRemoteKey.value = ''
  remoteEntries.value = []
  targetInstalledId.value = ''
  targetTouched.value = false
  manualVisible.value = false
  restoreResult.value = null
  await refreshBackupData()
})

async function refreshBackupData() {
  await loadDestinations()
  try {
    instances.value = await invoke<InstalledSoftware[]>('list_installed_software')
  } catch {
    instances.value = []
  }
}

/** 目的地在「备份目的地」tab 写入；v-show 常驻后需在切回时重读，否则保存后仍显示空态。 */
async function loadDestinations() {
  try {
    destinations.value = await listDestinations()
  } catch {
    destinations.value = []
  }
}

defineExpose({ refreshDestinations: loadDestinations })

onUnmounted(() => {
  unlistenProgress?.()
  unlistenProgress = null
  unlistenCompleted?.()
  unlistenCompleted = null
})
</script>

<style scoped>
.backup-sync-tab { display: flex; flex-direction: column; gap: 12px; padding: 12px 20px 20px; container-type: inline-size; }
.section-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; }
.section-title { font-size: 15px; font-weight: 500; color: var(--color-foreground); }
.section-desc { font-size: 12px; color: var(--color-muted-foreground); margin-top: 2px; }
.dest-row { display: flex; flex-wrap: wrap; gap: 10px 16px; align-items: flex-start; padding: 12px 0; min-height: 44px; }
.dest-main { flex: 1 1 280px; min-width: 0; }
.dest-title { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.dest-name { font-size: 13px; color: var(--color-foreground); overflow-wrap: anywhere; }
.kind-chip { font-size: 11px; padding: 2px 8px; border-radius: var(--radius-sm); background: color-mix(in oklch, var(--color-primary) 12%, transparent); color: var(--color-primary); white-space: nowrap; }
.kind-chip.chip-warn { background: color-mix(in oklch, var(--color-warning) 12%, transparent); color: var(--color-warning); }
.dest-meta { display: flex; gap: 4px 12px; flex-wrap: wrap; margin-top: 4px; font-size: 11px; color: var(--color-muted-foreground); }
.dest-meta > span { min-width: 0; }
.test-error { font-size: 11px; color: var(--color-destructive); overflow-wrap: anywhere; max-width: 280px; }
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
/* 从远端恢复：布局/表单骨架复用既有语义类，零新增设计语言 */
.remote-restore { display: flex; flex-direction: column; gap: 12px; }
.restore-field, .restore-target { display: flex; flex-direction: column; gap: 6px; max-width: 360px; }
.field { display: flex; flex-direction: column; gap: 4px; min-width: 0; font-size: 12px; color: var(--color-muted-foreground); }
.field select, .field input { height: 32px; min-width: 0; padding: 0 8px; font-size: 13px; color: var(--color-foreground); background: var(--color-card); border: 1px solid var(--color-border); border-radius: var(--radius-md); }
.field input[type='datetime-local'] { padding-right: 4px; }
.remote-row { align-items: center; cursor: pointer; }
.remote-row.selected { background: color-mix(in oklch, var(--color-primary) 6%, transparent); border-radius: var(--radius-md); }
.remote-row input[type='radio'] { flex: none; width: 16px; height: 16px; accent-color: var(--color-primary); }
.filename { font-size: 13px; color: var(--color-foreground); overflow-wrap: anywhere; }
.match-hint { display: flex; align-items: flex-start; gap: 6px; margin: 0; font-size: 11px; line-height: 1.5; overflow-wrap: anywhere; }
.match-hint svg { width: 14px; height: 14px; flex: none; margin-top: 1px; }
.match-hint.ok { color: var(--color-success); }
.match-hint.warn { color: var(--color-warning); }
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
/* 窄容器（含英文长文案）下动作区换行并左对齐 */
@container (max-width: 760px) {
  .manual-fields { grid-template-columns: 1fr; }
  .test-error { max-width: 100%; }
}
@media (prefers-reduced-motion: reduce) {
  .sk-badge, .sk-lines, .sk-switch { animation: none; }
  .progress-fill { transition: none; }
}
</style>
