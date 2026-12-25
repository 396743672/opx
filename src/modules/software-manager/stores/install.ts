import { defineStore } from 'pinia'
import { ref, computed, watch } from 'vue'
import { getTransport, listen, type UnlistenFn } from '@/utils/transport'
import { invoke } from '@/utils/ipc'

type InstallPhase = 'downloading' | 'extracting' | 'building' | 'completed' | 'failed'
interface InstallProgress {
  install_id: string
  revision: number
  phase: InstallPhase
  downloaded?: number
  total?: number | null
  percent?: number | null
  error?: string
  installed_id?: string
  leftover_path?: string | null
}

export interface InstallTask {
  id: string
  key: string
  name: string
  phase: InstallPhase
  revision: number
  downloaded: number
  total: number | null
  percent: number | null
  error: string | null
  installedId: string | null
  hidden: boolean
  checking: boolean
  sync: 'ok' | 'unavailable' | 'missing'
  lastActivity: number
}

const SILENCE_MS = 10_000
const CHECK_TIMEOUT_MS = 5_000
const terminal = (phase: InstallPhase) => phase === 'completed' || phase === 'failed'

async function withTimeout<T>(request: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    return await Promise.race([
      request,
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error('Install sync timeout')), CHECK_TIMEOUT_MS)
      }),
    ])
  } finally {
    clearTimeout(timer)
  }
}

export const useInstallStore = defineStore('install', () => {
  const tasks = ref<Record<string, InstallTask>>({})
  const lastCompleted = ref<InstallProgress | null>(null)
  const activeTasks = computed(() => Object.values(tasks.value).filter(
    (task) => !terminal(task.phase) && task.sync !== 'missing',
  ))
  // 命令可能晚于进度返回，其他窗口也会广播。每个 ID 只保留最新一帧，限制总量。
  const recent = new Map<string, InstallProgress>()
  const removals = new Map<string, ReturnType<typeof setTimeout>>()
  let generation = 0
  let subscription: Promise<UnlistenFn> | null = null
  let offResync: UnlistenFn | null = null
  let poll: ReturnType<typeof setInterval> | undefined

  function hasActiveTask(key: string): boolean {
    return activeTasks.value.some((task) => task.key === key)
  }

  function dismiss(id: string) {
    const task = tasks.value[id]
    if (!task) return
    if (!terminal(task.phase) && task.sync !== 'missing') {
      task.hidden = true // 仅隐藏，仍接收事件、补查和防重
      return
    }
    clearTimeout(removals.get(id))
    removals.delete(id)
    delete tasks.value[id]
  }

  function apply(task: InstallTask, payload: InstallProgress) {
    task.phase = payload.phase
    task.revision = payload.revision
    task.lastActivity = Date.now()
    task.sync = 'ok'
    task.percent = payload.percent ?? null
    if (payload.phase === 'downloading') {
      task.downloaded = payload.downloaded ?? 0
      task.total = payload.total ?? null
    }
    if (terminal(payload.phase)) {
      task.installedId = payload.installed_id ?? null
      task.error = payload.error ?? null
      task.hidden = false
      removals.set(task.id, setTimeout(() => dismiss(task.id), payload.phase === 'failed' ? 8000 : 3000))
    }
  }

  function receive(payload: InstallProgress) {
    const id = payload.install_id
    const task = tasks.value[id]
    const previous = task ?? recent.get(id)
    // 查询与事件可以乱序；换源时允许新一轮下载，但任何终态都不能再被改写。
    if (previous && (terminal(previous.phase) || payload.revision <= previous.revision)) return
    if (!task || terminal(payload.phase)) {
      recent.delete(id)
      recent.set(id, payload)
      if (recent.size > 256) recent.delete(recent.keys().next().value!)
    }
    if (task) apply(task, payload)
    // 其他窗口的安装也应刷新当前页面；早到的完成帧在创建任务时不再重复通知。
    if (payload.phase === 'completed') lastCompleted.value = payload
  }

  async function initEvents() {
    offResync ??= getTransport().onResync(syncTasks)
    if (!subscription) {
      const pending: Promise<UnlistenFn> = listen<InstallProgress>('install-progress', ({ payload }) => {
        if (subscription === pending) receive(payload)
      })
      subscription = pending
    }
    const pending = subscription
    try {
      await withTimeout(pending)
    } catch (error) {
      // 订阅失败不阻断安装：状态查询仍可工作，下次发起任务会重试订阅。
      if (subscription === pending) detach()
      console.warn('Install progress listener unavailable:', error)
    }
  }

  async function startTask(
    command: 'install_software' | 'install_custom' | 'upgrade_software',
    args: Record<string, unknown>,
    key: string,
    name: string,
  ) {
    const owner = generation
    await initEvents()
    if (owner !== generation) throw new Error('Install store disposed')
    const id = await invoke<string>(command, args)
    if (owner !== generation) return id
    tasks.value[id] = {
      id, key, name, phase: 'downloading', revision: -1, downloaded: 0, total: null,
      percent: null, error: null, installedId: null, hidden: false, checking: false,
      sync: 'ok', lastActivity: Date.now(),
    }
    const buffered = recent.get(id)
    if (buffered) apply(tasks.value[id], buffered)
    return id
  }

  async function recheck(id: string) {
    const task = tasks.value[id]
    if (!task || task.checking || terminal(task.phase)) return
    task.checking = true
    const revision = task.revision
    try {
      const result = await withTimeout(invoke<InstallProgress | null>('get_install_progress', { installId: id }))
      if (tasks.value[id] !== task || terminal(task.phase)) return
      if (result?.install_id === id) {
        receive(result)
        task.sync = 'ok'
      } else if (task.revision === revision) {
        // 进程重启或记录过期：没有可核对的结果，不推定成功或失败。
        task.sync = 'missing'
        task.hidden = false
      }
    } catch {
      if (task.revision === revision) task.sync = 'unavailable'
    } finally {
      task.lastActivity = Date.now()
      task.checking = false
    }
  }

  function syncTasks() {
    for (const task of activeTasks.value) void recheck(task.id)
  }

  watch(() => activeTasks.value.length, (count) => {
    if (!count) {
      clearInterval(poll)
      poll = undefined
    } else if (!poll) {
      poll = setInterval(() => {
        for (const task of activeTasks.value) {
          if (Date.now() - task.lastActivity >= SILENCE_MS) void recheck(task.id)
        }
      }, 2000)
    }
  }, { flush: 'sync' })

  function detach() {
    const pending = subscription
    subscription = null
    void pending?.then((stop) => stop(), () => {})
  }

  function cleanup() {
    generation++
    detach()
    offResync?.()
    offResync = null
    for (const timer of removals.values()) clearTimeout(timer)
    removals.clear()
    recent.clear()
    tasks.value = {}
    lastCompleted.value = null
  }

  return { tasks, activeTasks, lastCompleted, hasActiveTask, startTask, dismiss, recheck, syncTasks, initEvents, cleanup }
})
