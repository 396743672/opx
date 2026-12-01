<template>
  <Teleport to="body">
    <div class="repair-overlay" @click.self="close">
      <section ref="dialog" class="repair-dialog" role="dialog" aria-modal="true" aria-labelledby="repair-title" tabindex="-1">
        <header class="repair-head">
          <div>
            <h2 id="repair-title"><Icon icon="mdi:hammer-wrench" /> {{ t('installationRepair') }}</h2>
            <p>{{ t('installationRepairDesc') }}</p>
          </div>
          <button class="btn icon-close" :aria-label="t('close')" :disabled="applying" @click="close"><Icon icon="mdi:close" /></button>
        </header>
        <div class="repair-toolbar">
          <div v-if="report" class="scan-summary">
            <span>{{ t('installationRepairSummary', { total: report.items.length, count: repairableCount }) }}</span>
            <code class="root-path">{{ report.root_path }}</code>
          </div>
          <span v-else>{{ t('installationRepairScanHint') }}</span>
          <button class="btn" :disabled="scanning || applying" @click="scan">
            <Icon :icon="scanning ? 'mdi:loading' : 'mdi:refresh'" :class="{ spin: scanning }" />
            {{ scanning ? t('installationRepairScanning') : t('installationRepairRescan') }}
          </button>
        </div>
        <div class="repair-body" :aria-busy="scanning || applying">
          <div v-if="error" class="notice error" role="alert"><Icon icon="mdi:alert-circle-outline" /><span>{{ error }}</span></div>
          <div v-if="result" class="notice success" role="status">
            <Icon icon="mdi:check-circle" />
            <div>{{ t('installationRepairSuccess', { count: result.repaired_count }) }}<p>{{ t('installationRepairBackup') }}</p><code>{{ result.backup_path }}</code></div>
          </div>
          <div v-if="scanning" class="scan-loading" role="status"><Icon icon="mdi:loading" class="spin" />{{ t('installationRepairScanning') }}</div>
          <template v-else-if="report">
            <div v-if="report.warnings.length" class="notice warning">
              <Icon icon="mdi:information-outline" />
              <ul><li v-for="warning in report.warnings" :key="warning">{{ warning }}</li></ul>
            </div>
            <p v-if="report.items.length === 0" class="empty">{{ t('installationRepairEmpty') }}</p>
            <div v-if="repairableCount > 0" class="selection-row">
              <label><input type="checkbox" :checked="allSelected" :disabled="applying" @change="toggleAll" />{{ t('installationRepairSelectAll') }}</label>
              <span>{{ t('installationRepairSelected', { count: selected.length }) }}</span>
            </div>
            <article v-for="item in report.items" :key="item.id" class="repair-item" :class="{ selected: selected.includes(item.id) }">
              <div class="item-heading">
                <label v-if="item.repairable" class="item-label">
                  <input v-model="selected" type="checkbox" :value="item.id" :disabled="applying" />
                  <strong>{{ item.name }}</strong><span class="version">{{ item.version }}</span>
                </label>
                <div v-else class="item-label"><Icon :icon="item.problems.length ? 'mdi:alert-circle-outline' : 'mdi:check-circle'" :class="item.problems.length ? 'warning-text' : 'success-text'" /><strong>{{ item.name }}</strong><span class="version">{{ item.version }}</span></div>
                <span class="item-status" :class="item.repairable ? 'repair-text' : item.problems.length ? 'warning-text' : 'success-text'">{{ item.repairable ? t('installationRepairAvailable') : item.problems.length ? t('installationRepairManual') : t('installationRepairHealthy') }}</span>
              </div>
              <dl class="paths">
                <template v-if="item.current_path"><dt>{{ t('installationRepairRecordedPath') }}</dt><dd><code>{{ item.current_path }}</code></dd></template>
                <template v-if="item.detected_path"><dt>{{ t('installationRepairDetectedPath') }}</dt><dd><code>{{ item.detected_path }}</code></dd></template>
              </dl>
              <p v-if="item.java_version" class="java-version"><Icon icon="mdi:language-java" /><code>{{ item.java_version }}</code></p>
              <ul v-if="item.problems.length" class="problem-list"><li v-for="problem in item.problems" :key="problem">{{ problem }}</li></ul>
              <ul v-if="item.changes.length" class="change-list"><li v-for="change in item.changes" :key="change"><Icon icon="mdi:check" />{{ change }}</li></ul>
            </article>
          </template>
        </div>
        <footer class="repair-footer">
          <p>{{ applying ? t('installationRepairApplying') : t('installationRepairPreserveHint') }}</p>
          <div class="footer-actions">
            <button class="btn" :disabled="applying" @click="close">{{ t('close') }}</button>
            <button class="btn primary" :disabled="scanning || applying || selected.length === 0" @click="apply">
              <Icon :icon="applying ? 'mdi:loading' : 'mdi:hammer-wrench'" :class="{ spin: applying }" />
              {{ t('installationRepairApply', { count: selected.length }) }}
            </button>
          </div>
        </footer>
      </section>
    </div>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/utils/ipc'
import type { InstallationRepairReport, InstallationRepairResult } from '@/models/software'

const emit = defineEmits<{ close: []; repaired: [] }>()
const { t } = useI18n()
const dialog = ref<HTMLElement | null>(null)
const report = ref<InstallationRepairReport | null>(null)
const result = ref<InstallationRepairResult | null>(null)
const selected = ref<string[]>([])
const scanning = ref(false)
const applying = ref(false)
const error = ref('')
const repairableCount = computed(() => report.value?.items.filter(i => i.repairable).length ?? 0)
const allSelected = computed(() => repairableCount.value > 0 && selected.value.length === repairableCount.value)
let previousFocus: HTMLElement | null = null

function close() { if (!applying.value) emit('close') }
function toggleAll() { selected.value = allSelected.value ? [] : report.value?.items.filter(i => i.repairable).map(i => i.id) ?? [] }
async function scan() {
  scanning.value = true
  error.value = ''
  result.value = null
  selected.value = []
  try {
    report.value = await invoke<InstallationRepairReport>('scan_installation_repair')
    selected.value = report.value.items.filter(i => i.repairable).map(i => i.id)
  } catch (e) { error.value = String(e) }
  finally { scanning.value = false }
}
async function apply() {
  applying.value = true
  error.value = ''
  try {
    result.value = await invoke<InstallationRepairResult>('apply_installation_repair', { itemIds: [...selected.value] })
    report.value = result.value.report
    selected.value = []
    emit('repaired')
  } catch (e) {
    error.value = String(e)
    selected.value = []
    emit('repaired') // 失败后也刷新列表，确保回滚或外部变更的状态及时展示。
  } finally { applying.value = false }
}
function onKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close() }
  if (e.key !== 'Tab' || !dialog.value) return
  const focusable = [...dialog.value.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), [tabindex="0"]')]
  const first = focusable[0], last = focusable[focusable.length - 1]
  if (!first) { e.preventDefault(); dialog.value.focus(); return }
  if (e.shiftKey && (document.activeElement === first || document.activeElement === dialog.value)) { e.preventDefault(); last?.focus() }
  else if (!e.shiftKey && (document.activeElement === last || document.activeElement === dialog.value)) { e.preventDefault(); first.focus() }
}
onMounted(async () => {
  previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null
  document.addEventListener('keydown', onKeydown)
  await nextTick()
  dialog.value?.focus()
  await scan()
})
onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKeydown)
  previousFocus?.focus()
})
</script>

<style scoped>
.repair-overlay { position: fixed; inset: 0; z-index: 60; display: flex; align-items: center; justify-content: center; padding: 16px; background: oklch(0 0 0 / .45); backdrop-filter: blur(4px); }
.repair-dialog { display: flex; flex-direction: column; width: min(880px, 100%); max-height: min(90vh, 900px); overflow: hidden; outline: none; border: 1px solid var(--color-border); border-radius: var(--radius-xl); background: var(--color-card); color: var(--color-foreground); box-shadow: var(--shadow-popover); }
.repair-head { padding: 20px 24px 16px; display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; }
h2 { display: flex; align-items: center; gap: 8px; font-size: 18px; font-weight: 600; }
.repair-head p { margin-top: 6px; font-size: 13px; color: var(--color-muted-foreground); line-height: 1.6; }
.icon-close { flex: 0 0 36px; width: 36px; height: 36px; padding: 0; justify-content: center; }
.repair-toolbar { display: flex; justify-content: space-between; align-items: center; gap: 16px; padding: 14px 24px; background: var(--color-muted); border-block: 1px solid var(--color-border); font-size: 13px; }
.scan-summary { min-width: 0; display: flex; flex-direction: column; gap: 4px; }
.root-path { color: var(--color-muted-foreground); overflow-wrap: anywhere; }
.repair-body { overflow-y: auto; padding: 16px 24px; min-height: 140px; }
.notice { display: flex; align-items: flex-start; gap: 10px; padding: 12px 14px; margin-bottom: 14px; border-radius: var(--radius-md); font-size: 13px; line-height: 1.6; overflow-wrap: anywhere; }
.notice > div { min-width: 0; max-width: 100%; }
.notice code { white-space: normal; word-break: break-all; }
.notice > :first-child { flex-shrink: 0; margin-top: 3px; }
.notice ul { list-style: disc; padding-left: 16px; }
.notice p { margin-top: 4px; }
.notice.error { color: var(--color-destructive); background: color-mix(in oklab, var(--color-destructive) 8%, transparent); }
.notice.success { color: var(--color-success); background: color-mix(in oklab, var(--color-success) 8%, transparent); }
.notice.warning { color: var(--color-foreground); background: color-mix(in oklab, var(--color-warning) 10%, transparent); }
.scan-loading, .empty { display: flex; align-items: center; justify-content: center; gap: 10px; padding: 32px; color: var(--color-muted-foreground); font-size: 14px; }
.selection-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 12px; color: var(--color-muted-foreground); font-size: 12px; }
.selection-row label, .item-label { display: flex; align-items: center; gap: 10px; }
label, input { cursor: pointer; }
input[type="checkbox"] { width: 16px; height: 16px; accent-color: var(--color-primary); flex-shrink: 0; }
.repair-item { border: 1px solid var(--color-border); border-radius: var(--radius-lg); padding: 14px 16px; margin-bottom: 10px; }
.repair-item.selected { border-color: color-mix(in oklab, var(--color-primary) 45%, var(--color-border)); background: color-mix(in oklab, var(--color-primary) 3%, var(--color-card)); }
.item-heading { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 10px; font-size: 14px; }
.version { font-family: var(--font-mono); font-size: 12px; color: var(--color-muted-foreground); overflow-wrap: anywhere; }
.item-status { font-size: 12px; white-space: nowrap; }
.repair-text { color: var(--color-primary); }
.warning-text { color: var(--color-warning); }
.success-text { color: var(--color-success); }
.paths { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 5px 12px; font-size: 12px; line-height: 1.5; }
dt { color: var(--color-muted-foreground); }
dd { overflow-wrap: anywhere; }
code { font-family: var(--font-mono); font-size: 12px; overflow-wrap: anywhere; }
.java-version { display: flex; align-items: flex-start; gap: 8px; margin-top: 8px; color: var(--color-muted-foreground); }
.problem-list { list-style: disc; padding-left: 18px; margin-top: 10px; color: var(--color-muted-foreground); font-size: 12px; line-height: 1.7; overflow-wrap: anywhere; }
.change-list { margin-top: 10px; color: var(--color-primary); font-size: 12px; line-height: 1.7; overflow-wrap: anywhere; }
.change-list li { display: flex; align-items: flex-start; gap: 7px; }
.change-list svg { flex-shrink: 0; margin-top: 4px; }
.repair-footer { padding: 16px 24px; border-top: 1px solid var(--color-border); display: flex; justify-content: space-between; align-items: center; gap: 16px; }
.repair-footer p { color: var(--color-muted-foreground); font-size: 12px; line-height: 1.6; max-width: 390px; }
.footer-actions { display: flex; gap: 8px; flex-shrink: 0; }
button:focus-visible, input:focus-visible { outline: 2px solid var(--color-ring); outline-offset: 3px; }
.spin { animation: repair-spin 1s linear infinite; }
@keyframes repair-spin { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
@media (max-width: 640px) { .repair-head, .repair-toolbar, .repair-body, .repair-footer { padding: 14px 16px; } .repair-footer { align-items: stretch; flex-direction: column; } .footer-actions { justify-content: flex-end; } .item-heading { flex-wrap: wrap; } .paths { grid-template-columns: 1fr; gap: 2px; } .paths dd { margin-bottom: 6px; } .repair-toolbar { align-items: flex-start; } }
</style>
