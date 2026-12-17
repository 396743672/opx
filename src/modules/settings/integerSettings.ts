// v-model.number 在输入框清空时会返回空串。后端按 u16/u32 反序列化整份设置。
export const integerLimits = {
  alert_system_cpu: 100,
  alert_system_mem: 100,
  alert_process_cpu: 100,
  alert_process_mem: 100,
  snapshot_keep: 50,
  smtp_port: 65535,
  web_port: 65535,
} as const

type Field = keyof typeof integerLimits
export type IntegerInputs = Record<Field, number | ''>

export function validInteger(field: Field, value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 1 && value <= integerLimits[field]
}

/** 仅提交有效字段，保留其他字段上次保存的值，让用户可以继续编辑。 */
export function validIntegerChanges(inputs: IntegerInputs) {
  const changes: Partial<Record<Field, number>> = {}
  for (const field of Object.keys(integerLimits) as Field[]) {
    const value = inputs[field]
    if (validInteger(field, value)) changes[field] = value
  }
  return changes
}

/** 后端默认 Web 端口（AppSettings::default_web_port） */
export const DEFAULT_WEB_PORT = 17580

/**
 * 打开 Web 管理入口时用的端口。
 *
 * 保存有 400ms 防抖：改完端口立刻点「打开」时 `settings.web_port` 还是旧值，
 * 会打开一个已经不再监听的 URL。以输入框里的有效端口为准，其次已保存值，最后默认端口。
 */
export function webPortFor(input: unknown, saved?: number | null): number {
  if (validInteger('web_port', input)) return input
  if (validInteger('web_port', saved)) return saved
  return DEFAULT_WEB_PORT
}
