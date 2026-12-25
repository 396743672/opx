<template>
  <!-- 启动加载遮罩 -->
  <div
    v-if="booting"
    class="fixed inset-0 z-[60] flex flex-col items-center justify-center bg-background text-foreground"
  >
    <div class="flex items-center justify-center w-14 h-14 rounded-2xl bg-primary/10 text-primary mb-5">
      <Icon icon="mdi:monitor" class="text-3xl" />
    </div>
    <div class="text-lg font-semibold tracking-tight mb-1">OPX</div>
    <div class="text-sm text-muted-foreground/60 mb-3">{{ $t('bootLoading') }}</div>
    <div class="boot-progress" role="progressbar" :aria-label="$t('bootLoading')">
      <span class="boot-progress-bar" />
    </div>
  </div>
  <MainLayout v-show="!booting" />
  <!-- Web 模式无 token：访问令牌输入页（D3），整页重载后走干净启动 -->
  <TokenGate v-if="needToken" />
  <CloseDialog
    v-if="showCloseDialog"
    :default-choice="defaultChoice"
    @choose="onChoose"
    @cancel="showCloseDialog = false"
  />
  <StopProgressDialog v-if="showStopProgress" />
  <ErrorDialog v-if="lifecycleStore.errorMessage" />
  <ConfirmDialog />
  <InstallProgressPanel v-if="!needToken && lockStore.unlocked && !booting" />
  <ToastHost />
</template>

<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { Icon } from '@iconify/vue'
import MainLayout from '@/layouts/MainLayout.vue'
import CloseDialog from '@/components/CloseDialog.vue'
import StopProgressDialog from '@/components/StopProgressDialog.vue'
import ErrorDialog from '@/components/ErrorDialog.vue'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import ToastHost from '@/components/ToastHost.vue'
import TokenGate from '@/components/TokenGate.vue'
import { useSettingsStore } from '@/stores/settings'
import { useSystemStore } from '@/stores/system'
import { appBooting } from '@/composables/appBooting'
import InstallProgressPanel from '@/modules/software-manager/components/InstallProgressPanel.vue'
import { useInstallStore } from '@/modules/software-manager/stores/install'
import { useLifecycleStore } from '@/modules/software-manager/stores/lifecycle'
import { useLockStore } from '@/stores/lock'
import { invoke } from '@/utils/ipc'
import { listen, type UnlistenFn } from '@/utils/transport'
import { getTransport } from '@/utils/transport'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { toast } from '@/composables/useToast'
import { dispatchDataRefresh } from '@/composables/useDataRefresh'
import { CloseWindowAction } from '@/models/settings'
import type { FullMachineCompleted } from '@/models/fullmachine'

const settingsStore = useSettingsStore()
const systemStore = useSystemStore()
const lifecycleStore = useLifecycleStore()
const installStore = useInstallStore()
const lockStore = useLockStore()
const router = useRouter()
const { t } = useI18n()

const showCloseDialog = ref(false)
const showStopProgress = ref(false)
/** 启动加载态：与图表 rAF 时钟共享，设置加载完成即解除（骨架首屏） */
const booting = appBooting

// Web 模式且未持有 token（D3）：展示令牌输入页；HTTP 通道 401 时同样唤起
const transport = getTransport()
const needToken = ref(!transport.isDesktop && !transport.authenticated)
const offUnauthorized = transport.onUnauthorized(() => {
  needToken.value = true
})
onUnmounted(offUnauthorized)

const defaultChoice = computed<'tray' | 'exit'>(() =>
  settingsStore.settings?.close_window_action === CloseWindowAction.Exit
    ? 'exit'
    : 'tray'
)

let unlistenClose: UnlistenFn | null = null
let unlistenStopComplete: UnlistenFn | null = null
let unlistenTrayStop: UnlistenFn | null = null
let unlistenAutoRestartGiveUp: UnlistenFn | null = null
let unlistenProcessExited: UnlistenFn | null = null
let unlistenResourceAlert: UnlistenFn | null = null
let unlistenUpdateAvailable: UnlistenFn | null = null
let unlistenFullmachineCompleted: UnlistenFn | null = null
let exitTimer: number | null = null

async function executeTray() {
  await invoke('hide_main_window')
}

async function executeExit() {
  // 先显示进度对话框，再触发后端停止流程。
  // stop-complete 监听在 App 挂载时已注册，确保不遗漏事件。
  showStopProgress.value = true
  await invoke('quit_app')
}

async function onCloseRequested() {
  const s = settingsStore.settings
  if (!s) {
    await executeTray()
    return
  }
  if (s.ask_on_close) {
    showCloseDialog.value = true
  } else {
    if (s.close_window_action === CloseWindowAction.Exit) {
      await executeExit()
    } else {
      await executeTray()
    }
  }
}

async function onChoose(choice: 'tray' | 'exit', remember: boolean) {
  showCloseDialog.value = false
  if (remember && settingsStore.settings) {
    settingsStore.settings.close_window_action =
      choice === 'exit' ? CloseWindowAction.Exit : CloseWindowAction.CloseToTray
    settingsStore.settings.ask_on_close = false
    await settingsStore.saveSettings()
  }
  if (choice === 'exit') {
    await executeExit()
  } else {
    await executeTray()
  }
}

// 安装任务的生命周期跨路由。页面只消费结果，不负责启停监听。
function syncInstalls() {
  if (!needToken.value && document.visibilityState === 'visible') installStore.syncTasks()
}
watch(() => router.currentRoute.value.fullPath, syncInstalls)
watch(() => installStore.lastCompleted, (payload) => {
  if (payload && payload.leftover_path && lockStore.unlocked && !needToken.value) {
    toast(t('upgradeLeftoverLeft', { path: payload.leftover_path }), 'err', 8000)
  }
}, { flush: 'sync' })

onMounted(async () => {
  if (!needToken.value) void installStore.initEvents()
  document.addEventListener('visibilitychange', syncInstalls)
  window.addEventListener('focus', syncInstalls)
  // 冷首采样（本机实测 WMI/PDH/DXGI 约 2.6s）与设置加载并行：
  // 此时 OPX 启动遮罩仍在主界面之上，用户先看到 OPX，数据同时在后台拉取。
  // 最短展示 900ms：冷采样快时也能看清「正在加载监控数据」与进度条，不会一闪而过
  const splashMin = new Promise<void>((resolve) => window.setTimeout(resolve, 900))
  let firstSample: Promise<void> | null = null
  if (!needToken.value) {
    firstSample = systemStore.fetchAll()
    systemStore.startPolling()
  }

  // 软件状态事件全局监听：不依赖具体页面挂载，避免切页期间事件丢失（状态刷新与错误弹窗）
  await lifecycleStore.initListener()

  // 锁屏：先于路由守卫就绪。已锁定则立即展示锁屏（无需等系统数据，跳过启动遮罩）
  await lockStore.init()
  if (lockStore.hasPassword && !lockStore.unlocked) {
    booting.value = false
    router.replace('/lock')
  }
  // 禁用右键菜单和 F12 等开发者工具快捷键
  document.addEventListener('contextmenu', (e) => e.preventDefault())
  document.addEventListener('keydown', (e) => {
    if (
      e.key === 'F12' ||
      (e.ctrlKey && e.shiftKey && ['I', 'J', 'C'].includes(e.key.toUpperCase())) ||
      (e.ctrlKey && e.key.toUpperCase() === 'U')
    ) {
      e.preventDefault()
    }
  })

  // 超时兜底：设置加载异常时强制解除，避免永久白屏（正常路径由下面的首帧数据等待控制）
  const bootTimeout = window.setTimeout(() => {
    booting.value = false
  }, 6000)

  await settingsStore.loadSettings()
  // 遮罩等首帧系统数据（最多再等 3s）：用户看到 OPX 的同时数据已在后台加载，
  // 撤掉遮罩时首页直接显示实数，而不是长时间停在空骨架。
  if (firstSample) {
    await Promise.race([
      firstSample,
      new Promise<void>((resolve) => window.setTimeout(resolve, 3000)),
    ])
  }
  await splashMin
  booting.value = false
  // 首启引导（安装引导设计 §5）：新装（first_run_done=false）强制进入 /setup；
  // 存量安装该字段为 null（升级豁免）。watch 持续兜底，防止引导前手动改路由绕过。
  if (settingsStore.settings?.first_run_done === false) {
    router.replace('/setup')
  }
  watch(
    () => settingsStore.settings?.first_run_done,
    (v) => {
      if (v === false && router.currentRoute.value.path !== '/setup') {
        router.replace('/setup')
      }
    },
  )
  unlistenClose = await listen('close-requested', () => {
    onCloseRequested()
  })
  unlistenStopComplete = await listen('stop-complete', () => {
    if (exitTimer) clearTimeout(exitTimer)
    exitTimer = window.setTimeout(() => {
      invoke('exit_app')
    }, 600)
  })

  // 托盘菜单点击「运行中软件」→ 停止该软件（复用现有 stop_software 命令）
  unlistenTrayStop = await listen<string>('tray-software-stop', (e) => {
    const installedId = e.payload
    if (installedId) {
      invoke('stop_software', { installedId }).catch(() => {
        // 停止失败时以后端 emit 的 software-status-changed Error 事件为准，此处静默
      })
    }
  })

  unlistenAutoRestartGiveUp = await listen<{ name: string }>('auto-restart-giveup', (e) => {
    toast(t('autoRestartGiveUp', { name: e.payload?.name ?? '' }), 'err')
  })

  // SpringBoot / Node 进程被外部结束（未开自动重启）：toast 提示（软件实例走全局错误弹窗）
  unlistenProcessExited = await listen<{ name: string }>('process-exited', (e) => {
    toast(t('processStopped', { name: e.payload?.name ?? '' }), 'err')
  })

  // 资源采样超阈值：toast 提示
  unlistenResourceAlert = await listen<{ kind: string; name: string; metric: string; value: number; threshold: number }>(
    'resource-alert',
    (e) => {
      const p = e.payload
      if (!p) return
      toast(
        t('resourceAlert', {
          // 系统级告警后端不带名称（审计文案另算），按 kind 本地化
          name: p.kind === 'system' ? t('systemOverall') : p.name,
          metric: p.metric === 'cpu' ? 'CPU' : t('memory'),
          value: p.value,
          threshold: p.threshold,
        }),
        'err',
      )
    },
  )

  // 启动自动检查到可用更新：toast 提示（手动「立即更新」在关于页进行）
  unlistenUpdateAvailable = await listen<{ version: string | null; portable?: boolean }>(
    'update-available',
    (e) => {
      const v = e.payload?.version
      if (!v) return
      // 便携版应用内更新不可用（详见关于页引导），换文案避免误导
      toast(
        e.payload?.portable
          ? t('updateAvailablePortable', { version: v })
          : t('updateAvailable', { version: v }),
        'info',
      )
    },
  )

  // 整机还原成功后跨模块刷新：宿主比所有数据页面活得久，这里只发一个信号，
  // 由各页面自己决定重读哪些数据（页面可能尚未挂载，挂载时本就会重读）。
  // operation 与 status 是两个独立事实，各自判断：快照创建成功、还原失败都不刷新。
  unlistenFullmachineCompleted = await listen<FullMachineCompleted>('fullmachine-completed', (e) => {
    const p = e.payload
    if (!p) return
    if (p.operation !== 'Restore') return
    if (p.status !== 'Succeeded') return
    // 发起还原的窗口由命令返回路径负责重读；其他已打开的窗口也要丢弃旧设置。
    if (!settingsStore.restoring) void settingsStore.reloadAfterRestore()
    dispatchDataRefresh()
  })

  window.clearTimeout(bootTimeout)
})

onUnmounted(() => {
  document.removeEventListener('visibilitychange', syncInstalls)
  window.removeEventListener('focus', syncInstalls)
  installStore.cleanup()
  systemStore.stopPolling()
  unlistenClose?.()
  unlistenStopComplete?.()
  unlistenTrayStop?.()
  unlistenAutoRestartGiveUp?.()
  unlistenProcessExited?.()
  unlistenResourceAlert?.()
  unlistenUpdateAvailable?.()
  unlistenFullmachineCompleted?.()
  if (exitTimer) clearTimeout(exitTimer)
})
</script>

<style scoped>
/* 启动遮罩：冷采样期间显示不确定进度条，数据到达后随遮罩一起消失 */
.boot-progress {
  width: 176px;
  height: 6px;
  border-radius: 999px;
  background: color-mix(in oklch, var(--color-muted) 70%, var(--color-border));
  overflow: hidden;
}
.boot-progress-bar {
  display: block;
  width: 40%;
  height: 100%;
  border-radius: inherit;
  background: var(--color-primary);
  animation: boot-progress 1.1s ease-in-out infinite;
}
@keyframes boot-progress {
  0% { transform: translateX(-100%); }
  100% { transform: translateX(350%); }
}
@media (prefers-reduced-motion: reduce) {
  .boot-progress-bar { width: 100%; animation: none; opacity: 0.6; }
}
</style>
