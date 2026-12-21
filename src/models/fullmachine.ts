// 整机快照与灾难还原数据模型 —— 字段逐字对齐 docs/fullmachine-snapshot/01-spec.md §4/§7（含架构师修订）。
// 纪律：
// - Rust struct 字段与 TS interface 名、serde(snake_case) 一致；不自造字段。
// - phase/percent/bytes_* 只存在于 fullmachine-progress 事件，不属于 SnapshotMeta / RestoreResult。
// - needs_refill 只存在于 downloadAndRestoreFullMachine 命令返回；completed 事件 payload 不含它。
// - RefillItem 形状按交付总监裁决覆盖契约 §7.1 的 group/field/settings_tab。

export type FullMachinePhase =
  | 'packing' | 'uploading' | 'listing' | 'downloading'
  | 'verifying_target' | 'extracting' | 'landing' | 'done'

/** 后端 RefillItem.kind（Rust enum 默认 PascalCase 序列化）。WebhookUrl 为裁决追加项：alert_webhook_url 内嵌令牌需单独重填。 */
export type RefillKind = 'Webhook' | 'WebhookUrl' | 'Smtp' | 'Ddns'

export interface RefillItem {
  kind: RefillKind
  /** 完整 'i18n:fullmachineRefillXxx'；展示时去掉前缀，Ddns 项按 {provider} 插值。 */
  label_i18n: string
  /** 仅 Ddns 带：aliyun / cloudflare / dnspod / huawei；其余项为 null。 */
  provider?: string | null
}

export interface FullMachineSnapshotMeta {
  id: string
  created_at: string
  opx_version: string
  size_bytes: number
  sha256_hex: string
  included_roots: string[]
  redacted_fields: string[]
  name: string | null
  note: string | null
}

export interface FullMachineRestoreResult {
  snapshot_id: string
  opx_version: string
  restored_roots: string[]
  needs_refill: RefillItem[]
  web_token_regenerated: boolean
  applied_incrementals: string[]
  error_code: string | null
}

/** fullmachine-progress 事件 payload（不经过 ipc.ts 转译）。 */
export interface FullMachineProgress {
  phase: FullMachinePhase
  bytes_done: number
  bytes_total: number
  percent: number
  snapshot_id?: string
}

/** fullmachine-completed 事件 payload：仅终态信号，无 needs_refill / token / 增量。 */
export interface FullMachineCompleted {
  status: 'Succeeded' | 'Failed'
  operation: 'Create' | 'Restore'
  snapshot_id?: string
  error_code?: string | null
}

export interface FullMachineSchedule {
  version: number
  enabled: boolean
  interval_hours: number
  keep_count: number
  dest_ids: string[]
}
