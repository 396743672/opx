<template>
  <Teleport to="body">
    <div class="overlay">
      <div class="dialog">
        <div class="dialog-head">
          <div class="dialog-title">
            <Icon :icon="app ? 'mdi:pencil' : 'mdi:plus'" />
            {{ app ? $t('editApp') : $t('registerApp') }}
          </div>
          <button class="dialog-close" @click="$emit('cancel')">
            <Icon icon="mdi:close" />
          </button>
        </div>

        <div class="dialog-body">
          <!-- JAR file - 仅用于上传/替换包，始终为空 -->
          <div class="field">
            <div class="field-label">{{ $t('jarFile') }}</div>
            <div class="file-row">
              <input class="input input-mono flex-1" :value="form.jar_path" readonly placeholder="..." />
              <button v-if="isDesktop" class="btn" @click="selectJar">{{ $t('browse') }}</button>
              <!-- Web 端：浏览器无法访问服务器文件系统，选文件后 base64 上传到服务器 -->
              <label v-else class="btn upload-btn">
                {{ jarUploading ? $t('uploading') : $t('browse') }}
                <input type="file" accept=".jar" class="file-input" :disabled="jarUploading" @change="onWebJarSelected" />
              </label>
            </div>
            <div v-if="jarUploadError" class="text-xs text-destructive mt-1">{{ jarUploadError }}</div>
          </div>

          <!-- App name -->
          <div class="field">
            <div class="field-label">{{ $t('appName') }}</div>
            <input class="input" :value="form.name" :readonly="!!app" @input="onNameInput" :class="{ 'border-destructive': nameError }" />
            <div v-if="nameError" class="text-xs text-destructive mt-1">{{ nameError }}</div>
            <div v-else class="text-xs hint mt-1">{{ $t('siteNameHint') }}</div>
          </div>

          <!-- JDK select -->
          <div class="field">
            <div class="field-label">{{ $t('jdk') }}</div>
            <select class="input" v-model="form.jdk_installed_id" @change="onJdkChange">
              <option value="" disabled>{{ $t('selectJdk') }}</option>
              <option v-for="j in jdkList" :key="j.id" :value="j.id">
                {{ j.name }} ({{ j.version }}) {{ j.key === 'jdk' ? '[JDK]' : '[JRE]' }}
              </option>
            </select>
            <!-- Spring Boot 3.x/4.x 要求 Java 17+，选错运行时会在启动时直接 UnsupportedClassVersionError。
                 门槛是运行时版本要求，JDK 与 JRE 一视同仁。 -->
            <div v-if="jarInfo" class="text-xs mt-1" :class="jdkTooOld ? 'text-destructive' : 'hint'">
              <template v-if="jarInfo.spring_boot_version">
                Spring Boot {{ jarInfo.spring_boot_version }}<template v-if="compatRangeText"> · {{ compatRangeText }}</template>
              </template>
              <template v-else>{{ $t('jarNoSpringBootInfo') }}</template>
              <template v-if="jdkTooOld"> — {{ $t('jdkTooOldForJar') }}</template>
            </div>
            <!-- 官方上限的含义是「测试到哪」而非硬约束，超出多半仍能跑 → 只警告、不拦截 -->
            <div v-if="jdkAboveRange" class="text-xs text-warning mt-1">
              {{ $t('jdkAboveRangeForJar', { cur: selectedJdkMajor, max: jarInfo?.max_jdk }) }}
            </div>
            <!-- jar 的构建 JDK 只作「最佳搭配」参考：它不等于运行门槛（可用 --release 降级编译） -->
            <div v-if="buildJdkHint" class="text-xs mt-1" :class="buildJdkHint.level === 'warn' ? 'text-warning' : 'hint'">
              {{ buildJdkHint.text }}
            </div>
            <!-- 选 JRE 不影响启动，但 opx 的 JVM 监控走 jstat/jcmd，只有 JDK 提供 -->
            <div v-if="isJre" class="text-xs hint mt-1">{{ $t('jreNoJvmMonitor') }}</div>
          </div>

          <!-- Resource planning -->
          <div class="section-title">{{ $t('resourcePlanning') }}</div>
          <div class="grid-3">
            <div class="field">
              <div class="field-label">{{ $t('totalDeployServices') }}</div>
              <input class="input" type="number" v-model.number="tuning.totalServices" min="1" />
            </div>
            <div class="field">
              <div class="field-label">{{ $t('xms') }}</div>
              <input class="input" type="number" v-model.number="tuning.xmsMb" min="64" @input="jvm.xms_mb = tuning.xmsMb" />
            </div>
            <div class="field">
              <div class="field-label">{{ $t('xmx') }}</div>
              <input class="input" type="number" v-model.number="tuning.xmxMb" min="64" @input="jvm.xmx_mb = tuning.xmxMb" />
            </div>
          </div>
          <!-- 按钮移到额外 JVM 参数上方 -->

          <!-- JVM parameters -->
          <div class="section-title">{{ $t('jvmParameters') }}</div>
          <div class="grid-3">
            <div class="field">
              <div class="field-label">-Xms (MB)</div>
              <input class="input" type="number" v-model.number="jvm.xms_mb" min="64" />
            </div>
            <div class="field">
              <div class="field-label">-Xmx (MB)</div>
              <input class="input" type="number" v-model.number="jvm.xmx_mb" min="64" />
            </div>
            <div class="field">
              <div class="field-label">Metaspace (MB)</div>
              <input class="input" type="number" v-model.number="jvm.metaspace_mb" min="16" />
            </div>
          </div>
          <div class="field">
            <div class="field-label">{{ $t('gcType') }}</div>
            <!-- 选项与可用性由后端目录下发：JDK 8 上 ZGC / Shenandoah 选中会让 JVM
                 直接以 Unrecognized VM option 拒绝启动，所以这里禁用而不只是提示 -->
            <select class="input" v-model="jvm.gc_type">
              <option value="" disabled>{{ $t('selectGcType') }}</option>
              <option
                v-for="gc in gcOptions"
                :key="gc.name"
                :value="gc.name"
                :disabled="!gc.supported"
              >{{ gc.name }}{{ gc.recommended ? $t('gcRecommended') : gcUnsupportedLabel(gc) }}</option>
            </select>
            <div v-if="gcHint" class="text-xs hint mt-1">{{ gcHint }}</div>
            <div v-if="gcUnsupportedReason" class="text-xs text-destructive mt-1">
              {{ gcUnsupportedReason === 'vendor'
                ? $t('gcUnsupportedSelectedVendor', { gc: jvm.gc_type })
                : $t('gcUnsupportedSelectedVersion', { gc: jvm.gc_type, n: selectedJdkMajor ?? '' }) }}
            </div>
          </div>
          <!-- Port + Profile -->
          <div class="grid-2">
            <div class="field">
              <div class="field-label">{{ $t('port') }}</div>
              <input class="input" type="number" v-model.number="form.port" min="1" max="65535" />
            </div>
            <div class="field">
              <div class="field-label">Profile</div>
              <input class="input" v-model="form.profile" placeholder="prod" />
            </div>
          </div>

          <!-- 本机 IP -->
          <div class="field">
            <div class="field-label">{{ $t('localIp') }}</div>
            <input class="input" v-model="form.local_ip" placeholder="留空则自动探测真实网卡 IP" />
            <div class="text-xs hint mt-1">{{ $t('localIpHint') }}</div>
          </div>

          <!-- JVM extra flags -->
          <div class="field">
            <div class="field-label" style="display:flex;align-items:center;gap:8px;justify-content:space-between">
              <span>{{ $t('extraFlags') }}</span>
              <button class="btn primary" style="height:26px;font-size:11px;padding:0 8px" @click="generateOptimalParams">
                <Icon icon="mdi:auto-fix" style="font-size:13px" /> {{ $t('generateRecommendedParams') }}
              </button>
            </div>
            <textarea class="textarea input-mono" v-model="extraFlagsText" rows="4" placeholder="-XX:+HeapDumpOnOutOfMemoryError -XX:+ExitOnOutOfMemoryError -Dfile.encoding=UTF-8" />
            <label class="checkbox-label mt-2">
              <input type="checkbox" v-model="utf8Encoding" class="checkbox" />
              <span class="text-xs">{{ $t('utf8Charset') }}</span>
            </label>
          </div>

          <!-- Program args -->
          <div class="field">
            <div class="field-label">{{ $t('programArgs') }}</div>
            <textarea class="textarea input-mono" v-model="programArgsText" rows="4" placeholder="--server.port=8080" />
          </div>

          <!-- Environment variables -->
          <div class="field">
            <div class="field-label">{{ $t('environmentVariables') }}</div>
            <div v-for="(env, i) in form.env_vars" :key="i" class="env-row">
              <input class="input input-mono env-key" v-model="env[0]" placeholder="KEY" />
              <input class="input input-mono env-val" v-model="env[1]" placeholder="VALUE" />
              <button class="btn icon-btn" @click="removeEnv(i)">
                <Icon icon="mdi:close" />
              </button>
            </div>
            <button class="btn btn-add" @click="addEnv">
              <Icon icon="mdi:plus" /> {{ $t('add') }}
            </button>
          </div>

          <!-- 运行包路径（只读） -->
          <div class="field" v-if="app">
            <div class="field-label">{{ $t('runningJarPath') }}</div>
            <input class="input input-mono" :value="displayRelPath(app.jar_path)" readonly />
          </div>

          <!-- Log path（只读，编辑模式下不允许修改） -->
          <div class="field">
            <div class="field-label">{{ $t('logPath') }}</div>
            <input class="input input-mono" :value="displayRelPath(form.log_path)" readonly placeholder="logs/app.log" />
          </div>

          <!-- Dependencies -->
          <div class="field">
            <div class="field-label">{{ $t('dependencies') }}</div>
            <div v-if="store.dependencyCandidates.length === 0" class="text-muted text-sm">
              {{ $t('noDependencyCandidates') }}
            </div>
            <div v-else class="checkbox-grid">
              <label v-for="dep in store.dependencyCandidates" :key="dep.id" class="checkbox-label">
                <input type="checkbox" :value="dep.id" v-model="form.dependencies" class="checkbox" />
                {{ dep.name }}
              </label>
            </div>
          </div>

          <!-- Advanced settings -->
          <details class="advanced">
            <summary class="advanced-summary">{{ $t('advancedSettings') }}</summary>
            <div class="advanced-body">
              <label class="checkbox-label">
                <input type="checkbox" v-model="form.auto_start" class="checkbox" />
                {{ $t('autoStart') }}
              </label>
              <div v-if="form.auto_start" class="field">
                <div class="field-label">{{ $t('startupOrder') }}</div>
                <input class="input" type="number" v-model.number="form.startup_order" min="0" />
              </div>
              <label class="checkbox-label">
                <input type="checkbox" v-model="form.auto_restart" class="checkbox" />
                {{ $t('autoRestart') }}
              </label>
              <div class="field">
                <div class="field-label">{{ $t('group') }}</div>
                <select class="input" v-model="form.group">
                  <option :value="null">{{ $t('noGroup') }}</option>
                  <option v-for="g in store.groups" :key="g.id" :value="g.name">
                    {{ g.name }}
                  </option>
                </select>
              </div>
              <div class="field">
                <div class="field-label">{{ $t('stopTimeout') }}</div>
                <input
                  class="input"
                  type="number"
                  v-model.number="form.stop_timeout_secs"
                  min="1"
                  max="600"
                />
                <div class="text-muted text-sm">{{ $t('stopTimeoutHint') }}</div>
              </div>

              <div class="field actuator-settings">
                <div class="field-label">{{ $t('actuatorSettings') }}</div>
                <input
                  class="input input-mono"
                  v-model.trim="form.actuator_url"
                  :placeholder="$t('actuatorUrlPlaceholder')"
                />
                <div class="text-muted text-sm">{{ $t('actuatorUrlHint') }}</div>
                <input
                  class="input"
                  v-model.trim="form.actuator_username"
                  :placeholder="$t('actuatorUsernamePlaceholder')"
                />
                <input
                  class="input"
                  type="password"
                  v-model="actuatorPassword"
                  :placeholder="$t('actuatorPasswordPlaceholder')"
                  autocomplete="new-password"
                />
                <div v-if="props.app?.actuator_password_set" class="text-muted text-sm">
                  {{ $t('actuatorPasswordSaved') }}
                </div>
                <label v-if="props.app?.actuator_password_set" class="checkbox-label">
                  <input type="checkbox" v-model="clearActuatorPassword" class="checkbox" />
                  {{ $t('actuatorClearPassword') }}
                </label>
                <div class="text-muted text-sm">{{ $t('actuatorCredentialHint') }}</div>
              </div>
            </div>
          </details>
        </div>

        <div class="dialog-footer">
          <button class="btn" @click="$emit('cancel')">{{ $t('cancel') }}</button>
          <button class="btn primary" @click="save" :disabled="!valid || saving">
            {{ saving ? $t('saving') : $t('save') }}
          </button>
        </div>
      </div>
    </div>
  </Teleport>
  <Teleport to="body">
    <div v-if="saveError" class="overlay" style="z-index:70" @click.self="saveError = ''">
      <div class="confirm-box">
        <div class="confirm-title"><Icon icon="mdi:alert-circle-outline" /></div>
        <p class="confirm-msg">{{ saveError }}</p>
        <div class="confirm-actions">
          <button class="btn primary" @click="saveError = ''">{{ $t('confirm') }}</button>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<script setup lang="ts">
import { ref, reactive, computed, onMounted } from 'vue'
import { Icon } from '@iconify/vue'
import { open } from '@tauri-apps/plugin-dialog'
import { isDesktop } from '@/utils/transport'
import { invoke } from '@/utils/ipc'
import { fileToBase64 } from '@/utils/file'
import { useI18n } from 'vue-i18n'
import { useSpringBootStore } from '../stores/springboot'
import type { SpringBootApp, JvmOptsTemplate, JarInfo, GcOption, GcUnsupportedReason } from '@/models/springboot'

const { t } = useI18n()

/**
 * 可选的 GC 名单（顺序与后端 `jvm_opts::GC_CHOICES` 一致）。
 *
 * 仅用于两处**拿不到后端目录**的场合：解析已存的 jvm_opts 数组、以及还没选运行时之前的
 * 兜底渲染。一旦选好运行时，可用性与「推荐」一律以后端下发的 `gc_options` 为准。
 */
const GC_CHOICES = ['G1GC', 'ParallelGC', 'ZGC', 'ShenandoahGC', 'SerialGC']

const props = withDefaults(defineProps<{
  app?: SpringBootApp | null
}>(), {
  app: null,
})

const emit = defineEmits<{
  saved: [app: SpringBootApp]
  cancel: []
}>()

const store = useSpringBootStore()
const saving = ref(false)
const saveError = ref('')
const nameError = ref('')

/** 名称输入：禁止中文，编辑模式只读由 :readonly 控制 */
function onNameInput(e: Event) {
  const v = (e.target as HTMLInputElement).value
  if (/[\u4e00-\u9fff\u3400-\u4dbf]/.test(v)) {
    nameError.value = t('nameCannotContainChinese')
    return
  }
  nameError.value = ''
  form.name = v
}

// ponytail: 展示 JDK 和 JRE，过滤掉 MySQL/Redis 等其他软件，标注类型
const jdkList = computed(() =>
  store.jdkList.filter(j => j.key === 'jre' || j.key === 'jdk')
)

// JVM structured state
const jvm = reactive<JvmOptsTemplate>({
  xms_mb: 512,
  xmx_mb: 512,
  metaspace_mb: 128,
  gc_type: 'G1GC',
  extra_flags: ['-XX:+ExitOnOutOfMemoryError', '-XX:+HeapDumpOnOutOfMemoryError', '-Dfile.encoding=UTF-8'],
})

const extraFlagsText = ref('')
const utf8Encoding = ref(true)

/**
 * GC 下拉框的可选项：由后端按所选 JDK 下发（含 supported / recommended）。
 *
 * 初值放「全部可用、无推荐」而不是空数组——用户可能先选 jar 再选运行时，
 * 中间这段时间下拉框不该是空的；选好运行时后会被 `onJdkChange` 拿到的新目录覆盖。
 */
const gcOptions = ref<GcOption[]>(
  GC_CHOICES.map(name => ({ name, supported: true, recommended: false }))
)

/** apps.json 中存的是相对 data_dir 的路径（如 springboot/{name}/app.jar），
 *  jar_path 已解析为绝对路径，需要剥离 data_dir 前缀显示相对路径 */
function displayRelPath(p: string): string {
  if (!p) return p
  // 统一正斜杠便于匹配
  const normalized = p.replace(/\\/g, '/')
  // 找最后一个 /data/ 后的部分作为相对路径
  const idx = normalized.lastIndexOf('/data/')
  if (idx >= 0) return normalized.slice(idx + 1)
  // 已经是相对路径则直接返回（统一正斜杠）
  if (!/^[A-Za-z]:\//.test(normalized) && !normalized.startsWith('/')) return normalized
  return normalized
}

function parseJvmOpts(opts: string[]): JvmOptsTemplate {
  const result: JvmOptsTemplate = { xms_mb: 512, xmx_mb: 512, metaspace_mb: 128, gc_type: 'G1GC', extra_flags: [] }
  for (const opt of opts) {
    if (opt.startsWith('-Xms')) {
      result.xms_mb = parseInt(opt.slice(4).replace(/[gm]/g, '')) || 256
    } else if (opt.startsWith('-Xmx')) {
      result.xmx_mb = parseInt(opt.slice(4).replace(/[gm]/g, '')) || 1024
    } else if (opt.startsWith('-XX:MetaspaceSize=')) {
      result.metaspace_mb = parseInt(opt.slice(18).replace('m', '')) || 128
    } else if (GC_CHOICES.some(gc => opt === `-XX:+Use${gc}`)) {
      result.gc_type = opt.slice(8) // -XX:+Use 为 8 字符，slice(8) 取出 GC 名
    } else {
      result.extra_flags.push(opt)
    }
  }
  // ponytail: gc_type 为空时回退默认值
  if (!result.gc_type) result.gc_type = 'G1GC'
  return result
}

function buildJvmOpts(): string[] {
  const extraFlags = extraFlagsText.value
    ? extraFlagsText.value.split(/\s+/).filter(Boolean)
    : [...jvm.extra_flags]
  const opts = [
    `-Xms${jvm.xms_mb}m`,
    `-Xmx${jvm.xmx_mb}m`,
    `-XX:MetaspaceSize=${jvm.metaspace_mb}m`,
    `-XX:+Use${jvm.gc_type}`,
    ...extraFlags,
  ]
  if (utf8Encoding.value && !opts.includes('-Dfile.encoding=UTF-8')) {
    opts.push('-Dfile.encoding=UTF-8')
  }
  return opts
}

	// Resource planning state
const tuning = reactive({
  totalServices: 1,
  xmsMb: 512,
  xmxMb: 512,
})
const recommendedClicked = ref(false)

function computeRegionSize(xmxMb: number): number {
  // G1 默认分 ~2048 个 region，结果取 2 的幂，限制在 1~32m
  const ideal = xmxMb / 2048
  const pow2 = Math.round(Math.log2(ideal))
  return Math.max(1, Math.min(32, Math.pow(2, pow2)))
}

function generateOptimalParams() {
  const xmx = Math.max(64, tuning.xmxMb)
  tuning.xmsMb = Math.max(64, tuning.xmsMb)
  jvm.xms_mb = tuning.xmsMb
  jvm.xmx_mb = xmx

  const regionSize = computeRegionSize(xmx)
  // ParallelGCThreads: 按堆大小递增
  const gcThreads = xmx <= 1024 ? 2 : xmx <= 4096 ? 4 : 6
  const concThreads = Math.max(1, Math.round(gcThreads / 4))
  const directMem = Math.max(64, Math.round(xmx * 0.1))

  const flags = [
    '-XX:MaxGCPauseMillis=300',
    `-XX:G1HeapRegionSize=${regionSize}m`,
    `-XX:ParallelGCThreads=${gcThreads}`,
    `-XX:ConcGCThreads=${concThreads}`,
    '-XX:MetaspaceSize=128m',
    '-XX:MaxMetaspaceSize=256m',
    '-Xss256k',
    `-XX:MaxDirectMemorySize=${directMem}m`,
    '-XX:+HeapDumpOnOutOfMemoryError',
    '-XX:HeapDumpPath=logs/heapdump.hprof',
  ]
  extraFlagsText.value = flags.join('\n')
  recommendedClicked.value = true
}

// Web 端 JAR 上传状态
const jarUploading = ref(false)
const jarUploadError = ref('')

// Form state
const form = reactive({
  jar_path: '',
  name: '',
  jdk_installed_id: '',
  port: null as number | null,
  profile: '',
  env_vars: [] as [string, string][],
  log_path: '',
  dependencies: [] as string[],
  auto_start: false,
  startup_order: 0,
  auto_restart: false,
  group: null as string | null,
  jdk_type: '',
  stop_timeout_secs: 30,
  local_ip: '',
  actuator_url: '',
  actuator_username: '',
})

const actuatorPassword = ref('')
const clearActuatorPassword = ref(false)
const programArgsText = ref('')

/** 选 jar 时探测到的元信息（Spring Boot 版本 / 所需 JDK），仅用于提示，不参与提交 */
const jarInfo = ref<JarInfo | null>(null)

/** jar 元信息读取中：此刻版本门槛还未知，放行保存等于给拦截留了个绕过窗口 */
const jarInfoLoading = ref(false)

/** 从 JDK 版本串取主版本：`21.0.11` → 21；旧命名 `1.8.0_x` → 8。取不到返回 null。 */
function jdkMajor(version: string): number | null {
  const m = /^(\d+)(?:\.(\d+))?/.exec(version.trim())
  if (!m) return null
  const first = Number(m[1])
  // 1.x 是 JDK 8 及更早的旧命名（1.8.0 → 8）
  return first === 1 && m[2] !== undefined ? Number(m[2]) : first
}

/** 当前选中的运行时（可能是 JDK 也可能是 JRE） */
const selectedRuntime = computed(() =>
  store.jdkList.find(j => j.id === form.jdk_installed_id) ?? null
)

const isJre = computed(() => selectedRuntime.value?.key === 'jre')

/** 所选运行时的 Java 主版本；未选或取不到时为 null */
const selectedJdkMajor = computed(() =>
  selectedRuntime.value ? jdkMajor(selectedRuntime.value.version) : null
)

/** 官方兼容区间的展示文案：有上限显示 `官方兼容 Java 17–25`，没上限退回 `需 Java 17+` */
const compatRangeText = computed(() => {
  const min = jarInfo.value?.min_jdk
  if (!min) return ''
  const max = jarInfo.value?.max_jdk
  return max
    ? t('jarCompatRange', { min: String(min), max: String(max) })
    : t('jarNeedsJdk', { n: String(min) })
})

/**
 * 所选运行时是否低于该 jar 的要求（Spring Boot 3.x/4.x 需 Java 17+）。
 *
 * ⚠️ 门槛是**运行时版本**要求，与 JDK/JRE 类型无关：JRE 17 足以跑 Boot 3.x，
 * 而 JRE 8 跑 Boot 4.x 同样 UnsupportedClassVersionError。所以这里**只比版本、
 * 不看类型**——对 JRE 做豁免会放进一个启动即崩的配置。
 */
const jdkTooOld = computed(() => {
  const floor = jarInfo.value?.min_jdk
  if (!floor) return false
  const major = selectedJdkMajor.value
  return major !== null && major < floor
})

/**
 * 所选运行时是否**高于**官方兼容上限（如 Spring Boot 3.0 配 JDK 25）。
 *
 * 上限只是「官方测试到哪」，超出不代表跑不起来（顶多是第三方库不认新字节码），
 * 所以这里只驱动一条黄色提示，**不参与 `save()` 的拦截**。
 */
const jdkAboveRange = computed(() => {
  const max = jarInfo.value?.max_jdk
  const major = selectedJdkMajor.value
  if (!max || major === null) return false
  return major > max
})

/**
 * jar 的构建 JDK（MANIFEST `Build-Jdk`）与所选运行时不一致时的「最佳搭配」提示。
 *
 * ⚠️ 构建 JDK ≠ 运行门槛（同一份源码能用 `--release 17` 在 JDK 21 上编出 v61 字节码），
 * 所以只是建议：选得比它低时给黄色警告（有真实风险），选得比它高时给中性说明。
 */
const buildJdkHint = computed<{ level: 'warn' | 'hint'; text: string } | null>(() => {
  const built = jarInfo.value?.build_jdk
  const major = selectedJdkMajor.value
  if (!built || major === null || major === built) return null
  const params = { b: String(built), cur: String(major) }
  return major < built
    ? { level: 'warn', text: t('jarBuiltWithJdkLower', params) }
    : { level: 'hint', text: t('jarBuiltWithJdkHigher', params) }
})

/** 所选 JDK 主版本 → 该版本的 GC 推荐说明（未选运行时则不显示） */
const gcHint = computed(() => {
  const v = selectedJdkMajor.value
  if (v === null) return ''
  if (v <= 10) return t('gcHintJdk8')
  if (v <= 16) return t('gcHintJdk11')
  if (v <= 20) return t('gcHintJdk17')
  if (v <= 23) return t('gcHintJdk21')
  return t('gcHintJdk24')
})

/**
 * 当前选中的 GC 在该 JDK 上不可用时的**原因**——只在「编辑旧应用」时可能出现
 * （新建走下拉框已经禁用了不可用项）。此时启动会直接失败，所以给红色提示。
 *
 * 原因必须区分开：版本不够是「换高版本 JDK」，厂商不带（Oracle 不含 Shenandoah）
 * 则是「换版本也没用」——两种说法混成一句会让用户白折腾一轮。
 */
const gcUnsupportedReason = computed<GcUnsupportedReason | null>(() => {
  const opt = gcOptions.value.find(o => o.name === jvm.gc_type)
  if (!opt || opt.supported) return null
  return opt.unsupported_reason ?? 'version'
})

/** 下拉框里禁用项的后缀文案（可用项返回空串） */
function gcUnsupportedLabel(gc: GcOption): string {
  if (gc.supported) return ''
  return gc.unsupported_reason === 'vendor' ? t('gcUnsupportedVendor') : t('gcUnsupportedVersion')
}

const valid = computed(() => {
  if (jarInfoLoading.value) return false
  if (nameError.value) return false
  if (props.app) return form.name.trim() !== '' && form.jdk_installed_id !== ''
  return form.jar_path.trim() !== '' && form.name.trim() !== '' && form.jdk_installed_id !== '' && recommendedClicked.value
})

/** 检查名称是否已被其他应用使用 */
function isNameDuplicate(name: string, excludeId?: string): boolean {
  return store.apps.some(a => a.name.trim().toLowerCase() === name.trim().toLowerCase() && a.id !== excludeId)
}

onMounted(async () => {
  store.fetchJdkList()
  store.fetchDependencyCandidates()
  store.fetchGroups()

  if (props.app) {
    // ponytail: 编辑模式下 jar_path 留空（上传框干净），当前 jar 路径通过 app.jar_path 显示
    form.name = props.app.name
    form.jdk_installed_id = props.app.jdk_installed_id
    form.port = props.app.port
    form.profile = props.app.profile
    form.env_vars = props.app.env_vars.map(e => [...e] as [string, string])
    form.log_path = props.app.log_path
    form.dependencies = [...props.app.dependencies]
    form.auto_start = props.app.auto_start
    form.startup_order = props.app.startup_order
    form.auto_restart = props.app.auto_restart
    form.group = props.app.group
    form.jdk_type = props.app.jdk_type
    form.stop_timeout_secs = props.app.stop_timeout_secs
    form.local_ip = props.app.local_ip ?? ''
    form.actuator_url = props.app.actuator_url ?? ''
    form.actuator_username = props.app.actuator_username ?? ''
    programArgsText.value = props.app.program_args.join('\n')

    const parsed = parseJvmOpts(props.app.jvm_opts)
    jvm.xms_mb = parsed.xms_mb
    jvm.xmx_mb = parsed.xmx_mb
    tuning.xmsMb = parsed.xms_mb
    tuning.xmxMb = parsed.xmx_mb
    jvm.metaspace_mb = parsed.metaspace_mb
    jvm.gc_type = parsed.gc_type || 'G1GC'
    jvm.extra_flags = parsed.extra_flags
    extraFlagsText.value = parsed.extra_flags.join(' ')
    utf8Encoding.value = props.app.jvm_opts.includes('-Dfile.encoding=UTF-8')
    recommendedClicked.value = true

    // 编辑模式下 jar 已在位：直接读它的元信息，显示框架版本与所需 JDK
    if (props.app.jar_path) {
      jarInfoLoading.value = true
      try {
        jarInfo.value = await store.readJarInfo(props.app.jar_path)
      } catch (e) {
        console.error('读取 JAR 信息失败:', e)
      } finally {
        jarInfoLoading.value = false
      }
    }

    // 编辑模式不会触发 onJdkChange，这里单独取一次 GC 目录用于置灰与「推荐」标注。
    // 只补目录、**不覆盖已保存的参数**——否则一打开就把用户的堆大小/参数重置了。
    try {
      const rec = await store.getRecommendedOpts(form.jdk_installed_id)
      gcOptions.value = rec.gc_options
    } catch (e) {
      console.error('读取 GC 目录失败:', e)
    }
  }
})

/** 选中/上传 JAR 后的公共处理：设路径与名称、读端口、识别 Spring Boot 版本 */
async function applyJarPath(path: string, displayName: string) {
  form.jar_path = path
  if (!form.name) {
    form.name = displayName.replace(/\.jar$/i, '')
  }
  // ponytail: 自动从 JAR 内 application.yml/properties 读取端口
  try {
    const port = await store.readJarPort(path)
    if (port !== null && port > 0) form.port = port
  } catch (e) {
    console.error('读取 JAR 端口失败:', e)
  }
  // 识别构建该 JAR 的 Spring Boot 版本 → 提示所需运行时
  // （3.x/4.x 需 17+，选错会在启动时直接 UnsupportedClassVersionError）
  jarInfoLoading.value = true
  try {
    jarInfo.value = await store.readJarInfo(path)
  } catch (e) {
    console.error('读取 JAR 信息失败:', e)
    jarInfo.value = null
  } finally {
    jarInfoLoading.value = false
  }
}

/** 桌面端：Tauri dialog 选本地文件 */
async function selectJar() {
  const selected = await open({
    multiple: false,
    filters: [{ name: 'JAR', extensions: ['jar'] }],
  })
  if (selected && typeof selected === 'string') {
    const parts = selected.split(/[\\/]/)
    await applyJarPath(selected, parts[parts.length - 1] || '')
  }
}

/** Web 端：读浏览器文件为 base64 → 上传到服务器落盘 → 用返回的服务端路径继续 */
async function onWebJarSelected(e: Event) {
  const input = e.target as HTMLInputElement
  const file = input.files?.[0]
  if (!file) return
  jarUploadError.value = ''
  jarUploading.value = true
  try {
    const dataBase64 = await fileToBase64(file)
    const savedPath = await invoke<string>('upload_jar_file', { name: file.name, dataBase64 })
    await applyJarPath(savedPath, file.name)
  } catch (err) {
    console.error('Web JAR 上传失败:', err)
    jarUploadError.value = typeof err === 'string' ? err : String(err)
  } finally {
    jarUploading.value = false
    input.value = '' // 允许重复选同一文件
  }
}

async function onJdkChange() {
  if (!form.jdk_installed_id) return
  try {
    const recommended = await store.getRecommendedOpts(form.jdk_installed_id)
    jvm.xms_mb = recommended.xms_mb
    jvm.xmx_mb = recommended.xmx_mb
    tuning.xmsMb = recommended.xms_mb
    tuning.xmxMb = recommended.xmx_mb
    jvm.metaspace_mb = recommended.metaspace_mb
    jvm.gc_type = recommended.gc_type
    // 目录随推荐值一起换：换了 JDK 之后能选的 GC 也变了（如 JDK 8 下 ZGC 不可用）
    gcOptions.value = recommended.gc_options
    extraFlagsText.value = recommended.extra_flags.join(' ')
    const selected = store.jdkList.find(j => j.id === form.jdk_installed_id)
    form.jdk_type = selected?.key === 'jdk' ? 'jdk' : 'jre'
  } catch (e) {
    console.error('Failed to get recommended JVM opts:', e)
  }
}

function addEnv() {
  form.env_vars.push(['', ''])
}

function removeEnv(index: number) {
  form.env_vars.splice(index, 1)
}

async function save() {
  if (!valid.value || saving.value) return

  // 阻挡低于门槛的运行时保存。门槛来自 jar 的 Spring Boot 版本（3.x/4.x 需 17+），
  // 是**运行时**要求——JRE 与 JDK 一视同仁，所以这里不按类型豁免。
  if (jdkTooOld.value) {
    saveError.value = t('jdkTooOldBlockedSave', {
      cur: selectedRuntime.value?.version ?? '',
      n: jarInfo.value?.min_jdk ?? '',
    })
    return
  }

  // 名称重复校验
  const dupId = props.app ? props.app.id : undefined
  if (isNameDuplicate(form.name, dupId)) {
    saveError.value = t('appNameAlreadyExists', { name: form.name.trim() })
    saving.value = false
    return
  }
  saving.value = true
  saveError.value = ''
  try {
    const jvmOpts = buildJvmOpts()
    const programArgs = programArgsText.value
      ? programArgsText.value.split('\n').map(s => s.trim()).filter(Boolean)
      : []

    // ponytail: port 可为 null，向后端传 None
    const safePort = typeof form.port === 'number' && form.port > 0 ? form.port : null

    if (props.app) {
      const updated = await store.updateApp(props.app.id, {
        name: form.name,
        jdk_installed_id: form.jdk_installed_id,
        jvm_opts: jvmOpts,
        program_args: programArgs,
        profile: form.profile,
        env_vars: form.env_vars,
        port: safePort,
        log_path: form.log_path,
        dependencies: form.dependencies,
        auto_start: form.auto_start,
        startup_order: form.startup_order,
        auto_restart: form.auto_restart,
        jdk_type: form.jdk_type,
        group: form.group,
        stop_timeout_secs: form.stop_timeout_secs,
        local_ip: form.local_ip,
        actuator_url: form.actuator_url,
        actuator_username: form.actuator_username,
        actuator_password: clearActuatorPassword.value ? '' : (actuatorPassword.value || undefined),
      })
      emit('saved', updated)
    } else {
      const created = await store.createApp({
        jar_path: form.jar_path,
        name: form.name,
        jdk_installed_id: form.jdk_installed_id,
        jvm_opts: jvmOpts,
        program_args: programArgs,
        profile: form.profile,
        env_vars: form.env_vars,
        port: safePort,
        log_path: form.log_path,
        dependencies: form.dependencies,
        auto_start: form.auto_start,
        startup_order: form.startup_order,
        auto_restart: form.auto_restart,
        jdk_type: form.jdk_type,
        group: form.group,
        stop_timeout_secs: form.stop_timeout_secs,
        local_ip: form.local_ip,
        actuator_url: form.actuator_url,
        actuator_username: form.actuator_username,
        actuator_password: actuatorPassword.value || undefined,
      })
      emit('saved', created)
    }
  } catch (e: any) {
    saveError.value = typeof e === 'string' ? e : (e?.message || t('saveFailed'))
  } finally {
    saving.value = false
  }
}
</script>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 50;
  display: flex;
  align-items: center;
  justify-content: center;
  background: oklch(0 0 0 / 0.5);
  backdrop-filter: blur(4px);
  animation: fade 0.15s ease-out;
}
@keyframes fade {
  from { opacity: 0; }
  to { opacity: 1; }
}
.dialog {
  width: 520px;
  max-height: 85vh;
  border-radius: 10px;
  border: 1px solid var(--color-border);
  background: var(--color-card);
  box-shadow: var(--shadow-popover);
  display: flex;
  flex-direction: column;
}
.dialog-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 20px 20px 0;
}
.dialog-title {
  font-size: 15px;
  font-weight: 600;
  display: flex;
  align-items: center;
  gap: 10px;
}

.dialog-body {
  overflow-y: auto;
  padding: 16px 20px 0;
  flex: 1;
}
.dialog-footer {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding: 14px 20px;
  border-top: 1px solid var(--color-border);
}
.field {
  margin-bottom: 14px;
}
.field-label {
  font-size: 12px;
  color: var(--color-muted-foreground);
  margin-bottom: 6px;
}
.section-title {
  font-size: 13px;
  font-weight: 600;
  margin-bottom: 10px;
  padding-bottom: 6px;
  border-bottom: 1px solid var(--color-border);
}
.input {
  width: 100%;
  height: 34px;
  padding: 0 10px;
  background: var(--color-muted);
  border: 1px solid transparent;
  border-radius: 6px;
  color: var(--color-foreground);
  font-size: 13px;
  outline: none;
  box-sizing: border-box;
}
.input:focus {
  border-color: var(--color-primary);
}
.input[readonly] {
  color: var(--color-muted-foreground);
}
.input-mono {
  font-family: ui-monospace, 'Cascadia Code', 'JetBrains Mono', 'Consolas', monospace;
  font-size: 12px;
}
.textarea {
  width: 100%;
  padding: 8px 10px;
  background: var(--color-muted);
  border: 1px solid transparent;
  border-radius: 6px;
  color: var(--color-foreground);
  font-size: 13px;
  outline: none;
  resize: vertical;
  box-sizing: border-box;
  line-height: 1.4;
  white-space: pre-wrap;
  overflow-wrap: break-word;
}
.textarea:focus {
  border-color: var(--color-primary);
}
.grid-2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.grid-3 {
  display: grid;
  grid-template-columns: 1fr 1fr 1fr;
  gap: 10px;
}
.file-row {
  display: flex;
  gap: 8px;
  align-items: center;
}
/* Web 端上传按钮：label 包住隐藏的 file input，点击即触发选文件 */
.upload-btn {
  position: relative;
  cursor: pointer;
  white-space: nowrap;
}
.file-input {
  position: absolute;
  inset: 0;
  opacity: 0;
  width: 100%;
  cursor: pointer;
}
.flex-1 {
  flex: 1;
}
.env-row {
  display: flex;
  gap: 6px;
  align-items: center;
  margin-bottom: 6px;
}
.env-key {
  flex: 2;
  min-width: 0;
}
.env-val {
  flex: 3;
  min-width: 0;
}
.checkbox-grid {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.checkbox-label {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  cursor: pointer;
  padding: 4px 8px;
  border-radius: 4px;
  transition: background 0.15s;
}
.checkbox-label:hover {
  background: var(--color-muted);
}
.checkbox {
  accent-color: var(--color-primary);
}
.advanced {
  margin-bottom: 14px;
  border: 1px solid var(--color-border);
  border-radius: 6px;
  overflow: hidden;
}
.advanced-summary {
  font-size: 12px;
  font-weight: 600;
  padding: 8px 12px;
  cursor: pointer;
  background: var(--color-muted);
  color: var(--color-muted-foreground);
}
.advanced-summary:hover {
  color: var(--color-foreground);
}
.advanced-body {
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.text-muted {
  color: var(--color-muted-foreground);
}
.text-sm {
  font-size: 12px;
}
.btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 12px;
  border-radius: 6px;
  cursor: pointer;
  font-size: 13px;
  border: 1px solid var(--color-border);
  background: var(--color-card);
  color: var(--color-foreground);
  white-space: nowrap;
}
.btn:hover {
  background: var(--color-muted);
}
.btn.primary {
  background: var(--color-primary);
  color: var(--color-primary-foreground);
  border-color: var(--color-primary);
}
.btn.primary:hover {
  background: color-mix(in oklch, var(--color-primary) 88%, var(--color-background));
}
.btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.icon-btn {
  width: 32px;
  padding: 0;
  justify-content: center;
  flex-shrink: 0;
}
.btn-add {
  width: 100%;
  justify-content: center;
  border-style: dashed;
  color: var(--color-muted-foreground);
  font-size: 12px;
}
.btn-add:hover {
  color: var(--color-foreground);
  border-color: var(--color-primary);
}
select.input {
  appearance: auto;
}
.error-banner {
  margin: 0 20px;
  padding: 8px 12px;
  background: #fef2f2;
  color: #b91c1c;
  border-radius: 6px;
  font-size: 12px;
}
.mt-1 { margin-top: 4px; }
.text-xs { font-size: 12px; }
.text-destructive { color: #b91c1c; }
/* 提示级（非错误）：官方兼容上限之外、构建 JDK 不一致这类「能跑但要注意」的信息 */
.text-warning { color: #b45309; }
.border-destructive { border-color: #b91c1c !important; }
.hint { font-size: 11px; color: var(--color-muted-foreground); }
</style>
