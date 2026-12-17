<template>
  <div class="flex flex-col items-end gap-1">
    <input
      v-model.number="value"
      type="number"
      required
      min="1"
      :max="integerLimits[field]"
      :aria-label="label"
      :aria-invalid="invalid"
      :aria-describedby="invalid ? errorId : undefined"
      class="h-8 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary invalid:border-destructive"
      :class="field.endsWith('_port') ? 'w-24 font-mono' : 'w-20'"
    />
    <span v-if="invalid" :id="errorId" role="alert" class="text-xs text-destructive">
      {{ $t('settingIntegerError', { max: integerLimits[field] }) }}
    </span>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { integerLimits, validInteger } from '../integerSettings'

const props = defineProps<{ field: keyof typeof integerLimits; label: string }>()
const value = defineModel<number | ''>({ required: true })
const invalid = computed(() => !validInteger(props.field, value.value))
const errorId = computed(() => `setting-${props.field}-error`)
</script>
