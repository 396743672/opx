import assert from 'node:assert/strict'
import test from 'node:test'
import { integerLimits, validInteger, validIntegerChanges } from '../src/modules/settings/integerSettings.ts'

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
