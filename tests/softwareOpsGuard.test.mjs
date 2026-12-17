// 软件卡片操作按钮的状态守卫：防止"刚点启动就能点停止"、"运行中能升级/备份/重置"。
// 这些按钮只能在浏览器里手点，故把判定收敛成纯函数后直接单测状态矩阵（TDD）。
import assert from 'node:assert/strict'
import test from 'node:test'
import { operationAllowed } from '../src/utils/softwareOpsGuard.ts'

const ALL_OPS = [
  'start', 'stop', 'upgrade', 'config', 'log', 'backup', 'reset', 'startup', 'deps', 'uninstall',
]

test('启动过渡态（Starting/Initializing/Stopping）禁用一切按钮', () => {
  for (const status of ['Starting', 'Initializing', 'Stopping']) {
    for (const op of ALL_OPS) {
      assert.equal(operationAllowed(status, op), false, `${status} 不应允许 ${op}`)
    }
  }
})

test('运行中（Running）只允许停止和日志', () => {
  for (const op of ALL_OPS) {
    const allowed = operationAllowed('Running', op)
    assert.equal(allowed, op === 'stop' || op === 'log', `Running 的 ${op} 判定错误`)
  }
})

test('停止态（Stopped/Unknown）除停止外全部可用', () => {
  for (const status of ['Stopped', 'Unknown']) {
    for (const op of ALL_OPS) {
      assert.equal(operationAllowed(status, op), op !== 'stop', `${status} 的 ${op} 判定错误`)
    }
  }
})

test('Error 态：有存活进程才可停止，其余可用', () => {
  assert.equal(operationAllowed('Error', 'stop', { hasPid: true }), true)
  assert.equal(operationAllowed('Error', 'stop', { hasPid: false }), false)
  assert.equal(operationAllowed('Error', 'upgrade'), true)
  assert.equal(operationAllowed('Error', 'log'), true)
})

test('操作进行中（acting）一律禁用防重', () => {
  for (const op of ALL_OPS) {
    assert.equal(operationAllowed('Stopped', op, { acting: 'start' }), false, `acting 时 ${op} 应禁用`)
    assert.equal(operationAllowed('Running', op, { acting: 'stop' }), false, `acting 时 ${op} 应禁用`)
  }
})
