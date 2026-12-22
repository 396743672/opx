<template>
  <div class="animate-fade-in">
    <PageHeader
      icon="mdi:leaf"
      :title="$t('springBoot')"
      :subtitle="$t('applicationList')"
    >
      <template #actions>
        <button class="btn" @click="refreshAll" :disabled="store.loading">
          <Icon
            :icon="store.loading ? 'mdi:loading' : 'mdi:refresh'"
            :class="{ spinning: store.loading }"
          />
          {{ $t('refresh') }}
        </button>
        <button class="btn primary" @click="openAddDialog">
          <Icon icon="mdi:plus" /> {{ $t('addApplication') }}
        </button>
        <button class="btn" @click="showGroupManager = true">
          <Icon icon="mdi:cog" /> {{ $t('groupConfig') }}
        </button>
        <button class="btn" @click="showGlobalEnv = true">
          <Icon icon="mdi:earth" /> {{ $t('globalEnvVars') }}
        </button>
        <button v-if="isDesktop" class="btn" @click="onExport">
          <Icon icon="mdi:export-variant" /> {{ $t('exportConfig') }}
        </button>
        <button v-if="isDesktop" class="btn" @click="onImport">
          <Icon icon="mdi:import" /> {{ $t('importConfig') }}
        </button>
      </template>
    </PageHeader>

    <!-- Group tabs -->
    <div v-if="store.groups.length > 0" class="flex gap-2 mb-4 flex-wrap">
      <button
        class="tab-btn"
        :class="{ active: activeGroup === null }"
        @click="activeGroup = null"
      >{{ $t('all') }}</button>
      <button
        v-for="g in store.groups"
        :key="g.id"
        class="tab-btn"
        :class="{ active: activeGroup === g.name }"
        @click="activeGroup = g.name"
      >{{ g.name }}</button>
      <button
        v-if="activeGroup && groupApps.length > 0"
        class="btn primary"
        :disabled="startingGroup"
        @click="startGroup"
      >
        <Icon :icon="startingGroup ? 'mdi:loading' : 'mdi:play'" :class="{ spinning: startingGroup }" />
        {{ $t('startAll') }}
      </button>
      <button
        v-if="activeGroup && groupApps.some(a => a.status === AppStatus.Running)"
        class="btn"
        :disabled="stoppingGroup"
        @click="stopGroup"
      >
        <Icon :icon="stoppingGroup ? 'mdi:loading' : 'mdi:stop'" :class="{ spinning: stoppingGroup }" />
        {{ $t('stopAll') }}
      </button>
    </div>

    <!-- Loading state -->
    <div v-if="store.loading && store.apps.length === 0" class="py-8">
      <EmptyState icon="mdi:loading" :title="$t('loading')" />
    </div>

    <!-- Empty state -->
    <div v-else-if="filteredApps.length === 0">
      <EmptyState
        icon="mdi:leaf"
        :title="$t('noApplications')"
        :description="$t('noApplicationsDesc')"
      >
        <template #action>
          <button class="btn primary" @click="openAddDialog">
            <Icon icon="mdi:plus" /> {{ $t('addApplication') }}
          </button>
        </template>
      </EmptyState>
    </div>

    <!-- App grid -->
    <div v-else class="grid grid-cols-1 md:grid-cols-2 gap-4">
      <AppCard
        v-for="app in filteredApps"
        :key="app.id"
        :app="app"
        @start="id => handleAction('start', id)"
        @stop="id => handleAction('stop', id)"
        @restart="id => handleAction('restart', id)"
        @config="handleConfig"
        @replace="handleReplace"
        @replaceRestart="handleReplaceRestart"
        @monitor="handleMonitor"
        @logs="handleLogs"
        @delete="handleDelete"
      />
    </div>

    <!-- Dialogs -->
    <AppFormDialog
      v-if="showFormDialog"
      :app="editingApp"
      @saved="onFormSaved"
      @cancel="closeFormDialog"
    />
    <JvmMetricsDialog
      v-if="showJvmDialog"
      :app-id="monitoringAppId"
      :app-name="monitoringAppName"
      @close="closeJvmDialog"
    />
    <LogViewer
      v-if="showLogViewer"
      :app-id="logViewingAppId"
      :app-name="logViewingAppName"
      :log-path="logViewingAppLogPath"
      @close="closeLogViewer"
    />
    <GroupManager
      v-if="showGroupManager"
      :groups="store.groups"
      @close="closeGroupManager"
    />
    <GlobalEnvDialog
      v-if="showGlobalEnv"
      @close="showGlobalEnv = false"
    />

    <!-- Delete confirm -->
    <Teleport to="body">
      <div v-if="deleteTarget" class="overlay" @click.self="deleteTarget = null">
        <div class="confirm-box">
          <div class="confirm-title"><Icon icon="mdi:alert-circle-outline" /> {{ $t('confirmDelete') }}</div>
          <p class="confirm-msg">{{ $t('confirmDeleteMsg') }}「{{ deleteTarget.name }}」？</p>
          <div class="confirm-actions">
            <button class="btn" @click="deleteTarget = null">{{ $t('cancel') }}</button>
            <button class="btn danger" @click="doDelete">{{ $t('delete') }}</button>
          </div>
        </div>
      </div>
    </Teleport>

    <!-- Export group picker -->
    <Teleport to="body">
      <div v-if="showExportDialog" class="overlay" @click.self="showExportDialog = false">
        <div class="confirm-box">
          <div class="confirm-title"><Icon icon="mdi:export-variant" /> 选择导出分组</div>
          <p class="confirm-msg">勾选要导出的分组，不选则导出全部。</p>
          <div class="space-y-1 mb-4">
            <label v-for="g in store.groups" :key="g.id" class="flex items-center gap-2 text-sm cursor-pointer px-2 py-1 rounded hover:bg-muted">
              <input type="checkbox" :value="g.name" v-model="exportGroups" class="accent-primary" />
              {{ g.name }}
            </label>
          </div>
          <div class="confirm-actions">
            <button class="btn" @click="showExportDialog = false">{{ $t('cancel') }}</button>
            <button class="btn primary" @click="doExport">{{ $t('exportConfig') }}</button>
          </div>
        </div>
      </div>
    </Teleport>

    <!-- Progress overlay -->
    <Teleport to="body">
      <div v-if="progress" class="overlay" style="z-index:80">
        <div class="confirm-box">
          <div class="confirm-title">
            <Icon icon="mdi:loading" class="spinning" />
            {{ progress }}
          </div>
        </div>
      </div>
    </Teleport>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import { onDataRefresh } from '@/composables/useDataRefresh'
import { Icon } from '@iconify/vue'
import { invoke } from '@/utils/ipc'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@/utils/transport'
import { open, save } from '@tauri-apps/plugin-dialog'
import { isDesktop } from '@/utils/transport'
import { toast } from '@/composables/useToast'
import { translateError } from '@/utils/i18nError'
import PageHeader from '@/components/PageHeader.vue'
import EmptyState from '@/components/EmptyState.vue'
import AppCard from '../components/AppCard.vue'
import AppFormDialog from '../components/AppFormDialog.vue'
import JvmMetricsDialog from '../components/JvmMetricsDialog.vue'
import LogViewer from '../components/LogViewer.vue'
import GroupManager from '../components/GroupManager.vue'
import GlobalEnvDialog from '../components/GlobalEnvDialog.vue'
import { useSpringBootStore } from '../stores/springboot'
import type { SpringBootApp } from '@/models/springboot'
import { AppStatus } from '@/models/springboot'

const { t, te } = useI18n()

const store = useSpringBootStore()
const activeGroup = ref<string | null>(null)

// Form dialog
const showFormDialog = ref(false)
const editingApp = ref<SpringBootApp | null>(null)

// Monitor dialog
const showJvmDialog = ref(false)
const monitoringAppId = ref('')
const monitoringAppName = ref('')

// Log viewer
const showLogViewer = ref(false)
const logViewingAppId = ref('')
const logViewingAppName = ref('')
const logViewingAppLogPath = ref('')

// Group manager
const showGroupManager = ref(false)

// Global env dialog
const showGlobalEnv = ref(false)

// Export
const showExportDialog = ref(false)
const exportGroups = ref<string[]>([])
const progress = ref('')

async function onExport() {
  if (store.groups.length > 0) {
    exportGroups.value = []
    showExportDialog.value = true
    return
  }
  await doExport()
}

interface ExportSummary { apps: number; files: number; warnings: string[] }
interface ImportSummary { apps: number; warnings: string[] }

async function doExport() {
  showExportDialog.value = false
  // 导出走桌面端「另存为」对话框：Web 模式没有插件，直接调会抛 JS 异常
  if (!isDesktop) {
    toast(t('webDesktopOnlyHint'), 'err')
    return
  }
  try {
    const filePath = await save({ filters: [{ name: 'OPX Export', extensions: ['zip'] }], defaultPath: 'opx-springboot-export.zip' })
    if (!filePath) return
    progress.value = t('exportProgressPreparing')
    const r = await invoke<ExportSummary>('export_springboot_config', {
      filePath,
      groupNames: exportGroups.value.length > 0 ? exportGroups.value : null,
    })
    toast(t('exportSuccess'), 'ok')
    if (r.warnings?.length) toast(r.warnings.join('\n'), 'info')
  } catch (e) {
    toast(t('exportFailed', { msg: translateError(String(e), t, te) }), 'err')
  } finally {
    progress.value = ''
  }
}

async function onImport() {
  if (!confirm(t('importConfigConfirm'))) return
  try {
    const filePath = await open({ filters: [{ name: 'OPX Export', extensions: ['zip'] }], multiple: false })
    if (!filePath) return
    progress.value = t('importProgressPreparing')
    const r = await invoke<ImportSummary>('import_springboot_config', { filePath })
    toast(t('importSuccess'), 'ok')
    if (r.warnings?.length) toast(r.warnings.join('\n'), 'info')
    await refreshAll().catch(() => {})
  } catch (e) {
    toast(t('importFailed', { msg: translateError(String(e), t, te) }), 'err')
  } finally {
    progress.value = ''
  }
}

// 一键启动分组
const startingGroup = ref(false)
const stoppingGroup = ref(false)
const groupApps = computed(() => {
  if (!activeGroup.value) return []
  return store.apps
    .filter(a => a.group === activeGroup.value)
    .sort((a, b) => a.startup_order - b.startup_order)
})
async function startGroup() {
  if (startingGroup.value) return
  startingGroup.value = true
  try {
    for (const app of groupApps.value) {
      if (app.status === AppStatus.Running) continue
      await store.startApp(app.id)
      await new Promise(r => setTimeout(r, 1000))
    }
  } finally {
    startingGroup.value = false
    store.fetchApps()
  }
}
async function stopGroup() {
  if (stoppingGroup.value) return
  stoppingGroup.value = true
  const warnings: string[] = []
  try {
    // 逆序停止：先停 order 大的
    const sorted = [...groupApps.value].sort((a, b) => b.startup_order - a.startup_order)
    for (const app of sorted) {
      if (app.status !== AppStatus.Running) continue
      // 单个应用失败不能中断整组：记下后继续停剩下的
      try {
        const outcome = await store.stopApp(app.id)
        if (outcome.message) warnings.push(outcome.message)
      } catch (e) {
        warnings.push(`${app.name}: ${String(e)}`)
      }
    }
  } finally {
    stoppingGroup.value = false
    store.fetchApps()
  }
  if (warnings.length) toast(warnings.join('\n'), 'info')
}

// Delete confirm
const deleteTarget = ref<SpringBootApp | null>(null)

// Event listener cleanup
let unlisten: UnlistenFn | null = null
let unlistenExport: UnlistenFn | null = null
let unlistenImport: UnlistenFn | null = null

const filteredApps = computed(() => {
  if (activeGroup.value === null) return store.apps
  return store.apps.filter(a => a.group === activeGroup.value)
})

async function refreshAll() {
  await Promise.all([store.fetchApps(), store.fetchGroups()])
}

function openAddDialog() {
  editingApp.value = null
  showFormDialog.value = true
}

function closeFormDialog() {
  showFormDialog.value = false
  editingApp.value = null
}

function onFormSaved() {
  showFormDialog.value = false
  editingApp.value = null
  store.fetchApps()
}

function closeJvmDialog() {
  showJvmDialog.value = false
  monitoringAppId.value = ''
  monitoringAppName.value = ''
}

function closeLogViewer() {
  showLogViewer.value = false
  logViewingAppId.value = ''
  logViewingAppName.value = ''
  logViewingAppLogPath.value = ''
}

function closeGroupManager() {
  showGroupManager.value = false
  store.fetchGroups()
}

async function handleAction(action: 'start' | 'stop' | 'restart', id: string) {
  try {
    if (action === 'start') {
      await store.startApp(id)
    } else {
      // 停止/重启：强制终止不算失败，应用确实停了，只是没执行 shutdown hook
      const outcome = action === 'stop' ? await store.stopApp(id) : await store.restartApp(id)
      if (outcome.message) toast(outcome.message, 'info')
    }
  } catch (e) {
    // 启动/停止失败（如前置依赖未运行）必须提示，否则用户以为点了没反应
    toast(String(e), 'err')
  } finally {
    store.fetchApps()
  }
}

function handleConfig(id: string) {
  const app = store.apps.find(a => a.id === id)
  if (app) {
    editingApp.value = app
    showFormDialog.value = true
  }
}

async function handleReplace(id: string) {
  if (!isDesktop) {
    toast(t('webDesktopOnlyHint'), 'err')
    return
  }
  const selected = await open({
    multiple: false,
    filters: [{ name: 'JAR', extensions: ['jar'] }],
  })
  if (selected && typeof selected === 'string') {
    await store.replaceJar(id, selected)
    await store.fetchApps()
  }
}

async function handleReplaceRestart(id: string) {
  if (!isDesktop) {
    toast(t('webDesktopOnlyHint'), 'err')
    return
  }
  const selected = await open({
    multiple: false,
    filters: [{ name: 'JAR', extensions: ['jar'] }],
  })
  if (selected && typeof selected === 'string') {
    try {
      await store.replaceJarAndRestart(id, selected)
      toast(t('replaceRestartSuccess'), 'ok')
    } catch (e) {
      toast(String(e), 'err')
    }
    await store.fetchApps()
  }
}

function handleMonitor(id: string) {
  const app = store.apps.find(a => a.id === id)
  if (app) {
    monitoringAppId.value = id
    monitoringAppName.value = app.name
    showJvmDialog.value = true
  }
}

function handleDelete(id: string) {
  const app = store.apps.find(a => a.id === id)
  if (app) deleteTarget.value = app
}

async function doDelete() {
  if (!deleteTarget.value) return
  await store.deleteApp(deleteTarget.value.id)
  deleteTarget.value = null
  store.fetchApps()
}

function handleLogs(id: string) {
  const app = store.apps.find(a => a.id === id)
  if (app) {
    logViewingAppId.value = id
    logViewingAppName.value = app.name
    logViewingAppLogPath.value = app.log_path
    showLogViewer.value = true
  }
}

// 整机还原后 apps/data 被整体替换：重读应用、分组、JDK 与依赖候选。
// Promise.all 同步发起全部请求，单个失败不会阻止其他请求发出。
onDataRefresh(async () => {
  await Promise.all([
    store.fetchApps(),
    store.fetchGroups(),
    store.fetchJdkList(),
    store.fetchDependencyCandidates(),
  ])
})

onMounted(async () => {
  await Promise.all([
    store.fetchApps(),
    store.fetchGroups(),
    store.fetchJdkList(),
    store.fetchDependencyCandidates(),
  ])

  unlisten = await listen('springboot-status-changed', () => {
    store.fetchApps()
  })

  // 导出/导入进度：后端逐应用推送 export-progress，导入推送 import-progress
  unlistenExport = await listen<{ current?: number; total?: number; name?: string; done?: boolean }>(
    'export-progress',
    (e) => {
      const p = e.payload
      if (p.done || !p.total) return
      progress.value = t('exportProgress', { cur: p.current ?? 0, total: p.total, name: p.name ?? '' })
    },
  )
  unlistenImport = await listen<{ phase?: string; done?: boolean }>('import-progress', (e) => {
    const p = e.payload
    if (p.done) return
    if (p.phase === 'extracting') progress.value = t('importExtracting')
    else if (p.phase === 'config') progress.value = t('importApplying')
  })
})

onBeforeUnmount(() => {
  unlisten?.()
  unlistenExport?.()
  unlistenImport?.()
})
</script>

<style scoped>
.overlay {
  position: fixed; inset: 0; z-index: 50;
  display: flex; align-items: center; justify-content: center;
  background: oklch(0 0 0 / 0.5); backdrop-filter: blur(4px);
}
.confirm-box {
  width: 380px; padding: 24px;
  border-radius: 10px; border: 1px solid var(--color-border);
  background: var(--color-card); box-shadow: 0 8px 24px oklch(0 0 0 / 0.45);
}
.confirm-title {
  font-size: 15px; font-weight: 600; display: flex; align-items: center; gap: 8px; margin-bottom: 12px;
}
.confirm-title svg { color: var(--color-destructive); }
.confirm-msg { font-size: 13px; color: var(--color-muted-foreground); margin-bottom: 20px; }
.confirm-actions { display: flex; justify-content: flex-end; gap: 8px; }
</style>
