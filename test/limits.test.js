'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { createLimits } = require('../src/engine/limits')

const minute = 60000
const now = Date.parse('2026-12-21T12:00:00Z')
const iso = ms => new Date(ms).toISOString()

function fixture(t) {
  t.mock.timers.enable({ apis: ['Date', 'setInterval'], now })
  const home = fs.mkdtempSync(path.join(__dirname, 'limits-'))
  const calls = [], readers = []
  let visible = true, failure = false, refreshed
  function execFile(file, args, options, done) {
    calls.push({ file, args, options })
    if (failure) return done(Error('not signed in'))
    done(null, JSON.stringify({ quota_reset_date: '2027-01-01',
      quota: { percent_remaining: 25, entitlement: 300, remaining: 75 } }))
  }
  function open() {
    const reader = createLimits({ data: home, home, env: { CLAUDECODE: '1' }, execFile,
      windowOpen: () => visible, refresh: () => refreshed?.resolve() })
    readers.push(reader)
    return reader
  }
  t.after(() => {
    for (const reader of readers) reader.close()
    if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  return { home, open, calls, file: path.join(home, 'limits.json'),
    hide() { visible = false }, show() { visible = true }, fail() { failure = true },
    async tick(ms) {
      refreshed = Promise.withResolvers()
      t.mock.timers.tick(ms)
      await refreshed.promise
    }
  }
}

test('newest Codex session tail supplies timestamps, both windows, forecast and expiry', async t => {
  const { home, open, tick } = fixture(t)
  const folder = path.join(home, '.codex', 'sessions', '2026', '12', '21')
  fs.mkdirSync(folder, { recursive: true })
  function event(ago, used, id = 'codex') {
    return JSON.stringify({ timestamp: iso(now - ago * minute), type: 'event_msg',
      payload: { type: 'token_count', rate_limits: { limit_id: id,
        primary: { used_percent: used, window_minutes: 300, resets_at: (now + 30 * minute) / 1000 },
        secondary: { used_percent: 41, window_minutes: 10080, resets_at: (now + 300 * minute) / 1000 }
      } } })
  }
  const old = path.join(folder, 'old.jsonl'), latest = path.join(folder, 'latest.jsonl')
  fs.writeFileSync(old, event(0, 100))
  fs.utimesSync(old, new Date(0), new Date(0))
  fs.writeFileSync(latest, [event(0, 99), 'x'.repeat(540000), 'noise', event(12, 60), event(7, 70),
    event(2, 80), event(1, 100, 'other'), '{"payload":'].join('\n'))
  const reader = open()
  await reader.start()
  const codex = () => reader.state().codex
  assert.equal(codex().readAt, iso(now - 2 * minute))
  assert.deepEqual(codex().windows, [
    { id: 'primary', name: '5-hour limit', usedPercent: 80, resetsAt: iso(now + 30 * minute),
      forecast: { runsOutAt: iso(now + 8 * minute) } },
    { id: 'secondary', name: 'Weekly limit', usedPercent: 41, resetsAt: iso(now + 300 * minute), forecast: null }
  ])
  fs.appendFileSync(latest, '\n' + event(0, 84))
  t.mock.timers.tick(minute - 1)
  assert.equal(codex().windows[0].usedPercent, 80)
  await tick(1)
  assert.equal(codex().windows[0].usedPercent, 84)
  await tick(29 * minute)
  assert.deepEqual(codex().windows.map(w => w.id), ['secondary'])
})

test('Copilot polls at startup and after 15 minutes only with a window, failures hide cached data', async t => {
  const { open, calls, hide, show, fail, tick } = fixture(t)
  const reader = open()
  await reader.start()
  assert.equal(calls.length, 1)
  assert.equal(calls[0].file, 'gh')
  assert.deepEqual(calls[0].args.slice(0, 3), ['api', 'copilot_internal/user', '--jq'])
  assert.match(calls[0].args[3], /premium_interactions/)
  assert.match(calls[0].args[3], /quota_reset_date/)
  assert.equal(calls[0].options.env.CLAUDECODE, undefined)
  assert.deepEqual(reader.state().copilot.windows, [{ id: 'monthly', name: 'Monthly credits',
    usedPercent: 75, resetsAt: '2027-01-01T00:00:00.000Z', forecast: null }])
  await tick(14 * minute)
  assert.equal(calls.length, 1)
  hide()
  await tick(minute)
  assert.equal(calls.length, 1)
  show()
  fail()
  await tick(minute)
  assert.equal(calls.length, 2)
  assert.deepEqual(reader.state().copilot.windows, [])
  assert.match(reader.state().copilot.note, /GitHub CLI/)
  reader.close()
  t.mock.timers.tick(20 * minute)
  assert.equal(calls.length, 2)
})

test('Claude ignores malformed data, caps samples, persists valid readings and forgets expired windows', t => {
  const { file, open } = fixture(t)
  const reader = open()
  const reset = (now + 120 * minute) / 1000
  reader.claude({ five_hour: { utilization: '0', resetsAt: reset }, seven_day: { utilization: 1.5, resetsAt: reset } })
  assert.deepEqual(reader.state().claude, { windows: [], readAt: null, note: '', profile: 'default' })
  for (let i = 0; i < 100; i++) {
    reader.claude({ five_hour: { utilization: i / 100, resetsAt: reset },
      seven_day: { utilization: 0, resetsAt: reset + 5000 } })
    t.mock.timers.tick(minute)
  }
  const saved = JSON.parse(fs.readFileSync(file, 'utf8'))
  assert.equal(saved['claude/default.five_hour'].length, 64)
  assert.equal(saved['claude/default.seven_day'].length, 64)
  assert.deepEqual(reader.state().claude.windows.map(w => w.usedPercent), [99, 0])
  assert.deepEqual(open().state().claude, reader.state().claude)
  t.mock.timers.tick(20 * minute)
  assert.deepEqual(reader.state().claude.windows.map(w => w.name), ['Weekly limit'])
  reader.claude({ five_hour: { utilization: 0.1, resetsAt: reset + 18000 } })
  assert.equal(reader.state().claude.windows[0].forecast, null)
  assert.equal(JSON.parse(fs.readFileSync(file, 'utf8'))['claude/default.five_hour'].length, 1)
})

test('even unexpired monthly readings are dropped after eight days', async t => {
  const { open, file } = fixture(t)
  const reader = open()
  await reader.start()
  reader.close()
  t.mock.timers.tick(8 * 24 * 60 * minute + 1)
  assert.deepEqual(open().state().copilot.windows, [])
  assert.deepEqual(JSON.parse(fs.readFileSync(file, 'utf8')), {})
})

test('Claude /usage text gives both limits with local reset times', () => {
  const { readUsage } = require('../src/engine/limits')
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
  const now = new Date(2026, 11, 30, 17, 6).getTime()
  const text = `Using your subscription\n\nCurrent session: 32% used · 4h 56m of 5h · resets Dec 30, 5:10pm (${zone})\n`
    + `Current week (all models): 18% used · day 3 of 7 · resets Jan 2, 3pm (${zone})\nCurrent week (Opus): 90% used · resets Jan 2, 3pm (${zone})`
  assert.deepEqual(readUsage(text, now), {
    five_hour: { utilization: 0.32, resetsAt: new Date(2026, 11, 30, 17, 10) / 1000 },
    seven_day: { utilization: 0.18, resetsAt: new Date(2027, 0, 2, 15) / 1000 }
  })
  const short = `Current session: 5% used · resets 1am (${zone})`
  assert.equal(readUsage(short, now).five_hour.resetsAt, new Date(2026, 11, 31, 1) / 1000)
  assert.deepEqual(readUsage(text.replaceAll(zone, 'Mars/Base'), now), {})
  assert.deepEqual(readUsage('Not signed in', now), {})
})
