// 前端 .vue 组件的结构性回归守卫。
// 这些平台的交互只能在浏览器里手点（SSR 不跑 onMounted / 无法驱动 v-model），
// 但回归点都是"某段代码必须存在/不能存在"，用源码断言就能挡住改坏。
// 源码断言只在契约变化时才需要改动，改动前请确认你确实改变了这里的契约。
import assert from 'node:assert/strict'
import test from 'node:test'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8').replace(/\r\n/g, '\n')

/** 去掉 // 行注释：断言看的是代码行为，注释里出现的同名符号不该影响顺序判断 */
const code = (text) => text.replace(/^\s*\/\/.*$/gm, '')

test('PerformancePage takes max through maxValue instead of spreading thousands of arguments', () => {
  const src = read('../src/modules/system-monitor/pages/PerformancePage.vue')
  assert.match(src, /import\s*\{[^}]*\bmaxValue\b[^}]*\}\s*from\s*'@\/utils\/liveChart'/)
  assert.match(src, /max:maxValue\(rates\.rx,1024\)/)
  assert.match(src, /Math\.max\(1024,maxValue\(values\(d\)\),maxValue\(values\(d,true\)\)\)/)
  // 1h 窗口 + 250ms 采样 ≈ 14,401 点：任何 Math.max(...x) 都是爆栈隐患
  assert.equal(/Math\.max\([^()]*\.\.\./.test(src), false, 'Math.max spread is forbidden here')
  // 迷你图（spark）必须先降采样再出点
  assert.match(src, /compactChartPoints\(points\)/)
})

test('SettingsPage opens the web UI with the port currently typed in the input', () => {
  const src = read('../src/modules/settings/pages/SettingsPage.vue')
  assert.match(src, /webPortFor\(integerInputs\.web_port,\s*settingsStore\.settings\?\.web_port\)/)
  assert.equal(
    /settingsStore\.settings\?\.web_port \?\?/.test(src),
    false,
    'openWebUi must not fall back to the 400ms-debounced setting',
  )
  // 自动保存的 watch 依赖必须覆盖整数字段（漏掉 integerInputs 会让端口等字段改完不保存）
  const watchBlock = src.slice(src.indexOf('watch(\n  [closeActionValue'))
  const deps = watchBlock.slice(0, watchBlock.indexOf('],'))
  assert.ok(deps.includes('closeActionValue'), 'auto-save watch block not found')
  assert.ok(deps.includes('integerInputs'), 'integerInputs missing from auto-save deps')
  assert.ok(deps.includes('webEnabledValue'), 'webEnabledValue missing from auto-save deps')
})

test('SiteEditDialog lets a new site edit and save the source view', () => {
  const src = read('../src/modules/website-manager/components/SiteEditDialog.vue')
  // 新建站点写入预览后必须放行 sourceReady，否则 textarea 永久只读、保存按钮永久置灰
  const watcher = code(src.slice(src.indexOf('watch(tab')))
  const isNewBranch = watcher.slice(watcher.indexOf('if (props.isNew)'), watcher.indexOf('} else {'))
  assert.ok(isNewBranch.includes('generateNginxPreview'), 'new-site preview branch not found')
  assert.ok(isNewBranch.includes('sourceReady.value = true'), 'isNew branch must unlock sourceReady')
  // 新建站点还未落库：set_site_conf 按 id 找站点会失败，必须先 save_website 再写源码
  const save = code(src.slice(src.indexOf('async function save()'), src.indexOf('// 解除手写模式')))
  // 名称校验：新建站点即使从源码视图保存也必须校验（空名落库 = 打不开的站点）；
  // 已有站点在源码视图下不校验，保持原有行为。
  assert.ok(
    save.includes("(tab.value === 'form' || props.isNew) && !validateName()"),
    'new sites must validate the name even when saving from the source tab',
  )
  const sourceBranch = save.slice(save.indexOf("if (tab.value === 'source')"), save.indexOf('} else {'))
  assert.ok(sourceBranch.includes('save_website'), 'source-tab save must create the site first')
  assert.ok(
    sourceBranch.indexOf('save_website') < sourceBranch.indexOf('set_site_conf'),
    'save_website must run before set_site_conf',
  )
})

test('SiteEditDialog keeps the source tab locked for new sites, waits for the ref and shows name errors', () => {
  const src = read('../src/modules/website-manager/components/SiteEditDialog.vue')
  // F-1=A：新建站点不开放源码 Tab（后端按 id 找站点，未落库的站点写不了源码）
  assert.match(src, /:disabled="isNew"/)
  // nextTick 必须在 <script setup> 里正确引入，否则 isNew 分支等不到 textarea ref
  assert.match(src, /import\s*\{[^}]*\bnextTick\b[^}]*\}\s*from\s*'vue'/)
  const watcher = code(src.slice(src.indexOf('watch(tab')))
  const isNewBranch = watcher.slice(watcher.indexOf('if (props.isNew)'), watcher.indexOf('} else {'))
  assert.ok(isNewBranch.includes('await nextTick()'), 'isNew branch must wait for the textarea ref')
  assert.ok(
    isNewBranch.indexOf('await nextTick()') < isNewBranch.indexOf('sourceText.value.value'),
    'nextTick must run before the preview is written',
  )
  assert.ok(isNewBranch.includes('cancelled'), 'detach/cancel guard must survive the await')
  // F-2：名称校验失败时源码页也要能看到 nameError（表单页已有同名提示）
  const sourceView = src.slice(
    src.indexOf('class="body source-view"'),
    src.indexOf('<textarea ref="sourceText"'),
  )
  assert.ok(sourceView.includes('v-if="nameError"'), 'source view must render nameError')
})

test('SiteEditDialog clears nameError on tab switch and saves source with the created site id', () => {
  const src = read('../src/modules/website-manager/components/SiteEditDialog.vue')
  // 切页签必须清掉上一次的名称校验错误，否则源码页会显示过期红字
  const watcher = code(src.slice(src.indexOf('watch(tab')))
  const head = watcher.slice(0, watcher.indexOf("if (t === 'source')"))
  assert.ok(head.includes("nameError.value = ''"), 'tab watcher must reset nameError')
  // 新建站点的源码保存：set_site_conf 必须用 save_website 返回的 id，而不是 props.site.id
  const save = code(src.slice(src.indexOf('async function save()'), src.indexOf('// 解除手写模式')))
  const sourceBranch = save.slice(save.indexOf("if (tab.value === 'source')"), save.indexOf('} else {'))
  assert.match(sourceBranch, /const\s+created\s*=\s*await\s+invoke<Site>\('save_website'/)
  assert.ok(sourceBranch.includes('created.id'), 'source save must reuse the id returned by save_website')
  assert.equal(
    /set_site_conf',\s*\{\s*id:\s*props\.site\.id/.test(sourceBranch),
    false,
    'set_site_conf must not use props.site.id for a freshly created site',
  )
})

test('useRunningSoftware detaches listeners from onUnmounted', () => {
  const src = code(read('../src/composables/useRunningSoftware.ts'))
  assert.match(src, /export function attachRunningSoftware\(/)
  const mounted = src.slice(src.indexOf('onMounted('), src.indexOf('onUnmounted('))
  assert.ok(mounted.includes('attachRunningSoftware('), 'onMounted must attach the listeners')
  const unmounted = src.slice(src.indexOf('onUnmounted('))
  assert.ok(unmounted.includes('.()'), 'onUnmounted must call the detach function')
  assert.match(src, /detachListeners\?\.\(\)/, 'onUnmounted must invoke detach')
})

test('App surfaces the leftover old-version directory even after switching pages during an upgrade', () => {
  const src = code(read('../src/App.vue'))
  assert.match(src, /installStore\.lastCompleted/)
  // 后端 install-progress 的 completed 事件带 leftover_path（旧版本目录删不掉时的路径）
  assert.match(src, /payload\.leftover_path/, 'install-progress completed must read leftover_path')
  assert.match(src, /toast\(/, 'leftover_path must be surfaced to the user')
  // 必须走 8s 的长提示（默认 3s 读不完一整条带路径的文案）
  assert.match(
    src,
    /toast\(\s*t\('upgradeLeftoverLeft',\s*\{\s*path:\s*payload\.leftover_path\s*\}\s*\),\s*'err',\s*8000\)/,
    'leftover_path must raise a long-lived error toast',
  )
  assert.match(src, /upgradeLeftoverLeft/)
})

test('SiteEditDialog refuses to save HTTPS without any certificate', () => {
  const src = read('../src/modules/website-manager/components/SiteEditDialog.vue')
  const save = code(src.slice(src.indexOf('async function save()'), src.indexOf('// 解除手写模式')))
  // `listen 443 ssl;` 缺 ssl_certificate 会让 nginx -t 失败：表单保存前必须拦下来。
  // ACME 待签发（sslNeedIssue）不拦——那条路径会把 enabled 归一化成 false 再自动签发。
  assert.ok(
    save.includes('!sslNeedIssue.value && form.value.ssl.enabled && !form.value.ssl.cert_path'),
    'form save must block HTTPS without a certificate (but not the ACME pending path)',
  )
  assert.ok(save.includes("t('sslCertRequired')"), 'the blocked save must show sslCertRequired')
})

test('PerformancePage line() compacts long series before smoothing', () => {
  const src = read('../src/modules/system-monitor/pages/PerformancePage.vue')
  const line = code(src.slice(src.indexOf('function line('), src.indexOf('function spark(')))
  assert.ok(line.includes('compactChartPoints(segment)'), 'long segments must be compacted by pixel column')
  assert.ok(
    line.indexOf('compactChartPoints(segment)') < line.indexOf('smoothSegment('),
    'compaction must happen before smoothing',
  )
  assert.ok(line.includes('chartWidth.value'), 'compaction threshold comes from the chart width')
})

test('SoftwareInstanceRow routes every action button through the shared operation guard', () => {
  const src = code(read('../src/modules/software-manager/components/SoftwareInstanceRow.vue'))
  assert.match(src, /import\s*\{[^}]*operationAllowed[^}]*\}\s*from\s*'@\/utils\/softwareOpsGuard'/)
  // 八个独立操作按钮的 disabled 依据必须走 operationAllowed
  // （startup/deps 复用 canStartupSettings = canConfig 的 'config' 守卫，权限相同）
  for (const op of ['start', 'stop', 'upgrade', 'config', 'log', 'backup', 'reset', 'uninstall']) {
    assert.ok(
      src.includes(`operationAllowed(props.software.status, '${op}'`),
      `按钮 ${op} 未走 operationAllowed 守卫`,
    )
  }
  assert.match(src, /canStartupSettings\s*=\s*computed\(\(\)\s*=>\s*canConfig\.value\)/, 'startup/deps must inherit the config guard')
  // 日志/备份/重置必须各自独立判定，不得再共用一个 canOps（共用会放行运行中备份/重置）
  assert.equal(/\bcanOps\b/.test(src), false, 'canOps must not be reused — operations now have distinct guards')
})

test('global styles disable text selection but keep log/code/inputs selectable', () => {
  const src = read('../src/styles/main.css')
  assert.match(src, /body[\s\S]*?user-select:\s*none/)
  for (const sel of ['input', 'textarea', 'code', 'pre', '.log-line']) {
    assert.ok(src.includes(sel), `selection exemption for ${sel} missing`)
  }
})

test('boot splash shows only the loading label and a progress bar', () => {
  const src = read('../src/App.vue')
  assert.ok(src.includes("$t('bootLoading')"), 'splash must use the boot loading label')
  assert.ok(src.includes('class="boot-progress"'), 'splash must render a progress bar')
  assert.match(src, /@keyframes boot-progress/, 'progress bar must be animated')
  assert.equal(/bootLoadingMonitor/.test(src), false, 'splash must not name monitor data')
  for (const path of ['../src/locales/zh-CN.ts', '../src/locales/en-US.ts']) {
    assert.match(read(path), /bootLoading:/, `${path} missing bootLoading`)
    assert.equal(/bootLoadingMonitor:/.test(read(path)), false, `${path} keeps an unused boot label`)
  }
})

test('App starts system sampling while the OPX splash is visible and waits for the first sample', () => {
  const src = code(read('../src/App.vue'))
  const mounted = src.slice(src.indexOf('onMounted(async () => {'), src.indexOf('onUnmounted(() => {'))
  const start = mounted.indexOf('systemStore.startPolling()')
  const first = mounted.indexOf('systemStore.fetchAll()')
  const settings = mounted.indexOf('await settingsStore.loadSettings()')
  assert.ok(first >= 0, 'first sample must be started in onMounted')
  assert.ok(start >= 0, 'system polling must be started in onMounted')
  assert.ok(settings >= 0, 'settings load must remain in onMounted')
  assert.ok(
    first < settings && start < settings,
    'system sampling must begin before awaiting settings so the cold sample overlaps the splash',
  )
  const afterSettings = mounted.slice(settings)
  const wait = afterSettings.search(/Promise\.race\(\[\s*firstSample/)
  const boot = afterSettings.indexOf('booting.value = false')
  assert.ok(wait >= 0, 'splash must wait for the first sample (with a timeout)')
  assert.ok(wait < boot, 'splash must hide only after the first sample or timeout')
})

// ---------------- 从远端恢复（04 Spec §3.5 / §4.10）结构性守卫 ----------------

test('remote-restore section is desktop-only and listens to both restore events via transport', () => {
  const src = read('../src/modules/settings/components/BackupSyncTab.vue')
  assert.match(src, /<section v-if="isDesktop" class="remote-restore">/, '整区必须 v-if="isDesktop"（三条命令 409 desktop_only）')
  assert.match(src, /import\s*\{[^}]*\blisten\b[^}]*\}\s*from\s*'@\/utils\/transport'/)
  assert.ok(src.includes("listen<BackupRestoreProgressEvent>('backup-restore-progress'"), '必须订阅进度事件')
  assert.ok(src.includes("listen<BackupRestoreCompletedEvent>('backup-restore-completed'"), '必须订阅完成事件')
  assert.ok(src.includes('unlistenProgress?.()') && src.includes('unlistenCompleted?.()'), 'onUnmounted 必须退订两个事件')
  // 事件 payload 的 error_code 是裸 i18n:key，必须保留供 translateError/isRetryableCode 使用
  assert.ok(src.includes('completedEvent.value = e.payload'), '完成事件 payload 必须保留')
})

test('remote restore commands go through the single @/utils/ipc entry', () => {
  const api = read('../src/api/backupTransfer.ts')
  assert.match(api, /import\s*\{\s*invoke\s*\}\s*from\s*'@\/utils\/ipc'/)
  assert.equal(/from\s*'@tauri-apps\/api\/core'/.test(api), false, '禁止绕过 ipc.ts 直接 invoke')
  assert.ok(api.includes("invoke<RemoteBackupEntry[]>('list_remote_backups', { destId })"))
  assert.ok(api.includes("invoke<DownloadResult>('download_remote_backup', { destId, remoteKey, targetInstalledId })"))
  assert.ok(api.includes("invoke<SnapshotMeta>('import_remote_manifest', { destId, remoteKey, targetInstalledId, manual })"))
  const model = read('../src/models/backupTransfer.ts')
  assert.match(model, /export type\s*\{\s*SnapshotMeta\s*\}\s*from\s*'@\/models\/software'/, 'SnapshotMeta 必须复用，不得另造字段')
})

test('remote-restore section renders loading / empty / error / success states with retry gating', () => {
  const src = read('../src/modules/settings/components/BackupSyncTab.vue')
  const section = src.slice(src.indexOf('class="remote-restore"'), src.lastIndexOf('</template>'))
  assert.ok(section.includes('class="skeleton-list"'), '加载态必须有骨架')
  assert.ok(section.includes("$t('backupTransferRemoteNoBackup')"), '空态必须有 backupTransferRemoteNoBackup')
  assert.ok(section.includes('class="error-state"'), '错误态必须就地')
  assert.ok(section.includes('v-if="remoteRetryable"'), '列表错误仅可重试类给重试')
  assert.ok(section.includes('v-if="restoreRetryable && !downloading"'), '下载错误仅可重试类给重试')
  assert.ok(section.includes('manifestSourceLabel(manifestApplied)'), '成功态必须就地显示 manifest_source 标记')
  assert.ok(section.includes('class="progress-track"'), '下载中必须有唯一进度条')
  assert.equal(/取消下载|cancelRemoteDownload/.test(section), false, 'MVP 不画取消下载按钮')
})

test('manual snapshot form covers every ManualSnapshotMeta field and keeps data on failure', () => {
  const src = read('../src/modules/settings/components/BackupSyncTab.vue')
  const form = src.slice(src.indexOf('class="manual-meta"'), src.indexOf('</section>'))
  for (const field of ['source_key', 'source_version', 'created_at', 'name', 'note']) {
    assert.ok(form.includes(`manualForm.${field}`), `手动补录缺少字段 ${field}`)
  }
  assert.ok(form.includes('type="datetime-local"'), 'created_at 必须是 datetime-local')
  assert.ok(form.includes('readonlyMeta.snapshot_id') && form.includes('readonlyMeta.size_bytes'), '只读展示 snapshot_id/size_bytes')
  assert.ok(form.includes('manualMajorVersion'), '只读展示由 source_version 计算的 major_version')
  assert.ok(form.includes("$t('backupTransferManualMetaTitle')") && form.includes("$t('backupTransferManualMetaHint')"))
  const submit = src.slice(src.indexOf('async function submitManual()'), src.indexOf('onMounted(async () => {'))
  assert.ok(submit.includes('await importRemoteManifest('), '提交必须调 importRemoteManifest')
  assert.ok(submit.includes("toRfc3339(manualForm.created_at)"), 'created_at 必须补时区成 RFC3339')
  assert.ok(submit.includes('manualError.value = translate(String(e))'), '失败必须就地提示')
  assert.equal(/catch \(e\)[\s\S]*?resetManualForm\(\)/.test(submit), false, '失败不得清空表单')
})

// ---------------- 整机快照与灾难还原（01-spec §4/§7 / 02-ui-design）结构性守卫 ----------------

test('fullmachine section is desktop-only and listens to the two authoritative events', () => {
  const src = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.match(src, /<section v-if="isDesktop" class="fullmachine-snapshot">/, '整机区必须 v-if="isDesktop"')
  assert.ok(src.includes("listen<FullMachineProgress>('fullmachine-progress'"), '必须订阅进度事件')
  assert.ok(src.includes("listen<FullMachineCompleted>('fullmachine-completed'"), '必须订阅完成事件')
  assert.equal(src.includes('fullmachine-restore-progress'), false, '废弃事件名禁止出现')
  assert.ok(src.includes('unlistenFmProgress?.()') && src.includes('unlistenFmCompleted?.()'), 'onUnmounted 必须退订两个事件')
})

test('fullmachine commands go through the single @/utils/ipc entry', () => {
  const api = read('../src/api/fullmachine.ts')
  assert.match(api, /import\s*\{\s*invoke\s*\}\s*from\s*'@\/utils\/ipc'/)
  assert.equal(/from\s*'@tauri-apps\/api\/core'/.test(api), false, '禁止绕过 ipc.ts 直接 invoke')
  for (const cmd of [
    'create_fullmachine_snapshot', 'list_fullmachine_snapshots', 'upload_fullmachine_snapshot',
    'delete_fullmachine_snapshot',
    'download_and_restore_fullmachine', 'get_fullmachine_schedule', 'set_fullmachine_schedule',
  ]) assert.ok(api.includes(`'${cmd}'`), `缺少命令 ${cmd}`)
  const model = read('../src/models/fullmachine.ts')
  assert.ok(model.includes('kind: RefillKind'), 'RefillItem.kind 形状')
  assert.ok(model.includes('label_i18n: string'), 'RefillItem.label_i18n 形状')
  const completed = model.slice(model.indexOf('export interface FullMachineCompleted'), model.indexOf('export interface FullMachineSchedule'))
  assert.equal(/needs_refill/.test(completed), false, 'completed 事件 payload 不含 needs_refill')
})

test('fullmachine progress caps unknown total at 95 and only done/completed reaches 100', () => {
  const src = read('../src/modules/settings/components/FullmachineTab.vue')
  const width = src.slice(src.indexOf('const fmProgressWidth = computed'), src.indexOf('const fmProgressText = computed'))
  assert.ok(width.includes("p.phase === 'done'"), 'phase=done 才 100')
  assert.ok(width.includes("fmCompleted.value?.status === 'Succeeded'"), 'completed(Succeeded) 才 100')
  assert.ok(width.includes('Math.min(95'), '总量未知必须封顶 95')
  assert.ok(width.includes('Math.log10'), '按已处理字节对数推进')
})

test('all 8 phases use dedicated fullmachine keys without reusing legacy keys', () => {
  const src = read('../src/modules/settings/components/FullmachineTab.vue')
  const map = src.slice(src.indexOf('const FM_PHASE_LABEL_KEYS'), src.indexOf('function fmPhaseLabel'))
  for (const k of [
    'fullmachinePhasePacking', 'fullmachinePhaseUploading', 'fullmachinePhaseListing',
    'fullmachinePhaseDownloading', 'fullmachinePhaseVerifyingTarget', 'fullmachinePhaseExtracting',
    'fullmachinePhaseLanding', 'fullmachinePhaseDone',
  ]) assert.ok(map.includes(k), `缺少 phase key ${k}`)
  for (const k of ['phaseUploading', 'backupTransferPhaseListing', 'phaseVerifying', 'phaseDone']) {
    assert.equal(map.includes(k), false, `禁止复用旧 key ${k}`)
  }
})

test('fullmachine section renders four states, confirms restore and takes refill data from the command result', () => {
  const src = read('../src/modules/settings/components/FullmachineTab.vue')
  const section = src.slice(src.indexOf('class="fullmachine-snapshot"'), src.indexOf('</template>'))
  assert.ok(section.includes('class="skeleton-list"'), '加载态骨架')
  assert.ok(section.includes("$t('fullmachineNoSnapshot')"), '空态')
  assert.ok(section.includes('class="error-state"'), '错误态就地')
  assert.ok(section.includes('class="fm-progress-track"'), '唯一进度条')
  assert.ok(section.includes('class="warn-banner'), '空目录常驻说明')
  assert.equal(/取消下载|cancelFullmachine/.test(section), false, 'MVP 不画取消按钮')
  const restore = src.slice(src.indexOf('async function restoreFullMachine()'), src.indexOf('function fmSnapshotIdFromRemoteKey'))
  assert.ok(restore.includes("confirmAsync(t('fullmachineRestoreHint'), { danger: true })"), '还原前二次确认')
  assert.ok(restore.includes('await downloadAndRestoreFullMachine('), '命令返回作为横幅数据源')
  assert.ok(restore.indexOf('showFullmachineRefill(res)') > restore.indexOf('await downloadAndRestoreFullMachine('), '先等命令返回再写横幅')
})

test('refill banner is a module singleton hosted above CategoryTabs in SettingsPage', () => {
  const comp = read('../src/composables/fullmachineRefill.ts')
  assert.match(comp, /const result = ref<FullMachineRestoreResult \| null>\(null\)/, '单例状态')
  assert.ok(comp.includes('export function showFullmachineRefill('))
  const banner = read('../src/modules/settings/components/FullmachineRefillBanner.vue')
  assert.ok(banner.includes("from '@/composables/fullmachineRefill'"))
  assert.ok(banner.includes("$t('fullmachineRefillBanner'"))
  assert.ok(banner.includes('refillLabel(item)'), 'label_i18n 直译，不硬编码 group→文案')
  assert.ok(banner.includes("kind === 'Ddns' ? 'dns' : 'monitor'"), 'settings_tab→真实 tab 映射')
  const page = read('../src/modules/settings/pages/SettingsPage.vue')
  assert.ok(page.indexOf('<FullmachineRefillBanner') >= 0, '宿主必须在 SettingsPage')
  assert.ok(page.indexOf('<FullmachineRefillBanner') < page.indexOf('<CategoryTabs'), '宿主必须在 CategoryTabs 之上')
  assert.ok(page.includes('data-settings-tab="monitor"') && page.includes('data-settings-tab="dns"'), '跳转目标 tab 需可定位')
  assert.ok(page.includes('field?.focus()'), '跳转后焦点移到目标 tab 首个字段')
})

test('fullmachine UI uses mdi icons only, no emoji and no hardcoded copy', () => {
  const emoji = /[\u{1F300}-\u{1F9FF}\u{2600}-\u{26FF}\u{2700}-\u{27BF}]/u
  for (const f of ['../src/modules/settings/components/FullmachineTab.vue', '../src/modules/settings/components/FullmachineRefillBanner.vue']) {
    assert.equal(emoji.test(read(f)), false, `${f} 禁止 emoji 功能图标`)
  }
  const banner = read('../src/modules/settings/components/FullmachineRefillBanner.vue')
  assert.equal(banner.includes('去填写'), false, '按钮文案必须走 fullmachineGoFill')
  assert.equal(banner.includes('整机还原完成'), false, '横幅标题必须走 fullmachineRefillBanner')
  assert.equal(/#[0-9a-fA-F]{3,8}/.test(banner), false, '禁止裸 hex')
})

test('fullmachine is a dedicated settings tab, not embedded in the backup-sync tab', () => {
  const page = read('../src/modules/settings/pages/SettingsPage.vue')
  assert.ok(page.includes('import FullmachineTab from'), '必须导入独立整机组价')
  assert.ok(page.includes('<FullmachineTab ref="fmTabRef" v-show="activeTab === \'fullmachine\'" />'), '整机 tab 必须 v-show 常驻，切走不卸载')
  assert.ok(page.includes('refreshBackupTabData(tab)'), '切 tab 时刷新备份类 tab 数据')
  assert.ok(page.includes('void fmTabRef.value?.refreshDestinations()'), '切回整机 tab 重读目的地')
  assert.ok(page.includes('void bsTabRef.value?.refreshDestinations()'), '切回软件备份 tab 重读目的地')
  assert.ok(page.includes('<BackupSyncTab ref="bsTabRef" v-show='), '软件备份 tab 常驻且可被刷新')
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  const bs = read('../src/modules/settings/components/BackupSyncTab.vue')
  assert.ok(fm.includes('refreshDestinations: loadDestinations'), '整机 tab 暴露目的地刷新入口')
  assert.ok(bs.includes('refreshDestinations: loadDestinations'), '软件备份 tab 暴露目的地刷新入口')
  assert.ok(fm.includes('refresh: loadFullMachineSnapshots'), '整机 tab 暴露清单刷新入口')
  assert.ok(page.includes("defineOptions({ name: 'SettingsPage' })"), '设置页需具名以便 KeepAlive 精确缓存')
  const layout = read('../src/layouts/MainLayout.vue')
  assert.ok(layout.includes('<router-view v-slot="{ Component }">') && layout.includes("<KeepAlive :include=\"['SettingsPage']\">"), '路由层用插槽形式只缓存设置页，长任务跨菜单不丢')
  const fmSrc = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fmSrc.includes('onActivated(() => { void loadFullMachineSnapshots() })'), '跨菜单返回需补刷新 manifest')
  assert.ok(fmSrc.includes("watch(() => route.fullPath"), '路由兜底刷新，防止子 tab 不触发激活钩子')
  assert.match(page, /TAB_KEYS = \[[^\]]*'fullmachine'/, 'URL ?tab= 必须接受 fullmachine')
  assert.ok(page.includes("{ key: 'fullmachine', label: t('fullmachineTab')"), 'tab 标签必须走 i18n key')
  const backupSync = read('../src/modules/settings/components/BackupSyncTab.vue')
  assert.equal(backupSync.includes('fullmachine-snapshot'), false, '软件备份 tab 不得再嵌整机区')
  assert.equal(backupSync.includes('FullmachineTab'), false, '软件备份 tab 不得引用整机组件')
  assert.equal(backupSync.includes('downloadAndRestoreFullMachine'), false, '软件备份 tab 不得调整机还原命令')
  assert.equal(backupSync.includes('fullmachine-progress'), false, '软件备份 tab 不得订阅整机进度事件')
  assert.equal(backupSync.includes('fm-control'), false, '软件备份 tab 不得残留整机控件类名')
  const fullmachine = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fullmachine.includes('class="fullmachine-tab"'), '整机 tab 必须有独立根类')
  for (const f of ['../src/locales/zh-CN.ts', '../src/locales/en-US.ts']) {
    assert.match(read(f), /fullmachineTab:/, `${f} 缺少 tab 名词条`)
  }
})

// ---------------- 备份信息架构修复（03-ia-fix-spec：目的地独立 tab + 整机多选 + 远端可读性） ----------------

test('settings page exposes 7 tabs with backupDestinations as the first backup-group tab', () => {
  const page = read('../src/modules/settings/pages/SettingsPage.vue')
  const keys = page.slice(page.indexOf('const TAB_KEYS'), page.indexOf('const activeTab'))
  const order = ['general', 'monitor', 'dns', 'security', 'backupDestinations', 'backupSync', 'fullmachine']
  let prev = -1
  for (const k of order) {
    const at = keys.indexOf(`'${k}'`)
    assert.ok(at > prev, `TAB_KEYS 缺少或顺序错误：${k}`)
    prev = at
  }
  assert.ok(
    page.includes("{ key: 'backupDestinations', label: t('backupDestinations'), icon: 'mdi:folder-network-outline' }"),
    '备份目的地 tab 标签复用 backupDestinations + mdi:folder-network-outline',
  )
  assert.ok(page.includes('<BackupDestinationsTab v-show="activeTab === \'backupDestinations\'" />'), '备份目的地 tab 常驻挂载')
  assert.ok(page.includes("provide('settingsSetTab', setSettingsTab)"), '跨 tab 引导用 provide settingsSetTab')
  assert.ok(page.includes('function setSettingsTab(key: string)'), 'provide 的实现必须同步 activeTab')
  // 旧 key 改名只改值（locale 由后端改），页面仍传 backupSyncTab
  assert.ok(page.includes("{ key: 'backupSync', label: t('backupSyncTab'), icon: 'mdi:cloud-upload-outline' }"))
})

test('destination management lives in BackupDestinationsTab and BackupSyncTab is slimmed to remote restore only', () => {
  const dest = read('../src/modules/settings/components/BackupDestinationsTab.vue')
  for (const fn of ['saveAll', 'runTest', 'onAutoUpload', 'openAdd', 'openEdit', 'remove', 'onWizardSaved', 'load']) {
    assert.ok(dest.includes(fn), `目的地 tab 缺少搬入的函数 ${fn}`)
  }
  assert.ok(dest.includes('DestinationWizard'), '向导必须挂在目的地 tab')
  for (const key of ['backupDestinationsSaveHint', 'backupDestinationsUnsaved', 'backupDestinationsSave', 'backupDestinationsSaved']) {
    assert.ok(dest.includes(key), `目的地 tab 缺少新 key ${key}`)
  }
  assert.ok(dest.includes('class="save-bar"'), '保存栏只在目的地 tab')
  assert.equal(dest.includes('remote-restore'), false, '目的地 tab 不发起恢复')
  assert.ok(dest.includes("from './destinationKind'"), 'kind 映射走共享纯函数')

  const sync = read('../src/modules/settings/components/BackupSyncTab.vue')
  for (const banned of ['save-bar', 'onAutoUpload', 'DestinationWizard', 'openAdd', 'runTest', 'class="policy"', 'backupSyncSave']) {
    assert.equal(sync.includes(banned), false, `软件备份 tab 不应再含 ${banned}`)
  }
  assert.ok(sync.includes('class="remote-restore"'), '软件备份 tab 保留从远端恢复')
})

test('fullmachine upload destination picker is a keyboard-accessible checkbox list (no native multi-select)', () => {
  const src = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(src.includes('fm-dest-picker'), '必须使用 fieldset.fm-dest-picker')
  assert.ok(src.includes('fm-dest-options'), '必须使用 fm-dest-options 列表')
  assert.ok(src.includes('fm-dest-option'), '每行 fm-dest-option（label 包裹 checkbox）')
  assert.ok(src.includes('type="checkbox"'), '必须用 input[type=checkbox]')
  assert.ok(src.includes('is-checked'), '选中态类 is-checked')
  assert.ok(src.includes('max-height: 180px'), '多目的地时封顶滚动')
  assert.ok(src.includes('min-height: 36px'), '行最小高度 36px')
  assert.equal(src.includes('select multiple'), false, '禁止保留原生多选')
  assert.equal(src.includes('[multiple]'), false, '禁止保留 multi 选择器样式')
  assert.equal(/\bmultiple\b/.test(src), false, '不得残留 multiple 字样（除注释外）')
  // 选中态不能用不存在的 --color-primary-soft
  assert.equal(src.includes('--color-primary-soft'), false, '禁止引用不存在的 CSS 变量')
  assert.ok(src.includes('color-mix(in oklch, var(--color-primary) 6%, transparent)'), '选中底色用 6% 主色 mix')
  assert.ok(src.includes(':focus-within'), '键盘焦点可见（契约 §3.2）')
  assert.ok(src.includes(':has(input:focus-visible)'), 'checkbox 焦点整行可见')
  // 面板单 style scoped，无重复标签与误粘块
  assert.equal((src.match(/<style scoped>/g) || []).length, 1, '只允许一个 style scoped')
  assert.equal(src.includes('.backup-sync-tab'), false, '不得残留误粘的备份同步 tab 样式')
  assert.equal(src.includes('.save-hint'), false, '不得残留 save-hint 样式')
  // 两个「选择备份目的地」文案区分
  assert.ok(src.includes("$t('fullmachineUploadDestLabel')"), '上传区用 fullmachineUploadDestLabel')
  assert.ok(src.includes("$t('fullmachineRestoreDestLabel')"), '还原区用 fullmachineRestoreDestLabel')
  assert.ok(src.includes("$t('backupTransferSelectDestination')"), '还原下拉 placeholder 保持原 key')
  // 0 目的地引导
  assert.ok(src.includes("$t('fullmachineDestEmptyHint')") && src.includes('goBackupDestinations'), '0 目的地给出引导与跳转')
  assert.ok(src.includes("inject<"), '跨 tab 跳转走 inject settingsSetTab')
  assert.ok(src.includes("from './destinationKind'"), 'kind 映射走共享纯函数')
})

test('fullmachine redacted chip shows wording instead of a bare count and keeps field names in title', () => {
  const src = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(src.includes("$t('fullmachineRedactedCount', { n: s.redacted_fields.length })"), 'n>0 显示已移除敏感项 n 项')
  assert.ok(src.includes("$t('fullmachineRedactedNone')"), '0 显示不含密钥')
  assert.ok(src.includes('function redactedLabel('), 'aria-label 走 redactedLabel 纯函数')
  assert.ok(src.includes(':title="s.redacted_fields.join(\', \')"'), 'title 保留字段名列表')
})

test('remote list renders manifest-derived software label, three-state badge and sidecar time', () => {
  const src = read('../src/modules/settings/components/BackupSyncTab.vue')
  assert.ok(src.includes('function softwareLabel('), '行主标题走 softwareLabel')
  assert.ok(src.includes('function softwareDisplayName('), '显示名解析函数')
  assert.ok(src.includes('m.source_key') && src.includes('m.source_version'), '字段绑定用嵌套 manifest 的 source_key/source_version')
  assert.ok(src.includes("t('backupTransferSoftwareUnknown')"), '回退显示未知软件')
  assert.ok(src.includes("t('fullmachineTab')"), '整机 manifest 显示整机备份（隔离后不可见，但映射保留）')
  assert.ok(src.includes('manifest?.created_at ?? e.modified_at'), '时间优先 sidecar 创建时间')
  assert.ok(src.includes('e.manifest ?? null'), 'IPC 边界归一化 manifest')
  assert.ok(src.includes("$t('backupTransferMetaSourceSidecar')"), '有 manifest 徽标')
  assert.ok(src.includes("$t('backupTransferMetaSourceUnreadable')"), '有文件读不出徽标')
  assert.ok(src.includes("$t('backupTransferMetaSourceNone')"), '无元数据徽标')
  assert.ok(src.includes('chip-warn'), '无 manifest 徽标区分样式')
  assert.ok(src.includes('shortName('), '快照名 chip 省略号')
  assert.ok(src.includes("$t('backupTransferRestoreSourceDest')"), '目的地下拉 label 用新 key')
})

test('remote list isolates fullmachine packages and auto-matches installed instances by key+version', () => {
  const src = read('../src/modules/settings/components/BackupSyncTab.vue')
  assert.ok(src.includes('isFullmachineEntry'), '软件备份列表过滤整机包')
  assert.ok(src.includes('.filter((e) => !isFullmachineEntry(e))'), '排除整机包')
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes('isFullmachineEntry'), '整机列表只留整机包')
  const model = read('../src/models/backupTransfer.ts')
  assert.ok(model.includes('export interface RemoteManifestSummary'), 'TS 模型增量')
  for (const f of ['schema_version', 'installed_id', 'source_key', 'source_version', 'major_version', 'created_at', 'is_fullmachine']) {
    assert.ok(model.includes(`${f}:`), `RemoteManifestSummary 缺字段 ${f}`)
  }
  assert.ok(model.includes('manifest: RemoteManifestSummary | null'), 'RemoteBackupEntry.manifest 可空')
  assert.ok(model.includes('export function isFullmachineEntry('), '整机分类双条件纯函数')

  assert.ok(src.includes('function pickAutoTarget('), '自动匹配纯函数')
  assert.ok(src.includes('function versionDiffHint('), '版本差异提示纯函数')
  assert.ok(src.includes('applyAutoMatch()'), '自动匹配落地')
  assert.ok(src.includes('const targetTouched = ref(false)'), '手选保护标记')
  assert.ok(src.includes('function onTargetChange()'), '手改只挂标记')
  assert.ok(src.includes("t('backupTransferVersionDiffHint'"), '异版本提示文案 key')
  assert.ok(src.includes("t('backupTransferAutoMatched')"), '自动匹配成功提示 key')
  assert.ok(src.includes('role="status"'), '匹配提示可被读屏播报')
  assert.ok(src.includes('watch(') && src.includes('() => restoreRemoteKey.value'), '换行用 watch 重置并重算')
  assert.ok(src.includes('if (!targetTouched.value) applyAutoMatch()'), '手改后刷新不覆盖')
  assert.ok(src.includes("$t('fullmachineDestEmptyHint')") && src.includes('goBackupDestinations'), '0 目的地引导')
})

test('deep link from upload dialog lands on backupDestinations and old save keys lose all consumers', () => {
  const dlg = read('../src/modules/software-manager/components/UploadTargetDialog.vue')
  assert.ok(dlg.includes("tab: 'backupDestinations'"), '管理目的地必须落在备份目的地 tab')
  assert.equal(dlg.includes("tab: 'backupSync'"), false, '不得再跳软件备份 tab')

  const files = [
    '../src/modules/settings/pages/SettingsPage.vue',
    '../src/modules/settings/components/BackupDestinationsTab.vue',
    '../src/modules/settings/components/BackupSyncTab.vue',
    '../src/modules/settings/components/FullmachineTab.vue',
    '../src/modules/settings/components/DestinationWizard.vue',
    '../src/modules/software-manager/components/UploadTargetDialog.vue',
  ]
  for (const f of files) {
    const src = read(f)
    for (const dead of ['backupSyncSaveHint', 'backupSyncSave', 'backupSyncSaved', 'backupSyncUnsaved']) {
      assert.equal(src.includes(dead), false, `${f} 仍引用将被删除的旧 key ${dead}`)
    }
  }
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes("$t('save')"), '定时整机基线保存按钮复用通用 save key')
  assert.ok(fm.includes("toast(t('fullmachineScheduleSaved'), 'ok')"), '定时保存成功提示走 fullmachineScheduleSaved')
})

test('duplicate kindLabelKey mapping is extracted to one pure module', () => {
  const shared = read('../src/modules/settings/components/destinationKind.ts')
  assert.ok(shared.includes('export function kindLabelKey('), '导出纯函数')
  assert.ok(shared.includes('backupTransferKind'), '映射到既有 key 前缀')
  assert.equal(shared.includes('ref('), false, '不得带状态')
})

test('fullmachine baselines can be deleted and auto-cleaned after upload', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes('deleteFullMachineSnapshot'), '整机区调用删除命令')
  assert.ok(fm.includes("t('fullmachineDeleteConfirm')"), '删除前二次确认')
  assert.ok(fm.includes("$t('fullmachineDelete')"), '行内删除按钮文案')
  assert.ok(fm.includes("listen<TransferCompletedEvent>('backup-transfer-completed'"), '监听上传完成以刷新被清理的基线')
  assert.ok(fm.includes("t('fullmachineUploadCleaned')"), '自动清理后的提示')
  const api = read('../src/api/fullmachine.ts')
  assert.ok(api.includes("'delete_fullmachine_snapshot'"), 'API 暴露删除命令')
  for (const grp of ["$t('fullmachineGroupBackup')", "$t('fullmachineGroupRestore')"]) {
    assert.ok(fm.includes(grp), `缺少分组标题 ${grp}`)
  }
  // 备份区顺序：创建按钮 → 基线列表 → 上传目的地 → 上传按钮
  const backup = fm.slice(fm.indexOf('fullmachineGroupBackup'), fm.indexOf('fullmachineGroupRestore'))
  assert.ok(backup.indexOf('createFullMachine') > 0, '备份区必须先出现创建按钮')
  assert.ok(backup.indexOf('fmSnapshots') > backup.indexOf('createFullMachine'), '先创建基线，下面选生成的基线')
  assert.ok(backup.indexOf('fm-dest-picker') > backup.indexOf('fmSnapshots'), '选基线后选上传目的地')
  assert.ok(backup.indexOf('uploadFullMachine') > backup.indexOf('fm-dest-picker'), '选目的地后点上传')
})

test('fullmachine progress and errors render next to the triggering action, not at the page bottom', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes('const fmFeedbackArea'), '反馈归属纯计算')
  assert.ok(fm.includes("fmFeedbackArea === 'backup' && fmProgress"), '创建/上传进度在备份区')
  assert.ok(fm.includes("fmFeedbackArea === 'restore' && fmProgress"), '还原进度在还原区')
  assert.ok(fm.includes("fmFeedbackArea === 'backup' && fmError"), '备份区失败提示就地')
  assert.ok(fm.includes("fmFeedbackArea === 'restore' && fmError"), '还原区失败提示就地')
  assert.equal(fm.includes('v-if="fmProgress" class="download-progress"'), false, '不得再有沉底的全局进度块')
  assert.equal(/<!-- 进度条：唯一进度形态/.test(fm), false, '底部进度注释块已移除')
  const backup = fm.slice(fm.indexOf('fullmachineGroupBackup'), fm.indexOf('fullmachineGroupRestore'))
  assert.ok(backup.indexOf('download-progress') > backup.indexOf('createFullMachine'), '备份区进度紧跟创建按钮')
  assert.ok(fm.includes('fm-progress-percent') && fm.includes('fm-progress-track'), '打包进度共用大号百分比与主进度条')
})

test('fullmachine upload correlates early completions by returned job id, not shared snapshot timestamps', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  const upload = fm.slice(fm.indexOf('async function uploadFullMachine()'), fm.indexOf('async function restoreFullMachine()'))
  assert.ok(upload.indexOf('earlyUploads = new Map()') >= 0)
  assert.ok(upload.indexOf('earlyUploads = new Map()') < upload.indexOf('await uploadFullMachineSnapshot('))
  assert.ok(upload.indexOf('buffered.get(job.id)') > upload.indexOf('fmUploadRows.value = jobs.map('))
  assert.ok(fm.includes('r.jobId !== p.job_id'), '完成事件只能删除对应 job 的行')
  assert.ok(!fm.includes('fmUploadRows.value.push('), '迟到的进度不能复活已完成的行')
})

test('fullmachine upload shows per-destination progress from backup-transfer events', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes("listen<TransferProgressEvent>('backup-transfer-progress'"), '上传进度订阅传输事件而非整机进度事件')
  assert.ok(fm.includes('fmUploadActiveSnapshot'), '按本次上传 snapshot 绑定事件')
  assert.ok(fm.includes('fmUploadDestIds.value.includes(p.destination_id)'), '只收本次勾选目的地')
  assert.ok(fm.includes('fmUploadRows.value = fmUploadRows.value.filter'), '完成/失败后收起进度行')
  assert.ok(fm.includes('uploadPhaseLabel(row.phase)'), '阶段文案走通用传输词条')
  assert.ok(fm.includes('fmUploadAggregate'), '总进度按字节加权')
  assert.ok(fm.includes('fm-progress-track'), '总进度条为主角')
  assert.ok(fm.includes("$t('fullmachineUploadProgress')"), '上传进度标题走 i18n')
  const backup = fm.slice(fm.indexOf('fullmachineGroupBackup'), fm.indexOf('fullmachineGroupRestore'))
  assert.ok(backup.indexOf('fm-upload-progress') > backup.indexOf('uploadFullMachine'), '进度行紧随上传按钮')
})

test('upload failure on a missing baseline refreshes the stale list', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes("raw.includes('i18n:fullmachineSnapshotNotFound')"), '识别原始错误码')
  assert.ok(fm.includes("raw.includes(t('fullmachineSnapshotNotFound'))"), '识别 IPC 转译后的文案')
  assert.ok(fm.includes('await loadFullMachineSnapshots()'), '失效条目立即从清单移除')
})

// ---------------- 创建前停服确认 + 应用日志勾选项（整机基线创建契约） ----------------

test('fullmachine create passes log/stop flags through IPC and parses the running-software error at the boundary', () => {
  const api = read('../src/api/fullmachine.ts')
  assert.ok(
    api.includes('export function createFullMachineSnapshot(name?: string, note?: string, includeLogs?: boolean, stopRunning?: boolean): Promise<FullMachineSnapshotMeta>'),
    '创建命令必须暴露 includeLogs / stopRunning 两个可选参数',
  )
  const createApi = api.slice(api.indexOf('export function createFullMachineSnapshot'), api.indexOf('export function listFullMachineSnapshots'))
  assert.ok(createApi.includes("invoke<FullMachineSnapshotMeta>('create_fullmachine_snapshot'"), '仍走唯一 IPC 入口')
  for (const arg of [
    'name: name ?? null',
    'note: note ?? null',
    'includeLogs: includeLogs ?? false',
    'stopRunning: stopRunning ?? false',
  ]) assert.ok(createApi.includes(arg), `invoke 缺少 camelCase 参数 ${arg}`)

  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes("const FM_SOFTWARE_RUNNING_PREFIX = 'i18n:fullmachineSoftwareRunning|'"), '错误码前缀必须逐字匹配')
  const parse = code(fm.slice(fm.indexOf('function fmRunningSoftwareNames('), fm.indexOf('/** 8 个 phase')))
  assert.ok(parse.includes('raw.startsWith(FM_SOFTWARE_RUNNING_PREFIX)'), '必须先 startsWith 精确判定，不能模糊 includes')
  assert.ok(parse.includes('.split(\',\')'), '按逗号拆出名字数组')
  assert.ok(parse.includes('.map((s) => s.trim())') && parse.includes('.filter(Boolean)'), '名字须去空白并丢空项')
  assert.ok(parse.includes('return null'), '非该前缀的错误交回常规错误态')
  const create = code(fm.slice(fm.indexOf('async function createFullMachine()'), fm.indexOf('async function uploadFullMachine()')))
  assert.ok(create.includes('fmRunningSoftwareNames(String(e))'), '错误串在边界解析')
  assert.ok(create.includes('if (!detected) throw e'), '其他错误仍走外层 fmFail')
  assert.ok(create.includes('fmFail(String(e))'))
  assert.equal(/translate\(String\(e\)\)/.test(create), false, '带 |名字 后缀的 raw 不得直接交给 translateError')
})

test('fullmachine create confirms stopping managed apps, retries with stopRunning, and cancels silently', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  const create = code(fm.slice(fm.indexOf('async function createFullMachine()'), fm.indexOf('async function uploadFullMachine()')))
  assert.ok(create.includes('await createFullMachineSnapshot(undefined, undefined, includeLogs)'), '首次创建不带 stopRunning')
  assert.ok(create.includes("t('fullmachineSoftwareRunningConfirm', { names })"), '确认文案插值软件名')
  assert.ok(create.includes("{ danger: true, okText: t('fullmachineStopAndCreate') }"), '危险确认 + 专用确认按钮')
  const confirm = create.indexOf('confirmAsync(')
  const retry = create.indexOf('createFullMachineSnapshot(undefined, undefined, includeLogs, true)')
  assert.ok(confirm > 0 && retry > confirm, '必须先确认，确认后才带 stopRunning=true 重试')
  assert.ok(create.includes('if (!confirmed) return'), '取消必须提前收尾')
  const cancel = create.slice(create.indexOf('if (!confirmed) return'), retry)
  assert.equal(/toast\(|fmFail\(/.test(cancel), false, '取消不进错误态、不弹 toast')
})

test('fullmachine log option is a labeled keyboard-accessible checkbox, default off and create-only', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes('const fmIncludeLogs = ref(false)'), '默认不保留应用日志，组件内 ref 即可')
  const backup = fm.slice(fm.indexOf('fullmachineGroupBackup'), fm.indexOf('fullmachineGroupRestore'))
  const at = backup.indexOf('<label class="fm-create-option"')
  assert.ok(at > 0, '创建按钮附近必须有 fm-create-option')
  const label = backup.slice(at, backup.indexOf('</label>', at))
  assert.ok(label.includes('type="checkbox"'), '必须用原生 checkbox')
  assert.ok(label.includes('v-model="fmIncludeLogs"'), '绑定到创建选项 ref')
  assert.ok(label.includes(":disabled=\"fmState !== 'idle'\""), '创建中禁止改选项')
  assert.ok(label.includes("$t('fullmachineIncludeLogs')"), '可见 label 走 i18n')
  assert.ok(label.includes('aria-describedby="fm-include-logs-hint"') && label.includes('id="fm-include-logs-hint"'), '小字提示与控件关联')
  assert.ok(label.includes("$t('fullmachineIncludeLogsHint')"), '数据库日志始终保留的提示')
  assert.ok(fm.includes('.fm-create-option:has(input:focus-visible)'), '键盘焦点整行可见')
  assert.ok(fm.includes(".fm-create-option input[type='checkbox']"))
  const script = fm.slice(fm.indexOf('async function uploadFullMachine()'), fm.indexOf('</script>'))
  assert.equal(/includeLogs/.test(script), false, '该选项不得影响上传/还原')
})

test('fullmachine log/stop i18n keys exist in both locales with {names} interpolation', () => {
  for (const path of ['../src/locales/zh-CN.ts', '../src/locales/en-US.ts']) {
    const src = read(path)
    for (const key of [
      'fullmachineIncludeLogs:',
      'fullmachineIncludeLogsHint:',
      'fullmachineSoftwareRunningConfirm:',
      'fullmachineStopAndCreate:',
    ]) assert.ok(src.includes(key), `${path} 缺少 ${key}`)
    assert.ok(src.includes('{names}'), `${path} 确认文案必须用 {names} 插值软件名`)
  }
})

// ---------------- 运行时配置冲突：确认覆盖后重试（免安装版自动生成的 config 文件） ----------------

test('fullmachine restore detects runtime-config conflict in both raw-key and IPC-translated forms', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(
    fm.includes("const FM_TARGET_RUNTIME_CONFIG_PREFIX = 'i18n:fullmachineTargetRuntimeConfig|'"),
    '必须逐字匹配裸 key 前缀',
  )
  const parse = code(fm.slice(fm.indexOf('function fmTargetRuntimeConfigFiles('), fm.indexOf('/** 8 个 phase')))
  assert.ok(parse.includes('raw.startsWith(FM_TARGET_RUNTIME_CONFIG_PREFIX)'), '必须识别裸 i18n key 形态')
  assert.ok(
    parse.includes("const translatedPrefix = `${t('fullmachineTargetRuntimeConfig')}|`"),
    '必须识别 IPC 转译后的当前文案形态',
  )
  assert.ok(parse.includes('raw.startsWith(translatedPrefix)'), '转译形态必须 startsWith 精确判定')
  assert.ok(parse.includes(".split(',').map((s) => s.trim()).filter(Boolean)"), '按逗号拆文件列表并去空')
  assert.ok(parse.includes('return null'), '非该冲突交回常规错误态')
  assert.equal(/translate\(raw\)/.test(parse), false, '边界解析不得先转译 raw（转译会丢掉可判定的 key 形态）')
})

test('fullmachine restore confirms overwrite then retries with allowRuntimeConfig=true', () => {
  const api = read('../src/api/fullmachine.ts')
  assert.ok(
    api.includes('export function downloadAndRestoreFullMachine(destId: string, remoteKey: string, allowRuntimeConfig?: boolean): Promise<FullMachineRestoreResult>'),
    'API 必须暴露 allowRuntimeConfig 可选参数',
  )
  assert.ok(
    api.includes('allowRuntimeConfig: allowRuntimeConfig ?? false'),
    'invoke 必须显式传 camelCase allowRuntimeConfig 布尔值',
  )
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  const restore = code(fm.slice(fm.indexOf('async function restoreFullMachine()'), fm.indexOf('function fmSnapshotIdFromRemoteKey')))
  assert.ok(restore.includes('fmTargetRuntimeConfigFiles(raw)'), '还原必须在边界识别冲突')
  assert.ok(restore.includes('if (!detected) throw e'), '其他错误仍走外层 fmFail')
  assert.ok(
    restore.includes("t('fullmachineRestoreOverwriteConfirm', { files })"),
    '确认文案必须插值文件列表',
  )
  assert.ok(
    restore.includes("{ danger: true, okText: t('fullmachineRestoreOverwrite') }"),
    '危险确认 + 专用确认按钮',
  )
  const confirm = restore.indexOf("t('fullmachineRestoreOverwriteConfirm'")
  const retry = restore.indexOf('downloadAndRestoreFullMachine(fmRestoreDestId.value, fmRestoreRemoteKey.value, true)')
  assert.ok(confirm > 0 && retry > confirm, '必须先确认，确认后才带 allowRuntimeConfig=true 重试')
  assert.ok(restore.indexOf('showFullmachineRefill(res)') > retry, '重试结果沿用原成功处理（横幅/进度/完成态）')
})

test('fullmachine restore overwrite cancellation is silent and keeps other errors on fmFail', () => {
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  const restore = code(fm.slice(fm.indexOf('async function restoreFullMachine()'), fm.indexOf('function fmSnapshotIdFromRemoteKey')))
  assert.ok(restore.includes('if (!confirmed) return'), '取消必须提前收尾')
  const cancel = restore.slice(
    restore.indexOf('if (!confirmed) return'),
    restore.indexOf('downloadAndRestoreFullMachine(fmRestoreDestId.value, fmRestoreRemoteKey.value, true)'),
  )
  assert.equal(/toast\(|fmFail\(/.test(cancel), false, '取消不进错误态、不弹 toast')
  assert.ok(restore.includes('fmFail(String(e))'), '其他错误仍走原 fmFail')
})

test('fullmachine runtime-config overwrite i18n keys exist in both locales with explicit data-loss wording', () => {
  for (const path of ['../src/locales/zh-CN.ts', '../src/locales/en-US.ts']) {
    const src = read(path)
    for (const key of [
      'fullmachineTargetRuntimeConfig:',
      'fullmachineRestoreOverwriteConfirm:',
      'fullmachineRestoreOverwrite:',
    ]) assert.ok(src.includes(key), `${path} 缺少 ${key}`)
    assert.ok(src.includes('{files}'), `${path} 确认文案必须用 {files} 插值文件列表`)
    // 目标 key 只在边界判定里用到：加插值会让 IPC 转译后的 startsWith 判定失效
    const target = src.slice(src.indexOf('fullmachineTargetRuntimeConfig:'), src.indexOf('fullmachineRestoreOverwriteConfirm:'))
    assert.equal(/\{/.test(target), false, `${path} fullmachineTargetRuntimeConfig 不得含插值占位符`)
    // 确认文案必须点名会被清掉的凭证密文与 data 整目录替换
    const confirm = src.slice(src.indexOf('fullmachineRestoreOverwriteConfirm:'), src.indexOf('fullmachineRestoreOverwrite:'))
    for (const name of ['master.key', 'credentials.enc.json', 'state.json', 'history.jsonl', 'inbox']) {
      assert.ok(confirm.includes(name), `${path} 确认文案必须点名 ${name}`)
    }
    assert.ok(/data 目录|data directory/.test(confirm), `${path} 确认文案必须说明 data 目录替换`)
  }
})

test('browser open button is disabled while web management is off', () => {
  const page = read('../src/modules/settings/pages/SettingsPage.vue')
  assert.ok(page.includes('!webToken || !webEnabledValue'), 'Web 服务未启用时按钮必须禁用')
  assert.ok(page.includes('webOpenBrowserDisabledHint'), '禁用原因用 title 说明')
  assert.ok(page.includes('if (!webToken.value || !webEnabledValue.value) return'), '命令入口再兜底一次，防防抖期状态不同步')
  for (const path of ['../src/locales/zh-CN.ts', '../src/locales/en-US.ts']) {
    assert.ok(read(path).includes('webOpenBrowserDisabledHint:'), `${path} 缺少禁用提示词条`)
  }
})

// ---------------- 整机还原完成后的跨模块刷新（A 方案：全局派发 + 页面自订阅） ----------------

test('fullmachine completion dispatches one refresh only for Restore + Succeeded', () => {
  const app = code(read('../src/App.vue'))
  assert.ok(app.includes("listen<FullMachineCompleted>('fullmachine-completed'"), 'App 必须订阅完成事件')
  assert.ok(app.includes("import type { FullMachineCompleted }"), 'payload 必须复用契约类型')
  const handler = app.slice(
    app.indexOf("listen<FullMachineCompleted>('fullmachine-completed'"),
    app.indexOf('window.clearTimeout(bootTimeout)'),
  )
  assert.ok(handler.includes("p.operation !== 'Restore'"), 'Create 不得触发刷新')
  assert.ok(handler.includes("p.status !== 'Succeeded'"), 'Failed 不得触发刷新')
  const op = handler.indexOf("p.operation !== 'Restore'")
  const status = handler.indexOf("p.status !== 'Succeeded'")
  const dispatch = handler.indexOf('dispatchDataRefresh()')
  assert.ok(op >= 0 && status >= 0 && op < status && status < dispatch, '两个独立事实都判断完才派发')
  assert.equal((handler.match(/dispatchDataRefresh\(\)/g) ?? []).length, 1, '一个完成事件只派发一次')
  assert.ok(app.includes('unlistenFullmachineCompleted?.()'), 'App 卸载必须退订')

  // 不能靠 remount 绕过：设置页 KeepAlive 状态与用户当前操作必须保留
  const layout = read('../src/layouts/MainLayout.vue')
  assert.ok(layout.includes('<router-view v-slot="{ Component }">') && layout.includes("<KeepAlive :include=\"['SettingsPage']\">"), '路由缓存策略不变')
  const view = layout.slice(layout.indexOf('<router-view'), layout.indexOf('</router-view>'))
  assert.equal(/:key=/.test(view), false, '禁止给 router-view 加 key 强制 remount')

  // 还原流程本身不改：原完成事件订阅、确认弹窗仍在 FullmachineTab
  const fm = read('../src/modules/settings/components/FullmachineTab.vue')
  assert.ok(fm.includes("listen<FullMachineCompleted>('fullmachine-completed'"), '原完成事件订阅保留')
  assert.ok(fm.includes("confirmAsync(t('fullmachineRestoreHint')"), '还原确认逻辑保留')
})

test('data refresh helper isolates subscriber failures and detaches on unmount', () => {
  const src = code(read('../src/composables/useDataRefresh.ts'))
  assert.ok(src.includes("export const DATA_REFRESH_EVENT = 'opx:data-refresh'"), '事件名必须是唯一常量')
  assert.ok(src.includes('window.addEventListener(DATA_REFRESH_EVENT, onRefresh)'), '挂载期订阅')
  assert.ok(src.includes('return () => window.removeEventListener(DATA_REFRESH_EVENT, onRefresh)'), '退订函数必须摘掉同一个回调')
  assert.ok(src.includes('onUnmounted(detach)'), '组件卸载自动退订')
  assert.ok(src.includes('.then(handler)') && src.includes('.catch('), '同步抛错与 Promise reject 都要兜住')
  assert.ok(src.includes("console.error('[opx:data-refresh] refresh failed:'"), '空 catch 不允许，错误要点名')
  assert.ok(src.includes('window.dispatchEvent(new CustomEvent(DATA_REFRESH_EVENT))'), '一次调用只派发一个事件')
  assert.equal(/invoke\(/.test(src), false, 'helper 不直接拉数据，刷新内容由各页面决定')
})

test('all eight stale-empty modules subscribe to refresh with their real loaders', () => {
  const modules = [
    {
      path: '../src/modules/software-manager/pages/RepositoryPage.vue',
      label: '软件仓库',
      loaders: ['catalogStore.loadCatalog()', 'loadInstalled()', 'loadDefaultJre()'],
    },
    {
      path: '../src/modules/software-manager/pages/SoftwareListPage.vue',
      label: '软件管理',
      loaders: ['loadInstalled()', 'loadUpgrades()'],
    },
    {
      path: '../src/modules/website-manager/pages/WebsiteListPage.vue',
      label: '网站管理',
      loaders: ['load()'],
    },
    {
      path: '../src/modules/dns-accounts/pages/DnsAccountsPage.vue',
      label: 'DNS 账号',
      loaders: ['load()'],
    },
    {
      path: '../src/modules/springboot-manager/pages/SpringBootPage.vue',
      label: '应用管理',
      loaders: ['store.fetchApps()', 'store.fetchGroups()', 'store.fetchJdkList()', 'store.fetchDependencyCandidates()'],
    },
    {
      path: '../src/modules/node-apps/NodeAppsPage.vue',
      label: 'Node 应用',
      loaders: ['load()'],
    },
    {
      path: '../src/modules/stack/StackList.vue',
      label: '服务组',
      loaders: ['store.loadStacks()', 'store.loadCandidates()'],
    },
    {
      path: '../src/modules/firewall/pages/FirewallPage.vue',
      label: '端口与防火墙',
      loaders: ['load(true)'],
    },
  ]
  for (const { path, label, loaders } of modules) {
    const src = code(read(path))
    assert.match(
      src,
      /import\s*\{[^}]*onDataRefresh[^}]*\}\s*from\s*'@\/composables\/useDataRefresh'/,
      `${label} 必须导入 onDataRefresh`,
    )
    assert.equal((src.match(/onDataRefresh\(/g) ?? []).length, 1, `${label} 只能订阅一次，避免重复刷新`)
    const at = src.indexOf('onDataRefresh(')
    const call = src.slice(at, src.indexOf('onMounted(', at))
    assert.ok(call.length > 0, `${label} 订阅必须放在 onMounted 之前`)
    for (const loader of loaders) {
      assert.ok(call.includes(loader), `${label} 刷新必须调用真实的 ${loader}`)
    }
  }
})
