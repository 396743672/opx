// 行为级回归：把真实的 useScrollClock 用 esbuild 打成一个可在 Node 跑的包，
// 用可控的 rAF / document.visibilityState 驱动它，断言「不可见时不调度 rAF」。
// 这些是页面里手点才能观察的副作用，用可运行 probe 才能挡住回归。
import assert from 'node:assert/strict'
import test, { after } from 'node:test'
import { readFileSync, mkdirSync, rmSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { build } from 'esbuild'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..')
const tmpDir = join(here, '.scrollClock.tmp')
const bundlePath = join(tmpDir, 'clock.mjs')

const stubSettings = `
export function useSettingsStore() {
  return { settings: {
    monitor_animation_mode: 'balanced',
    monitor_chart_fps: 'display',
    monitor_collect_interval_ms: 1000,
    monitor_history_window_secs: 60,
  } }
}`
const stubLiveChart = `
export function chartLagMs(i) { return 2 * i + 250 }
export function chartWindow(s) { return { spanMs: (s ?? 60) * 1000, label: 'w' } }
export function collectIntervalMs(v) { return [250,500,1000,2000,5000].includes(v) ? v : 1000 }
`
// 共享启动遮罩标志：测试持同一个 ref，直接翻转 booting 观察 rAF 门控。
// 默认 false 表示「已过启动阶段」，让既有用例语义不变；新用例显式置 true。
const stubBoot = `
import { ref } from 'vue'
export const appBooting = globalThis.__opxBooting ??= ref(false)
`

await build({
  entryPoints: [join(root, 'src/composables/useScrollClock.ts')],
  outfile: bundlePath,
  bundle: true,
  write: true,
  format: 'esm',
  platform: 'node',
  external: ['vue'],
  logLevel: 'silent',
  plugins: [
    {
      name: 'stubs',
      setup(b) {
        b.onResolve({ filter: /^@\/stores\/settings$/ }, () => ({ path: 'settings', namespace: 'stub' }))
        b.onResolve({ filter: /^@\/utils\/liveChart$/ }, () => ({ path: 'liveChart', namespace: 'stub' }))
        b.onResolve({ filter: /^@\/composables\/appBooting$/ }, () => ({ path: 'booting', namespace: 'stub' }))
        b.onLoad({ filter: /.*/, namespace: 'stub' }, (a) => ({
          contents:
            a.path === 'settings' ? stubSettings : a.path === 'booting' ? stubBoot : stubLiveChart,
          loader: 'js',
        }))
      },
    },
  ],
})

const { useScrollClock } = await import(`file://${bundlePath.replace(/\\/g, '/')}`)
const { effectScope, ref } = await import('vue')

/** 从 store/全局拿到测试可控的 booting ref（来自 stub 模块）。 */
function bootRef() {
  return globalThis.__opxBooting ??= ref(false)
}

after(() => rmSync(tmpDir, { recursive: true, force: true }))

/** 建立一个受控的 window/document，rAF 只入队、由测试手动驱动。 */
function makeEnv(initialVisibility = 'visible') {
  const listeners = new Map()
  const queue = new Map()
  let nextId = 0
  let scheduled = 0
  const env = {
    now: 1000,
    scheduled() { return scheduled },
    pending() { return queue.size },
    frame(t) {
      const cbs = [...queue.values()]
      queue.clear()
      env.now = t
      for (const cb of cbs) cb(t)
    },
    setVisibility(state) {
      env.doc.visibilityState = state
      for (const fn of listeners.get('visibilitychange') ?? []) fn()
    },
    win: {
      requestAnimationFrame(cb) {
        const id = ++nextId
        queue.set(id, cb)
        scheduled++
        return id
      },
      cancelAnimationFrame(id) { queue.delete(id) },
    },
    doc: {
      visibilityState: initialVisibility,
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, [])
        listeners.get(type).push(fn)
      },
      removeEventListener(type, fn) {
        const arr = listeners.get(type) ?? []
        const i = arr.indexOf(fn)
        if (i >= 0) arr.splice(i, 1)
      },
    },
  }
  return env
}

function withEnv(env, fn) {
  const prevWin = globalThis.window
  const prevDoc = globalThis.document
  const prevNow = globalThis.performance?.now
  globalThis.window = env.win
  globalThis.document = env.doc
  globalThis.performance = { now: () => env.now }
  try {
    return fn()
  } finally {
    globalThis.window = prevWin
    globalThis.document = prevDoc
    if (prevNow) globalThis.performance = { now: prevNow }
  }
}

function mountClock() {
  const scope = effectScope()
  let clock
  const warn = console.warn
  console.warn = () => {} // onMounted/onUnmounted 脱离组件会告警，这里只测调度副作用
  try {
    scope.run(() => { clock = useScrollClock() })
  } finally {
    console.warn = warn
  }
  return { clock, scope }
}

test('mount with no samples must NOT spin rAF (startup guard)', () => {
  const env = makeEnv('visible')
  withEnv(env, () => {
    const { clock, scope } = mountClock()
    // 挂载时 latest=0：此时任何 rAF 都是空转（clockEnd 返回 0、publish 不写值）。
    assert.equal(env.scheduled(), 0)
    // 首个真实采样到达后才开始排帧。
    clock.accept(2000)
    assert.equal(env.scheduled(), 1)
    scope.stop()
  })
})

test('accept() starts the rAF loop and visible frames advance the clock', () => {
  const env = makeEnv('visible')
  withEnv(env, () => {
    const { clock, scope } = mountClock()
    clock.accept(2000)
    assert.equal(env.pending(), 1, '第一帧应被调度')
    const before = clock.end.value
    env.frame(1016)
    env.frame(1032)
    assert.ok(clock.end.value >= before, '可见时右沿只前进')
    assert.ok(env.pending() >= 1, '可见时持续调度下一帧')
    scope.stop()
  })
})

test('hidden document must NOT schedule rAF (the startup/drag stutter guard)', () => {
  const env = makeEnv('hidden')
  withEnv(env, () => {
    const { clock, scope } = mountClock()
    clock.accept(2000)
    // 收到采样后，隐藏状态下不应再排队任何渲染帧
    assert.equal(env.pending(), 0, '隐藏时 accept() 不得调度 rAF')
    env.frame(5000)
    assert.equal(env.pending(), 0, '隐藏时 tick 不得续帧')
    // 回到前台后恢复调度
    env.setVisibility('visible')
    assert.equal(env.pending(), 1, '恢复可见后应重新调度 rAF')
    scope.stop()
  })
})

test('visibilitychange while running cancels the pending frame and stops the loop', () => {
  const env = makeEnv('visible')
  withEnv(env, () => {
    const { clock, scope } = mountClock()
    clock.accept(2000)
    assert.equal(env.pending(), 1)
    env.setVisibility('hidden')
    assert.equal(env.pending(), 0, '切到后台必须取消在途帧')
    env.frame(9000)
    assert.equal(env.pending(), 0, '后台帧不得续帧')
    scope.stop()
  })
})

test('booting mask must NOT schedule rAF even when document is visible (skeleton-first guard)', () => {
  const env = makeEnv('visible')
  bootRef().value = true
  withEnv(env, () => {
    const { clock, scope } = mountClock()
    clock.accept(2000)
    assert.equal(env.pending(), 0, '遮罩期间即使 visible+有数据也不得排帧（v-show 图表已挂载）')
    env.frame(5000)
    assert.equal(env.pending(), 0, '遮罩期间 tick 不得续帧')
    scope.stop()
  })
  bootRef().value = false
})

test('releasing the boot mask resumes rAF and catches the clock up', () => {
  const env = makeEnv('visible')
  bootRef().value = true
  withEnv(env, () => {
    const { clock, scope } = mountClock()
    clock.accept(2000)
    assert.equal(env.pending(), 0, '遮罩中不排帧')
    // 解除遮罩（模拟设置加载完成）
    bootRef().value = false
    assert.equal(env.pending(), 1, '解除遮罩后必须补排一帧')
    env.frame(6000)
    assert.ok(clock.end.value > 0, '恢复后右沿推进')
    assert.ok(env.pending() >= 1, '恢复后循环续帧')
    scope.stop()
  })
  bootRef().value = false
})

test('source guard: schedule() is gated by visibility, boot mask, and data presence', () => {
  const src = readFileSync(join(root, 'src/composables/useScrollClock.ts'), 'utf8')
  assert.match(src, /visibilitychange/, '必须监听 visibilitychange')
  // 隐藏判定必须在 schedule 里拦住，而不是只靠浏览器自动降频
  const schedule = src.slice(src.indexOf('function schedule()'), src.indexOf('function tick('))
  assert.match(schedule, /hidden/, 'schedule() 必须检查 hidden')
  assert.match(schedule, /appBooting\.value/, 'schedule() 必须检查启动遮罩，避免遮罩期空转')
  assert.match(schedule, /latest/, 'schedule() 必须在无数据时早返回，避免启动空转')
})

test('App.vue releases boot mask on settings load, not on first systemInfo', () => {
  const src = readFileSync(join(root, 'src/App.vue'), 'utf8')
  // 遮罩解除必须紧随设置加载完成
  const loadAt = src.indexOf('await settingsStore.loadSettings()')
  const releaseAt = src.indexOf('booting.value = false', loadAt)
  assert.ok(loadAt > 0, '必须存在 await settingsStore.loadSettings()')
  assert.ok(releaseAt > loadAt, '设置加载完成后必须解除 booting')
  // 不得再以 systemInfo 首值为解除条件（watch 监听 systemStore.systemInfo 的旧逻辑）
  assert.equal(
    /watch\(\s*\(\)\s*=>\s*systemStore\.systemInfo/.test(src),
    false,
    '不得再监听 systemInfo 首值来解除遮罩',
  )
  // 3s 兜底安全网仍在
  assert.match(src, /setTimeout\([\s\S]*?3000\)/, '3s 超时兜底必须保留')
})
