import assert from 'node:assert/strict'
import test from 'node:test'
import {
  DEFAULT_WEB_PORT,
  integerLimits,
  validInteger,
  validIntegerChanges,
  webPortFor,
} from '../src/modules/settings/integerSettings.ts'

test('all integer settings enforce the backend ranges before saving', () => {
  for (const [field, max] of Object.entries(integerLimits)) {
    assert.ok(validInteger(field, 1))
    assert.ok(validInteger(field, max))
    for (const value of ['', '9', null, undefined, 0, -1, 9.5, max + 1, NaN, Infinity]) {
      assert.equal(validInteger(field, value), false, field + ' accepted ' + value)
    }
  }
})

test('invalid drafts preserve saved integers while other changes continue to save', () => {
  const saved = { ...integerLimits, alert_system_cpu: 75, web_port: 8080, smtp_port: 25, snapshot_keep: 8 }
  const draft = { ...saved, alert_system_cpu: 9.5, alert_process_mem: 80, web_port: 8.5, smtp_port: '', snapshot_keep: 5.5 }
  Object.assign(saved, validIntegerChanges(draft))
  assert.deepEqual(saved, {
    ...integerLimits, alert_system_cpu: 75, alert_process_mem: 80, web_port: 8080, smtp_port: 25, snapshot_keep: 8,
  })
  draft.alert_system_cpu = 10
  draft.web_port = 8081
  Object.assign(saved, validIntegerChanges(draft))
  assert.equal(saved.alert_system_cpu, 10)
  assert.equal(saved.web_port, 8081)
})

test('web UI port prefers the still-unsaved valid input over the debounced setting', () => {
  // 保存有 400ms 防抖：刚把端口改成 8081 立刻点「打开」，必须用 8081 而不是旧的 8080
  assert.equal(webPortFor(8081, 8080), 8081)
  assert.equal(webPortFor(8080, 8080), 8080)
  // 输入框被清空 / 非法时退回已保存值，再退回后端默认端口
  assert.equal(webPortFor('', 8080), 8080)
  assert.equal(webPortFor(8.5, 8080), 8080)
  assert.equal(webPortFor(70000, 8080), 8080)
  assert.equal(webPortFor('', undefined), DEFAULT_WEB_PORT)
  assert.equal(webPortFor(null, -1), 17580)
})
