import assert from 'node:assert/strict'
import test from 'node:test'
import {
  appendChartSample,
  chartLagMs,
  chartWindow,
  compactChartPoints,
  cpuScaleMax,
  historyWindowMs,
  maxValue,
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

test('history is capped at 20000 samples and stays strictly ordered on replay', () => {
  const cutoff = 0
  const history = Array.from({ length: 25_000 }, (_, i) => ({ sampled_at: i }))
  const next = appendChartSample(history, { sampled_at: 25_000 }, cutoff)
  assert.equal(next.length, 20_000, 'history must never exceed MAX_LIVE_SAMPLES')
  assert.equal(next[0].sampled_at, 5_001, 'oldest samples were dropped')
  assert.equal(next.at(-1).sampled_at, 25_000)
  assert.equal(history.length, 25_000, 'input array is not mutated in place')

  // Out-of-order sample (settings replay / clock skew): everything at or after it is dropped
  // so the series handed to the chart stays strictly increasing.
  const replayed = appendChartSample([{ sampled_at: 1 }, { sampled_at: 2 }, { sampled_at: 3 }], { sampled_at: 1.5 }, 0)
  assert.deepEqual(replayed, [{ sampled_at: 1 }, { sampled_at: 1.5 }])
  const older = appendChartSample([{ sampled_at: 5 }, { sampled_at: 6 }], { sampled_at: 2 }, 0)
  assert.deepEqual(older, [{ sampled_at: 2 }])
  for (let i = 1; i < replayed.length; i++) {
    assert.ok(replayed[i].sampled_at > replayed[i - 1].sampled_at)
  }
})

test('maxValue copes with huge series without spreading arguments', () => {
  assert.equal(maxValue([], 1024), 1024)
  assert.equal(maxValue([null, undefined, NaN, 3, 9], 1024), 1024)
  assert.equal(maxValue([null, 2048, 3], 1024), 2048)
  assert.equal(maxValue([-5], 1024), 1024)
  // 20k values would be near the argument-count limit for Math.max(...values)
  const big = Array.from({ length: 20_000 }, (_, i) => (i === 12_345 ? 4_096 : 1))
  assert.equal(maxValue(big, 0), 4_096)
})

test('compactChartPoints bounds a 1h series to two points per pixel column and preserves extremes', () => {
  const width = 600
  const points = Array.from({ length: 14_401 }, (_, i) => ({ x: (i / 14_400) * width, y: 50 }))
  points[7_000].y = -20 // global minimum
  points[11_111].y = 130 // global maximum
  const drawn = compactChartPoints(points)
  assert.ok(drawn.length <= 2 * width + 2, `expected <= ${2 * width + 2} points, got ${drawn.length}`)
  assert.equal(drawn[0], points[0])
  assert.equal(drawn.at(-1), points.at(-1))
  assert.ok(drawn.includes(points[7_000]), 'global minimum must survive compaction')
  assert.ok(drawn.includes(points[11_111]), 'global maximum must survive compaction')
  const ys = drawn.map((p) => p.y)
  assert.equal(Math.min(...ys), -20)
  assert.equal(Math.max(...ys), 130)
  for (let i = 1; i < drawn.length; i++) assert.ok(drawn[i].x >= drawn[i - 1].x)
})
