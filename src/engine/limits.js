'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { cleanEnv, names } = require('./agents')
const { isExtra } = require('./extra')
const { lines } = require('./parse')
const { readJson, writeJson } = require('./store')

const minute = 60000
const sampleCap = 64
const maxAge = 8 * 24 * 60 * minute
const iso = ms => new Date(ms).toISOString()
const percent = n => Number.isFinite(n) && n >= 0 && n <= 100

// Samples are chronological, with all internal times in milliseconds.
function forecast(samples, now) {
  const last = samples.at(-1)
  if (!last || last.resetsAt <= now || last.at > now) return null
  let first = last, count = 1
  for (let i = samples.length - 2; i >= 0; i--) {
    const sample = samples[i]
    if (sample.at < now - 60 * minute || sample.resetsAt !== last.resetsAt) break
    if (sample.at >= first.at) continue
    first = sample
    count++
  }
  const elapsed = last.at - first.at, rise = last.usedPercent - first.usedPercent
  if (count < 3 || elapsed < 10 * minute || rise <= 0) return null
  const end = last.at + (100 - last.usedPercent) * elapsed / rise
  return end >= last.resetsAt ? { lasts: true } : { runsOutAt: iso(end) }
}

async function readCodex(root, record) {
  let newest
  async function visit(dir) {
    const entries = await fs.promises.opendir(dir).catch(() => null)
    if (!entries) return
    for await (const entry of entries) {
      const file = path.join(dir, entry.name)
      if (entry.isDirectory()) await visit(file)
      else if (entry.isFile() && entry.name.endsWith('.jsonl')) {
        const stat = await fs.promises.stat(file).catch(() => null)
        if (stat && (!newest || stat.mtimeMs > newest.mtimeMs)) {
          newest = { file, size: stat.size, mtimeMs: stat.mtimeMs }
        }
      }
    }
  }
  await visit(path.join(root, 'sessions'))
  if (!newest?.size) return
  const start = Math.max(0, newest.size - 512 * 1024 - 1)
  let partial = start > 0
  const reader = lines(line => {
    if (partial) { partial = false; return }
    if (!line.includes('"rate_limits"')) return
    let row
    try { row = JSON.parse(line) } catch { return }
    const limits = row?.payload?.rate_limits
    if (row?.type !== 'event_msg' || row.payload?.type !== 'token_count' || !limits
      || (limits.limit_id && limits.limit_id !== 'codex')) return
    const at = Date.parse(row.timestamp)
    for (const id of ['primary', 'secondary']) {
      const w = limits[id]
      if (!Number.isFinite(w?.resets_at)) continue
      record('codex', id, at, w.used_percent, w.resets_at * 1000, w.window_minutes)
    }
  })
  for await (const chunk of fs.createReadStream(newest.file, { start, end: newest.size - 1 })) reader.write(chunk)
  reader.end()
}

// Reads "Current session: 32% used · … · resets Dec 21, 5:10pm (America/New_York)" from Claude's own /usage.
function readUsage(text, now, zone = Intl.DateTimeFormat().resolvedOptions().timeZone) {
  const found = {}
  for (const line of text.split('\n')) {
    const [, name, used, month, day, hour, minutes = '00', half, area] =
      line.match(/^Current (session|week \(all models\)): (\d+(?:\.\d+)?)% used.*resets (?:([A-Z][a-z]{2}) (\d+), )?(\d+)(?::(\d\d))?([ap]m) \((.+)\)/) || []
    if (!name || area !== zone) continue
    const today = new Date(now)
    const date = month ? month + ' ' + day : today.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })
    const at = new Date(`${date}, ${today.getFullYear()} ${hour}:${minutes} ${half}`)
    if (at < now - 24 * 60 * minute) at.setFullYear(at.getFullYear() + 1)
    else if (!month && at < now) at.setDate(at.getDate() + 1)
    found[name === 'session' ? 'five_hour' : 'seven_day'] = { utilization: used / 100, resetsAt: at / 1000 }
  }
  return found
}

const windows = { claude: ['five_hour', 'seven_day'], codex: ['primary', 'secondary'], gemini: ['five_hour', 'weekly'], copilot: ['monthly'] }
function windowName(minutes) {
  if (minutes === 300) return '5-hour limit'
  if (minutes === 10080) return 'Weekly limit'
  if (!minutes) return 'Monthly credits'
  return minutes % 60 ? minutes + '-minute limit' : minutes / 60 + '-hour limit'
}

function createLimits({ data, home, env, execFile, refresh, windowOpen, askClaude, askGemini,
  profile = () => 'default', profileEnv = () => ({}), github = 'gh', enabled = () => true }) {
  const file = path.join(data, 'limits.json')
  const history = {}
  let dirty = false, closed = false, timer, polling = false, nextCopilot = 0, nextClaude = 0, nextGemini = 0
  const notes = new Map()
  let githubRevision = 0

  function record(agent, id, at, usedPercent, resetsAt, minutes, account = profile(agent)) {
    const now = Date.now()
    if (closed || !Number.isFinite(at) || at > now || at < now - maxAge || !percent(usedPercent)
      || !Number.isFinite(resetsAt) || resetsAt <= now || resetsAt > 8.64e15
      || (agent !== 'copilot' && (!Number.isSafeInteger(minutes) || minutes <= 0))) return false
    const key = agent + '/' + account + '.' + id
    const samples = history[key] ||= []
    const last = samples.at(-1)
    // Claude's two sources round the same reset time differently.
    if (agent === 'claude' && last?.resetsAt > now && Math.abs(resetsAt - last.resetsAt) <= 2 * minute) resetsAt = last.resetsAt
    if (last && (at < last.at || (at === last.at && resetsAt === last.resetsAt && usedPercent === last.usedPercent))) return false
    if (last && (resetsAt !== last.resetsAt || minutes !== last.minutes)) samples.length = 0
    else if (last && Math.floor(at / minute) === Math.floor(last.at / minute)) samples.pop()
    samples.push({ at, usedPercent, resetsAt, minutes })
    if (samples.length > sampleCap) samples.shift()
    dirty = true
    return true
  }
  function save() {
    if (!dirty || closed) return
    try { writeJson(file, history); dirty = false }
    catch (err) { console.error('Could not save usage limits', err.code) }
  }
  const saved = readJson(file)
  for (const [key, samples] of Object.entries(saved || {})) {
    const [, agent, account = 'default', id] = key.match(/^(\w+)(?:\/([\w-]{1,128}))?\.(\w+)$/) || []
    if (!Array.isArray(samples) || !Object.hasOwn(windows, agent) || !windows[agent].includes(id)) continue
    for (const s of samples.slice(-sampleCap)) record(agent, id, s?.at, s?.usedPercent, s?.resetsAt, s?.minutes, account)
  }
  if (saved) { dirty = true; save() }

  function claude(values, account = profile('claude')) {
    const at = Date.now()
    for (const id of windows.claude) {
      const w = values?.[id]
      if (!Number.isFinite(w?.utilization) || !Number.isFinite(w.resetsAt)) continue
      record('claude', id, at, Number((w.utilization * 100).toFixed(6)), w.resetsAt * 1000, id === 'five_hour' ? 300 : 10080, account)
    }
    if (dirty) { save(); refresh() }
  }

  function gemini(text) {
    const values = require('./gemini').parseUsage(text)
    for (const [id, w] of Object.entries(values)) {
      if (windows.gemini.includes(id)) record('gemini', id, Date.now(), w.usedPercent, w.resetsAt, id === 'five_hour' ? 300 : 10080)
    }
    if (dirty) { save(); refresh() }
  }

  function copilot() {
    const account = profile('copilot')
    const revision = githubRevision
    const jq = '{quota_reset_date, quota: .quota_snapshots.premium_interactions}'
    function done(err, stdout) {
      if (closed || revision !== githubRevision) return
      notes.set(account, 'Could not read Copilot credits with GitHub CLI.')
      if (!err) {
        try {
          const { quota, quota_reset_date } = JSON.parse(stdout)
          const { percent_remaining, entitlement, remaining } = quota
          const left = percent_remaining ?? (Number.isFinite(remaining) && Number.isFinite(entitlement)
            && entitlement > 0 ? 100 * remaining / entitlement : null)
          if (percent(left) && Date.parse(quota_reset_date) > Date.now()) {
            record('copilot', 'monthly', Date.now(), 100 - left, Date.parse(quota_reset_date), undefined, account)
            notes.delete(account)
          }
        } catch { /* Missing or malformed quota. */ }
      }
      save()
      refresh()
    }
    try {
      execFile(github, ['api', 'copilot_internal/user', '--jq', jq],
        { env: cleanEnv({ ...env, ...profileEnv('copilot', account) }), windowsHide: true, timeout: 15000, maxBuffer: 8192 }, done)
    } catch (err) { done(err) }
  }

  async function poll() {
    if (closed || polling) return
    polling = true
    const now = Date.now()
    for (const [key, samples] of Object.entries(history)) {
      while (samples.length && (samples[0].at < now - maxAge || samples[0].resetsAt <= now)) {
        if (key.startsWith('claude')) nextClaude = 0
        samples.shift()
        dirty = true
      }
      if (!samples.length) delete history[key]
    }
    if (windowOpen() && enabled('copilot') && now >= nextCopilot) {
      nextCopilot = now + 15 * minute
      copilot()
    }
    if (windowOpen() && enabled('claude') && askClaude && now >= nextClaude) {
      nextClaude = now + 5 * minute
      const account = profile('claude')
      askClaude(text => { if (!closed) claude(readUsage(text, Date.now()), account) }, account)
    }
    if (windowOpen() && enabled('gemini') && askGemini && now >= nextGemini) {
      nextGemini = now + 5 * minute
      askGemini(text => { if (!closed) gemini(text) })
    }
    try {
      const account = profile('codex')
      const root = profileEnv('codex', account).CODEX_HOME || path.join(home, '.codex')
      if (enabled('codex')) await readCodex(root, (...args) => record(...args, account))
    }
    catch { /* Session may have moved during the scan. */ }
    polling = false
    if (!closed) { save(); refresh() }
  }

  function state(select = profile) {
    const now = Date.now()
    const limits = {}
    for (const agent of Object.keys(names)) {
      const account = select(agent)
      const note = agent === 'copilot' ? notes.get(account) || '' : agent === 'free' ? 'Free limits vary by service' : isExtra(agent) ? names[agent] + ' does not share its limits with Tesseract' : ''
      const result = limits[agent] = { windows: [], readAt: null, note, profile: account }
      if (note) continue
      for (const id of windows[agent] || []) {
        const samples = history[agent + '/' + account + '.' + id]
        const last = samples?.at(-1)
        if (!last || last.resetsAt <= now || last.at < now - maxAge) continue
        const readAt = iso(last.at)
        if (!result.readAt || readAt > result.readAt) result.readAt = readAt
        result.windows.push({ id, name: windowName(last.minutes), usedPercent: last.usedPercent,
          resetsAt: iso(last.resetsAt), forecast: forecast(samples, now) })
      }
    }
    return limits
  }

  function switched(agent) {
    if (agent === 'github') {
      githubRevision++
      for (const key of Object.keys(history)) if (key.startsWith('copilot/')) delete history[key]
      dirty = true
      save()
    }
    if (agent === 'copilot' || agent === 'github') nextCopilot = 0
    if (agent === 'claude') nextClaude = 0
    if (agent === 'gemini') {
      // Gemini has one sign-in, so the old numbers belong to somebody else.
      for (const key of Object.keys(history)) if (key.startsWith('gemini/')) delete history[key]
      dirty = true
      save()
      nextGemini = 0
    }
    if (timer) poll()
  }
  return { state, claude, switched,
    async start() { timer = setInterval(poll, minute); await poll() },
    close() { closed = true; clearInterval(timer) }
  }
}

module.exports = { createLimits, forecast, readUsage }
