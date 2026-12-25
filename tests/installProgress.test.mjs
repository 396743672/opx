import { createServer } from 'vite'
import { createPinia } from 'pinia'
import { fileURLToPath } from 'node:url'
import { readFileSync } from 'node:fs'
import { setImmediate as flush } from 'node:timers/promises'
import { createSSRApp, watch } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createI18n } from 'vue-i18n'
import vue from '@vitejs/plugin-vue'
import test from 'node:test'
import assert from 'node:assert/strict'

const server = await createServer({
  configFile: false,
  resolve: { alias: { '@': fileURLToPath(new URL('../src', import.meta.url)) } },
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true },
  plugins: [vue(), {
    name: 'install-transport',
    load(id) {
      if (id.endsWith('/src/utils/ipc.ts')) return "export { invoke } from './transport'"
      if (id.endsWith('/src/utils/transport.ts')) return `
        const transport = {}
        export const getTransport = () => transport
        export const listen = (...args) => transport.listen(...args)
        export const invoke = (...args) => transport.invoke(...args)
      `
    },
  }],
})
const { getTransport } = await server.ssrLoadModule('/src/utils/transport.ts')
const { useInstallStore } = await server.ssrLoadModule('/src/modules/software-manager/stores/install.ts')
const { default: Panel } = await server.ssrLoadModule('/src/modules/software-manager/components/InstallProgressPanel.vue')
const { default: zh } = await server.ssrLoadModule('/src/locales/zh-CN.ts')
await server.close()

// Run the real Pinia store with a controllable IPC/WS transport, never an actual installation.
function fixture(t) {
  t.mock.timers.enable({ apis: ['Date', 'setInterval', 'setTimeout'] })
  const pinia = createPinia()
  const store = useInstallStore(pinia)
  const listeners = new Set()
  const reconnects = new Set()
  const queries = []
  const transport = getTransport()
  Object.assign(transport, {
    async listen(name, callback) {
      assert.equal(name, 'install-progress')
      listeners.add(callback)
      return () => listeners.delete(callback)
    },
    onResync(callback) {
      reconnects.add(callback)
      return () => reconnects.delete(callback)
    },
    async invoke(name, args) {
      if (name === 'get_install_progress') {
        queries.push(args.installId)
        return transport.snapshot(args.installId)
      }
      return args.id
    },
    snapshot: () => null,
  })
  const start = (id, key = id, command = 'install_software') => store.startTask(command, { id }, key, key)
  const send = (id, phase, revision, fields = {}) => {
    for (const cb of listeners) cb({ payload: { install_id: id, phase, revision, ...fields } })
  }
  const tick = async (ms) => { t.mock.timers.tick(ms); await flush() }
  t.after(() => { store.cleanup(); store.$dispose() })
  return { pinia, store, transport, start, send, tick, queries, listeners, reconnects }
}

test('only the app owns the listener and panel across routes; page refresh follows reconciled completion', () => {
  const read = file => readFileSync(new URL('../src/' + file, import.meta.url), 'utf8')
  const app = read('App.vue')
  assert.match(app, /<InstallProgressPanel v-if="!needToken && lockStore.unlocked/)
  assert.match(app, /installStore\.initEvents\(\)/)
  assert.match(app, /watch\(\(\) => router\.currentRoute\.value\.fullPath, syncInstalls\)/)
  assert.match(app, /addEventListener\('visibilitychange', syncInstalls\)/)
  assert.match(app, /removeEventListener\('visibilitychange', syncInstalls\)/)
  for (const name of ['RepositoryPage', 'SoftwareListPage']) {
    const page = read('modules/software-manager/pages/' + name + '.vue')
    assert.doesNotMatch(page, /installStore\.(cleanup|initEvents)|listen\('install-progress'|<InstallProgressDialog/)
    assert.match(page, /watch\(\(\) => installStore\.lastCompleted,[^}]*loadInstalled\(\)/)
  }
})

test('concurrent starts wait for one subscription; early completion and failure survive command return', async t => {
  const { store, transport, start, send, tick, listeners, reconnects } = fixture(t)
  let ready, calls = 0, started = 0, notifications = 0
  const gate = new Promise(resolve => { ready = resolve })
  const attach = transport.listen
  transport.listen = async (...args) => { calls++; await gate; return attach(...args) }
  transport.invoke = async (_, { id }) => {
    started++
    send(id, 'extracting', 1, { percent: 100 })
    if (id === 'ok') send(id, 'completed', 2, { installed_id: 'new' })
    else send(id, 'failed', 2, { error: 'no archive' })
    send(id, 'downloading', 3)
    return id
  }
  const stop = watch(() => store.lastCompleted, () => notifications++, { flush: 'sync' })
  t.after(stop)
  const pending = [store.initEvents(), start('ok'), start('bad', 'custom', 'install_custom')]
  assert.equal(calls, 1)
  assert.equal(started, 0)
  ready()
  await Promise.all(pending)
  assert.equal(listeners.size, 1)
  assert.equal(reconnects.size, 1)
  assert.equal(store.tasks.ok.installedId, 'new')
  assert.equal(store.tasks.bad.error, 'no archive')
  assert.equal(store.hasActiveTask('custom'), false)
  send('bad', 'completed', 4)
  send('ok', 'extracting', 4)
  assert.equal(store.tasks.bad.phase, 'failed')
  assert.equal(store.tasks.ok.phase, 'completed')
  await tick(3000)
  assert.equal(store.tasks.ok, undefined)
  send('ok', 'completed', 5)
  assert.equal(notifications, 1)
  assert.equal(store.tasks.ok, undefined)
  await tick(5000)
  assert.equal(store.tasks.bad, undefined)
})

test('idle lost terminal frame is recovered by task ID; no polling before silence or after completion', async t => {
  const { store, transport, start, send, tick, queries } = fixture(t)
  await store.initEvents()
  await tick(60_000)
  await start('job', 'db')
  send('job', 'extracting', 1, { percent: 100 })
  transport.snapshot = id => ({ install_id: id, phase: 'completed', revision: 2, installed_id: 'db-new' })
  await tick(8000)
  assert.equal(store.hasActiveTask('db'), true, '100% extraction is not a successful commit')
  assert.deepEqual(queries, [])
  await tick(2000)
  assert.equal(store.lastCompleted.installed_id, 'db-new')
  assert.equal(store.hasActiveTask('db'), false)
  await tick(60_000)
  assert.equal(store.tasks.job, undefined)
  assert.deepEqual(queries, ['job'])
})

test('hidden tasks still block duplicates; reconnect reconciles each ID and surfaces failures and leftover paths', async t => {
  const { store, transport, start, send, queries, reconnects } = fixture(t)
  await start('old', 'db', 'upgrade_software')
  await start('other', 'db')
  send('other', 'extracting', 1, { percent: 92 })
  store.dismiss('other')
  assert.equal(store.tasks.other.hidden, true)
  assert.equal(store.activeTasks.length, 2)
  transport.snapshot = id => id === 'old'
    ? { install_id: id, revision: 2, phase: 'completed', installed_id: 'db', leftover_path: 'old-dir' }
    : { install_id: id, revision: 2, phase: 'failed', error: 'disk full' }
  for (const callback of reconnects) callback()
  await flush()
  assert.deepEqual(queries.sort(), ['old', 'other'])
  assert.equal(store.lastCompleted.leftover_path, 'old-dir')
  assert.equal(store.tasks.other.hidden, false)
  assert.equal(store.tasks.other.error, 'disk full')
  assert.equal(store.hasActiveTask('db'), false)
  store.dismiss('other')
  assert.equal(store.tasks.other, undefined)
})

test('a late snapshot cannot undo a newer event; legitimate mirror retries and long builds stay active', async t => {
  const { store, transport, start, send, queries, tick } = fixture(t)
  await start('job')
  let resolve
  transport.snapshot = () => new Promise(done => { resolve = done })
  store.syncTasks()
  store.syncTasks()
  assert.deepEqual(queries, ['job'])
  send('job', 'extracting', 3, { percent: 91 })
  resolve({ install_id: 'job', revision: 2, phase: 'downloading', percent: 12 })
  await flush()
  assert.equal(store.tasks.job.percent, 91)
  send('job', 'downloading', 4, { percent: 2 })
  assert.equal(store.tasks.job.percent, 2)
  send('job', 'building', 5)
  transport.snapshot = id => ({ install_id: id, revision: 5, phase: 'building' })
  for (let i = 0; i < 6; i++) await tick(10_000)
  assert.equal(store.tasks.job.phase, 'building')
  assert.equal(store.hasActiveTask('job'), true)
  assert.equal(store.tasks.job.percent, null)
  assert.equal(queries.length, 7)
})

test('a timeout or transport error is not failure; manual recheck ignores an obsolete response', async t => {
  const { store, transport, start, tick } = fixture(t)
  await start('task')
  let finish
  transport.snapshot = () => new Promise(resolve => { finish = resolve })
  const check = store.recheck('task')
  await tick(5000)
  await check
  assert.equal(store.tasks.task.sync, 'unavailable')
  assert.equal(store.tasks.task.checking, false)
  assert.equal(store.hasActiveTask('task'), true)
  transport.snapshot = () => { throw new Error('offline') }
  await store.recheck('task')
  assert.equal(store.hasActiveTask('task'), true)
  transport.snapshot = () => ({ install_id: 'task', phase: 'completed', revision: 4 })
  await store.recheck('task')
  finish({ install_id: 'task', phase: 'downloading', revision: 1 })
  await flush()
  assert.equal(store.tasks.task.phase, 'completed')
})

test('a missing task is reported as unknown, never inferred from another installed version', async t => {
  const { store, start, tick, queries } = fixture(t)
  await start('missing', 'db')
  store.dismiss('missing')
  await store.recheck('missing')
  assert.equal(store.tasks.missing.sync, 'missing')
  assert.equal(store.tasks.missing.hidden, false)
  assert.equal(store.hasActiveTask('db'), false)
  assert.equal(store.lastCompleted, null)
  await tick(60_000)
  assert.deepEqual(queries, ['missing'])
  store.dismiss('missing')
  assert.equal(store.tasks.missing, undefined)
})

test('cleanup while listen is pending detaches exactly that subscription and stops polling', async t => {
  const { store, transport, listeners, reconnects, start, queries, tick } = fixture(t)
  const attach = transport.listen
  let resolve
  transport.listen = (...args) => new Promise(done => { resolve = () => done(attach(...args)) })
  const first = store.initEvents()
  store.cleanup()
  transport.listen = attach
  await start('task')
  resolve()
  await first
  assert.equal(listeners.size, 1)
  assert.equal(reconnects.size, 1)
  store.cleanup()
  await tick(60_000)
  assert.equal(listeners.size, 0)
  assert.equal(reconnects.size, 0)
  assert.deepEqual(queries, [])
})

test('a command that returns after app disposal cannot revive a task or restart polling', async t => {
  const { store, transport, start, tick } = fixture(t)
  let finish, calls = 0
  transport.invoke = async () => {
    calls++
    return new Promise(resolve => { finish = resolve })
  }
  const pending = start('late')
  await flush()
  store.cleanup()
  finish('late')
  await pending
  await tick(60_000)
  assert.equal(store.tasks.late, undefined)
  assert.equal(calls, 1)
})

test('late and missing snapshots must not override live progress or a terminal event', async t => {
  const { store, transport, start, send } = fixture(t)
  await start('racing')
  let finish
  transport.snapshot = () => new Promise(resolve => { finish = resolve })
  let check = store.recheck('racing')
  send('racing', 'extracting', 2, { percent: 75 })
  finish(null)
  await check
  assert.equal(store.tasks.racing.sync, 'ok')
  check = store.recheck('racing')
  send('racing', 'failed', 3, { error: 'disk full' })
  finish({ install_id: 'racing', revision: 2, phase: 'extracting', percent: 75 })
  await check
  assert.equal(store.tasks.racing.phase, 'failed')
  assert.equal(store.tasks.racing.error, 'disk full')
  assert.equal(store.hasActiveTask('racing'), false)
})

test('real progress panel renders one card per task, offers recovery, and disappears after reconciliation', async t => {
  const { pinia, store, transport, start, send } = fixture(t)
  async function renderPanel() {
    const app = createSSRApp(Panel)
    app.use(pinia)
    app.use(createI18n({ legacy: false, locale: 'zh-CN', messages: { 'zh-CN': zh } }))
    const context = {}
    await renderToString(app, context)
    return context.teleports.body
  }
  await start('a', 'Database')
  await start('b', 'Runtime')
  send('a', 'extracting', 1, { percent: 80 })
  send('b', 'building', 1)
  const panel = await renderPanel()
  assert.equal(panel.match(/class="progress-toast"/g).length, 2)
  assert.match(panel, /80%/)
  assert.doesNotMatch(panel, /100%/)
  assert.ok(panel.includes(zh.recheckInstall) && panel.includes(zh.hideInstallTask))
  store.dismiss('a')
  store.dismiss('b')
  const hidden = await renderPanel()
  assert.doesNotMatch(hidden, /progress-toast/)
  assert.match(hidden, /显示后台安装任务（2）/)
  transport.snapshot = id => ({ install_id: id, phase: 'completed', revision: 2 })
  await Promise.all([store.recheck('a'), store.recheck('b')])
  assert.doesNotMatch(await renderPanel(), /progress-panel/)
})
