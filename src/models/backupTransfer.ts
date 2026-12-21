// 备份远程传输数据模型 —— 字段逐字对齐 02-technical-spec.md §3.3 / §3.5 / §5.4。
// 纪律：TS 端不得出现 Rust 没有的字段；phases/percent 只属于 progress 事件，不属于 TransferJob。
// 渲染输入三字段（software_name/version/snapshot_created_at）由后端 enqueue 冻结，前端只读、不手填。
// 远程恢复部分逐字对齐 04-remote-restore-spec.md §5.1（key 对前端不透明，phase 只属于事件）。

/** SnapshotMeta 唯一权威定义在 software.ts；这里只做转发，禁止另造近似结构（04 Spec §0.5 #6）。 */
export type { SnapshotMeta } from '@/models/software'

export type DestinationKind = 'local_dir' | 'sftp' | 'ftps' | 'webdav' | 'smb' | 'cloud_api'
export type BackendKind = 'OsKeyring' | 'LocalEncrypted'
export type JobStatus = 'Queued' | 'Running' | 'Succeeded' | 'Failed' | 'Cancelled' | 'Skipped'
export type TransferPhase = 'hashing' | 'connecting' | 'uploading' | 'verifying' | 'done'

export interface Destination {
  id: string
  name: string
  kind: DestinationKind
  enabled: boolean
  auto_upload: boolean
  installed_ids: string[]
  remote_base: string
  path_template: string | null // null=默认预设 {source_key}/{installed_id}/；见 §3.5
  keep_count: number
  credential_backend_hint: BackendKind | null
  cloud_provider: string | null
  host: string | null
  port: number | null
  username: string | null
  tls_mode: 'explicit' | 'implicit' | 'none' | null
  accept_invalid_certs: boolean
  created_at: string
  updated_at: string
  deleted_at: string | null
}

export interface TransferJob {
  id: string
  snapshot_id: string
  installed_id: string
  destination_id: string
  source_key: string
  software_name: string
  software_version: string
  snapshot_created_at: string
  remote_path: { template: string; dir: string; filename: string } | null
  status: JobStatus
  bytes_total: number
  bytes_sent: number
  sha256: string | null
  error_code: string | null
  created_at: string
  finished_at: string | null
}

/** history.jsonl 的每行记录（model.rs:201）：字段比 TransferJob 少，不是它的别名。
 *  历史行没有 source_key / bytes_total / sha256 / phase，UI 不得凭空补这些字段。 */
export interface TransferRecord {
  id: string
  job_id: string
  snapshot_id: string
  installed_id: string
  destination_id: string
  status: JobStatus
  bytes_sent: number
  error_code: string | null
  created_at: string
  finished_at: string | null
}

/** 命令返回类型（§7 命令表） */
export interface TestResult {
  ok: boolean
  latency_ms: number
  error_code: string | null
}
export interface CredentialStatus {
  backend: BackendKind | null // 后端恒返回 BackendKind；前端查询失败时记 null（未知），不显示 secret
  has_secret: boolean
}

/** 百度网盘设备码授权（baidu_auth_start 返回；device_code 不下发前端） */
export interface BaiduDeviceCode {
  user_code: string
  verification_url: string
  qrcode_url: string
  expires_in: number
  interval: number
}
export interface BaiduAuthPoll {
  status: 'pending' | 'slow_down' | 'ok' | 'expired' | 'error'
  error_code?: string | null
}
export interface TransferHistoryPage {
  items: TransferRecord[]
  total: number
  page: number
  limit: number
}
export interface TransferPolicy {
  chunk_size: number
  concurrency: number
  max_retries: number
  connect_timeout_secs: number
  chunk_timeout_secs: number
  job_budget_secs: number
  keep_count: number
  history_ttl_days: number
}

/** 事件 payload（§5.4）：不经过 ipc.ts 转译，error_code 显示点用 translateError 兜底。 */
export interface TransferProgressEvent {
  job_id: string
  snapshot_id: string
  destination_id: string
  bytes_sent: number
  bytes_total: number
  percent: number
  phase: TransferPhase
}
export interface TransferCompletedEvent {
  job_id: string
  status: JobStatus
  destination_id: string
  snapshot_id: string
  error_code?: string | null
}
export interface CredentialDegradedEvent {
  destination_id: string
  reason: string
  backend: BackendKind
}

// ---------------- 路径模板三预设（§3.5.2，value 逐字节锁定） ----------------

/** 自定义项的哨兵值：仅表示“展开输入框”，永不作为 path_template 落盘（空串是配置错误）。 */
export const CUSTOM_TEMPLATE_SENTINEL = ''

export const PATH_TEMPLATE_PRESETS: { labelKey: string; value: string | null }[] = [
  { labelKey: 'backupTransferPathDefault', value: null },
  { labelKey: 'backupTransferPathByDate', value: '{yyyy}/{MM}/{dd}/{name_version}/' },
  { labelKey: 'backupTransferPathCustom', value: CUSTOM_TEMPLATE_SENTINEL },
]

export type PathPresetMode = 'default' | 'byDate' | 'custom'

/** 8 个变量逐字抄 §3.5.1；token 只作字面量展示，不进 i18n 插值。 */
export const PATH_TEMPLATE_VARS: { token: string; descKey: string }[] = [
  { token: '{source_key}', descKey: 'backupTransferVarSourceKey' },
  { token: '{installed_id}', descKey: 'backupTransferVarInstalledId' },
  { token: '{name}', descKey: 'backupTransferVarName' },
  { token: '{version}', descKey: 'backupTransferVarVersion' },
  { token: '{name_version}', descKey: 'backupTransferVarNameVersion' },
  { token: '{yyyy}', descKey: 'backupTransferVarYyyy' },
  { token: '{MM}', descKey: 'backupTransferVarMm' },
  { token: '{dd}', descKey: 'backupTransferVarDd' },
]

const BY_DATE_TEMPLATE = '{yyyy}/{MM}/{dd}/{name_version}/'

/** 把落盘值反解成下拉模式：null→默认，字面量预设→按日期，其余→自定义。 */
export function detectPathPresetMode(value: string | null): PathPresetMode {
  if (value === null) return 'default'
  if (value === BY_DATE_TEMPLATE) return 'byDate'
  return 'custom'
}

/** 固定示例数据（§3.1）：预览纯前端，不调后端、不写盘。 */
export const PREVIEW_CONTEXT = {
  source_key: 'postgresql',
  installed_id: 'ins_8f3a…',
  name: 'PostgreSQL',
  version: '16.2',
  created_at: '2026-12-17T09:31:04+08:00',
  snapshot_id: '20261217_093104',
} as const

/** 日期只认快照生成时间自带的偏移，按字符串取日期段（§3.5.3），不取系统当前时间。 */
function dateParts(createdAt: string): { yyyy: string; MM: string; dd: string } | null {
  const m = createdAt.match(/^(\d{4})-(\d{2})-(\d{2})/)
  return m ? { yyyy: m[1], MM: m[2], dd: m[3] } : null
}

export interface PathPreview {
  dir: string
  filename: string
  full: string
}

/** 渲染只读预览。模板只决定目录，文件名恒 <snapshot_id>.zip（§3.5.4 第 5 条）。 */
export function renderPathPreview(template: string | null): PathPreview {
  const ctx = PREVIEW_CONTEXT
  const filename = `${ctx.snapshot_id}.zip`
  if (template === null) {
    const dir = `${ctx.source_key}/${ctx.installed_id}/`
    return { dir, filename, full: `${dir}${filename}` }
  }
  const parts = dateParts(ctx.created_at)
  if (!parts) return { dir: '', filename, full: filename }
  const values: Record<string, string> = {
    source_key: ctx.source_key,
    installed_id: ctx.installed_id,
    name: ctx.name,
    version: ctx.version,
    name_version: `${ctx.name}-${ctx.version}`,
    ...parts,
  }
  const rendered = template.replace(/\{([A-Za-z_]+)\}/g, (whole, key: string) => values[key] ?? whole)
  const segments = rendered.split('/').filter((s) => s.length > 0)
  const dir = segments.length ? `${segments.join('/')}/` : ''
  return { dir, filename, full: `${dir}${filename}` }
}

export type TemplateIssue = 'empty' | 'unknownVariable' | 'illegalChar' | 'tooLong'
export interface TemplateValidation {
  ok: boolean
  issue?: TemplateIssue
  detail?: string
}

/** 保存前就地校验（§4.9）：未知变量 / 非法字符 / 空串 / 超长。以服务端校验为最终裁决。 */
export function validateTemplate(template: string): TemplateValidation {
  if (template.length === 0) return { ok: false, issue: 'empty' }
  const known = new Set(PATH_TEMPLATE_VARS.map((v) => v.token.slice(1, -1)))
  let bad: string | null = null
  template.replace(/\{([^}]*)\}/g, (_whole, name: string) => {
    if (!known.has(name) && bad === null) bad = name
    return _whole
  })
  if (bad) return { ok: false, issue: 'unknownVariable', detail: bad }
  if (/[\\<>"|?*\u0000-\u001F]/.test(template) || /(^|\/)\.\.(\/|$)|(^|\/)\.(\/|$)/.test(template)) {
    return { ok: false, issue: 'illegalChar' }
  }
  // 去掉所有合法的 {var} 后仍有花括号 = 括号不配对
  if (/[{}]/.test(template.replace(/\{[A-Za-z_]+\}/g, ''))) return { ok: false, issue: 'illegalChar' }
  const preview = renderPathPreview(template)
  const bytes = (s: string) => new TextEncoder().encode(s).length
  if (bytes(preview.dir) > 1024 || preview.dir.split('/').some((seg) => bytes(seg) > 255)) {
    return { ok: false, issue: 'tooLong' }
  }
  return { ok: true }
}

// ---------------- 远程恢复（04 Spec §5.1，字段逐字对齐，不自造） ----------------

/** Rust enum RemoteEntryKind 的 serde(snake_case) 取值。 */
export type RemoteEntryKind = 'snapshot_zip' | 'manifest_sidecar' | 'checksum_sidecar' | 'unknown'
/** Rust enum ManifestSource 的 serde(snake_case) 取值。 */
export type ManifestSource = 'sidecar' | 'manual' | 'none'
/** phase 只存在于 backup-restore-progress 事件，不属于 DownloadResult。 */
export type RestorePhase = 'listing' | 'downloading' | 'verifying' | 'landing' | 'done'

/** 与 Rust RemoteManifestSummary 逐字对齐（字段名=契约，不得自造）。 */
export interface RemoteManifestSummary {
  schema_version: number
  installed_id: string
  source_key: string
  source_version: string
  major_version: number | null
  created_at: string
  name: string | null
  note: string | null
  is_fullmachine: boolean
}

export interface RemoteBackupEntry {
  /** 后端原生完整远端键；对前端不透明，仅原样回传命令入参，绝不拼接为本地路径。 */
  key: string
  snapshot_id: string
  filename: string
  kind: RemoteEntryKind
  /** 服务端未报告大小时为 0（webdav/ftps 常见），UI 显示「—」不谎报 0 B。 */
  size_bytes: number
  /** RFC3339（尽力），解析不了为 null，UI 显示「—」不编造时间。 */
  modified_at: string | null
  has_manifest: boolean
  has_checksum: boolean
  /** sidecar 解析成功才有；旧后端不返回该字段 → IPC 边界归一化为 null（九大校验边界之一）。 */
  manifest: RemoteManifestSummary | null
}

/** 整机包分类：双条件（manifest 派生字段 或 旧数据 fullmachine/ 路径前缀）。 */
export function isFullmachineEntry(e: Pick<RemoteBackupEntry, 'key' | 'manifest'>): boolean {
  return e.manifest?.is_fullmachine === true || e.key.startsWith('fullmachine/')
}

/** 远端备份列表行（前端展示用）：从 RemoteBackupEntry 投影，key 保持不透明。 */
export interface RemoteBackupRow extends RemoteBackupEntry {
  /** size_bytes=0 → '—'；modified_at=null → '—'。 */
  sizeLabel: string
  timeLabel: string
}

/** 成功态 DTO；失败态走命令 Err(i18n:key)，不返回半截对象（04 Spec §6.5）。 */
export interface DownloadResult {
  snapshot_id: string
  installed_id: string
  destination_id: string
  size_bytes: number
  sha256_hex: string
  manifest_source: ManifestSource
  error_code: string | null
}

/** 旧备份手动补录输入；snapshot_id/size_bytes/major_version 由服务端填充，前端不传。 */
export interface ManualSnapshotMeta {
  source_key: string
  source_version: string
  created_at: string
  name: string | null
  note: string | null
}

/** backup-restore-progress 事件 payload（不经过 ipc.ts 转译）。 */
export interface BackupRestoreProgressEvent {
  dest_id: string
  snapshot_id: string
  bytes_downloaded: number
  bytes_total: number
  percent: number
  phase: RestorePhase
}

/** backup-restore-completed 事件 payload；error_code 为裸 i18n:key，显示点用 translateError。 */
export interface BackupRestoreCompletedEvent {
  dest_id: string
  snapshot_id: string
  status: string
  manifest_source: ManifestSource
  error_code?: string | null
}

/** 04 Spec §5.1 命名别名，与上面的事件类型同形。 */
export type DownloadProgress = BackupRestoreProgressEvent
export type DownloadCompleted = BackupRestoreCompletedEvent
