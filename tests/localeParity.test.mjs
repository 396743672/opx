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

/** Rust 原始字符串前缀：r"..." / r#"..."# / r##"..."## */
const RAW_STRING = /r(#*)"/y

/**
 * 剥离 Rust 源码里的注释：行注释整段丢掉、块注释（允许嵌套）只保留换行。
 *
 * 逐字符扫描而非正则——字符串字面量里的 `//`（例如 `"http://127.0.0.1"`）不是注释，
 * 字面量内容必须原样留下（`i18n:key` 就在字面量里）。
 */
function stripRustComments(source) {
  let out = ''
  let i = 0
  const n = source.length
  while (i < n) {
    const c = source[i]
    const d = source[i + 1]
    if (c === '/' && d === '/') {
      while (i < n && source[i] !== '\n') i++
      continue
    }
    if (c === '/' && d === '*') {
      let depth = 1
      i += 2
      while (i < n && depth > 0) {
        if (source[i] === '/' && source[i + 1] === '*') {
          depth++
          i += 2
        } else if (source[i] === '*' && source[i + 1] === '/') {
          depth--
          i += 2
        } else {
          if (source[i] === '\n') out += '\n'
          i++
        }
      }
      continue
    }
    // 字符串字面量（含 b"..." / r#"..."#）：原样保留
    RAW_STRING.lastIndex = i
    const looksRaw = c === 'r' && !/[A-Za-z0-9_]/.test(source[i - 1] ?? '')
    const raw = looksRaw ? RAW_STRING.exec(source) : null
    if (raw) {
      const closing = `"${raw[1]}`
      const end = source.indexOf(closing, i + raw[0].length)
      const stop = end === -1 ? n : end + closing.length
      out += source.slice(i, stop)
      i = stop
      continue
    }
    if (c === '"') {
      out += c
      i++
      while (i < n && source[i] !== '"') {
        if (source[i] === '\\') {
          out += source[i] + (source[i + 1] ?? '')
          i += 2
          continue
        }
        out += source[i]
        i++
      }
      if (i < n) {
        out += '"'
        i++
      }
      continue
    }
    // 字符字面量（'"'、'\n'）：整段跳过，避免其中的引号被当成字符串开头
    const chr = /^'(?:\\.|[^\\'])'/.exec(source.slice(i, i + 4))
    if (chr) {
      out += chr[0]
      i += chr[0].length
      continue
    }
    out += c
    i++
  }
  return out
}

/** 从 `from` 起跳过字符串字面量，返回其后的位置（不是字面量则返回 `from`） */
function skipString(source, from) {
  if (source[from] !== '"') return from
  let i = from + 1
  while (i < source.length && source[i] !== '"') i += source[i] === '\\' ? 2 : 1
  return Math.min(i + 1, source.length)
}

/**
 * 去掉内联 `#[cfg(test)]` 项（模组/函数）：那里的 `i18n:xxx` 是测试夹具，
 * 不该被当成"运行时用到的 key"。按属性后面第一个 `{`（或 `;`）做括号配对跳过整块。
 */
function stripCfgTestItems(source) {
  const attr = '#[cfg(test)]'
  let out = ''
  let from = 0
  for (;;) {
    const at = source.indexOf(attr, from)
    if (at === -1) return out + source.slice(from)
    out += source.slice(from, at)
    let i = at + attr.length
    while (i < source.length && source[i] !== '{' && source[i] !== ';') {
      const next = skipString(source, i)
      i = next === i ? i + 1 : next
    }
    if (i >= source.length) return out
    if (source[i] === ';') {
      from = i + 1
      continue
    }
    let depth = 0
    while (i < source.length) {
      const ch = source[i]
      if (ch === '"') {
        i = skipString(source, i)
        continue
      }
      const chr = /^'(?:\\.|[^\\'])'/.exec(source.slice(i, i + 4))
      if (chr) {
        i += chr[0].length
        continue
      }
      if (ch === '{') depth++
      if (ch === '}') {
        depth--
        if (depth === 0) {
          i++
          break
        }
      }
      i++
    }
    from = i
  }
}

/** 扫描前先剥掉注释与内联测试块，只留下真正会随发布生效的代码 */
const liveCode = (text) => stripCfgTestItems(stripRustComments(text))

test('the Rust i18n scanner ignores comments, inline test modules and string-safe //', () => {
  const sample = `fn real() -> String { "i18n:realKey".into() } // i18n:lineCommentKey
/* i18n:blockKey
   /* i18n:nestedBlockKey */
   i18n:stillBlockKey */
#[cfg(test)]
mod tests {
    #[test]
    fn t() { assert_eq!(err(), "i18n:inlineTestKey"); }
}
fn url() -> &'static str { "http://127.0.0.1" }
fn after() { "i18n:afterKey" }
`
  const keys = [...liveCode(sample).matchAll(/i18n:([A-Za-z0-9_.-]+)/g)].map((m) => m[1])
  assert.deepEqual(keys, ['realKey', 'afterKey'])
})

test('every i18n: key referenced by Rust sources exists in both locales', () => {
  const root = fileURLToPath(new URL('..', import.meta.url))
  const zhKeys = new Set(flatten(zh))
  const enKeys = new Set(flatten(en))
  const found = new Map() // key → 首次出现的位置（便于定位漏翻来源）
  for (const rootName of ['crates', 'src-tauri']) {
    for (const file of rustSources(join(root, rootName))) {
      const code = liveCode(readFileSync(file, 'utf8'))
      const lines = code.split(/\r?\n/)
      lines.forEach((line, index) => {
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

// 运行时编译守卫：字面量 @ 必须写成 {'@'}，否则 vue-i18n 的 createCompileError
// 打出 code 10（INVALID_LINKED_FORMAT）→ 全局 errorHandler 弹「运行出错 10」+ 白屏。
// tsc/vite 抓不到（消息是字符串，只有渲染时才编译）。这里直接以子进程调用
// scripts/check-i18n.mjs（build 也用它），保证 build 与 node --test 单一逻辑源。
test('all locale messages compile without vue-i18n runtime errors', async () => {
  const { spawnSync } = await import('node:child_process')
  const root = fileURLToPath(new URL('..', import.meta.url))
  const res = spawnSync(process.execPath, ['scripts/check-i18n.mjs'], {
    cwd: root,
    encoding: 'utf8',
  })
  assert.equal(
    res.status,
    0,
    `i18n 消息编译校验失败（字面量 @ 要写成 {'@'}）:\n${res.stdout}\n${res.stderr}`,
  )
})
