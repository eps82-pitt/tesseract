'use strict'

const minute = 60000
const maxAutoContinuations = 3

function toMs(value) {
  if (value instanceof Date) return value.getTime()
  if (typeof value === 'number') return Number.isFinite(value) ? value : NaN
  if (typeof value === 'string' && value) return Date.parse(value)
  return NaN
}

function parseClock(value) {
  if (typeof value !== 'string') return null
  const match = value.trim().match(/^(\d{1,2}):(\d{2})$/)
  if (!match) return null
  const hours = Number(match[1])
  const minutes = Number(match[2])
  if (!Number.isInteger(hours) || !Number.isInteger(minutes) || hours < 0 || hours > 23 || minutes < 0 || minutes > 59) {
    return null
  }
  return hours * 60 + minutes
}

function inQuietHours(now, quiet) {
  if (!quiet || quiet.enabled === false) return false
  const from = parseClock(quiet.from)
  const to = parseClock(quiet.to)
  if (from == null || to == null || from === to) return false
  const ms = toMs(now)
  if (!Number.isFinite(ms)) return false
  const date = new Date(ms)
  const current = date.getHours() * 60 + date.getMinutes()
  return from < to ? (current >= from && current < to) : (current >= from || current < to)
}

function quietEndsAt(now, quiet) {
  if (!inQuietHours(now, quiet)) return null
  const to = parseClock(quiet.to)
  const end = new Date(toMs(now))
  const current = end.getHours() * 60 + end.getMinutes()
  end.setHours(Math.floor(to / 60), to % 60, 0, 0)
  if (current >= to) end.setDate(end.getDate() + 1)
  return end.toISOString()
}

function warningKey(agent, windowId, resetsAt) {
  const ms = toMs(resetsAt)
  const period = Number.isFinite(ms) ? new Date(ms).toISOString() : String(resetsAt)
  return `${agent}.${windowId}.${period}`
}

function pruneSeen(seen, nowMs) {
  const kept = new Set()
  for (const key of seen || []) {
    if (typeof key !== 'string' || !key) continue
    if (Number.isFinite(nowMs)) {
      const parts = key.split('.')
      const ms = Date.parse(parts.slice(2).join('.'))
      if (Number.isFinite(ms) && ms <= nowMs) continue
    }
    kept.add(key)
  }
  return kept
}

function checkLimitWarnings({ limits, warnAt, seen = [], firstLaunch = false, now }) {
  const nowMs = now == null ? NaN : toMs(now)
  const nextSeen = pruneSeen(seen, nowMs)
  if (warnAt == null || warnAt === false || warnAt === 'off'
    || !Number.isFinite(warnAt) || warnAt < 50 || warnAt > 95) {
    return { warn: [], seen: [...nextSeen] }
  }
  const warn = []
  for (const [agent, info] of Object.entries(limits || {})) {
    for (const w of Array.isArray(info?.windows) ? info.windows : []) {
      if (!w || typeof w.id !== 'string' || !w.id || !Number.isFinite(w.usedPercent)) continue
      const resetMs = toMs(w.resetsAt)
      if (!Number.isFinite(resetMs)) continue
      if (Number.isFinite(nowMs) && resetMs <= nowMs) continue
      if (w.usedPercent < warnAt) continue
      const key = warningKey(agent, w.id, resetMs)
      if (nextSeen.has(key)) continue
      nextSeen.add(key)
      if (!firstLaunch) {
        warn.push({
          key,
          agent,
          windowId: w.id,
          name: w.name || w.id,
          usedPercent: w.usedPercent,
          resetsAt: new Date(resetMs).toISOString()
        })
      }
    }
  }
  return { warn, seen: [...nextSeen] }
}

function continueAfterReset({ resetsAt, continuations = 0 } = {}) {
  const resetMs = toMs(resetsAt)
  if (!Number.isFinite(resetMs)) return { ok: false, reason: 'missing-reset' }
  if (!Number.isSafeInteger(continuations) || continuations < 0) return { ok: false, reason: 'invalid-count' }
  if (continuations >= maxAutoContinuations) {
    return { ok: false, reason: 'limit-reached', max: maxAutoContinuations }
  }
  return {
    ok: true,
    notBefore: new Date(resetMs + minute).toISOString(),
    continuations: continuations + 1
  }
}

function isContinuationDue(notBefore, now = Date.now()) {
  const at = toMs(notBefore)
  const current = toMs(now)
  return Number.isFinite(at) && Number.isFinite(current) && current >= at
}

module.exports = {
  maxAutoContinuations,
  parseClock,
  inQuietHours,
  quietEndsAt,
  warningKey,
  checkLimitWarnings,
  continueAfterReset,
  isContinuationDue
}
