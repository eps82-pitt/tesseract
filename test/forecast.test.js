'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const { forecast } = require('../src/engine/limits')

const now = Date.parse('2026-12-21T12:00:00Z')
const minute = 60000
const sample = (ago, usedPercent, reset = 120) =>
  ({ at: now - ago * minute, usedPercent, resetsAt: now + reset * minute })

test('rising use over ten minutes predicts exhaustion at the measured pace', () => {
  const samples = [sample(10, 40), sample(5, 44), sample(0, 50)]
  assert.deepEqual(forecast(samples, now), { runsOutAt: '2026-12-21T12:50:00.000Z' })
})

test('flat and falling use have no forecast', () => {
  for (const end of [40, 39]) assert.equal(forecast([sample(20, 40), sample(10, 40), sample(0, end)], now), null)
})

test('requires three distinct readings in the past hour spanning at least ten minutes', () => {
  const pair = [sample(10, 40), sample(0, 60)]
  for (const samples of [[], pair, [sample(61, 30), ...pair], [...pair, sample(0, 60)],
    [sample(9, 40), sample(5, 50), sample(0, 60)]]) assert.equal(forecast(samples, now), null)
})

test('a reset between samples starts a new history', () => {
  assert.equal(forecast([sample(20, 10, -15), sample(10, 20), sample(0, 30)], now), null)
})

test('exhaustion at or after reset means the limit lasts', () => {
  for (const reset of [49, 50]) {
    assert.deepEqual(forecast([sample(10, 40, reset), sample(5, 45, reset), sample(0, 50, reset)], now),
      { lasts: true })
  }
})
