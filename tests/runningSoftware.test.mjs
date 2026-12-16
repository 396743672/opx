import assert from 'node:assert/strict'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { createPinia } from 'pinia'
import { createServer } from 'vite'
import { createSSRApp } from 'vue'
import { renderToString } from 'vue/server-renderer'

test('monitor follows a restart PID through delayed refreshes and reconnects', async (t) => {
  // Exercise the real stores and composable without a Tauri process or browser theme setup.
  const server = await createServer({
    configFile: false,
    resolve: { alias: { '@': fileURLToPath(new URL('../src', import.meta.url)) } },
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
    plugins: [{
      name: 'mock-transport',
      load(id) {
        if (id.endsWith('/src/stores/settings.ts')) return 'export const useSettingsStore = () => ({})'
        if (id.endsWith('/src/utils/ipc.ts')) return "export { invoke } from './transport'"
        if (id.endsWith('/src/utils/transport.ts')) return `
          const transport = {}
          export const getTransport = () => transport
          export const invoke = (...args) => transport.invoke(...args)
          export const listen = (...args) => transport.listen(...args)
        `
      },
    }],
  })
  t.after(() => server.close())
  const { getTransport } = await server.ssrLoadModule('/src/utils/transport.ts')
  const { useLifecycleStore } = await server.ssrLoadModule('/src/modules/software-manager/stores/lifecycle.ts')
  const { useSystemStore } = await server.ssrLoadModule('/src/stores/system.ts')
  const { useRunningSoftware } = await server.ssrLoadModule('/src/composables/useRunningSoftware.ts')
  const pinia = createPinia()
  const lifecycle = useLifecycleStore(pinia)
  const system = useSystemStore(pinia)
  let rows, onStatus, reconnect
  const software = { id: 'db', status: 'Stopped', pid: null }
  Object.assign(getTransport(), {
    invoke: async (command, args) => {
      if (command === 'list_installed_software') return [{ ...software }]
      if (command === 'sample_process_resources') return args.pids.map(pid => ({ pid, cpu_usage: 10 }))
      throw new Error(command)
    },
    listen: async (name, fn) => {
      assert.equal(name, 'software-status-changed')
      onStatus = (status, pid) => fn({ payload: { installed_id: software.id, status, pid } })
      return () => {}
    },
    onResync(fn) {
      reconnect = fn
      return () => {}
    },
  })
  await lifecycle.initListener()
  t.after(() => lifecycle.destroyListener())
  await lifecycle.refreshInstalled()
  await renderToString(createSSRApp({
    setup() {
      rows = useRunningSoftware().runningSoftware
      return () => null
    },
  }).use(pinia))
  const pids = () => rows.value.map(row => row.pid)
  assert.deepEqual(pids(), [])
  onStatus('Running', 101)
  assert.deepEqual(pids(), [101])
  system.setProcessPids(pids())
  await system.sampleProcesses(pids())
  assert.equal(system.processSamples[101].pid, 101)

  // Both requests captured the old PID. A restart arrives before either response.
  Object.assign(software, { status: 'Running', pid: 101 })
  const refresh = lifecycle.refreshInstalled()
  const sample = system.sampleProcesses(pids())
  onStatus('Running', 202)
  system.setProcessPids(pids())
  await Promise.all([refresh, sample])
  assert.deepEqual(pids(), [202])
  assert.equal(system.processSamples[101], undefined)
  assert.equal(system.processHistory[101], undefined)
  await system.sampleProcesses(pids())
  assert.equal(system.processSamples[202].pid, 202)

  software.pid = 303
  await reconnect()
  assert.deepEqual(pids(), [303])
  onStatus('Running', null)
  assert.deepEqual(pids(), [null])
  onStatus('Stopped', null)
  assert.deepEqual(pids(), [])
})

test('attachRunningSoftware unsubscribes its listeners and survives detach during listen', async (t) => {
  const server = await createServer({
    configFile: false,
    resolve: { alias: { '@': fileURLToPath(new URL('../src', import.meta.url)) } },
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
    plugins: [{
      name: 'mock-transport',
      load(id) {
        if (id.endsWith('/src/stores/settings.ts')) return 'export const useSettingsStore = () => ({})'
        if (id.endsWith('/src/utils/ipc.ts')) return "export { invoke } from './transport'"
        if (id.endsWith('/src/utils/transport.ts')) return `
          const transport = {}
          export const getTransport = () => transport
          export const invoke = (...args) => transport.invoke(...args)
          export const listen = (...args) => transport.listen(...args)
        `
      },
    }],
  })
  t.after(() => server.close())
  const { attachRunningSoftware } = await server.ssrLoadModule('/src/composables/useRunningSoftware.ts')

  let refreshes = 0
  let offResyncCalls = 0
  let offListenCalls = 0
  let resyncHandler
  let listenHandler
  let resolveListen
  const detach = attachRunningSoftware({
    refreshApps: () => { refreshes++ },
    onResync: (fn) => {
      resyncHandler = fn
      return () => { offResyncCalls++ }
    },
    listen: (name, fn) => {
      assert.equal(name, 'springboot-status-changed')
      listenHandler = fn
      return new Promise((resolve) => { resolveListen = () => resolve(() => { offListenCalls++ }) })
    },
  })

  // Both registrations point at refreshApps and are live while mounted.
  resyncHandler()
  listenHandler()
  assert.equal(refreshes, 2)

  // Unmount happens while `listen` is still pending: its unlisten must run on arrival.
  detach()
  assert.equal(offResyncCalls, 1, 'resync callback is unregistered on detach')
  assert.equal(offListenCalls, 0, 'the pending listen has nothing to unlisten yet')
  resolveListen()
  await Promise.resolve()
  await Promise.resolve()
  assert.equal(offListenCalls, 1, 'leaked listener is unsubscribed as soon as listen resolves')
  assert.equal(offResyncCalls, 1, 'detach is idempotent')

  // Normal unmount after listen resolved: detach calls the real unlisten exactly once.
  let off = 0
  const detach2 = attachRunningSoftware({
    refreshApps: () => {},
    onResync: () => () => {},
    listen: async () => () => { off++ },
  })
  await Promise.resolve()
  await Promise.resolve()
  detach2()
  detach2()
  assert.equal(off, 1)
})
