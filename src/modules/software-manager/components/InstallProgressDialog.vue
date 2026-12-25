<template>
  <div class="progress-toast">
    <div class="toast-head">
      <button class="task-toggle" :aria-expanded="!collapsed" @click="collapsed = !collapsed">
        <span class="toast-title" :class="{ 'title-failed': failed }">
          <Icon :icon="phaseIcon" />
          {{ phaseText }}
        </span>
        <span class="toast-name" :title="task.name">{{ task.name }}</span>
        <span v-if="task.percent != null && !missing && !failed" class="tnum text-xs text-muted-foreground">{{ task.percent }}%</span>
        <Icon :icon="collapsed ? 'mdi:chevron-up' : 'mdi:chevron-down'" />
      </button>
      <button class="task-action" :title="dismissText" :aria-label="dismissText" @click="store.dismiss(task.id)">
        <Icon :icon="missing || failed ? 'mdi:close' : 'mdi:eye-off-outline'" />
      </button>
    </div>
    <div v-show="!collapsed" class="toast-body">
      <div v-if="failed" class="error-line">{{ task.error || $t('installFailed') }}</div>
      <template v-else>
        <div v-if="!missing" class="prog-bar" :class="{ indeterminate: task.percent == null }">
          <i :style="{ width: (task.percent ?? 0) + '%' }"></i>
        </div>
        <div class="prog-stats">
          <span v-if="missing">{{ $t('installRecordMissing') }}</span>
          <span v-else-if="task.sync === 'unavailable'">{{ $t('installSyncUnavailable') }}</span>
          <span v-else-if="task.phase === 'downloading'">
            {{ formatSize(task.downloaded) }}
            <template v-if="task.total != null">/ {{ formatSize(task.total) }}</template>
          </span>
          <span v-else-if="task.phase === 'building'">{{ $t('buildingHint') }}</span>
          <span v-else>{{ $t('extracting') }}</span>
          <button :disabled="task.checking" @click="store.recheck(task.id)">
            {{ $t(task.checking ? 'checking' : 'recheckInstall') }}
          </button>
        </div>
      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import { useInstallStore, type InstallTask } from '../stores/install'

const { t } = useI18n()
const store = useInstallStore()
const props = defineProps<{ task: InstallTask }>()
const collapsed = ref(false)
const missing = computed(() => props.task.sync === 'missing')
const failed = computed(() => props.task.phase === 'failed')
const dismissText = computed(() => t(missing.value || failed.value ? 'close' : 'hideInstallTask'))
watch([missing, failed], () => { collapsed.value = false })

const phaseIcon = computed(() => {
  if (missing.value) return 'mdi:help-circle-outline'
  if (props.task.phase === 'downloading') return 'mdi:download'
  if (props.task.phase === 'extracting') return 'mdi:package-variant-closed'
  if (props.task.phase === 'building') return 'mdi:hammer-wrench'
  return 'mdi:alert-circle'
})
const phaseText = computed(() => {
  if (missing.value) return t('installStatusUnknown')
  if (failed.value) return t('installFailed')
  return t(props.task.phase)
})

function formatSize(bytes: number): string {
  if (bytes < 1024) return bytes + ' B'
  if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + ' KB'
  return (bytes / (1024 * 1024)).toFixed(1) + ' MB'
}
</script>

<style scoped>
.progress-toast {
  border-radius: 8px;
  border: 1px solid var(--color-border);
  background: var(--color-card);
  padding: 10px 12px;
}
button {
  background: none;
  border: none;
  color: inherit;
  padding: 0;
  cursor: pointer;
}
.toast-head, .task-toggle, .toast-title, .task-action {
  display: flex;
  align-items: center;
  gap: 8px;
}
.task-toggle, .toast-name {
  flex: 1;
  min-width: 0;
  text-align: left;
}
.toast-title {
  font-size: 13px;
  font-weight: 600;
  gap: 6px;
}
.toast-title, .task-toggle svg, .task-action {
  flex-shrink: 0;
}
.task-action {
  justify-content: center;
  color: var(--color-muted-foreground);
  width: 24px;
  height: 24px;
  border-radius: 4px;
}
.task-action:hover {
  background: var(--color-muted);
  color: var(--color-foreground);
}
.toast-name {
  font-size: 12px;
  color: var(--color-muted-foreground);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.toast-body {
  margin-top: 8px;
  font-size: 12px;
}
.title-failed, .error-line {
  color: var(--color-destructive);
  overflow-wrap: anywhere;
}
.prog-bar {
  height: 6px;
  background: var(--color-muted);
  border-radius: 999px;
  overflow: hidden;
  margin-bottom: 6px;
}
.prog-bar i {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: var(--color-primary);
  transition: width 0.3s ease-out;
}
.prog-bar.indeterminate i {
  width: 40% !important;
  animation: indet 1.4s ease-in-out infinite;
}
@keyframes indet {
  0% { margin-left: -40%; }
  50% { margin-left: 100%; }
  100% { margin-left: 100%; }
}
.prog-stats {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  color: var(--color-muted-foreground);
}
.prog-stats button {
  flex-shrink: 0;
  color: var(--color-primary);
}
.prog-stats button:disabled {
  cursor: wait;
}
</style>
