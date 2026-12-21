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

test('SoftwareListPage surfaces the leftover old-version directory after an upgrade', () => {
  const src = code(read('../src/modules/software-manager/pages/SoftwareListPage.vue'))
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
  const section = src.slice(src.indexOf('class="remote-restore"'), src.indexOf('class="save-bar"'))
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
  const form = src.slice(src.indexOf('class="manual-meta"'), src.indexOf('class="restore-actions"'))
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
