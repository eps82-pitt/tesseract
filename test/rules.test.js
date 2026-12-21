'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const {
  maxAutoContinuations,
  parseClock,
  inQuietHours,
  quietEndsAt,
  warningKey,
  checkLimitWarnings,
  continueAfterReset,
  isContinuationDue
} = require('../src/engine/rules')

const local = (y, m, d, h, min) => new Date(y, m - 1, d, h, min, 0, 0)

test('quiet hours handle same-day, midnight crossover, disabled and invalid ranges', () => {
  assert.equal(parseClock('22:30'), 22 * 60 + 30)
  assert.equal(parseClock('24:00'), null)
  assert.equal(parseClock('12:60'), null)
  assert.equal(parseClock('bad'), null)

  const night = { from: '22:00', to: '07:00' }
  assert.equal(inQuietHours(local(2026, 12, 21, 21, 59), night), false)
  assert.equal(inQuietHours(local(2026, 12, 21, 22, 0), night), true)
  assert.equal(inQuietHours(local(2026, 12, 22, 2, 15), night), true)
  assert.equal(inQuietHours(local(2026, 12, 22, 6, 59), night), true)
  assert.equal(inQuietHours(local(2026, 12, 22, 7, 0), night), false)
  assert.equal(quietEndsAt(local(2026, 12, 21, 23, 30), night), local(2026, 12, 22, 7, 0).toISOString())
  assert.equal(quietEndsAt(local(2026, 12, 22, 3, 15), night), local(2026, 12, 22, 7, 0).toISOString())
  assert.equal(quietEndsAt(local(2026, 12, 22, 12, 0), night), null)

  const day = { from: '09:00', to: '17:00' }
  assert.equal(inQuietHours(local(2026, 12, 21, 8, 59), day), false)
  assert.equal(inQuietHours(local(2026, 12, 21, 9, 0), day), true)
  assert.equal(inQuietHours(local(2026, 12, 21, 16, 59), day), true)
  assert.equal(inQuietHours(local(2026, 12, 21, 17, 0), day), false)
  assert.equal(quietEndsAt(local(2026, 12, 21, 10, 0), day), local(2026, 12, 21, 17, 0).toISOString())

  assert.equal(inQuietHours(local(2026, 12, 21, 23, 0), { enabled: false, from: '22:00', to: '07:00' }), false)
  assert.equal(inQuietHours(local(2026, 12, 21, 12, 0), { from: '09:00', to: '09:00' }), false)
})

test('limit warnings fire once per agent, window and reset period and skip first launch', () => {
  const now = Date.parse('2026-12-21T12:00:00.000Z')
  const resetA = '2026-12-21T15:00:00.000Z'
  const resetB = '2026-12-21T20:00:00.000Z'
  const limits = {
    claude: {
      windows: [
        { id: 'five_hour', name: '5-hour limit', usedPercent: 85, resetsAt: resetA },
        { id: 'seven_day', name: 'Weekly limit', usedPercent: 40, resetsAt: '2026-12-28T12:00:00.000Z' }
      ]
    },
    codex: {
      windows: [
        { id: 'primary', name: '5-hour limit', usedPercent: 90, resetsAt: '2026-12-21T11:00:00.000Z' }
      ]
    }
  }

  const firstSeenInput = []
  const first = checkLimitWarnings({ limits, warnAt: 80, seen: firstSeenInput, firstLaunch: true, now })
  assert.deepEqual(first.warn, [])
  assert.deepEqual(firstSeenInput, [])
  assert.deepEqual(first.seen, [warningKey('claude', 'five_hour', resetA)])

  // Same reset period does not warn again.
  const repeat = checkLimitWarnings({ limits, warnAt: 80, seen: first.seen, firstLaunch: false, now })
  assert.deepEqual(repeat.warn, [])

  // New reset period warns once.
  const nextPeriod = {
    claude: { windows: [{ id: 'five_hour', name: '5-hour limit', usedPercent: 82, resetsAt: resetB }] }
  }
  const second = checkLimitWarnings({ limits: nextPeriod, warnAt: 80, seen: repeat.seen, firstLaunch: false, now })
  assert.equal(second.warn.length, 1)
  assert.equal(second.warn[0].agent, 'claude')
  assert.equal(second.warn[0].resetsAt, resetB)

  // Off or out-of-range warnAt emits nothing.
  assert.deepEqual(checkLimitWarnings({ limits: nextPeriod, warnAt: 'off', seen: [], now }).warn, [])
  assert.deepEqual(checkLimitWarnings({ limits: nextPeriod, warnAt: 49, seen: [], now }).warn, [])
  assert.deepEqual(checkLimitWarnings({ limits: nextPeriod, warnAt: 96, seen: [], now }).warn, [])

  // Expired seen keys are pruned once now passes their reset.
  const pruned = checkLimitWarnings({ limits: {}, warnAt: 80, seen: second.seen, now: Date.parse(resetA) })
  assert.deepEqual(pruned.seen, [warningKey('claude', 'five_hour', resetB)])
})

test('continue after reset schedules reset plus one minute and caps at three continuations', () => {
  assert.equal(maxAutoContinuations, 3)
  const reset = '2026-12-21T17:12:00.000Z'
  const expected = '2026-12-21T17:13:00.000Z'

  const first = continueAfterReset({ resetsAt: reset, continuations: 0 })
  assert.deepEqual(first, { ok: true, notBefore: expected, continuations: 1 })
  assert.equal(isContinuationDue(first.notBefore, Date.parse('2026-12-21T17:12:59.999Z')), false)
  assert.equal(isContinuationDue(first.notBefore, Date.parse('2026-12-21T17:13:00.000Z')), true)

  const second = continueAfterReset({ resetsAt: reset, continuations: 1 })
  assert.equal(second.continuations, 2)
  const third = continueAfterReset({ resetsAt: reset, continuations: 2 })
  assert.equal(third.continuations, 3)

  const fourth = continueAfterReset({ resetsAt: reset, continuations: 3 })
  assert.deepEqual(fourth, { ok: false, reason: 'limit-reached', max: 3 })

  assert.deepEqual(continueAfterReset({ resetsAt: null, continuations: 0 }), { ok: false, reason: 'missing-reset' })
  assert.deepEqual(continueAfterReset({ resetsAt: reset, continuations: -1 }), { ok: false, reason: 'invalid-count' })
})
