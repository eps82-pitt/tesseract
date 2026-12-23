'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { validId, names } = require('./agents')
const { extra } = require('./extra')
const { finish, now, capSteps, short } = require('./parse')
const { previousTitle, setTitle } = require('./titles')
const { messagesOf, keepAnswer } = require('./conversation')

function readJson(file) {
  try { return JSON.parse(retry(() => fs.readFileSync(file, 'utf8')).replace(/^\uFEFF/, '')) }
  catch { return null }
}

const replaceFile = (from, to) => retry(() => fs.renameSync(from, to))

// Windows refuses to read or replace a file for a moment while antivirus or indexing uses it.
function retry(action) {
  for (let tries = 0; ; tries++) {
    try { return action() }
    catch (err) {
      if (tries === 10 || !['EPERM', 'EACCES', 'EBUSY'].includes(err.code)) throw err
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20)
    }
  }
}

function writeJson(file, value) {
  fs.writeFileSync(file + '.tmp', JSON.stringify(value), { mode: 0o600 })
  replaceFile(file + '.tmp', file)
}

function createStore(data) {
  const dir = path.join(data, 'jobs')
  fs.mkdirSync(dir, { recursive: true })
  if (!fs.lstatSync(dir).isDirectory()) throw Error('The task history folder cannot be a link.')
  const jobs = new Map(), sessions = new Map()
  const ignoredFile = path.join(data, 'ignored.json')
  const ignored = new Set([readJson(ignoredFile)].flat().filter(validId))
  function filename(id) {
    if (!validId(id) || !fs.lstatSync(dir).isDirectory()) throw Error('Invalid task history location.')
    return path.join(dir, id + '.json')
  }

  function remember(job) {
    // Detach short strings from the backing storage of large JSON records.
    jobs.set(job.id, job.status === 'running' ? job : structuredClone({
      ...job, messages: undefined, steps: [], prompt: job.prompt.slice(0, 300), result: job.result.slice(0, 300),
      need: job.need && { ...job.need, text: job.need.text.slice(0, 300) }
    }))
  }
  function read(id) {
    const file = filename(id)
    const stat = fs.lstatSync(file, { throwIfNoEntry: false })
    if (!stat?.isFile() || stat.nlink > 1) return null
    const job = readJson(file)
    if (job?.id !== id || !Object.hasOwn(names, job.agent) || !Array.isArray(job.steps)
      || (job.need != null && typeof job.need.text !== 'string')
      || typeof job.prompt !== 'string' || typeof job.result !== 'string'
      || !Number.isFinite(Date.parse(job.lastActivity)) || !['app', 'handoff', 'terminal'].includes(job.source)) return null
    if (job.source === 'app' && !Array.isArray(job.messages)) {
      job.messages = messagesOf(job)
      keepAnswer(job)
    }
    capSteps(job.steps)
    if (job.source === 'app' && !job.subagent && job.title === short(job.prompt) && job.title.endsWith('…')) {
      setTitle(job, previousTitle(job))
    }
    // Up to 0.1.1 a refused command marked the finished task as needing permission.
    if (job.need?.kind === 'permission') Object.assign(job, { need: null, status: 'done', now: 'Finished' })
    return job
  }
  function full(id) {
    const job = jobs.get(id)
    if (!job) return null
    if (job.status === 'running') return job
    const record = read(id)
    if (record) delete record.sessionId
    return record
  }
  function save(job) {
    writeJson(filename(job.id), { ...job, sessionId: sessions.get(job.id) })
  }
  function remove(id, forget = false) {
    const job = jobs.get(id)
    if (forget) {
      if (job.source !== 'app') ignored.add(id)
      if (sessions.has(id)) ignored.add('terminal-' + sessions.get(id))
      writeJson(ignoredFile, [...ignored])
    }
    fs.rmSync(filename(id), { force: true })
    jobs.delete(id)
    sessions.delete(id)
  }
  function clearHistory() {
    let count = 0
    for (const job of jobs.values()) {
      if (!['done', 'failed', 'stopped'].includes(job.status)) continue
      if (job.source !== 'app') ignored.add(job.id)
      if (sessions.has(job.id)) ignored.add('terminal-' + sessions.get(job.id))
      remove(job.id)
      count++
    }
    writeJson(ignoredFile, [...ignored])
    return { ok: true, count }
  }
  async function searchJobs(text) {
    if (typeof text !== 'string' || text.length > 4000) return { ok: false, error: 'Enter a search term.' }
    const query = text.trim().toLowerCase()
    const ids = []
    for (const job of jobs.values()) {
      if (!query || job.title?.toLowerCase().includes(query)) ids.push(job.id)
      else {
        // Read one record at a time, yielding to agent output between files.
        try {
          const record = job.status === 'running' ? job : JSON.parse(await fs.promises.readFile(filename(job.id), 'utf8'))
          if (record.prompt.toLowerCase().includes(query) || record.result.toLowerCase().includes(query)
            || messagesOf(record).some(m => typeof m?.text === 'string' && m.text.toLowerCase().includes(query))) ids.push(job.id)
        } catch { /* History may have been cleared during search. */ }
      }
    }
    return { ok: true, ids }
  }
  function prune(size = 300) {
    const old = [...jobs.values()].filter(j => ['done', 'failed', 'stopped'].includes(j.status))
      .sort((a, b) => b.lastActivity.localeCompare(a.lastActivity)).slice(size)
    for (const job of old) remove(job.id)
    return old.length
  }
  for (const name of fs.readdirSync(dir)) {
    if (!name.endsWith('.json')) continue
    const id = name.slice(0, -5)
    if (!validId(id)) continue
    const job = read(id)
    if (!job) continue
    if (validId(job.sessionId)) sessions.set(job.id, job.sessionId)
    delete job.sessionId
    const waiting = job.status === 'queued' && Number.isFinite(Date.parse(job.notBefore))
    if (job.source === 'app' && !waiting && ['running', 'queued'].includes(job.status)) {
      finish(job, 'stopped', now())
      job.canReply = sessions.has(job.id)
      save(job)
    }
    remember(job)
  }
  return { clearHistory, searchJobs, jobs, sessions, ignored, remember, full, save, remove, prune }
}

function usage(jobs) {
  const today = { claude: { tokens: 0, jobs: 0 }, codex: { tokens: 0, jobs: 0 },
    gemini: { tokens: 0, jobs: 0 }, copilot: { jobs: 0 },
    ...Object.fromEntries(Object.keys(extra).map(id => [id, { tokens: 0, jobs: 0 }])), free: { tokens: 0, jobs: 0, week: { tokens: 0, jobs: 0 } } }
  const date = new Date().toDateString(), weekAgo = Date.now() - 7 * 24 * 3600000
  for (const job of jobs) {
    if (job.agent === 'free' && Date.parse(job.started) >= weekAgo) {
      today.free.week.jobs++
      today.free.week.tokens += job.usage.input + job.usage.output
    }
    if (new Date(job.started).toDateString() !== date) continue
    const total = today[job.agent]
    total.jobs++
    if ('tokens' in total) total.tokens += job.usage.input + job.usage.output
  }
  return { today }
}

module.exports = { replaceFile, createStore, readJson, writeJson, usage }
