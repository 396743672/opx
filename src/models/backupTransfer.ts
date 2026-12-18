// 备份远程传输数据模型 —— 字段逐字对齐 02-technical-spec.md §3.3 / §3.5 / §5.4。
// 纪律：TS 端不得出现 Rust 没有的字段；phases/percent 只属于 progress 事件，不属于 TransferJob。
// 渲染输入三字段（software_name/version/snapshot_created_at）由后端 enqueue 冻结，前端只读、不手填。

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
