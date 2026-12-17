import type { SoftwareStatus } from '@/models/software'

/**
 * 软件卡片操作按钮的统一状态守卫。
 *
 * 为什么集中成纯函数：按钮可用性散落在各 computed 里时，容易只改一处漏一处
 * （历史 bug：canStop 放行 Starting 导致「刚点启动就能点停止」；canOps 不看
 * 状态导致「运行中能备份/重置」）。集中后 TDD 用状态矩阵一次覆盖。
 *
 * 状态语义：
 * - Starting/Initializing/Stopping 是过渡态：进程正在变化，一切按钮禁用，
 *   避免对不稳定实例做升级/配置/备份等有副作用的操作。
 * - Running：只读的「日志」和生命周期的「停止」可用；其余会改数据/文件的
 *   操作（升级、配置、备份、重置、自启、依赖、卸载）全部禁用，须先停止。
 * - Stopped/Error/Unknown：稳定态，除「停止」外全部可用。
 */
export type SoftwareOp =
  | 'start'
  | 'stop'
  | 'upgrade'
  | 'config'
  | 'log'
  | 'backup'
  | 'reset'
  | 'startup'
  | 'deps'
  | 'uninstall'

// 用字符串字面量而非 enum 值，让本模块零运行时依赖、可被 node --test 直接加载；
// 调用方传入的 SoftwareStatus enum 序列化后正是这些字符串，类型层面仍受 SoftwareStatus 约束。
const TRANSIENT = new Set<string>(['Starting', 'Initializing', 'Stopping'])

export function operationAllowed(
  status: SoftwareStatus,
  op: SoftwareOp,
  opts: { hasPid?: boolean; acting?: string | null } = {},
): boolean {
  // 操作进行中（启动/停止命令在途）一律禁用，防重复点击
  if (opts.acting) return false

  const state: string = status

  if (TRANSIENT.has(state)) return false

  if (state === 'Running') {
    // 运行中：日志只读可读、停止用于结束生命周期；其余一律先停再操作
    return op === 'log' || op === 'stop'
  }

  // Stopped / Error / Unknown：稳定态
  if (op === 'stop') {
    // 无存活进程的 Error（启动失败/崩溃）不能停止
    return state === 'Error' && Boolean(opts.hasPid)
  }
  return true
}
