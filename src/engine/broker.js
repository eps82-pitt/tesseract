'use strict'

// Lets a running task start other agents: a private pipe, one token per task, and the three calls behind it.

const fs = require('node:fs')
const net = require('node:net')
const os = require('node:os')
const path = require('node:path')
const { randomUUID, randomBytes, timingSafeEqual } = require('node:crypto')
const { names, validId } = require('./agents')
const { createJob, short, limit } = require('./parse')

const fail = error => ({ ok: false, error })
const SUBAGENT_AGENTS = ['claude', 'codex', 'gemini', 'copilot']
const MAX_SUBAGENTS_ACTIVE = 3
const MAX_SUBAGENTS_TOTAL = 10
const MAX_PIPE_BYTES = 1024 * 1024
const SUBAGENT_WAIT_MS = 45000
const BEST_FOR = {
  claude: 'Complex architecture, careful refactoring, and multi-file reasoning',
  codex: 'Fast, focused coding, writing tests, and running commands',
  gemini: 'Research, large codebase reading, and alternative perspectives',
  copilot: 'Quick edits, reviews, and lightweight self-contained tasks'
}

function subagentPrompt() {
  return [
    'Subagents are enabled for this task. You have three tools: list_subagents, start_subagent, and wait_for_subagents.',
    '- The user turned this on so you hand out work without being asked. Decide yourself; never ask whether to use subagents.',
    '- Unless the task is a quick question or small change, call list_subagents before you start and split the work into self-contained parts.',
    '- Give each part to the agent and model best at it, whichever that is, your own agent and model included. Between good fits, choose the one with more of its limits left, and spare any that run low, yourself included. Never use one at its limit.',
    '- Keep only planning, small or tangled parts, and the final check for yourself.',
    '- Run independent parts at the same time, up to 3, but never two that edit the same files.',
    '- Give full context because subagents know nothing of this conversation.',
    '- Call wait_for_subagents to collect results, then review and check their work before finishing.'
  ].join('\n')
}

function createBroker({ data, windows, agents, store, active, models, limits, enabled, accountState, profile, isReadOnlyJob, run }) {
  const { jobs } = store
  const subagentTokens = new Map(), subagentTotals = new Map(), waiters = new Set()
  let pipeServer = null, pipePath = null
  for (const job of jobs.values()) {
    if (job.subagent && job.parentId) {
      subagentTotals.set(job.parentId, (subagentTotals.get(job.parentId) || 0) + 1)
    }
  }
  function resolveToolPath() {
    const bundled = path.join(__dirname, 'subagents.js')
    if (!bundled.includes('.asar' + path.sep)) return bundled
    const target = path.join(data, 'subagents.js')
    try {
      const source = fs.readFileSync(bundled)
      const current = fs.existsSync(target) ? fs.readFileSync(target) : null
      if (!current || !source.equals(current)) {
        fs.mkdirSync(data, { recursive: true })
        fs.writeFileSync(target, source, { mode: 0o600 })
      }
      return target
    } catch { return bundled }
  }
  // Claude reads its tools from a file. The other agents get them when their session starts.
  function mcpConfigFile(exec, tool) {
    const file = path.join(data, 'subagents-claude.json')
    const server = { command: exec, args: [tool], env: { ELECTRON_RUN_AS_NODE: '1' } }
    const next = JSON.stringify({ mcpServers: { tesseract: server } }, null, 2)
    const current = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : null
    if (current !== next) {
      fs.mkdirSync(data, { recursive: true })
      fs.writeFileSync(file, next, { mode: 0o600 })
    }
    return file
  }
  function ensurePipe() {
    if (pipeServer) return pipePath
    const suffix = randomBytes(16).toString('hex')
    pipePath = windows ? '\\\\.\\pipe\\tesseract-subagents-' + suffix
      : path.join(os.tmpdir(), 'tesseract-subagents-' + suffix + '.sock')
    pipeServer = net.createServer(socket => {
      let buf = ''
      let bytes = 0
      let handled = false
      const reply = obj => {
        if (socket.destroyed) return
        try { socket.end(JSON.stringify(obj) + '\n') } catch { socket.destroy() }
      }
      socket.setEncoding('utf8')
      socket.on('error', () => {})
      socket.on('data', chunk => {
        if (handled) return
        bytes += Buffer.byteLength(chunk)
        if (bytes > MAX_PIPE_BYTES) {
          handled = true
          return reply({ ok: false, error: 'Subagent request exceeded size limit.' })
        }
        buf += chunk
        const nl = buf.indexOf('\n')
        if (nl === -1) return
        handled = true
        let req
        try { req = JSON.parse(buf.slice(0, nl).trim()) }
        catch { return reply({ ok: false, error: 'Malformed subagent request.' }) }
        const parentId = verifySubagentToken(req?.token)
        if (!parentId) return reply({ ok: false, error: 'Unauthorized or expired subagent token.' })
        // The token must not travel on inside a title or task.
        const args = req.args && JSON.parse(JSON.stringify(req.args).replaceAll(req.token, '[redacted]'))
        Promise.resolve(handleSubagentCall(parentId, req.call, args))
          .then(reply)
          .catch(() => reply({ ok: false, error: 'Could not complete the subagent request.' }))
      })
    })
    pipeServer.on('error', () => {})
    pipeServer.listen(pipePath)
    pipeServer.unref()
    return pipePath
  }
  function mintSubagentToken(jobId) {
    const raw = randomBytes(32).toString('hex')
    subagentTokens.set(jobId, Buffer.from(raw, 'utf8'))
    return { token: raw, pipe: ensurePipe() }
  }
  function revokeSubagentToken(jobId) {
    subagentTokens.delete(jobId)
    for (const waiter of waiters) {
      if (waiter.parentId === jobId) waiter.cancel()
    }
  }
  function verifySubagentToken(raw) {
    if (typeof raw !== 'string' || raw.length !== 64) return null
    const candidate = Buffer.from(raw, 'utf8')
    if (candidate.length !== 64) return null
    let matched = null
    for (const [jobId, expected] of subagentTokens) {
      if (expected.length === candidate.length && timingSafeEqual(expected, candidate)) matched = jobId
    }
    if (!matched || !active.has(matched)) return null
    const job = jobs.get(matched)
    if (!job || job.subagent || (job.parentId && !job.retry)) return null
    return matched
  }
  function notifyWaiters(childId) {
    for (const waiter of [...waiters]) {
      if (waiter.ids.includes(childId)) waiter.check()
    }
  }
  function subagentResult(id) {
    const summary = jobs.get(id)
    const full = store.full(id) || summary
    if (!full) return null
    const isRunning = active.has(id) || ['running', 'queued'].includes(full.status)
    return {
      id: full.id, agent: full.agent, model: full.model, title: full.title,
      status: full.status, done: !isRunning,
      result: limit(full.result || ''),
      filesChanged: Array.isArray(full.filesChanged) ? full.filesChanged : [],
      now: full.now || ''
    }
  }
  const full = parentId => [...active.values()].filter(proc => proc.parentId === parentId && proc.subagent).length >= MAX_SUBAGENTS_ACTIVE
  function handleSubagentCall(parentId, call, args) {
    const parent = jobs.get(parentId)
    if (!parent || !active.has(parentId)) return fail('Parent task is no longer running.')
    if (parent.subagent || (parent.parentId && !parent.retry)) return fail('Subagents cannot start their own subagents.')
    if (call === 'list_subagents') {
      const list = []
      for (const id of SUBAGENT_AGENTS) {
        if (!enabled(id)) continue
        const info = agents.find(a => a.id === id)
        if (!info?.available || !info.file) continue
        if (accountState(id) === 'signed-out') continue
        const limitInfo = limits.state(() => profile(id))[id]
        const winList = limitInfo?.windows || []
        const leftFor = pred => {
          const w = winList.find(pred)
          return w && Number.isFinite(w.usedPercent) ? Number(Math.max(0, 100 - w.usedPercent).toFixed(1)) : null
        }
        const atLimit = winList.some(w => Number.isFinite(w.usedPercent) && w.usedPercent >= 100)
        list.push({
          id, name: names[id], bestFor: BEST_FOR[id],
          models: models.list(id).map(({ id: mId, name, efforts }) => ({ id: mId, name, efforts })),
          limits: {
            fiveHourLeftPercent: leftFor(w => w.name === '5-hour limit'),
            weeklyLeftPercent: leftFor(w => w.name === 'Weekly limit'),
            ...(id === 'copilot' ? { monthlyLeftPercent: leftFor(w => w.name === 'Monthly credits') } : {}),
            atLimit, note: limitInfo?.note || ''
          }
        })
      }
      return { ok: true, result: { agents: list, readOnlyOnly: isReadOnlyJob(parent) } }
    }
    if (call === 'start_subagent') {
      if (!args || typeof args !== 'object' || Array.isArray(args)) return fail('Provide subagent arguments as an object.')
      if (args.agent === 'free') return fail('Free models cannot be used as a subagent.')
      if (typeof args.agent !== 'string' || !SUBAGENT_AGENTS.includes(args.agent)) {
        return fail('Choose an agent: claude, codex, gemini, or copilot.')
      }
      if (typeof args.title !== 'string' || !args.title.trim() || args.title.includes('\0') || args.title.length > 200) {
        return fail('Provide a short subagent title (up to 200 characters).')
      }
      if (typeof args.task !== 'string' || !args.task.trim() || args.task.includes('\0') || args.task.length > 100 * 1024) {
        return fail('Provide full subagent task instructions (up to 100 KB).')
      }
      if (args.readOnly !== undefined && typeof args.readOnly !== 'boolean') return fail('readOnly must be true or false.')
      if (args.model !== undefined && typeof args.model !== 'string') return fail('model must be a string.')
      if (args.effort !== undefined && typeof args.effort !== 'string') return fail('effort must be a string.')
      const agentId = args.agent
      if (!enabled(agentId)) return fail(names[agentId] + ' is disabled in Settings. Choose another agent.')
      const info = agents.find(a => a.id === agentId)
      if (!info?.available || !info.file) return fail(names[agentId] + ' is not installed on this computer. Choose another agent.')
      if (accountState(agentId) === 'signed-out') {
        return fail(names[agentId] + ' is signed out. Sign in under Settings > Accounts or choose another agent.')
      }
      const limitInfo = limits.state(() => profile(agentId))[agentId]
      const maxed = limitInfo?.windows?.find(w => Number.isFinite(w.usedPercent) && w.usedPercent >= 100)
      if (maxed) {
        return fail(names[agentId] + ' has reached 100% of its ' + maxed.name + '. Choose another agent.')
      }
      if (full(parentId)) {
        return fail('At most 3 subagents can run at once for this task. Wait for one to finish first.')
      }
      const total = subagentTotals.get(parentId) || 0
      if (total >= MAX_SUBAGENTS_TOTAL) {
        return fail('This task has already started the maximum of 10 subagents.')
      }
      const parentRO = isReadOnlyJob(parent)
      if (parentRO && args.readOnly === false) {
        return fail('This task is read-only, so it can only start read-only subagents.')
      }
      const readOnly = parentRO || args.readOnly === true
      const catalog = models.list(agentId)
      // Never one that may charge extra, unless nothing else is on.
      const model = args.model || (models.options(agentId).find(m => m.on && !m.paid) || catalog[0])?.id
      const effort = args.effort || ''
      if (!models.shown({ agent: agentId, model }) || !models.valid({ agent: agentId, model, effort })) {
        return fail('Choose a valid model and effort for ' + names[agentId] + '.')
      }
      const child = createJob(randomUUID(), 'app', agentId, parent.project, args.task)
      Object.assign(child, {
        parentId, subagent: true, subagents: false, title: short(args.title),
        model, effort, readOnly, profile: profile(agentId)
      })
      if (parent.worktree && parent.folder) {
        child.folder = parent.folder
        child.worktree = { ...parent.worktree, owner: parent.worktree.owner || parent.id }
      }
      subagentTotals.set(parentId, total + 1)
      const res = run(child, null, [])
      if (!res.ok) {
        subagentTotals.set(parentId, total)
        return res
      }
      return { ok: true, result: { id: child.id, agent: agentId, model, effort, title: child.title, status: child.status, readOnly } }
    }
    if (call === 'wait_for_subagents') {
      if (!args || typeof args !== 'object' || Array.isArray(args) || !Array.isArray(args.ids)
        || !args.ids.length || args.ids.length > MAX_SUBAGENTS_TOTAL) {
        return fail('Provide 1 to 10 subagent IDs.')
      }
      const ids = [...new Set(args.ids)]
      for (const id of ids) {
        const child = jobs.get(id)
        if (!validId(id) || !child || child.parentId !== parentId || !child.subagent) {
          return fail('All IDs must belong to subagents started by this task.')
        }
      }
      const build = () => {
        const results = ids.map(subagentResult).filter(Boolean)
        return { ok: true, result: { allDone: results.every(r => r.done), results } }
      }
      const current = build()
      if (current.result.allDone) return current
      return new Promise(resolve => {
        let done = false
        const finishWait = () => {
          if (done) return
          done = true
          clearTimeout(timer)
          waiters.delete(waiter)
          resolve(build())
        }
        const waiter = {
          parentId, ids,
          check() { if (build().result.allDone) finishWait() },
          cancel: finishWait
        }
        const timer = setTimeout(finishWait, SUBAGENT_WAIT_MS)
        waiters.add(waiter)
      })
    }
    return fail('Unknown subagent call.')
  }
  function close() {
    for (const jobId of [...subagentTokens.keys()]) revokeSubagentToken(jobId)
    for (const waiter of [...waiters]) waiter.cancel()
    pipeServer?.close()
    pipeServer = null
  }
  return { resolveToolPath, mcpConfigFile, mintSubagentToken, revokeSubagentToken, notifyWaiters, close }
}

module.exports = { createBroker, subagentPrompt }
