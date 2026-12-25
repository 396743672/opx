<script setup lang="ts">
// 整机快照与灾难还原（01-spec §7.3 / 02-ui-design §3）：从设置页独立 tab 进入。
// 立即执行命令，不进全局 settings watch / save-bar；目的地列表自身加载。
import { computed, inject, onActivated, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import SwitchBtn from '@/components/SwitchBtn.vue'
import { kindLabelKey } from './destinationKind'
import { listen, isDesktop, type UnlistenFn } from '@/utils/transport'
import { translateError } from '@/utils/i18nError'
import { formatBytes } from '@/utils/format'
import { i18n } from '@/utils/i18n'
import { confirmAsync } from '@/composables/useConfirm'
import { toast } from '@/composables/useToast'
import { onDataRefresh } from '@/composables/useDataRefresh'
import { useSettingsStore } from '@/stores/settings'
import { showFullmachineRefill } from '@/composables/fullmachineRefill'
import {
  createFullMachineSnapshot, deleteFullMachineSnapshot, downloadAndRestoreFullMachine,
  getFullMachineSchedule, listFullMachineSnapshots, setFullMachineSchedule, uploadFullMachineSnapshot,
} from '@/api/fullmachine'
import { listDestinations, listRemoteBackups } from '@/api/backupTransfer'
import { isFullmachineEntry } from '@/models/backupTransfer'
import type {
  FullMachineCompleted, FullMachinePhase, FullMachineProgress,
  FullMachineRestoreResult, FullMachineSchedule, FullMachineSnapshotMeta,
} from '@/models/fullmachine'
import type {
  Destination, RemoteBackupEntry, TransferCompletedEvent, TransferPhase, TransferProgressEvent,
} from '@/models/backupTransfer'

const { t } = useI18n()
const settingsStore = useSettingsStore()
const route = useRoute()
const router = useRouter()
/** 跨 tab 引导：SettingsPage provide 的 setTab；脱离父级时降级 router.push */
const settingsSetTab = inject<((key: string) => void) | null>('settingsSetTab', null)
const destinations = ref<Destination[]>([])

type FmBusy = 'creating' | 'uploading' | 'restoring'
const fmState = ref<'idle' | FmBusy>('idle')
/** 保留应用日志：仅作用于创建整机基线（默认不保留；数据库日志始终保留）。 */
const fmIncludeLogs = ref(false)
const fmSnapshots = ref<FullMachineSnapshotMeta[]>([])
const fmLoading = ref(false)
const fmListError = ref('')
const fmUploadSnapshotId = ref('')
const fmUploadDestIds = ref<string[]>([])
const fmDeleting = ref('')
const fmRestoreDestId = ref('')
const fmRestoreRemoteKey = ref('')
const fmRemoteEntries = ref<RemoteBackupEntry[]>([])
const fmRemoteLoading = ref(false)
const fmRemoteError = ref('')
const fmProgress = ref<FullMachineProgress | null>(null)
/** 上传进度：backup-transfer-progress 事件驱动，按目的地一行；与本次上传的 snapshot_id 绑定。 */
interface FmUploadRow {
  jobId: string
  destId: string
  destName: string
  phase: TransferPhase
  percent: number
  bytesSent: number
  bytesTotal: number
}
const fmUploadRows = ref<FmUploadRow[]>([])
const fmUploadActiveSnapshot = ref('')
// 小文件可能先完成、后收到入队响应。每个任务只保留最新事件，且终态不能被迟到的进度覆盖。
let earlyUploads: Map<string, TransferProgressEvent | TransferCompletedEvent> | null = null
const fmError = ref('')
const fmRetryable = ref(false)
const fmNotice = ref('')
const fmLastAction = ref<'create' | 'upload' | 'restore' | null>(null)
const fmCompleted = ref<FullMachineCompleted | null>(null)
const fmSchedule = ref<FullMachineSchedule>({ version: 1, enabled: false, interval_hours: 24, keep_count: 5, dest_ids: [] })
const fmScheduleSaving = ref(false)
const fmScheduleError = ref('')
/** 事件过滤：progress payload 无 dest_id，按本次操作的 snapshotId（还原从 remoteKey 解析）+ destId 过滤。 */
const fmActive = ref<{ action: FmBusy; snapshotId: string; destId: string } | null>(null)
let fmProgressTimer: ReturnType<typeof setTimeout> | undefined
let unlistenFmProgress: UnlistenFn | null = null
let unlistenFmCompleted: UnlistenFn | null = null
let unlistenTransferProgress: UnlistenFn | null = null
let unlistenTransferCompleted: UnlistenFn | null = null

function translate(code: string | null | undefined): string {
  return translateError(code, t, i18n.global.te as (k: string) => boolean)
}

/** 后端停服前置检查的错误串：i18n:fullmachineSoftwareRunning|名字A,名字B。 */
const FM_SOFTWARE_RUNNING_PREFIX = 'i18n:fullmachineSoftwareRunning|'
/** 边界解析：只在错误串命中该前缀时拆出名字数组；其他错误原样交回常规错误态。 */
function fmRunningSoftwareNames(raw: string): string[] | null {
  if (!raw.startsWith(FM_SOFTWARE_RUNNING_PREFIX)) return null
  return raw.slice(FM_SOFTWARE_RUNNING_PREFIX.length).split(',').map((s) => s.trim()).filter(Boolean)
}

/** 后端运行时配置冲突的错误串：i18n:fullmachineTargetRuntimeConfig|文件A,文件B。 */
const FM_TARGET_RUNTIME_CONFIG_PREFIX = 'i18n:fullmachineTargetRuntimeConfig|'
/**
 * 边界归一化：同一冲突有两种表示——裸 i18n key（未转译）与 IPC 转译后的当前文案，
 * 二者都保留 `|` 后缀。在这里一次性归一成文件数组，调用点不再猜错误形态。
 * 非该冲突返回 null，交回常规错误态；不要在判断前把 raw 交给 translateError。
 */
function fmTargetRuntimeConfigFiles(raw: string): string[] | null {
  // IPC 层只替换 i18n:key 片段，因此转译形态 = 当前文案 + '|' + 文件列表
  const translatedPrefix = `${t('fullmachineTargetRuntimeConfig')}|`
  let payload: string
  if (raw.startsWith(FM_TARGET_RUNTIME_CONFIG_PREFIX)) {
    payload = raw.slice(FM_TARGET_RUNTIME_CONFIG_PREFIX.length)
  } else if (raw.startsWith(translatedPrefix)) {
    payload = raw.slice(translatedPrefix.length)
  } else {
    return null
  }
  return payload.split(',').map((s) => s.trim()).filter(Boolean)
}

/** 8 个 phase 全部用 fullmachine 专用 key（修订契约 §4.7，禁止复用 phaseUploading 等旧 key）。 */
const FM_PHASE_LABEL_KEYS: Record<FullMachinePhase, string> = {
  packing: 'fullmachinePhasePacking',
  uploading: 'fullmachinePhaseUploading',
  listing: 'fullmachinePhaseListing',
  downloading: 'fullmachinePhaseDownloading',
  verifying_target: 'fullmachinePhaseVerifyingTarget',
  extracting: 'fullmachinePhaseExtracting',
  landing: 'fullmachinePhaseLanding',
  done: 'fullmachinePhaseDone',
}
function fmPhaseLabel(p: FullMachinePhase): string {
  return t(FM_PHASE_LABEL_KEYS[p] ?? 'fullmachinePhasePacking')
}

/** 上传走 backup-transfer-progress（非 fullmachine-progress），阶段文案复用通用传输词条。 */
const TRANSFER_PHASE_KEYS: Record<TransferPhase, string> = {
  hashing: 'phaseHashing',
  connecting: 'phaseConnecting',
  uploading: 'phaseUploading',
  verifying: 'phaseVerifying',
  done: 'phaseDone',
}
function uploadPhaseLabel(phase: TransferPhase): string {
  return t(TRANSFER_PHASE_KEYS[phase] ?? 'phaseUploading')
}
function formatFmTime(rfc: string): string {
  if (!rfc) return '—'
  const d = new Date(rfc)
  return isNaN(d.getTime()) ? rfc : d.toLocaleString()
}
function formatFmSize(n: number): string {
  return n > 0 ? formatBytes(n) : '—'
}

/** 脱敏字段 chip 的可读文案：0 → 不含密钥；n>0 → 已移除敏感项 n 项。 */
function redactedLabel(s: FullMachineSnapshotMeta): string {
  return s.redacted_fields.length
    ? t('fullmachineRedactedCount', { n: s.redacted_fields.length })
    : t('fullmachineRedactedNone')
}

/** 跨 tab 跳「备份目的地」：优先父级注入的 setTab（同页切换同步 activeTab），否则改 URL query。 */
function goBackupDestinations() {
  if (settingsSetTab) {
    settingsSetTab('backupDestinations')
    return
  }
  void router.push({ path: '/settings', query: { ...route.query, tab: 'backupDestinations' } })
}

/** 远端整机包：snapshot_zip 且属于整机（manifest 派生字段 或 旧 fullmachine/ 前缀双条件）。 */
const fmRemoteRows = computed(() => fmRemoteEntries.value.filter(
  (e) => e.kind === 'snapshot_zip' && isFullmachineEntry(e),
))

/** 上传总进度：按字节加权（多目的地速率不同也不虚报），总量未知时退回百分比均值。 */
const fmUploadAggregate = computed(() => {
  const rows = fmUploadRows.value
  if (!rows.length) return 0
  const total = rows.reduce((sum, r) => sum + r.bytesTotal, 0)
  if (total > 0) {
    const sent = rows.reduce((sum, r) => sum + r.bytesSent, 0)
    return Math.min(100, Math.max(0, Math.round(sent * 100 / total)))
  }
  return Math.round(rows.reduce((sum, r) => sum + r.percent, 0) / rows.length)
})

/** 总量未知时对数字节推进、封顶 95%；只有 done / completed(Succeeded) 才 100%，不除零。 */
const fmProgressWidth = computed(() => {
  const p = fmProgress.value
  if (!p) return 0
  if (p.phase === 'done' || fmCompleted.value?.status === 'Succeeded') return 100
  if (p.bytes_total > 0) {
    const pct = p.percent > 0 ? p.percent : (p.bytes_done / p.bytes_total) * 100
    return Math.min(100, Math.max(0, Math.round(pct)))
  }
  const done = Math.max(0, p.bytes_done)
  const denom = Math.log10(1 + 4 * 1024 * 1024 * 1024)
  return Math.min(95, Math.round(95 * Math.log10(1 + done) / denom))
})

const fmProgressText = computed(() => {
  const p = fmProgress.value
  if (!p || p.phase === 'done') return '' // 完成事件不带字节数，避免闪出 0 B
  const done = formatBytes(Math.max(0, p.bytes_done))
  return p.bytes_total > 0 ? `${done} / ${formatBytes(p.bytes_total)}` : done
})

/** 进度/错误就地归属：还原类操作反馈在还原区，其余（创建/上传/删除）在备份区，不再沉到页面底部。 */
const fmFeedbackArea = computed<'backup' | 'restore'>(() => (fmLastAction.value === 'restore' ? 'restore' : 'backup'))

/** 仅 Unreachable/Timeout 可重试；TargetNotEmpty/ZipInvalid/PackageTooLarge 等不重试。 */
function fmIsRetryable(raw: string | null | undefined): boolean {
  if (!raw) return false
  const text = String(raw)
  const m = text.match(/i18n:([A-Za-z0-9_.-]+)/)
  return m ? m[1] === 'backupTransferUnreachable' : text === t('backupTransferUnreachable')
}

async function loadFullMachineSnapshots() {
  fmLoading.value = true
  fmListError.value = ''
  try {
    fmSnapshots.value = await listFullMachineSnapshots()
    if (!fmSnapshots.value.some((s) => s.id === fmUploadSnapshotId.value)) fmUploadSnapshotId.value = ''
  } catch (e) {
    fmListError.value = translate(String(e))
    // 失败保留旧数据，不清空
  } finally {
    fmLoading.value = false
  }
}

async function loadFmRemoteBackups() {
  if (!fmRestoreDestId.value) {
    fmRemoteEntries.value = []
    fmRemoteError.value = ''
    return
  }
  fmRemoteLoading.value = true
  fmRemoteError.value = ''
  try {
    fmRemoteEntries.value = await listRemoteBackups(fmRestoreDestId.value)
  } catch (e) {
    fmRemoteError.value = translate(String(e))
    // 失败保留已选目的地/包
  } finally {
    fmRemoteLoading.value = false
  }
}

function onFmRestoreDestChange() {
  fmRestoreRemoteKey.value = ''
  fmRemoteError.value = ''
  void loadFmRemoteBackups()
}

function fmBegin(action: FmBusy, snapshotId: string, destId: string) {
  clearTimeout(fmProgressTimer)
  fmState.value = action
  fmError.value = ''
  fmRetryable.value = false
  fmNotice.value = ''
  fmProgress.value = null
  fmCompleted.value = null
  fmActive.value = { action, snapshotId, destId }
}

function fmEnd() {
  fmActive.value = null
  fmState.value = 'idle'
  if (fmCompleted.value?.status === 'Succeeded' || fmNotice.value) {
    clearTimeout(fmProgressTimer)
    // 让 100% 停留一瞬再收起，回到 idle；进度条不常驻
    fmProgressTimer = setTimeout(() => { fmProgress.value = null; fmCompleted.value = null }, 1500)
  }
}

function fmFail(raw: string) {
  fmError.value = translate(raw)
  fmRetryable.value = fmIsRetryable(raw)
  fmProgress.value = null // 失败收起进度条，就地错误态保留已选目的地/包
}

/** 删除本地整机基线（二次确认）；该基线有上传任务在途时后端拒绝（i18n:fullmachineInUse）。 */
async function deleteBaseline(s: FullMachineSnapshotMeta) {
  if (fmState.value !== 'idle' || fmDeleting.value) return
  if (!(await confirmAsync(t('fullmachineDeleteConfirm'), { danger: true }))) return
  fmDeleting.value = s.id
  try {
    await deleteFullMachineSnapshot(s.id)
    if (fmUploadSnapshotId.value === s.id) fmUploadSnapshotId.value = ''
    await loadFullMachineSnapshots()
    toast(t('fullmachineDeleted'), 'ok')
  } catch (e) {
    fmFail(String(e))
  } finally {
    fmDeleting.value = ''
  }
}

function onTransferProgress(p: TransferProgressEvent) {
  if (p.snapshot_id !== fmUploadActiveSnapshot.value) return
  if (!fmUploadDestIds.value.includes(p.destination_id)) return
  if (earlyUploads) {
    const prior = earlyUploads.get(p.job_id)
    if (!prior || !('status' in prior)) earlyUploads.set(p.job_id, p)
    return
  }
  const row = fmUploadRows.value.find((r) => r.jobId === p.job_id)
  if (!row) return
  row.phase = p.phase
  row.percent = Math.min(100, Math.max(0, p.percent))
  row.bytesSent = p.bytes_sent
  row.bytesTotal = p.bytes_total
}

/** 上传任务完成（backup-transfer-completed）：收起该目的地进度行；全部目的地成功后后端自动清理本地基线。 */
async function onTransferCompleted(p: TransferCompletedEvent) {
  if (p.snapshot_id === fmUploadActiveSnapshot.value) {
    if (earlyUploads) {
      earlyUploads.set(p.job_id, p)
      return
    }
    const row = fmUploadRows.value.find((r) => r.jobId === p.job_id)
    if (!row) return
    fmUploadRows.value = fmUploadRows.value.filter((r) => r.jobId !== p.job_id)
    if (!fmUploadRows.value.length) fmUploadActiveSnapshot.value = ''
    if (p.status !== 'Succeeded' && p.status !== 'Skipped') {
      const reason = p.error_code ? translate(p.error_code) : t('backupTransferStatusFailed')
      fmError.value = `${row.destName}：${reason}`
    }
  }
  if (p.status !== 'Succeeded') return
  if (!fmSnapshots.value.some((s) => s.id === p.snapshot_id)) return
  await loadFullMachineSnapshots()
  if (!fmSnapshots.value.some((s) => s.id === p.snapshot_id)) {
    if (fmUploadSnapshotId.value === p.snapshot_id) fmUploadSnapshotId.value = ''
    fmNotice.value = t('fullmachineUploadCleaned')
  }
}

async function createFullMachine() {
  if (fmState.value !== 'idle') return
  const includeLogs = fmIncludeLogs.value
  fmBegin('creating', '', '')
  fmLastAction.value = 'create'
  try {
    let meta: FullMachineSnapshotMeta
    try {
      meta = await createFullMachineSnapshot(undefined, undefined, includeLogs)
    } catch (e) {
      const detected = fmRunningSoftwareNames(String(e))
      if (!detected) throw e
      // 先征得同意再停服：取消直接收尾，不进错误态、不弹 toast
      const names = detected.join(i18n.global.locale.value === 'zh-CN' ? '、' : ', ')
      const confirmed = await confirmAsync(
        t('fullmachineSoftwareRunningConfirm', { names }),
        { danger: true, okText: t('fullmachineStopAndCreate') },
      )
      if (!confirmed) return
      meta = await createFullMachineSnapshot(undefined, undefined, includeLogs, true)
    }
    fmNotice.value = `${t('backupTransferStatusSucceeded')} · ${meta.id}`
    fmUploadSnapshotId.value = meta.id
    await loadFullMachineSnapshots()
  } catch (e) {
    fmFail(String(e))
    await loadFullMachineSnapshots()
  } finally {
    fmEnd()
  }
}

async function uploadFullMachine() {
  if (fmState.value !== 'idle' || fmUploadActiveSnapshot.value || !fmUploadSnapshotId.value || !fmUploadDestIds.value.length) return
  fmBegin('uploading', fmUploadSnapshotId.value, fmUploadDestIds.value.join(','))
  fmLastAction.value = 'upload'
  // 进度行只属于本次上传；先绑定 snapshot 再发命令，避免事件早于命令返回时漏接
  fmUploadActiveSnapshot.value = fmUploadSnapshotId.value
  earlyUploads = new Map()
  fmUploadRows.value = []
  try {
    const jobs = await uploadFullMachineSnapshot(fmUploadSnapshotId.value, [...fmUploadDestIds.value])
    fmNotice.value = t('fullmachineUploadQueued', { count: jobs.length })
    fmUploadRows.value = jobs.map((j) => ({
      jobId: j.id,
      destId: j.destination_id,
      destName: destinations.value.find((d) => d.id === j.destination_id)?.name ?? j.destination_id,
      phase: 'hashing' as TransferPhase,
      percent: 0,
      bytesSent: j.bytes_sent,
      bytesTotal: j.bytes_total,
    }))
    const buffered = earlyUploads
    earlyUploads = null
    if (!jobs.length) fmUploadActiveSnapshot.value = ''
    for (const job of jobs) {
      const event = buffered.get(job.id)
      if (!event) continue
      if ('status' in event) void onTransferCompleted(event)
      else onTransferProgress(event)
    }
  } catch (e) {
    const raw = String(e)
    fmUploadActiveSnapshot.value = ''
    earlyUploads = null
    fmUploadRows.value = []
    fmFail(raw)
    // 基线可能已被别处删除（含自动清理）：IPC 层已把 i18n key 转成当前文案，两种形态都要识别
    if (raw.includes('i18n:fullmachineSnapshotNotFound') || raw.includes(t('fullmachineSnapshotNotFound'))) {
      await loadFullMachineSnapshots()
    }
  } finally {
    fmEnd()
  }
}

/** 还原前二次确认：不可逆动作的认知兜底（后端零写入是硬兜底）。 */
async function restoreFullMachine() {
  if (fmState.value !== 'idle' || !fmRestoreDestId.value || !fmRestoreRemoteKey.value) return
  if (!(await confirmAsync(t('fullmachineRestoreHint'), { danger: true }))) return
  const snapshotId = fmSnapshotIdFromRemoteKey(fmRestoreRemoteKey.value)
  fmBegin('restoring', snapshotId, fmRestoreDestId.value)
  fmLastAction.value = 'restore'
  try {
    await settingsStore.beginRestore()
    // 横幅唯一数据源 = 命令返回；completed 事件仅终态信号，不携带 needs_refill/token/增量。
    let res: FullMachineRestoreResult
    try {
      res = await downloadAndRestoreFullMachine(fmRestoreDestId.value, fmRestoreRemoteKey.value)
    } catch (e) {
      // 运行时配置冲突（仅纯运行时配置，真实用户数据仍由 TargetNotEmpty 拒绝）。
      // 在边界解析错误形态；其他错误原样抛出走外层 fmFail。
      const raw = String(e)
      const detected = fmTargetRuntimeConfigFiles(raw)
      if (!detected) throw e
      const files = detected.join(i18n.global.locale.value === 'zh-CN' ? '、' : ', ')
      // 覆盖前二次确认：告知配置被备份版本覆盖、data 整目录替换、凭证密文不保留
      const confirmed = await confirmAsync(
        t('fullmachineRestoreOverwriteConfirm', { files }),
        { danger: true, okText: t('fullmachineRestoreOverwrite') },
      )
      // 取消则静默收尾：不进错误态、不弹 toast
      if (!confirmed) return
      res = await downloadAndRestoreFullMachine(fmRestoreDestId.value, fmRestoreRemoteKey.value, true)
    }
    try {
      await settingsStore.reloadAfterRestore()
    } catch (e) {
      toast(String(e), 'err')
    }
    showFullmachineRefill(res)
    fmProgress.value = { phase: 'done', bytes_done: 0, bytes_total: 0, percent: 100, snapshot_id: res.snapshot_id }
    fmCompleted.value = { status: 'Succeeded', operation: 'Restore', snapshot_id: res.snapshot_id }
  } catch (e) {
    fmFail(String(e))
  } finally {
    settingsStore.endRestore()
    fmEnd()
  }
}

/** remote_key 形如 fullmachine/<id>.zip；解析失败返回空串 = 不按 snapshot_id 过滤。 */
function fmSnapshotIdFromRemoteKey(remoteKey: string): string {
  const m = remoteKey.match(/fullmachine\/(\d{8}_\d{6}(?:-\d+)?)\.zip/)
  return m ? m[1] : ''
}

function retryLastFmAction() {
  if (fmState.value !== 'idle') return
  if (fmLastAction.value === 'create') void createFullMachine()
  else if (fmLastAction.value === 'upload') void uploadFullMachine()
  else if (fmLastAction.value === 'restore') void restoreFullMachine()
}

async function loadFullMachineSchedule() {
  try {
    fmSchedule.value = await getFullMachineSchedule()
  } catch {
    // 默认 enabled=false（手动为主）；加载失败不阻断整机区
  }
}

async function saveFullMachineSchedule() {
  if (fmScheduleSaving.value) return
  fmScheduleSaving.value = true
  fmScheduleError.value = ''
  const hours = Number(fmSchedule.value.interval_hours)
  if (!Number.isFinite(hours) || hours < 1 || hours > 720) {
    fmScheduleError.value = t('backupTransferInvalidPolicy')
    fmScheduleSaving.value = false
    return
  }
  try {
    // keep_count / dest_ids 原样透传，不露出、不置空（02-ui-design §5）
    fmSchedule.value = await setFullMachineSchedule({ ...fmSchedule.value, interval_hours: Math.floor(hours), version: 1 })
    toast(t('fullmachineScheduleSaved'), 'ok')
  } catch (e) {
    fmScheduleError.value = translate(String(e))
  } finally {
    fmScheduleSaving.value = false
  }
}

/** 目的地在「备份目的地」tab 写入；v-show 常驻后需在切回时重读，否则保存后仍显示空态。 */
async function loadDestinations() {
  try { destinations.value = await listDestinations() } catch { destinations.value = [] }
}

onDataRefresh(async () => {
  fmRestoreDestId.value = ''
  fmRestoreRemoteKey.value = ''
  fmRemoteEntries.value = []
  fmUploadDestIds.value = []
  await Promise.all([loadDestinations(), loadFullMachineSchedule(), loadFullMachineSnapshots()])
})

onMounted(async () => {
  await loadDestinations()
  unlistenFmProgress = await listen<FullMachineProgress>('fullmachine-progress', (e) => {
    const active = fmActive.value
    if (!active) return
    const p = e.payload
    if (p.snapshot_id && active.snapshotId && p.snapshot_id !== active.snapshotId) return
    // payload 契约无 dest_id；后端若补充该字段，一并按本次目的地过滤
    const withDest = p as FullMachineProgress & { dest_id?: string }
    if (withDest.dest_id && active.destId && withDest.dest_id !== active.destId) return
    fmProgress.value = p
  })
  unlistenFmCompleted = await listen<FullMachineCompleted>('fullmachine-completed', (e) => {
    const active = fmActive.value
    if (!active || active.action === 'uploading') return
    const c = e.payload
    if (active.action === 'creating' && c.operation !== 'Create') return
    if (active.action === 'restoring' && c.operation !== 'Restore') return
    fmCompleted.value = c // 裸 i18n:key 保留供可重试判定；不含 needs_refill
    if (c.status === 'Succeeded') {
      fmProgress.value = { phase: 'done', bytes_done: 0, bytes_total: 0, percent: 100, snapshot_id: c.snapshot_id }
    } else if (c.error_code) {
      fmFail(c.error_code)
    }
  })
  // 上传进度走 backup-transfer-progress（非 fullmachine-progress）：只收本次上传的 snapshot + 目的地
  unlistenTransferProgress = await listen<TransferProgressEvent>('backup-transfer-progress', (e) => {
    onTransferProgress(e.payload)
  })
  // 上传任务完成（backup-transfer-completed）：收起进度行；全部目的地成功后后端自动清理本地基线
  unlistenTransferCompleted = await listen<TransferCompletedEvent>('backup-transfer-completed', (e) => {
    void onTransferCompleted(e.payload)
  })
  await loadFullMachineSnapshots()
  await loadFullMachineSchedule()
})

/** 从其他主菜单返回时补一次列表刷新：打包可能在离开期间完成，manifest 必须重新读取。 */
onActivated(() => { void loadFullMachineSnapshots() })
// 子 tab 的 onActivated 不保证触发；路由回来时再兜底刷一次（切设置内 tab 也会触发，成本仅一次读清单）
watch(() => route.fullPath, (path) => {
  if (path.startsWith('/settings')) void loadFullMachineSnapshots()
})
defineExpose({ refresh: loadFullMachineSnapshots, refreshDestinations: loadDestinations })

onUnmounted(() => {
  unlistenFmProgress?.()
  unlistenFmProgress = null
  unlistenFmCompleted?.()
  unlistenFmCompleted = null
  unlistenTransferProgress?.()
  unlistenTransferProgress = null
  unlistenTransferCompleted?.()
  unlistenTransferCompleted = null
  clearTimeout(fmProgressTimer)
})
</script>

<template>
  <div class="fullmachine-tab">
    <section v-if="isDesktop" class="fullmachine-snapshot">
      <div class="section-head">
        <div>
          <h3 class="section-title">{{ $t('fullmachineSectionTitle') }}</h3>
          <p class="section-desc">{{ $t('fullmachineSectionDesc') }}</p>
        </div>
      </div>

      <!-- ===== 备份：① 创建基线 → ② 选择基线 → ③ 选上传目的地 → ④ 上传 ===== -->
      <section class="fm-group" :aria-label="$t('fullmachineGroupBackup')">
        <h4 class="fm-group-title">{{ $t('fullmachineGroupBackup') }}</h4>

        <div class="fm-control">
          <button class="btn primary" :disabled="fmState !== 'idle'" @click="createFullMachine">
            <Icon v-if="fmState === 'creating'" icon="mdi:refresh" class="spinning" />
            <Icon v-else icon="mdi:backup-restore" />
            {{ $t('fullmachineCreate') }}
          </button>
          <span class="section-desc">{{ $t('fullmachineCreateHint') }}</span>
          <label class="fm-create-option">
            <input v-model="fmIncludeLogs" type="checkbox" :disabled="fmState !== 'idle'" aria-describedby="fm-include-logs-hint" />
            <span>{{ $t('fullmachineIncludeLogs') }}</span>
            <span id="fm-include-logs-hint" class="section-desc">{{ $t('fullmachineIncludeLogsHint') }}</span>
          </label>
        </div>

        <!-- 创建/上传进度：紧跟创建按钮就地展示，不落到还原区下方 -->
        <div v-if="fmFeedbackArea === 'backup' && fmProgress" class="fm-progress-box download-progress">
          <div class="fm-progress-head">
            <span class="fm-progress-title"><Icon icon="mdi:package-variant-closed" /> {{ fmPhaseLabel(fmProgress.phase) }}</span>
            <span class="fm-progress-percent tnum">{{ fmProgressWidth }}%</span>
          </div>
          <div class="fm-progress-track" role="progressbar" :aria-valuenow="fmProgressWidth" aria-valuemin="0" aria-valuemax="100">
            <div class="progress-fill" :style="{ width: `${fmProgressWidth}%` }" />
          </div>
          <div v-if="fmProgressText" class="fm-progress-detail tnum">{{ fmProgressText }}</div>
        </div>
        <!-- 失败：就地提示，保留已选目的地/包；仅可重试类给重试 -->
        <div v-if="fmFeedbackArea === 'backup' && fmError" class="error-state">
          <Icon icon="mdi:alert-circle-outline" />
          <span>{{ fmError }}</span>
          <button v-if="fmRetryable && fmState === 'idle'" class="btn" @click="retryLastFmAction">
            <Icon icon="mdi:refresh" /> {{ $t('backupTransferRetry') }}
          </button>
        </div>

        <!-- 生成的基线：选一条用于上传；每行可删除本地基线 -->
        <div v-if="fmLoading" class="skeleton-list" aria-hidden="true">
          <div v-for="n in 2" :key="n" class="skeleton-row">
            <span class="sk-badge" /><span class="sk-lines" /><span class="sk-switch" />
          </div>
        </div>
        <div v-else-if="fmListError" class="error-state">
          <Icon icon="mdi:alert-circle-outline" />
          <span>{{ fmListError }}</span>
          <button class="btn" @click="loadFullMachineSnapshots"><Icon icon="mdi:refresh" /> {{ $t('backupTransferRefresh') }}</button>
        </div>
        <div v-else-if="fmSnapshots.length === 0" class="empty-state">
          <p>{{ $t('fullmachineNoSnapshot') }}</p>
          <p class="section-desc">{{ $t('fullmachineCreateHint') }}</p>
        </div>
        <div v-else class="dest-list divide-y divide-border">
          <div
            v-for="s in fmSnapshots"
            :key="s.id"
            class="dest-row fm-snap-row"
            :class="{ selected: s.id === fmUploadSnapshotId }"
          >
            <label class="fm-snap-main">
              <input v-model="fmUploadSnapshotId" type="radio" name="fullmachine-snapshot" :value="s.id" :disabled="fmState !== 'idle'" />
              <div class="dest-main">
                <div class="dest-title">
                  <span class="dest-name">{{ s.name || s.id }}</span>
                  <span v-if="s.name" class="mono dest-id" :title="s.id">{{ s.id }}</span>
                  <span class="kind-chip">OPX {{ s.opx_version }}</span>
                  <span class="kind-chip" :title="s.redacted_fields.join(', ')" :aria-label="redactedLabel(s)">
                    <Icon icon="mdi:shield-lock-outline" />
                    {{ s.redacted_fields.length
                      ? $t('fullmachineRedactedCount', { n: s.redacted_fields.length })
                      : $t('fullmachineRedactedNone') }}
                  </span>
                </div>
                <div class="dest-meta">
                  <span class="tnum">{{ formatFmTime(s.created_at) }}</span>
                  <span class="tnum">{{ formatFmSize(s.size_bytes) }}</span>
                  <span class="roots">{{ s.included_roots.join(' / ') }}</span>
                </div>
              </div>
            </label>
            <button
              type="button"
              class="btn btn-sm fm-snap-delete"
              :disabled="fmState !== 'idle' || !!fmDeleting"
              :title="$t('fullmachineDelete')"
              :aria-label="$t('fullmachineDelete')"
              @click="deleteBaseline(s)"
            >
              <Icon v-if="fmDeleting === s.id" icon="mdi:refresh" class="spinning" />
              <Icon v-else icon="mdi:delete-outline" />
              {{ $t('fullmachineDelete') }}
            </button>
          </div>
        </div>

        <!-- 上传到哪些目的地 -->
        <div class="fm-control">
          <fieldset class="fm-dest-picker" :disabled="fmState !== 'idle' || !!fmUploadActiveSnapshot">
            <legend class="field-label">
              {{ $t('fullmachineUploadDestLabel') }}
              <span v-if="fmUploadDestIds.length" class="kind-chip tnum">{{ fmUploadDestIds.length }}</span>
            </legend>

            <p v-if="destinations.length === 0" class="section-desc fm-dest-empty">
              {{ $t('fullmachineDestEmptyHint') }}
              <button class="btn btn-sm" type="button" @click="goBackupDestinations">{{ $t('addDestination') }}</button>
            </p>

            <div v-else class="fm-dest-options" role="group" :aria-label="$t('fullmachineUploadDestLabel')">
              <label
                v-for="d in destinations"
                :key="d.id"
                class="fm-dest-option"
                :class="{ 'is-checked': fmUploadDestIds.includes(d.id) }"
              >
                <input
                  v-model="fmUploadDestIds"
                  type="checkbox"
                  :value="d.id"
                  :disabled="fmState !== 'idle'"
                />
                <span class="fm-dest-name" :title="d.name">{{ d.name }}</span>
                <span class="kind-chip">{{ $t(kindLabelKey(d.kind)) }}</span>
              </label>
            </div>
          </fieldset>
        </div>

        <div class="fm-control">
          <button class="btn" :disabled="fmState !== 'idle' || !!fmUploadActiveSnapshot || !fmUploadSnapshotId || !fmUploadDestIds.length" @click="uploadFullMachine">
            <Icon v-if="fmState === 'uploading'" icon="mdi:refresh" class="spinning" />
            <Icon v-else icon="mdi:cloud-upload-outline" />
            {{ $t('fullmachineUpload') }}
          </button>
          <span v-if="fmNotice" class="fm-notice"><Icon icon="mdi:check-circle" /> {{ fmNotice }}</span>
        </div>

        <!-- 上传进度：总进度条为主角，目的地明细降级为小字；完成/失败事件到达即收起 -->
        <div v-if="fmUploadRows.length" class="fm-progress-box fm-upload-progress" role="status" :aria-label="$t('fullmachineUploadProgress')">
          <div class="fm-progress-head">
            <span class="fm-progress-title"><Icon icon="mdi:cloud-upload-outline" /> {{ $t('fullmachineUploadProgress') }}</span>
            <span class="fm-progress-percent tnum">{{ fmUploadAggregate }}%</span>
          </div>
          <div class="fm-progress-track" role="progressbar" :aria-valuenow="fmUploadAggregate" aria-valuemin="0" aria-valuemax="100">
            <div class="progress-fill" :style="{ width: `${fmUploadAggregate}%` }" />
          </div>
          <div v-for="row in fmUploadRows" :key="row.destId" class="fm-upload-row">
            <span class="fm-upload-name" :title="row.destName">{{ row.destName }}</span>
            <span class="fm-upload-phase">{{ uploadPhaseLabel(row.phase) }}</span>
            <span class="progress-text tnum">{{ formatBytes(row.bytesSent) }} / {{ formatBytes(row.bytesTotal) }} · {{ row.percent }}%</span>
          </div>
        </div>
      </section>

      <!-- ===== 还原：选目的地 → 选远端备份 → 下载并还原 ===== -->
      <section class="fm-group" :aria-label="$t('fullmachineGroupRestore')">
        <h4 class="fm-group-title">{{ $t('fullmachineGroupRestore') }}</h4>

        <div class="fm-control">
          <div class="restore-selects">
            <label class="field">
              <span>{{ $t('fullmachineRestoreDestLabel') }}</span>
              <select v-model="fmRestoreDestId" :disabled="fmState !== 'idle'" @change="onFmRestoreDestChange">
                <option value="">{{ $t('backupTransferSelectDestination') }}</option>
                <option v-for="d in destinations" :key="d.id" :value="d.id">{{ d.name }}</option>
              </select>
            </label>
            <label class="field">
              <span>{{ $t('backupTransferSelectRemoteBackup') }}</span>
              <select v-model="fmRestoreRemoteKey" :disabled="fmState !== 'idle' || fmRemoteLoading || !fmRestoreDestId">
                <option value="">{{ $t('backupTransferSelectRemoteBackup') }}</option>
                <option v-for="r in fmRemoteRows" :key="r.key" :value="r.key">{{ r.filename }}</option>
              </select>
            </label>
          </div>
          <div v-if="fmRemoteLoading" class="skeleton-list" aria-hidden="true">
            <div class="skeleton-row"><span class="sk-badge" /><span class="sk-lines" /></div>
          </div>
          <div v-else-if="fmRemoteError" class="test-error">{{ fmRemoteError }}</div>
          <!-- 空目录常驻说明：warning 语义色 + 图标，不藏 tooltip -->
          <div class="warn-banner fm-restore-hint">
            <Icon icon="mdi:alert-outline" />
            <span>{{ $t('fullmachineRestoreHint') }}</span>
          </div>
          <button class="btn" :disabled="fmState !== 'idle' || !fmRestoreDestId || !fmRestoreRemoteKey" @click="restoreFullMachine">
            <Icon v-if="fmState === 'restoring'" icon="mdi:refresh" class="spinning" />
            <Icon v-else icon="mdi:download" />
            {{ $t('fullmachineRestore') }}
          </button>
          <!-- 还原进度/失败：紧跟还原按钮就地展示 -->
          <div v-if="fmFeedbackArea === 'restore' && fmProgress" class="fm-progress-box download-progress">
            <div class="fm-progress-head">
              <span class="fm-progress-title"><Icon icon="mdi:download" /> {{ fmPhaseLabel(fmProgress.phase) }}</span>
              <span class="fm-progress-percent tnum">{{ fmProgressWidth }}%</span>
            </div>
            <div class="fm-progress-track" role="progressbar" :aria-valuenow="fmProgressWidth" aria-valuemin="0" aria-valuemax="100">
              <div class="progress-fill" :style="{ width: `${fmProgressWidth}%` }" />
            </div>
            <div v-if="fmProgressText" class="fm-progress-detail tnum">{{ fmProgressText }}</div>
          </div>
          <div v-if="fmFeedbackArea === 'restore' && fmError" class="error-state">
            <Icon icon="mdi:alert-circle-outline" />
            <span>{{ fmError }}</span>
            <button v-if="fmRetryable && fmState === 'idle'" class="btn" @click="retryLastFmAction">
              <Icon icon="mdi:refresh" /> {{ $t('backupTransferRetry') }}
            </button>
          </div>
        </div>
      </section>

      <!-- 定时（可选，默认关闭）：只露 enabled + interval_hours，keep_count/dest_ids 原样透传 -->
      <details class="policy fm-schedule">
        <summary>{{ $t('fullmachineScheduleTitle') }}</summary>
        <p class="section-desc">{{ $t('fullmachineScheduleDesc') }}</p>
        <div class="fm-schedule-grid">
          <label class="auto-switch">
            <SwitchBtn :model-value="fmSchedule.enabled" @update:model-value="(v) => fmSchedule.enabled = v" />
            <span>{{ $t('fullmachineScheduleEnabled') }}</span>
          </label>
          <label class="field">
            <span>{{ $t('fullmachineScheduleInterval') }}</span>
            <input v-model.number="fmSchedule.interval_hours" type="number" min="1" max="720" />
          </label>
        </div>
        <div v-if="fmScheduleError" class="test-error">{{ fmScheduleError }}</div>
        <div class="restore-actions">
          <button class="btn btn-sm" :disabled="fmScheduleSaving" @click="saveFullMachineSchedule">
            <Icon v-if="fmScheduleSaving" icon="mdi:refresh" class="spinning" />
            {{ $t('save') }}
          </button>
        </div>
      </details>
    </section>
  </div>
</template>

<style scoped>
.fullmachine-tab { display: flex; flex-direction: column; gap: 12px; padding: 12px 20px 20px; container-type: inline-size; }
.fullmachine-snapshot { display: flex; flex-direction: column; gap: 12px; padding-top: 12px; border-top: 1px solid var(--color-border); }
.section-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; }
.section-title { font-size: 15px; font-weight: 500; color: var(--color-foreground); }
.section-desc { font-size: 12px; color: var(--color-muted-foreground); margin-top: 2px; }
.empty-state, .error-state { display: flex; flex-direction: column; align-items: center; gap: 12px; padding: 24px 0; font-size: 13px; color: var(--color-muted-foreground); text-align: center; }
.error-state { color: var(--color-destructive); }
.error-state svg { width: 20px; height: 20px; }
.warn-banner { display: flex; align-items: flex-start; gap: 8px; padding: 8px 12px; font-size: 12px; line-height: 1.5; border-radius: var(--radius-md); background: color-mix(in oklch, var(--color-warning) 12%, transparent); color: var(--color-warning); }
.warn-banner svg { width: 16px; height: 16px; flex: none; }
.dest-row { display: flex; flex-wrap: wrap; gap: 10px 16px; align-items: flex-start; padding: 12px 0; min-height: 44px; }
.dest-row.dimmed { opacity: 0.82; }
.dest-main { flex: 1 1 280px; min-width: 0; }
.dest-title { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.dest-name { font-size: 13px; color: var(--color-foreground); }
.kind-chip { display: inline-flex; align-items: center; gap: 4px; font-size: 11px; padding: 2px 8px; border-radius: var(--radius-sm); background: color-mix(in oklch, var(--color-primary) 12%, transparent); color: var(--color-primary); white-space: nowrap; }
.kind-chip svg { width: 12px; height: 12px; flex: none; }
.dest-meta { display: flex; gap: 4px 12px; flex-wrap: wrap; margin-top: 4px; font-size: 11px; color: var(--color-muted-foreground); }
.test-error { font-size: 11px; color: var(--color-destructive); overflow-wrap: anywhere; max-width: 280px; }
.skeleton-list { display: flex; flex-direction: column; }
.skeleton-row { display: flex; align-items: center; gap: 12px; padding: 12px 0; border-bottom: 1px solid var(--color-border); }
.sk-badge, .sk-lines, .sk-switch { display: block; background: var(--color-muted); border-radius: var(--radius-sm); animation: pulse 1.2s ease-in-out infinite; }
.sk-badge { width: 48px; height: 16px; }
.sk-lines { width: 55%; height: 28px; }
.sk-switch { margin-left: auto; width: 36px; height: 20px; border-radius: 999px; }
@keyframes pulse { 50% { opacity: 0.5; } }
.policy { font-size: 12px; color: var(--color-muted-foreground); }
.policy summary { cursor: pointer; }
.restore-selects { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
.field { display: flex; flex-direction: column; gap: 4px; min-width: 0; font-size: 12px; color: var(--color-muted-foreground); }
.field select, .field input { height: 32px; min-width: 0; padding: 0 8px; font-size: 13px; color: var(--color-foreground); background: var(--color-card); border: 1px solid var(--color-border); border-radius: var(--radius-md); }
.field input[type='datetime-local'] { padding-right: 4px; }
.field-label { padding: 0; }
/* 四种长任务进度（打包/还原/上传）共用一套视觉：标题 + 大号百分比 + 8px 主条 + 明细 */
.fm-progress-box { display: flex; flex-direction: column; gap: 8px; padding: 8px 12px; border-radius: var(--radius-md); background: var(--color-muted); }
.fm-progress-head { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; }
.fm-progress-title { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; color: var(--color-foreground); }
.fm-progress-title svg { width: 14px; height: 14px; flex: none; }
.fm-progress-percent { font-size: 18px; font-weight: 600; line-height: 1.1; color: var(--color-primary); }
.fm-progress-track { height: 8px; border-radius: 999px; background: var(--color-border); overflow: hidden; }
.fm-progress-detail { font-size: 11px; color: var(--color-muted-foreground); }
.fm-upload-row { display: flex; align-items: baseline; gap: 8px; font-size: 11px; color: var(--color-muted-foreground); }
.fm-upload-name { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-foreground); }
.fm-upload-phase { flex: none; }
.progress-line { display: flex; align-items: center; justify-content: space-between; gap: 12px; font-size: 12px; color: var(--color-muted-foreground); }
.progress-track { height: 4px; flex: 1; border-radius: 999px; background: var(--color-border); overflow: hidden; }
.progress-fill { height: 100%; border-radius: 999px; background: var(--color-primary); transition: width 150ms ease; }
.fullmachine-snapshot .dest-row.selected { background: color-mix(in oklch, var(--color-primary) 6%, transparent); border-radius: var(--radius-md); }
.fullmachine-snapshot .dest-row input[type='radio'] { flex: none; width: 16px; height: 16px; accent-color: var(--color-primary); }
.dest-id { font-size: 11px; color: var(--color-muted-foreground); }
.roots { overflow-wrap: anywhere; }
.fm-group { display: flex; flex-direction: column; gap: 12px; padding-top: 12px; border-top: 1px solid var(--color-border); }
.fm-group-title { font-size: 13px; font-weight: 500; color: var(--color-foreground); }
.fm-control { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
/* 创建选项：原生 checkbox + 可见 label；焦点整行可见，小字复用 section-desc 的色阶 */
.fm-create-option { display: flex; align-items: center; gap: 8px; min-height: 32px; font-size: 12px; color: var(--color-foreground); cursor: pointer; }
.fm-create-option input[type='checkbox'] { flex: 0 0 16px; width: 16px; height: 16px; margin: 0; accent-color: var(--color-primary); }
.fm-create-option .section-desc { margin-top: 0; }
.fm-create-option:focus-within { outline: 2px solid var(--color-primary); outline-offset: 2px; }
.fm-create-option:has(input:focus-visible) { outline: 2px solid var(--color-primary); outline-offset: 2px; }
.fm-create-option input:disabled { cursor: not-allowed; }
.fm-snap-main { display: flex; align-items: flex-start; gap: 10px 16px; flex: 1 1 280px; min-width: 0; cursor: pointer; }
.fm-snap-delete { flex: none; margin-top: 2px; }
.btn-sm { height: 28px; padding: 0 8px; font-size: 12px; }
/* 上传目的地多选：fieldset + checkbox 列表（原生键盘/读屏语义；选中态不靠颜色单一信号） */
.fm-dest-picker { border: 0; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 8px; min-width: 0; }
.fm-dest-picker .field-label { display: flex; align-items: center; gap: 8px; padding: 0; font-size: 12px; color: var(--color-muted-foreground); }
.fm-dest-options { display: flex; flex-direction: column; gap: 4px; max-height: 180px; overflow-y: auto; padding-right: 2px; }
.fm-dest-option { display: flex; align-items: center; gap: 8px; min-height: 36px; padding: 8px; border: 1px solid var(--color-border); border-radius: var(--radius-md); background: var(--color-card); font-size: 13px; color: var(--color-foreground); cursor: pointer; }
.fm-dest-option:hover { border-color: color-mix(in oklch, var(--color-primary) 40%, var(--color-border)); }
.fm-dest-option.is-checked { border-color: var(--color-primary); background: color-mix(in oklch, var(--color-primary) 6%, transparent); }
.fm-dest-option input[type='checkbox'] { flex: 0 0 16px; width: 16px; height: 16px; margin: 0; accent-color: var(--color-primary); }
.fm-dest-option:focus-within { outline: 2px solid var(--color-primary); outline-offset: 2px; }
.fm-dest-option:has(input:focus-visible) { outline: 2px solid var(--color-primary); outline-offset: 2px; }
.fm-dest-picker:disabled .fm-dest-option, .fm-dest-option.is-disabled { cursor: not-allowed; opacity: 0.6; }
.fm-dest-name { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.fm-dest-empty { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin: 0; }
.fullmachine-snapshot .restore-selects { grid-template-columns: 1fr; }
.fm-notice { display: inline-flex; align-items: center; gap: 4px; font-size: 11px; color: var(--color-success); overflow-wrap: anywhere; }
.fm-notice svg { width: 12px; height: 12px; flex: none; }
.fm-restore-hint { font-size: 11px; }
.fm-schedule-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; align-items: end; margin-top: 8px; }
.fm-schedule-grid .field input { width: 100%; }
.fm-schedule .section-desc { margin-top: 4px; }
.restore-actions { display: flex; align-items: center; justify-content: flex-end; gap: 8px; }
.restore-actions svg { width: 14px; height: 14px; }
@container (max-width: 760px) {
  .fm-schedule-grid { grid-template-columns: 1fr; }
}
@media (prefers-reduced-motion: reduce) {
  .sk-badge, .sk-lines, .sk-switch { animation: none; }
  .progress-fill { transition: none; }
}
</style>
