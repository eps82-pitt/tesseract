'use strict'

const path = require('node:path')
const { readJson, writeJson } = require('./store')
const { quietEndsAt, checkLimitWarnings } = require('./rules')
const { names } = require('./agents')

function createNotifications(data, values, jobs, notify) {
  const file = path.join(data, 'warnings.json')
  const saved = readJson(file)
  const waiting = new Set()
  const initialized = new Set(Array.isArray(saved?.initialized) ? saved.initialized : [])
  let seen = Array.isArray(saved?.seen) ? saved.seen : []
  let timer

  // A task waiting for permission is still running.
  const stateOf = job => job?.need?.kind === 'approval' || (job?.stuck && job.status === 'running') ? 'needs-you' : job?.status

  function deliver(job) {
    const status = stateOf(job)
    const event = { done: 'finished', failed: 'failed', 'needs-you': 'needsYou', warning: 'limitWarning' }[status]
    if (!values.notify || !values.notifications[event]) return
    const end = quietEndsAt(Date.now(), values.quietHours)
    if (!end) return notify({ id: job.id, title: job.title, status, silent: !values.notifications.sound })
    if (event !== 'needsYou') return
    waiting.add(job.id)
    if (!timer) timer = setTimeout(flush, Math.max(1, Date.parse(end) - Date.now()))
  }

  function flush() {
    clearTimeout(timer)
    timer = null
    for (const id of [...waiting]) {
      waiting.delete(id)
      const job = jobs.get(id)
      if (stateOf(job) === 'needs-you') deliver(job)
    }
  }

  function check(limits) {
    let dirty = false
    for (const [agent, info] of Object.entries(limits)) {
      if (!info.windows.length || !values.enabledAgents.includes(agent)) continue
      const key = agent + '/' + info.profile
      const firstLaunch = !initialized.has(key)
      const result = checkLimitWarnings({ limits: { [key]: info }, warnAt: values.warnAt, seen, firstLaunch, now: Date.now() })
      if (firstLaunch || result.warn.length || result.seen.length !== seen.length) dirty = true
      initialized.add(key)
      seen = result.seen
      for (const w of result.warn) {
        deliver({ status: 'warning', title: names[agent] + ' · ' + w.name + ' · ' + Math.round(w.usedPercent) + '% used' })
      }
    }
    if (dirty) {
      try { writeJson(file, { seen, initialized: [...initialized] }) }
      catch (err) { console.error('Could not save warning history', err.code) }
    }
  }

  return { deliver, check, flush, close() { clearTimeout(timer) } }
}

module.exports = { createNotifications }
