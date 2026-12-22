'use strict'

const fs = require('node:fs/promises')
const { createReadStream } = require('node:fs')
const path = require('node:path')
const { names, validId } = require('./agents')
const { createJob, parser, finish, lines, short, newInput } = require('./parse')

const hour = 3600000
const iso = time => new Date(time).toISOString()
const date = value => typeof value === 'string' && Number.isFinite(Date.parse(value))

function handoff(data, mtime, time) {
  if (!validId(data?.id) || typeof data.helper !== 'string' || !Object.hasOwn(names, data.helper) || typeof data.folder !== 'string'
    || typeof data.title !== 'string' || !date(data.started) || !['done', 'failed', 'running'].includes(data.status)) return
  const job = createJob(data.id, 'handoff', data.helper, data.folder, data.title, iso(data.started))
  job.parentId = validId(data.parent) ? data.parent : null
  job.lastActivity = iso(mtime)
  job.now = job.title
  job.result = typeof data.result === 'string' ? data.result : ''
  if (Number.isFinite(data.tokens)) job.usage.output = data.tokens
  if (data.status !== 'running') finish(job, data.status, date(data.ended) ? iso(data.ended) : iso(mtime))
  else if (time - mtime >= 2 * hour) {
    job.result = 'Stopped without finishing'
    finish(job, 'failed', iso(mtime + 2 * hour))
  }
  return job
}

async function readHandoff(file, log, mtime, time) {
  const data = JSON.parse((await fs.readFile(file, 'utf8')).replace(/^\uFEFF/, ''))
  const job = handoff(data, mtime, time)
  if (!job || !log) return job
  const { lastActivity, now, result } = job
  const stream = parser(job)
  for await (const chunk of createReadStream(log)) stream.write(chunk)
  stream.flush()
  // The helper's status file owns completion, even if its log ends mid-turn.
  job.lastActivity = lastActivity
  if (job.status !== 'running') job.now = now
  if (result) job.result = result
  if (job.status === 'failed' && stream.usageError) job.now = job.result = stream.usageError
  return job
}

async function terminal(session, file, size, mtime, time, stale = time - mtime >= 2 * hour) {
  const start = Math.max(0, size - 512 * 1024)
  let skipPartial = start > 0
  const job = createJob('terminal-' + session, 'terminal', 'claude', '', '', iso(mtime))
  const stream = parser(job)
  const reported = new Map()
  let started, fallback = '', named = '', suggested = '', complete = false, billed = false
  const reader = lines(line => {
    if (skipPartial) { skipPartial = false; return }
    let row
    try { row = JSON.parse(line) } catch { return }
    if (!row || row.isSidechain || row.isMeta) return
    if (row.type === 'custom-title' && typeof row.customTitle === 'string') named = row.customTitle
    if (row.type === 'ai-title' && typeof row.aiTitle === 'string') suggested = row.aiTitle
    if (row.type === 'last-prompt' && typeof row.lastPrompt === 'string') fallback = row.lastPrompt
    if (row.type === 'system' && row.subtype === 'turn_duration') complete = true
    if (!['user', 'assistant', 'result'].includes(row.type)) return
    if (!started && date(row.timestamp)) started = iso(row.timestamp)
    if (typeof row.cwd === 'string') job.project = row.cwd
    const content = row.message?.content
    if (row.type === 'user') {
      const question = Array.isArray(content) ? content.find(b => b?.type === 'text')?.text : content
      if (!job.prompt && typeof question === 'string' && row.origin?.kind !== 'task-notification') job.prompt = question
    } else if (row.type === 'assistant' && row.message?.id && row.message.usage) {
      // Claude can log several blocks for one billed message.
      reported.set(row.message.id, row.message.usage)
    }
    complete = row.type === 'result' || (row.type === 'assistant' && (row.message?.stop_reason === 'end_turn'
      || (Array.isArray(content) && content.at(-1)?.type === 'text' && !row.message.stop_reason)))
    if (row.type === 'result' && row.usage) billed = true
    stream.record(row)
  })
  for await (const chunk of createReadStream(file, { start: Math.max(0, start - 1) })) reader.write(chunk)
  reader.end()
  if (!job.project) return
  job.started = started || iso(mtime)
  job.prompt ||= fallback || 'Claude session'
  // Pasted text and commands arrive wrapped in tags.
  job.title = short(named || suggested || job.prompt.replace(/<\/?[a-z][^>\n]*>/gi, '').trim() || 'Claude session')
  if (!billed) {
    for (const used of reported.values()) {
      if (Number.isFinite(used.input_tokens)) job.usage.input += newInput(used)
      if (Number.isFinite(used.output_tokens)) job.usage.output += used.output_tokens
    }
  }
  job.lastActivity = iso(mtime)
  if (complete) stream.end(0, '', false, iso(mtime))
  else if (stale) finish(job, 'stopped', iso(mtime))
  return job
}

async function list(dir) {
  try { return await fs.readdir(dir, { withFileTypes: true }) } catch { return [] }
}

// Claude lists its open chats here, one file per process. The value says whether the chat is idle.
async function openChats(dir) {
  const open = new Map()
  for (const entry of await list(dir)) {
    if (!entry.isFile() || !entry.name.endsWith('.json')) continue
    try {
      const { pid, sessionId, status } = JSON.parse(await fs.readFile(path.join(dir, entry.name), 'utf8'))
      if (!Number.isSafeInteger(pid) || pid <= 0) continue
      try { process.kill(pid, 0) } catch (err) { if (err.code !== 'EPERM') continue }
      open.set(sessionId, status === 'idle' && open.get(sessionId) !== false)
    } catch { /* Claude may be writing it, or has just closed. */ }
  }
  return open
}

function createWatcher(home, store, publish) {
  const handoffs = path.join(home, '.claude', 'mission-control', 'jobs')
  const projects = path.join(home, '.claude', 'projects')
  let seen = new Map()
  let scanning = false, timer, closed = false
  async function scan(time = Date.now()) {
    if (scanning || closed) return
    scanning = true
    try {
      const current = new Map()
      const open = await openChats(path.join(home, '.claude', 'sessions'))
      const dirs = (await list(projects)).filter(e => e.isDirectory()).map(e => path.join(projects, e.name))
      for (const dir of [handoffs, ...dirs]) {
        const external = dir === handoffs
        const ext = external ? '.json' : '.jsonl'
        for (const entry of await list(dir)) {
          if (closed) return
          if (!entry.isFile() || !entry.name.endsWith(ext)) continue
          const key = path.basename(entry.name, ext)
          const id = external ? key : 'terminal-' + key
          if (!validId(id) || store.ignored.has(id)) continue
          const file = path.join(dir, entry.name)
          try {
            const { size, mtimeMs } = await fs.stat(file)
            if (!external && time - mtimeMs > 24 * hour) continue
            const log = external && path.join(dir, key + '.log')
            const info = log && await fs.lstat(log).catch(() => null)
            // The five minutes cover a chat that isn't in Claude's list but is still working.
            const idle = time - mtimeMs
            // An interrupted chat has no final answer, but Claude marks it idle.
            const stale = idle >= 2 * hour || (!external && (open.get(key) || (idle >= hour / 12 && !open.has(key))))
            const stamp = [size, mtimeMs, stale, info?.size, info?.mtimeMs].join('/')
            if (seen.get(file) === stamp) {
              current.set(file, stamp)
              continue
            }
            if (!external && [...store.sessions.values()].includes(key)) continue
            const job = external
              ? await readHandoff(file, info?.isFile() && log, mtimeMs, time)
              : await terminal(key, file, size, mtimeMs, time, stale)
            if (!job || job.id !== id || closed || store.ignored.has(id)) continue
            const old = store.jobs.get(id)
            if (old && old.source !== job.source) continue
            if (!external && [...store.sessions.values()].includes(key)) continue
            publish(job, old)
            current.set(file, stamp)
          } catch { /* A producer may still be writing. Retry on the next scan. */ }
        }
      }
      seen = current
      for (const job of store.jobs.values()) {
        if (job.source === 'terminal' && time - Date.parse(job.lastActivity) > 24 * hour) {
          store.remove(job.id)
          publish(null)
        }
      }
    } finally { scanning = false }
  }
  return {
    scan,
    async start() {
      await scan()
      if (!closed) timer = setInterval(() => scan().catch(console.error), 3000)
    },
    close() { closed = true; clearInterval(timer) }
  }
}

module.exports = { createWatcher, handoff, terminal }
