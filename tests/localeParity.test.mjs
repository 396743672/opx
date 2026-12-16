// 语言包 key 对齐守卫：zh-CN 与 en-US 的 key 集合必须完全一致，
// 否则漏翻的 key 会在界面上退化成裸 key（或另一种语言回退成中文）。
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const zh = (await import('../src/locales/zh-CN.ts')).default
const en = (await import('../src/locales/en-US.ts')).default

/** 展平嵌套语言包为 `a.b.c` 形式的 key 列表（数组不视为分组） */
function flatten(value, prefix = '') {
  return Object.entries(value).flatMap(([key, child]) =>
    child && typeof child === 'object' && !Array.isArray(child)
      ? flatten(child, `${prefix}${key}.`)
      : [`${prefix}${key}`],
  )
}

test('zh-CN and en-US define exactly the same translation keys', () => {
  const zhKeys = new Set(flatten(zh))
  const enKeys = new Set(flatten(en))
  const missingInEn = [...zhKeys].filter((key) => !enKeys.has(key))
  const missingInZh = [...enKeys].filter((key) => !zhKeys.has(key))
  assert.deepEqual(missingInEn, [], 'keys present in zh-CN but missing in en-US')
  assert.deepEqual(missingInZh, [], 'keys present in en-US but missing in zh-CN')
  assert.ok(zhKeys.size > 1000, 'locale parse looks wrong (too few keys)')
})

/** 仓库里所有 Rust 源文件（跳过 tests 集成测试目录：那里的 `i18n:xxx` 是测试夹具） */
function rustSources(dir, out = []) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (entry.name === 'target' || entry.name === 'tests' || entry.name === 'node_modules') continue
      rustSources(join(dir, entry.name), out)
    } else if (entry.name.endsWith('.rs')) {
      out.push(join(dir, entry.name))
    }
  }
  return out
}

test('every i18n: key referenced by Rust sources exists in both locales', () => {
  const root = fileURLToPath(new URL('..', import.meta.url))
  const zhKeys = new Set(flatten(zh))
  const enKeys = new Set(flatten(en))
  const found = new Map() // key → 首次出现的位置（便于定位漏翻来源）
  for (const rootName of ['crates', 'src-tauri']) {
    for (const file of rustSources(join(root, rootName))) {
      const lines = readFileSync(file, 'utf8').split(/\r?\n/)
      lines.forEach((line, index) => {
        // 注释里的示例（如 `i18n:key`）不是真实 key
        if (/^\s*\/\//.test(line)) return
        for (const match of line.matchAll(/i18n:([A-Za-z0-9_.-]+)/g)) {
          const key = match[1]
          if (!found.has(key)) found.set(key, `${file}:${index + 1}`)
        }
      })
    }
  }
  assert.ok(found.size > 30, `Rust i18n scan looks wrong (only ${found.size} keys)`)
  const missing = [...found.entries()]
    .filter(([key]) => !zhKeys.has(key) || !enKeys.has(key))
    .map(([key, where]) => `${key} (used at ${where.replace(root, '')})`)
  assert.deepEqual(missing, [], 'Rust i18n keys missing from zh-CN/en-US locales')
})
