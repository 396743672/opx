// 语言包 key 对齐守卫：zh-CN 与 en-US 的 key 集合必须完全一致，
// 否则漏翻的 key 会在界面上退化成裸 key（或另一种语言回退成中文）。
import assert from 'node:assert/strict'
import test from 'node:test'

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
