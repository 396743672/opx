import { defineStore } from 'pinia'
import { ref, computed, watch } from 'vue'
import type { AppSettings, ThemeMode, Language } from '@/models/settings'
import { invoke } from '@/utils/ipc'
import { i18n } from '@/utils/i18n'

export const useSettingsStore = defineStore('settings', () => {
  const settings = ref<AppSettings | null>(null)

  const systemPrefersDark = ref(
    typeof window !== 'undefined' &&
      window.matchMedia('(prefers-color-scheme: dark)').matches
  )

  if (typeof window !== 'undefined') {
    const mql = window.matchMedia('(prefers-color-scheme: dark)')
    mql.addEventListener('change', (e) => {
      systemPrefersDark.value = e.matches
    })
  }

  const theme = computed<ThemeMode>(
    () => (settings.value?.theme as ThemeMode) ?? 'auto'
  )
  const language = computed<Language>(() => settings.value?.language ?? 'zh-CN')

  const isDark = computed(
    () =>
      theme.value === 'dark' ||
      (theme.value === 'auto' && systemPrefersDark.value)
  )
  const sidebarCollapsed = computed(() => settings.value?.sidebar_collapsed ?? false)

  function applyTheme() {
    const isDark = theme.value === 'dark' ||
      (theme.value === 'auto' && systemPrefersDark.value)
    const isWarm = theme.value === 'warm'
    document.documentElement.classList.toggle('dark', isDark)
    document.documentElement.classList.toggle('warm', isWarm)
  }

  function applyLanguage() {
    const lang = language.value
    if (i18n.global.locale.value !== lang) {
      i18n.global.locale.value = lang
    }
    // 同步到 localStorage，下次启动时 i18n.ts 直接读取，避免启动遮罩显示错误语言
    try {
      localStorage.setItem('opx_language', lang)
    } catch {
      // localStorage 不可用时静默
    }
  }

  watch(isDark, applyTheme, { immediate: true })

  async function loadSettings() {
    settings.value = await invoke('get_settings')
    applyTheme()
    applyLanguage()
  }

  // 还原期间禁止把旧的整份设置写回。先等已发出的保存完成，再允许后端替换文件。
  const restoring = ref(false)
  const pendingSaves = new Set<Promise<unknown>>()

  async function beginRestore() {
    restoring.value = true
    await Promise.allSettled([...pendingSaves])
  }

  function endRestore() {
    restoring.value = false
  }

  async function reloadAfterRestore() {
    // 重读失败也不能保留旧对象，否则下一次切主题会覆盖已恢复的配置。
    settings.value = null
    await loadSettings()
  }

  async function saveSettings() {
    if (!settings.value || restoring.value) return
    const request = invoke('save_settings', { settings: settings.value })
    pendingSaves.add(request)
    try {
      await request
    } finally {
      pendingSaves.delete(request)
    }
  }

  async function setTheme(mode: ThemeMode) {
    if (!settings.value || restoring.value) return
    settings.value.theme = mode
    applyTheme()
    await saveSettings()
  }

  async function setSidebarCollapsed(v: boolean) {
    if (!settings.value || restoring.value) return
    settings.value.sidebar_collapsed = v
    await saveSettings()
  }

  async function setLanguage(lang: Language) {
    if (!settings.value || restoring.value) return
    settings.value.language = lang
    applyLanguage()
    await saveSettings()
    // 托盘菜单文案跟随语言，通知后端重建（托盘未初始化时忽略）
    try {
      await invoke('refresh_tray_menu')
    } catch {
      /* 非桌面包或无托盘环境 */
    }
  }

  return {
    settings,
    theme,
    language,
    isDark,
    sidebarCollapsed,
    systemPrefersDark,
    restoring,
    beginRestore,
    endRestore,
    reloadAfterRestore,
    loadSettings,
    saveSettings,
    setTheme,
    setSidebarCollapsed,
    setLanguage,
  }
})
