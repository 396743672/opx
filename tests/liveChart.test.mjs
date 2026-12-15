import assert from 'node:assert/strict'
import test from 'node:test'
import {
  appendChartSample,
  chartLagMs,
  chartWindow,
  compactChartPoints,
  cpuScaleMax,
  historyWindowMs,
  sampleIndexAt,
  visibleSamples,
} from '../src/utils/liveChart.ts'

test('chart windows follow the setting across all polling intervals, with room for animation', () => {
  for (const seconds of [60, 300, 900, 3600]) {
    const { spanMs } = chartWindow(seconds)
    assert.equal(spanMs, seconds * 1000)
    for (const interval of [250, 500, 1000, 2000, 5000]) {
      const retained = historyWindowMs(seconds, interval)
      const count = Math.floor(retained / interval) + 1
      const samples = Array.from({ length: count }, (_, i) => ({ sampled_at: i * interval }))
      const shown = visibleSamples(samples, spanMs, interval)
      const left = samples.at(-1).sampled_at - chartLagMs(interval) - spanMs
      assert.ok(shown[0].sampled_at <= left - interval)
      assert.equal(shown.at(-1), samples.at(-1))
      if (interval === 250 && seconds === 3600) assert.ok(shown.length >= 14_401)
    }
  }
  for (const invalid of [undefined, null, 0, NaN, 42]) {
    assert.equal(chartWindow(invalid).spanMs, 60_000)
  }
})

test('shrinking the window clips the visible series immediately and retains interpolation data', () => {
  const samples = Array.from({ length: 3601 }, (_, i) => ({ sampled_at: i * 1000 }))
  const shown = visibleSamples(samples, 60_000, 1000)
  assert.ok(shown.length < 70)
  assert.equal(sampleIndexAt(shown, 0), -1)
  assert.equal(sampleIndexAt(shown, 3_599_500), shown.length - 2)
  assert.equal(sampleIndexAt(shown, 3_600_000), shown.length - 1)
  assert.equal(sampleIndexAt([], 1000), -1)
})

test('history drops expired samples without duplicating the latest on settings changes', () => {
  const history = [{ sampled_at: 1 }, { sampled_at: 2 }, { sampled_at: 3 }]
  const next = appendChartSample(history, { sampled_at: 3 }, 2)
  assert.deepEqual(next, history.slice(1))
  assert.equal(history.length, 3)
  assert.deepEqual(appendChartSample(next, { sampled_at: 4 }, 3), [{ sampled_at: 3 }, { sampled_at: 4 }])
})

test('CPU axis accommodates multicore usage in steps of one logical core', () => {
  assert.equal(cpuScaleMax([]), 100)
  assert.equal(cpuScaleMax([{ cpu_usage: 72 }]), 100)
  assert.equal(cpuScaleMax([{ cpu_usage: 170 }]), 200)
  assert.equal(cpuScaleMax([{ cpu_usage: 250 }, { cpu_usage: 170 }]), 300)
})

test('dense curves keep both extremes per pixel in time order and preserve endpoints', () => {
  const points = Array.from({ length: 14_401 }, (_, i) => ({ x: i / 24, y: 50 }))
  points[101].y = 10
  points[102].y = 90
  points[130].y = 80
  points[131].y = 20
  const drawn = compactChartPoints(points)
  assert.ok(drawn.length <= 1204)
  assert.equal(drawn[0], points[0])
  assert.equal(drawn.at(-1), points.at(-1))
  for (const index of [101, 102, 130, 131]) assert.ok(drawn.includes(points[index]))
  assert.ok(drawn.every((point, i) => !i || point.x > drawn[i - 1].x))
})
