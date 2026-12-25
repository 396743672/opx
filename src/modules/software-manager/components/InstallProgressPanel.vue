<template>
  <Teleport to="body">
    <section v-if="visible.length || hidden.length" class="progress-panel" :class="{ compact: !visible.length }">
      <template v-if="visible.length">
        <button class="progress-panel-header" :aria-expanded="!collapsed" @click="collapsed = !collapsed">
          <Icon icon="mdi:download" class="text-primary" />
          <span>{{ $t('installTasks') }} ({{ visible.length }})</span>
          <Icon :icon="collapsed ? 'mdi:chevron-up' : 'mdi:chevron-down'" class="text-muted-foreground ml-auto" />
        </button>
        <div v-show="!collapsed" class="progress-panel-body">
          <InstallProgressDialog v-for="task in visible" :key="task.id" :task="task" />
        </div>
      </template>
      <button v-if="hidden.length" class="progress-panel-header" @click="showHidden">
        <Icon icon="mdi:eye-outline" class="text-primary" />
        {{ $t('showInstallTasks', { count: hidden.length }) }}
      </button>
    </section>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Icon } from '@iconify/vue'
import { useInstallStore } from '../stores/install'
import InstallProgressDialog from './InstallProgressDialog.vue'

const store = useInstallStore()
const collapsed = ref(false)
const visible = computed(() => Object.values(store.tasks).filter((task) => !task.hidden && task.phase !== 'completed'))
const hidden = computed(() => store.activeTasks.filter((task) => task.hidden))
watch(() => visible.value.some((task) => task.phase === 'failed' || task.sync === 'missing'), (attention) => {
  if (attention) collapsed.value = false
})
watch(() => visible.value.length, (count) => {
  if (!count) collapsed.value = false
})

function showHidden() {
  for (const task of hidden.value) task.hidden = false
  collapsed.value = false
  store.syncTasks()
}
</script>

<style scoped>
/* 右下角浮动进度面板 */
.progress-panel {
  position: fixed;
  bottom: 16px;
  right: 16px;
  z-index: 100;
  width: min(380px, calc(100vw - 32px));
  border-radius: 10px;
  border: 1px solid var(--color-border);
  background: var(--color-popover);
  box-shadow: var(--shadow-popover);
  overflow: hidden;
}
.progress-panel.compact {
  width: auto;
}
.progress-panel-header {
  border: 0;
  color: inherit;
  width: 100%;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 14px;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  user-select: none;
  background: var(--color-muted);
}
.progress-panel-header svg {
  width: 16px;
  height: 16px;
}
.ml-auto {
  margin-left: auto;
}
.progress-panel-body {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 6px 8px;
  max-height: min(360px, 60vh);
  overflow-y: auto;
}
</style>
