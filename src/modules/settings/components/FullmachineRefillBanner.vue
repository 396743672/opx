<template>
  <!-- 宿主在 SettingsPage 根节点、CategoryTabs 之上：切 tab 不卸载，长寿命待填状态不消失 -->
  <div v-if="visible && result" class="fullmachine-refill warn-banner" role="status">
    <Icon icon="mdi:alert-circle-outline" class="banner-icon" />
    <div class="banner-body">
      <div class="banner-title">{{ $t('fullmachineRefillBanner', { count: result.needs_refill.length }) }}</div>

      <ul v-if="result.needs_refill.length" class="refill-list">
        <li v-for="(item, i) in result.needs_refill" :key="`${item.kind}-${i}`" class="refill-item">
          <span class="kind-chip warn">
            <Icon icon="mdi:alert-outline" />
            {{ refillLabel(item) }}
          </span>
          <button class="btn btn-sm" @click="$emit('navigate', tabFor(item.kind))">
            {{ $t('fullmachineGoFill') }}
          </button>
        </li>
      </ul>

      <div v-if="result.web_token_regenerated" class="banner-note">
        <Icon icon="mdi:shield-lock-outline" />
        <span>{{ $t('fullmachineTokenUpdated') }}</span>
      </div>

      <!-- 增量不自动恢复：仅 advisory 行，列出 id 供用户去既有备份/恢复对话框手动应用 -->
      <div v-if="result.applied_incrementals.length" class="banner-note info">
        <Icon icon="mdi:information-outline" />
        <span>
          {{ $t('fullmachineIncrementalsHint', { count: result.applied_incrementals.length }) }}
          <span class="mono incremental-ids">{{ incrementalPreview }}</span>
        </span>
      </div>

      <!-- 部分成功（资产已落地但后续步骤报错）：横幅就地保留，不用 Toast 承载 -->
      <div v-if="result.error_code" class="banner-note error">
        <Icon icon="mdi:alert-outline" />
        <span>{{ translate(result.error_code) }}</span>
      </div>
    </div>

    <button class="banner-close" :aria-label="$t('close')" @click="dismiss">
      <Icon icon="mdi:close" />
    </button>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import { i18n } from '@/utils/i18n'
import { translateError } from '@/utils/i18nError'
import { dismissFullmachineRefill, useFullmachineRefill } from '@/composables/fullmachineRefill'
import type { RefillItem, RefillKind } from '@/models/fullmachine'

defineEmits<{ (e: 'navigate', tab: string): void }>()
const { t } = useI18n()
const { result, visible } = useFullmachineRefill()

function translate(code: string | null | undefined): string {
  return translateError(code, t, i18n.global.te as (k: string) => boolean)
}

function dismiss() {
  dismissFullmachineRefill()
}

/** 契约 settings_tab（notification/ddns）已废弃，按 kind 映射到真实 tab key（02-ui-design §6.3）。 */
function tabFor(kind: RefillKind): string {
  return kind === 'Ddns' ? 'dns' : 'monitor'
}

/** provider 代码用语言无关的稳定展示名，不在组件内写死中文（02-ui-design §6.3）。 */
const PROVIDER_LABEL: Record<string, string> = {
  cloudflare: 'Cloudflare',
  aliyun: 'Aliyun',
  dnspod: 'DNSPod',
  huawei: 'Huawei',
}

/** label_i18n 是后端给的 'i18n:fullmachineRefillXxx'，直译不硬编码 group→文案映射。 */
function refillLabel(item: RefillItem): string {
  const key = (item.label_i18n ?? '').replace(/^i18n:/, '')
  if (!key) return ''
  if (item.kind === 'Ddns') {
    const provider = item.provider ?? ''
    return t(key, { provider: PROVIDER_LABEL[provider] ?? provider })
  }
  return t(key)
}

/** 超 3 个折叠为 +N，避免长串 id 撑破横幅；数字语言无关。 */
const incrementalPreview = computed(() => {
  const ids = result.value?.applied_incrementals ?? []
  const head = ids.slice(0, 3).join(' · ')
  return ids.length > 3 ? `${head} +${ids.length - 3}` : head
})
</script>

<style scoped>
.fullmachine-refill { align-items: flex-start; }
.banner-icon { width: 16px; height: 16px; flex: none; margin-top: 2px; }
.banner-body { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 8px; }
.banner-title { font-size: 12px; font-weight: 500; line-height: 1.5; }
.refill-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; }
.refill-item { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.kind-chip { display: inline-flex; align-items: center; gap: 4px; font-size: 11px; padding: 2px 8px; border-radius: var(--radius-sm); background: color-mix(in oklch, var(--color-warning) 12%, transparent); color: var(--color-warning); white-space: nowrap; }
.kind-chip svg { width: 12px; height: 12px; flex: none; }
.banner-note { display: flex; align-items: flex-start; gap: 8px; font-size: 11px; line-height: 1.5; overflow-wrap: anywhere; }
.banner-note svg { width: 13px; height: 13px; flex: none; margin-top: 2px; }
.banner-note.info { color: var(--color-info); }
.banner-note.error { color: var(--color-destructive); }
.incremental-ids { color: var(--color-muted-foreground); overflow-wrap: anywhere; }
.banner-close { flex: none; display: inline-flex; align-items: center; justify-content: center; width: 24px; height: 24px; border-radius: var(--radius-sm); color: var(--color-muted-foreground); }
.banner-close:hover { background: color-mix(in oklch, var(--color-warning) 10%, transparent); }
.banner-close svg { width: 14px; height: 14px; }
</style>
