// i18n 消息编译守卫：用真实 vue-i18n 运行时把所有词条走一遍。
//
// 为什么必须运行时编译而非仅 key 对齐：vue-i18n 的消息语法里 `@` 是 linked message
// 前缀，字面量 `@`（如 user@server、root@localhost）必须写成 {'@'}，否则 t() 触发
// `createCompileError`（code 10 = INVALID_LINKED_FORMAT），经全局 errorHandler 弹
// 「运行出错 10」+ 组件渲染中断。这类错误 dev 的 tsc/vite 都发现不了——消息是字符串，
// 只有渲染到那条时才编译。2026-11-24、2026-12-17 两次踩坑，故此守卫串进 npm run build。
//
// 退出码非 0 即拦下打包；CI 的 `node --test tests/*.mjs` 也通过 tests 版本复检同一逻辑。
import { createI18n } from 'vue-i18n'

const zh = (await import('../src/locales/zh-CN.ts')).default
const en = (await import('../src/locales/en-US.ts')).default

function flatten(value, prefix = '', out = {}) {
  for (const [key, child] of Object.entries(value)) {
    const path = `${prefix}${key}`
    if (child && typeof child === 'object' && !Array.isArray(child)) flatten(child, `${path}.`, out)
    else out[path] = child
  }
  return out
}

async function check(locale, messages) {
  const flat = flatten(messages)
  // vue-i18n 遇到非法消息语法时**不抛异常**，而是 console.error 打 `[intlify] Message
  // compilation error` 后回退显示原文；全局 errorHandler 仍会弹「运行出错 10」。
  // 因此检测信号是 console.error 里的 "Message compilation error"，不是 try/catch。
  const i18n = createI18n({ legacy: false, locale, messages: { [locale]: messages }, missingWarn: false, fallbackWarn: false })
  const bad = []
  const origError = console.error
  const origWarn = console.warn
  let captured = []
  console.error = (...args) => { captured.push(args.map(String).join(' ')) }
  console.warn = () => {}
  try {
    for (const key of Object.keys(flat)) {
      captured = []
      i18n.global.t(key)
      const compileErr = captured.find((line) => line.includes('Message compilation error'))
      if (compileErr) bad.push({ key, message: compileErr })
    }
  } finally {
    console.error = origError
    console.warn = origWarn
  }
  return bad
}

let failed = false
for (const [locale, messages] of [
  ['zh-CN', zh],
  ['en-US', en],
]) {
  const bad = await check(locale, messages)
  if (bad.length) {
    failed = true
    console.error(`[check-i18n] ${locale}: ${bad.length} 条消息运行时编译失败：`)
    for (const { key, message } of bad) {
      console.error(`  - ${key}: ${String(message).split('\n')[0]}`)
    }
    console.error('提示：消息里的字面量 @ 要写成 {\'@\'}（单引号），否则 vue-i18n 当作 linked message 前缀。')
  } else {
    console.log(`[check-i18n] ${locale}: OK`)
  }
}

if (failed) process.exit(1)
