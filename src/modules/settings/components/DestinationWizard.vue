<template>
  <Teleport to="body">
    <div class="overlay" @keydown.esc="$emit('close')">
      <div class="dialog wide" role="dialog" aria-modal="true" :aria-label="$t(editing ? 'editDestination' : 'addDestination')">
        <div class="dialog-head">
          <div class="dialog-title">
            <Icon :icon="editing ? 'mdi:pencil' : 'mdi:plus'" />
            {{ $t(editing ? 'editDestination' : 'addDestination') }}
          </div>
          <button class="dialog-close" :aria-label="$t('close')" @click="$emit('close')">
            <Icon icon="mdi:close" />
          </button>
        </div>

        <!-- 固定进度：第 N / 4 步 + 分段条 -->
        <div class="wizard-progress">
          <span class="step-text">{{ $t('backupTransferStep', { n: step }) }} · {{ $t(`backupTransferStep${step}`) }}</span>
          <div class="segments" role="presentation">
            <span v-for="n in 4" :key="n" class="segment" :class="{ done: n <= step }" />
          </div>
        </div>

        <div class="wizard-body">
          <!-- 步骤 1：名称 + 类型 -->
          <div v-show="step === 1" class="step-pane">
            <label class="field">
              <span class="field-label">{{ $t('name') }}</span>
              <input ref="nameInput" v-model="draft.name" class="input" maxlength="80" @blur="nameTouched = true" />
              <span v-if="nameError" class="field-error">{{ nameError }}</span>
            </label>
            <fieldset class="kind-group">
              <legend class="field-label">{{ $t('backupTransferKind') }}</legend>
              <label
                v-for="k in KIND_OPTIONS"
                :key="k.value"
                class="kind-option"
                :class="{ disabled: !k.enabled, selected: draft.kind === k.value }"
              >
                <input
                  type="radio"
                  name="dest-kind"
                  :value="k.value"
                  :checked="draft.kind === k.value"
                  :disabled="!k.enabled || editing"
                  @change="onKindChange(k.value)"
                />
                <span>{{ $t(k.labelKey) }}</span>
                <span v-if="!k.enabled" class="soon">{{ $t('backupTransferComingSoon') }}</span>
              </label>
            </fieldset>
            <p v-if="editing" class="hint">{{ $t('backupTransferKindLocked') }}</p>
          </div>

          <!-- 步骤 2：连接信息 + 路径组织方式 + 只读预览 -->
          <div v-show="step === 2" class="step-pane">
            <label v-if="draft.kind === 'cloud_api'" class="field">
              <span class="field-label">{{ $t('backupTransferBaiduAppName') }}</span>
              <input v-model="baiduApp" class="input mono" placeholder="opx-backup" @blur="remoteTouched = true" />
              <span class="hint">{{ $t('backupTransferBaiduPathHint') }} <code>/apps/{{ baiduApp || '&lt;应用名&gt;' }}</code></span>
              <span v-if="remoteError" class="field-error">{{ remoteError }}</span>
            </label>
            <label v-else class="field">
              <span class="field-label">{{ $t('backupTransferRemoteBase') }}</span>
              <input v-model="draft.remote_base" class="input mono" @blur="remoteTouched = true" />
              <span v-if="draft.kind === 'local_dir'" class="hint">{{ $t('backupTransferLocalPathHint') }}</span>
              <span v-if="remoteError" class="field-error">{{ remoteError }}</span>
            </label>

            <div v-if="draft.kind === 'sftp' || draft.kind === 'ftps' || draft.kind === 'smb'" class="field-row">
              <label class="field grow">
                <span class="field-label">{{ $t('backupTransferHost') }}</span>
                <input v-model="draft.host" class="input" />
              </label>
              <label class="field small" v-if="draft.kind === 'sftp' || draft.kind === 'ftps'">
                <span class="field-label">{{ $t('port') }}</span>
                <input v-model.number="draft.port" type="number" min="1" max="65535" class="input" />
              </label>
              <label class="field grow" v-if="draft.kind === 'sftp' || draft.kind === 'ftps'">
                <span class="field-label">{{ $t('backupTransferUsername') }}</span>
                <input v-model="draft.username" class="input" />
              </label>
            </div>

            <label v-if="draft.kind === 'ftps'" class="field">
              <span class="field-label">{{ $t('backupTransferTlsMode') }}</span>
              <select :value="draft.tls_mode ?? 'explicit'" class="select" @change="onTlsModeChange">
                <option value="explicit">{{ $t('backupTransferTlsExplicit') }}</option>
                <option value="implicit">{{ $t('backupTransferTlsImplicit') }}</option>
              </select>
            </label>

            <label v-if="draft.kind === 'cloud_api'" class="field">
              <span class="field-label">{{ $t('backupTransferCloudProvider') }}</span>
              <input :value="$t('backupTransferKindBaidu')" class="input" disabled />
            </label>

            <label class="field">
              <span class="field-label">{{ $t('keepCount') }}</span>
              <input v-model.number="draft.keep_count" type="number" min="1" max="100" class="input small" />
              <small v-if="!validKeep" class="field-error">{{ $t('backupTransferInvalidPolicy') }} (1–100)</small>
            </label>

            <label v-if="needsInternalAck" class="chk-block">
              <input v-model="internalAck" type="checkbox" />
              <span>{{ $t('internalAddressConfirm') }}</span>
            </label>

            <!-- 路径组织方式：三预设 value 逐字节来自 PATH_TEMPLATE_PRESETS（§3.5.2） -->
            <div class="path-block">
              <label class="field">
                <span class="field-label">{{ $t('backupTransferPathOrganization') }}</span>
                <select class="select" :value="pathMode" @change="onPathModeChange">
                  <option v-for="p in PATH_TEMPLATE_PRESETS" :key="p.labelKey" :value="detectPathPresetMode(p.value)">
                    {{ $t(p.labelKey) }}
                  </option>
                </select>
              </label>
              <p class="hint">{{ $t(pathModeDescKey) }}</p>

              <label v-if="pathMode === 'custom'" class="field">
                <span class="field-label">{{ $t('backupTransferPathTemplateInput') }}</span>
                <input v-model="customTemplate" class="input mono" spellcheck="false" @input="onTemplateInput" />
                <span v-if="templateError" class="field-error">{{ templateError }}</span>
                <span v-else-if="error" class="field-error">{{ error }}</span>
              </label>

              <!-- 8 变量速查（自定义获得焦点时常驻展开） -->
              <details class="vars" :open="pathMode === 'custom'">
                <summary class="field-label">{{ $t('backupTransferPathVarsTitle') }}</summary>
                <div class="vars-grid">
                  <div v-for="v in PATH_TEMPLATE_VARS" :key="v.token" class="var-row">
                    <code>{{ v.token }}</code>
                    <span>{{ $t(v.descKey) }}</span>
                  </div>
                </div>
                <p class="hint">{{ $t('backupTransferPathCleanRule') }} · {{ $t('backupTransferPathTimeBase') }} · {{ $t('backupTransferPathNameSource') }}</p>
              </details>

              <!-- 只读实时预览：示例数据 + 固定文件名，不调命令 -->
              <div class="preview">
                <div class="preview-hint">{{ $t('backupTransferPathPreviewHint') }}</div>
                <template v-if="preview.dir">
                  <div class="preview-line">
                    <span class="preview-label">{{ $t('backupTransferPathDirLabel') }}</span>
                    <code class="preview-dir">{{ preview.dir }}</code>
                  </div>
                  <div class="preview-line">
                    <span class="preview-label">{{ $t('backupTransferPathFileLabel') }}</span>
                    <code class="preview-file">{{ preview.filename }}</code>
                  </div>
                </template>
                <div v-else class="preview-empty">{{ $t('backupTransferPathPreviewEmpty') }}</div>
              </div>
            </div>
          </div>

          <!-- 步骤 3：凭证与证书 -->
          <div v-show="step === 3" class="step-pane">
            <!-- 百度网盘：AppKey/SecretKey + 设备码授权（OAuth token 由后端写入凭据库） -->
            <template v-if="draft.kind === 'cloud_api'">
              <label class="field">
                <span class="field-label">{{ $t('backupTransferBaiduAppKey') }}</span>
                <input v-model="baiduAppKey" class="input mono" autocomplete="off" spellcheck="false" />
              </label>
              <label class="field">
                <span class="field-label">{{ $t('backupTransferBaiduSecretKey') }}</span>
                <input v-model="baiduSecretKey" type="password" class="input" autocomplete="new-password" />
              </label>
              <span v-if="editing && hasCredential" class="hint">{{ $t('backupTransferBaiduCredentialHint') }}</span>
              <div class="test-row">
                <button
                  class="btn"
                  :disabled="baiduAuthorizing || !baiduAppKey.trim() || !baiduSecretKey.trim()"
                  @click="startBaiduAuth"
                >
                  <Icon v-if="!baiduAuthorizing" icon="mdi:account-key-outline" />
                  <Icon v-else icon="mdi:refresh" class="spinning" />
                  {{ $t('backupTransferBaiduAuthorize') }}
                </button>
                <span
                  v-if="baiduAuthText"
                  class="test-result"
                  :class="baiduAuthState === 'ok' ? 'ok' : baiduAuthState === 'error' || baiduAuthState === 'expired' ? 'bad' : ''"
                >
                  {{ baiduAuthText }}
                </span>
              </div>
              <div v-if="baiduDevice" class="warn-banner baidu-device">
                <Icon icon="mdi:cellphone-key" />
                <div class="baidu-device-body">
                  <span>{{ $t('backupTransferBaiduDeviceHint') }}</span>
                  <div class="baidu-device-url">
                    <code>{{ baiduDevice.verification_url }}</code>
                    <button class="btn btn-sm" type="button" @click="openBaiduUrl">
                      <Icon icon="mdi:open-in-new" /> {{ $t('backupTransferBaiduOpenUrl') }}
                    </button>
                    <button class="btn btn-sm" type="button" @click="copyBaiduUrl">
                      <Icon icon="mdi:content-copy" /> {{ $t('backupTransferBaiduCopyUrl') }}
                    </button>
                  </div>
                  <div class="baidu-device-code">
                    <code>{{ baiduDevice.user_code }}</code>
                    <button class="btn btn-sm" type="button" @click="copyBaiduCode">
                      <Icon icon="mdi:content-copy" /> {{ $t('backupTransferBaiduCopyCode') }}
                    </button>
                  </div>
                </div>
              </div>
            </template>
            <label v-else class="field">
              <span class="field-label">{{ $t('backupTransferSecret') }}</span>
              <input v-model="secret" type="password" class="input" autocomplete="new-password" />
              <span class="hint">{{ $t('backupTransferUseOsKeyring') }}</span>
              <span v-if="editing && hasCredential" class="hint">{{ $t('replaceCredential') }}</span>
            </label>
            <label class="chk-block">
              <input v-model="draft.accept_invalid_certs" type="checkbox" />
              <span>{{ $t('backupTransferAcceptInvalidCerts') }}</span>
            </label>
            <div v-if="draft.accept_invalid_certs" class="warn-banner">
              <Icon icon="mdi:alert-outline" />
              <span>{{ $t('tlsWarning') }}</span>
            </div>
            <template v-if="degraded">
              <div class="warn-banner">
                <Icon icon="mdi:alert-outline" />
                <span>{{ $t('credentialDegradedBanner') }}</span>
              </div>
              <label class="chk-block">
                <input v-model="degradeAck" type="checkbox" />
                <span>{{ $t('degradationAck') }}</span>
              </label>
            </template>
          </div>

          <!-- 步骤 4：生效范围 + 预检 + 保存 -->
          <div v-show="step === 4" class="step-pane">
            <label class="chk-block">
              <input v-model="draft.enabled" type="checkbox" />
              <span>{{ $t('enabled') }}</span>
            </label>
            <label class="chk-block">
              <input v-model="draft.auto_upload" type="checkbox" />
              <span>{{ $t('autoUpload') }}</span>
            </label>
            <p v-if="draft.auto_upload" class="hint">{{ $t('backupTransferAutoUploadExpandHint') }}</p>
            <fieldset class="instances">
              <legend class="field-label">{{ $t('backupTransferInstalledIds') }}</legend>
              <label v-for="i in instances" :key="i.id" class="chk-block">
                <input v-model="draft.installed_ids" type="checkbox" :value="i.id" />
                <span>{{ i.name }} {{ i.version }}</span>
              </label>
            </fieldset>
            <div class="test-row">
              <button class="btn" :disabled="testing || !canTest" @click="runTest">
                <Icon v-if="!testing" icon="mdi:link-variant" />
                <span v-else class="spinning">{{ $t('loading') }}</span>
                {{ $t('testConnection') }}
              </button>
              <span v-if="testResult" class="test-result" :class="testResult.ok ? 'ok' : 'bad'">
                {{ testResult.ok ? $t('connected', { ms: testResult.latency_ms }) : translate(testResult.error_code) }}
              </span>
            </div>
            <p v-if="error" class="field-error block">{{ error }}</p>
          </div>
        </div>

        <div class="wizard-footer">
          <button v-if="step > 1" class="btn ghost" @click="prev">{{ $t('backupTransferPrev') }}</button>
          <span class="spacer" />
          <button v-if="step < 4" class="btn primary" :disabled="!canNext" @click="next">{{ $t('backupTransferNext') }}</button>
          <button v-else class="btn primary" :disabled="!canSave || saving" @click="save">
            <Icon v-if="saving" icon="mdi:refresh" class="spinning" />
            {{ $t('backupTransferSaveDest') }}
          </button>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { Icon } from '@iconify/vue'
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import { newId } from '@/utils/id'
import { copyText } from '@/utils/clipboard'
import { isDesktop } from '@/utils/transport'
import { toast } from '@/composables/useToast'
import { translateError } from '@/utils/i18nError'
import { i18n } from '@/utils/i18n'
import {
  baiduAuthPoll,
  baiduAuthStart,
  saveDestination,
  setDestinationCredential,
  setAutoUpload,
  testDestination,
} from '@/api/backupTransfer'
import type { InstalledSoftware } from '@/models/software'
import type {
  BackendKind,
  BaiduDeviceCode,
  Destination,
  DestinationKind,
  TestResult,
} from '@/models/backupTransfer'
import {
  PATH_TEMPLATE_PRESETS,
  PATH_TEMPLATE_VARS,
  detectPathPresetMode,
  renderPathPreview,
  validateTemplate,
  type PathPresetMode,
} from '@/models/backupTransfer'

const props = defineProps<{
  dest?: Destination | null
  instances: InstalledSoftware[]
  degraded: boolean
  hasCredential?: boolean
}>()
const emit = defineEmits<{
  close: []
  saved: [dest: Destination, backend: BackendKind | null]
  persisted: [dest: Destination]
  degraded: [backend: BackendKind]
}>()
const { t } = useI18n()
const editing = computed(() => !!props.dest)

const KIND_OPTIONS: { value: DestinationKind; labelKey: string; enabled: boolean }[] = [
  { value: 'local_dir', labelKey: 'backupTransferKindLocalDir', enabled: true },
  { value: 'sftp', labelKey: 'backupTransferKindSftp', enabled: true },
  { value: 'webdav', labelKey: 'backupTransferKindWebdav', enabled: true },
  { value: 'ftps', labelKey: 'backupTransferKindFtps', enabled: true },
  { value: 'cloud_api', labelKey: 'backupTransferKindBaidu', enabled: true },
  { value: 'smb', labelKey: 'backupTransferKindSmb', enabled: false },
]

function blankDest(): Destination {
  return {
    id: newId(), name: '', kind: 'local_dir', enabled: true, auto_upload: false,
    installed_ids: [], remote_base: '', path_template: null, keep_count: 5,
    credential_backend_hint: null, cloud_provider: null, host: null, port: null,
    username: null, tls_mode: null, accept_invalid_certs: false,
    created_at: new Date().toISOString(), updated_at: new Date().toISOString(), deleted_at: null,
  }
}
const draft = reactive<Destination>({ ...(props.dest ?? blankDest()) })
const originalAutoUpload = props.dest?.auto_upload ?? false

const step = ref(1)
const nameInput = ref<HTMLInputElement | null>(null)
const pathMode = ref<PathPresetMode>(detectPathPresetMode(draft.path_template))
const customTemplate = ref(pathMode.value === 'custom' ? (draft.path_template ?? '') : '')
const secret = ref('')
const nameTouched = ref(false)
const remoteTouched = ref(false)
const degradeAck = ref(false)
const internalAck = ref(false)
const testResult = ref<TestResult | null>(null)
const testing = ref(false)
const saving = ref(false)
const error = ref('')

// 百度网盘设备码授权状态（仅 cloud_api 使用）
const baiduAppKey = ref('')
const baiduSecretKey = ref('')
const baiduDevice = ref<BaiduDeviceCode | null>(null)
const baiduAuthorizing = ref(false)
const baiduAuthState = ref<'idle' | 'waiting' | 'ok' | 'expired' | 'error'>('idle')
const baiduAuthError = ref('')
let baiduTimer: number | null = null
const baiduAuthText = computed(() => {
  switch (baiduAuthState.value) {
    case 'ok': return t('backupTransferBaiduAuthorized')
    case 'expired': return t('backupTransferBaiduAuthExpired')
    case 'error': return baiduAuthError.value || t('backupTransferAuthFailed')
    case 'waiting': return t('backupTransferBaiduAuthWaiting')
    default: return ''
  }
})
/** 百度网盘只允许 /apps/<应用名>/ 下：向导里只填应用名，映射到 remote_base */
const baiduApp = computed({
  get: () => draft.remote_base.replace(/^\/apps\//, '').replace(/\/+$/, ''),
  set: (v: string) => {
    const name = v.trim().replace(/^\/+|\/+$/g, '')
    draft.remote_base = name ? `/apps/${name}` : ''
  },
})

const pathModeDescKey = computed(() => `backupTransferPath${pathMode.value === 'byDate' ? 'ByDate' : pathMode.value === 'custom' ? 'Custom' : 'Default'}Desc`)
const effectiveTemplate = computed<string | null>(() => {
  if (pathMode.value === 'default') return null
  if (pathMode.value === 'byDate') return PATH_TEMPLATE_PRESETS[1].value
  // 自定义空串保留为空串：预览显示“填好模板后…”，校验禁用保存；绝不回落成默认预设
  return customTemplate.value
})
const preview = computed(() => renderPathPreview(effectiveTemplate.value))
const templateCheck = computed(() => (pathMode.value === 'custom' ? validateTemplate(customTemplate.value) : { ok: true }))
const templateError = computed(() => {
  const v = templateCheck.value
  if (v.ok) return ''
  switch (v.issue) {
    case 'empty': return t('backupTransferInvalidTemplateEmpty')
    case 'unknownVariable': return `${t('backupTransferInvalidTemplateUnknown')} {${v.detail ?? ''}}`
    case 'tooLong': return t('backupTransferInvalidTemplateTooLong')
    default: return t('backupTransferInvalidTemplateIllegal')
  }
})
const nameError = computed(() => (nameTouched.value && !draft.name.trim() ? t('backupTransferNameRequired') : ''))
const remoteError = computed(() => (remoteTouched.value && !draft.remote_base.trim() ? t('backupTransferRemoteRequired') : ''))
const needsInternalAck = computed(() => /^https?:\/\//i.test(draft.remote_base.trim()) && internalHost(draft.remote_base))
const validKeep = computed(() => Number.isInteger(draft.keep_count) && draft.keep_count >= 1 && draft.keep_count <= 100)
const canTest = computed(() => validKeep.value && !!draft.remote_base.trim() && templateCheck.value.ok)
const canNext = computed(() => {
  if (step.value === 1) return !!draft.name.trim() && KIND_OPTIONS.some((k) => k.value === draft.kind && k.enabled)
  if (step.value === 2) return canTest.value && (!needsInternalAck.value || internalAck.value)
  if (step.value === 3) return !props.degraded || degradeAck.value
  return true
})
const canSave = computed(() => canNext.value && !!draft.name.trim() && canTest.value)

function internalHost(raw: string): boolean {
  const m = raw.match(/^https?:\/\/([^/:]+)/i)
  if (!m) return false
  const h = m[1].toLowerCase()
  return h === 'localhost' || h.startsWith('127.') || h.startsWith('10.') || h.startsWith('192.168.')
    || /^172\.(1[6-9]|2\d|3[01])\./.test(h) || h === '::1'
}
function translate(code: string | null | undefined): string {
  return translateError(code, t, i18n.global.te as (k: string) => boolean)
}
function onKindChange(kind: DestinationKind) {
  if (!KIND_OPTIONS.find((k) => k.value === kind)?.enabled || editing.value) return
  draft.kind = kind
  draft.port = kind === 'ftps' ? 21 : kind === 'sftp' ? 22 : null
  draft.tls_mode = kind === 'ftps' ? 'explicit' : null
  draft.cloud_provider = kind === 'cloud_api' ? 'baidu' : null
  testResult.value = null
}
function onTlsModeChange(e: Event) {
  const mode = (e.target as HTMLSelectElement).value
  draft.tls_mode = mode === 'implicit' ? 'implicit' : 'explicit'
  // 仅在端口为空/默认值时跟随切换，避免覆盖用户手填端口
  if (draft.port == null || draft.port === 21 || draft.port === 990) {
    draft.port = draft.tls_mode === 'implicit' ? 990 : 21
  }
  testResult.value = null
}
function stopBaiduPoll() {
  if (baiduTimer !== null) {
    window.clearInterval(baiduTimer)
    baiduTimer = null
  }
}
async function startBaiduAuth() {
  if (baiduAuthorizing.value) return
  stopBaiduPoll()
  baiduAuthError.value = ''
  baiduDevice.value = null
  baiduAuthState.value = 'idle'
  baiduAuthorizing.value = true
  try {
    baiduDevice.value = await baiduAuthStart(draft.id, baiduAppKey.value.trim(), baiduSecretKey.value.trim())
    baiduAuthState.value = 'waiting'
    const interval = Math.max(5, baiduDevice.value.interval || 5) * 1000
    baiduTimer = window.setInterval(() => void pollBaiduAuth(), interval)
    void pollBaiduAuth()
  } catch (e) {
    baiduAuthState.value = 'error'
    baiduAuthError.value = translate(String(e))
  } finally {
    baiduAuthorizing.value = false
  }
}
async function pollBaiduAuth() {
  try {
    const r = await baiduAuthPoll(draft.id)
    if (r.status === 'ok') {
      baiduAuthState.value = 'ok'
      baiduDevice.value = null
      stopBaiduPoll()
    } else if (r.status === 'expired') {
      baiduAuthState.value = 'expired'
      stopBaiduPoll()
    } else if (r.status === 'error') {
      baiduAuthState.value = 'error'
      baiduAuthError.value = translate(r.error_code)
      stopBaiduPoll()
    }
  } catch (e) {
    baiduAuthState.value = 'error'
    baiduAuthError.value = translate(String(e))
    stopBaiduPoll()
  }
}
async function copyBaiduCode() {
  if (!baiduDevice.value) return
  const ok = await copyText(baiduDevice.value.user_code)
  toast(t(ok ? 'webCopyDone' : 'backupTransferCopyFailed'), ok ? 'ok' : 'err')
}
async function copyBaiduUrl() {
  if (!baiduDevice.value) return
  const ok = await copyText(baiduDevice.value.verification_url)
  toast(t(ok ? 'webCopyDone' : 'backupTransferCopyFailed'), ok ? 'ok' : 'err')
}
async function openBaiduUrl() {
  const url = baiduDevice.value?.verification_url
  if (!url) return
  if (isDesktop) {
    await openUrl(url).catch(() => {})
  } else {
    window.open(url, '_blank', 'noopener')
  }
}
function onPathModeChange(e: Event) {
  const mode = (e.target as HTMLSelectElement).value as PathPresetMode
  pathMode.value = mode
  error.value = ''
  testResult.value = null
}
function onTemplateInput() {
  error.value = ''
}
function next() {
  if (step.value === 1) nameTouched.value = true
  if (step.value === 2) remoteTouched.value = true
  if (!canNext.value) return
  error.value = ''
  if (step.value < 4) step.value += 1
}
function prev() {
  if (step.value > 1) step.value -= 1
}

async function runTest() {
  if (!canTest.value) return
  testing.value = true
  testResult.value = null
  try {
    // test_backup_destination 只认已保存配置（按 id 查找）：先把当前草稿落盘
    // （save_backup_destination 按 id upsert），新目的地才能被测，编辑态也测的是表单当前值。
    draft.name = draft.name.trim()
    draft.remote_base = draft.remote_base.trim()
    draft.path_template = effectiveTemplate.value
    const saved = await saveDestination({ ...draft })
    draft.id = saved.id
    emit('persisted', saved)
    if (secret.value) {
      const backend = await setDestinationCredential(saved.id, secret.value)
      secret.value = ''
      draft.credential_backend_hint = backend
      if (backend === 'LocalEncrypted') emit('degraded', backend)
    }
    testResult.value = await testDestination(saved.id)
  } catch (e) {
    testResult.value = { ok: false, latency_ms: 0, error_code: String(e) }
  } finally {
    testing.value = false
  }
}

async function save() {
  if (!canSave.value || saving.value) return
  // 后端 set_auto_upload 按 installed_ids 成员语义工作：自动上传目标必须带显式实例集，
  // 空集（=全部实例）无法表达「全部减去某一个」，故保存前展开为当前全部实例（§7 对接约定）。
  if (draft.auto_upload && draft.installed_ids.length === 0) {
    const all = props.instances.map((i) => i.id)
    if (!all.length) {
      error.value = t('backupTransferAutoUploadNeedsInstances')
      return
    }
    draft.installed_ids = all
  }
  saving.value = true
  error.value = ''
  try {
    draft.name = draft.name.trim()
    draft.remote_base = draft.remote_base.trim()
    draft.path_template = effectiveTemplate.value
    const saved = await saveDestination({ ...draft })

    let backend: BackendKind | null = saved.credential_backend_hint
    if (secret.value) {
      backend = await setDestinationCredential(saved.id, secret.value)
      secret.value = ''
      if (backend === 'LocalEncrypted') emit('degraded', backend)
    }
    if (draft.auto_upload !== originalAutoUpload && draft.installed_ids.length > 0) {
      for (const installedId of draft.installed_ids) {
        await setAutoUpload(installedId, [saved.id], draft.auto_upload)
      }
    }
    emit('saved', saved, backend)
  } catch (e) {
    // 服务端校验为最终裁决：就地显示在第 4 步，不清空表单、不堆顶部 Toast
    error.value = translate(String(e))
  } finally {
    saving.value = false
  }
}

onMounted(() => {
  nameInput.value?.focus()
  if (draft.kind === 'cloud_api') {
    draft.cloud_provider = draft.cloud_provider || 'baidu'
    if (props.hasCredential) baiduAuthState.value = 'ok'
  }
})
onUnmounted(() => stopBaiduPoll())
</script>

<style scoped>
.overlay {
  position: fixed; inset: 0; z-index: 60;
  display: flex; align-items: center; justify-content: center;
  background: oklch(0 0 0 / 0.5);
}
.dialog {
  width: 640px; max-width: 96vw; max-height: 90vh;
  display: flex; flex-direction: column;
  padding: 20px; gap: 12px;
  border: 0; border-radius: var(--radius-xl);
  background: var(--color-popover); box-shadow: var(--shadow-popover);
}
.dialog.wide { width: 720px; }
.dialog-head { display: flex; align-items: center; justify-content: space-between; flex: none; }
.dialog-title { display: flex; align-items: center; gap: 8px; font-size: 15px; font-weight: 500; color: var(--color-foreground); }
.dialog-title svg { width: 16px; height: 16px; color: var(--color-primary); }
.wizard-progress { display: flex; align-items: center; gap: 12px; flex: none; }
.step-text { font-size: 12px; color: var(--color-muted-foreground); white-space: nowrap; }
.segments { display: flex; gap: 4px; flex: 1; }
.segment { height: 4px; flex: 1; border-radius: 999px; background: var(--color-border); }
.segment.done { background: var(--color-primary); }
.wizard-body { flex: 1 1 auto; min-height: 0; overflow-y: auto; padding-right: 4px; }
.step-pane { display: flex; flex-direction: column; gap: 12px; }
.field { display: flex; flex-direction: column; gap: 4px; }
.field.grow { flex: 1; min-width: 0; }
.field.small input { max-width: 120px; }
.field-row { display: flex; gap: 8px; align-items: flex-start; }
.field-label { font-size: 12px; color: var(--color-muted-foreground); }
.input, .select {
  height: 32px; padding: 0 12px;
  border: 1px solid var(--color-border); border-radius: var(--radius-md);
  background: var(--color-card); color: var(--color-foreground); font-size: 13px;
}
.input.mono { font-family: var(--font-mono); font-size: 12px; }
.field-error { font-size: 12px; color: var(--color-destructive); overflow-wrap: anywhere; }
.field-error.block { margin-top: 8px; }
.hint { font-size: 12px; color: var(--color-muted-foreground); line-height: 1.5; overflow-wrap: anywhere; }
.kind-group, .instances { border: 0; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 8px; }
.kind-option { display: inline-flex; align-items: center; gap: 8px; font-size: 13px; cursor: pointer; padding: 8px 12px; min-height: 44px; border: 1px solid var(--color-border); border-radius: var(--radius-md); }
.kind-option.selected { border-color: var(--color-primary); background: color-mix(in oklch, var(--color-primary) 10%, transparent); }
.kind-option.disabled { opacity: 0.5; cursor: not-allowed; }
.kind-option .soon { font-size: 11px; color: var(--color-muted-foreground); }
.chk-block { display: flex; align-items: center; gap: 8px; font-size: 13px; cursor: pointer; min-height: 32px; }
.warn-banner { display: flex; align-items: flex-start; gap: 8px; padding: 8px 12px; font-size: 12px; line-height: 1.5; border-radius: var(--radius-md); background: color-mix(in oklch, var(--color-destructive) 10%, transparent); color: var(--color-destructive); }
.warn-banner svg { width: 16px; height: 16px; flex: none; }
.path-block { display: flex; flex-direction: column; gap: 8px; padding: 12px; border: 1px solid var(--color-border); border-radius: var(--radius-lg); background: var(--color-muted); }
.vars { font-size: 12px; }
.vars summary { cursor: pointer; }
.vars-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 4px 12px; margin-top: 8px; }
.var-row { display: flex; gap: 8px; align-items: baseline; min-width: 0; }
.var-row code { font-family: var(--font-mono); font-size: 11px; color: var(--color-primary); white-space: nowrap; }
.var-row span { color: var(--color-muted-foreground); font-size: 11px; overflow-wrap: anywhere; }
.preview { padding: 8px 12px; border-radius: var(--radius-md); background: var(--color-card); border: 1px solid var(--color-border); }
.preview-hint, .preview-empty { font-size: 11px; color: var(--color-muted-foreground); }
.preview-line { display: flex; gap: 8px; align-items: baseline; padding-top: 4px; }
.preview-label { font-size: 11px; color: var(--color-muted-foreground); white-space: nowrap; }
.preview code { font-family: var(--font-mono); font-size: 12px; color: var(--color-foreground); overflow-wrap: anywhere; }
.test-row { display: flex; align-items: center; gap: 12px; }
.test-result { font-size: 12px; overflow-wrap: anywhere; }
.test-result.ok { color: var(--color-success); }
.test-result.bad { color: var(--color-destructive); }
.baidu-device { color: var(--color-foreground); background: color-mix(in oklch, var(--color-primary) 10%, transparent); }
.baidu-device-body { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
.baidu-device-url, .baidu-device-code { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.baidu-device-url code { font-family: var(--font-mono); font-size: 12px; overflow-wrap: anywhere; }
.baidu-device-code code { font-family: var(--font-mono); font-size: 15px; letter-spacing: 1px; font-weight: 600; }
.wizard-footer { display: flex; align-items: center; gap: 8px; flex: none; padding-top: 12px; border-top: 1px solid var(--color-border); }
.spacer { flex: 1; }
</style>
