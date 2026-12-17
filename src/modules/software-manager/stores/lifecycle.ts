import { defineStore } from 'pinia'
import { ref, shallowRef } from 'vue'
import { listen, type UnlistenFn } from '@/utils/transport'
import { getTransport } from '@/utils/transport'
import { invoke } from '@/utils/ipc'
import { SoftwareStatus, type InstalledSoftware, type SoftwareStatusEvent } from '@/models/software'

/**
 * 软件生命周期 Pinia store
 *
 * 监听后端 `software-status-changed` 事件，维护三个字典：
 * - statuses: installed_id → SoftwareStatus
 * - errors:   installed_id → string | null
 * - pids:     installed_id → number | null
 *
 * 组件用法：
 * - onMounted:  await lifecycleStore.initListener()
 * - onBeforeUnmount: lifecycleStore.destroyListener()
 * - getStatus(id) / getError(id) / getPid(id) 取实时状态
 */
export const useLifecycleStore = defineStore('software-lifecycle', () => {
  const statuses = ref<Record<string, SoftwareStatus>>({})
  const errors = ref<Record<string, string | null>>({})
  const pids = ref<Record<string, number | null>>({})
  const installedSoftware = shallowRef<InstalledSoftware[]>([])
  let changedDuringRefresh: Set<string> | null = null
  // 全局错误提示（统一弹窗显示，替代原生 window.alert）
  const errorMessage = ref<string | null>(null)
  // 运行时暂存的「初始化密码」（如 MySQL 初始化 root 密码）。
  // 仅存在于内存，绝不持久化到磁盘；首次初始化消费一次后（server 起来）清除。
  const initPasswords = ref<Record<string, string>>({})
  let unlisten: UnlistenFn | null = null
  // WS 重连补偿（D4）：重连成功后全量刷新状态缓存（桌面模式恒不触发）
  let offResync: UnlistenFn | null = null

  function setStatus(
    id: string,
    status: SoftwareStatus,
    pid?: number | null,
    error?: string | null,
  ) {
    changedDuringRefresh?.add(id)
    statuses.value[id] = status
    // pid: undefined 不改，null 清除，number 设置
    if (pid !== undefined) {
      pids.value[id] = pid
    }
    // error: undefined 不改，null 清除，string 设置
    if (error !== undefined) {
      errors.value[id] = error
    }
    // 初始化密码仅消费一次：server 起来后清除运行时暂存，避免明文密码常驻内存
    if (status === SoftwareStatus.Running) {
      delete initPasswords.value[id]
    }
  }

  function setInitPassword(id: string, password: string) {
    if (password) initPasswords.value[id] = password
    else delete initPasswords.value[id]
  }

  function getInitPassword(id: string): string | undefined {
    return initPasswords.value[id]
  }

  function clearInitPassword(id: string) {
    delete initPasswords.value[id]
  }

  function getStatus(id: string): SoftwareStatus {
    return statuses.value[id] ?? SoftwareStatus.Unknown
  }

  function getError(id: string): string | null {
    return errors.value[id] ?? null
  }

  function clearErrorMessage() {
    errorMessage.value = null
  }

  function getPid(id: string, fallback: number | null = null): number | null {
    // 尚未收到 PID 时可以使用列表值，事件明确清空的 PID 不能再回退。
    return pids.value[id] === undefined ? fallback : pids.value[id]
  }

  async function refreshInstalled() {
    // 重连期间可能重启，单查状态无法识别 Running → Running 的 PID 变化。
    // 只接纳最后一次查询，并让查询发出后收到的事件优先。
    const changed = new Set<string>()
    changedDuringRefresh = changed
    try {
      const list = await invoke<InstalledSoftware[]>('list_installed_software')
      if (changedDuringRefresh !== changed) return
      changedDuringRefresh = null
      for (const sw of list) {
        if (!changed.has(sw.id)) setStatus(sw.id, sw.status, sw.pid, sw.last_error)
      }
      installedSoftware.value = list
    } catch (error) {
      if (changedDuringRefresh === changed) changedDuringRefresh = null
      console.error('Failed to refresh installed software:', error)
    }
  }

  async function initListener() {
    if (unlisten) return
    unlisten = await listen<SoftwareStatusEvent>(
      'software-status-changed',
      (e) => {
        const { installed_id, status, pid, error } = e.payload
        // 直接传 pid/error（可能是 null），让 setStatus 区分 null（清除）与 undefined（不改）
        setStatus(installed_id, status as SoftwareStatus, pid, error)
        // 其他入口新安装并启动的实例还没有名称等元数据，按需补拉列表。
        if (status === SoftwareStatus.Running && !installedSoftware.value.some((s) => s.id === installed_id)) {
          void refreshInstalled()
        }
        // 启动/重启失败（如端口占用）弹框提示原因，而不只是把按钮状态置为 Error。
        if (status === SoftwareStatus.Error && error) {
          errorMessage.value = error
        }
      },
    )
    offResync = getTransport().onResync(refreshInstalled)
  }

  function destroyListener() {
    if (unlisten) {
      unlisten()
      unlisten = null
    }
    offResync?.()
    offResync = null
  }

  return {
    statuses,
    installedSoftware,
    refreshInstalled,
    errors,
    pids,
    initPasswords,
    errorMessage,
    setStatus,
    getStatus,
    getError,
    getPid,
    setInitPassword,
    getInitPassword,
    clearInitPassword,
    clearErrorMessage,
    initListener,
    destroyListener,
  }
})
