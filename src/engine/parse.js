'use strict'

const { StringDecoder } = require('node:string_decoder')
const path = require('node:path')
const { validId, names } = require('./agents')
const { setTitle, answerText } = require('./titles')
const { appendMessage, keepAnswer } = require('./conversation')

const now = () => new Date().toISOString()
const string = value => typeof value === 'string' ? value : ''
function short(text) {
  let line = text.trim().split(/\r?\n/, 1)[0]
  // End at a whole word, unless that word is very long, and never inside an emoji.
  if (line.length > 80) line = line.slice(0, 79).replace(/(\s+\S{0,20}|[\ud800-\udbff])$/, '') + '…'
  return Buffer.from(line).toString()
}

function capSteps(steps) {
  if (steps.length > 500) return steps.splice(50, steps.length - 500)[0]
}

function addStep(job, item) {
  item.id = String((Number(job.steps.at(-1)?.id) || job.steps.length) + 1)
  job.steps.push(item)
  return capSteps(job.steps)
}

function limit(text, bytes = 20 * 1024) {
  const buf = Buffer.from(text)
  if (buf.length <= bytes) return text
  while ((buf[bytes] & 0xc0) === 0x80) bytes--
  return buf.toString('utf8', 0, bytes)
}

function lines(onLine) {
  const decoder = new StringDecoder('utf8')
  let pending = '', skipping = false
  function feed(text) {
    // Discard an oversized malformed record without buffering the rest of the log.
    const rows = text.split('\n')
    for (let i = 0; i < rows.length; i++) {
      if (pending.length + rows[i].length > 8 * 1024 * 1024) skipping = true
      if (!skipping) pending += rows[i]
      if (i === rows.length - 1) break
      if (!skipping) onLine(pending.replace(/\r$/, ''))
      pending = ''
      skipping = false
    }
  }
  return {
    write: chunk => feed(decoder.write(chunk)),
    end() {
      feed(decoder.end())
      if (pending && !skipping) onLine(pending.replace(/\r$/, ''))
      pending = ''
    }
  }
}

function createJob(id, source, agent, project, prompt, started = now()) {
  return {
    id, parentId: null, source, agent, model: '', effort: '', project, title: short(prompt), prompt,
    status: 'running', need: null, started, ended: null, lastActivity: started,
    now: 'Starting', result: '', steps: [], filesChanged: [],
    usage: { input: 0, output: 0, costUsd: null }, canReply: false
  }
}

function usageMessage(agent, text) {
  if (typeof text !== 'string') return ''
  const limit = /(?:usage|rate|session|weekly|monthly|plan|spending|request)[ _-]limit|too many requests/i
  const exhausted = /(?:hit|reached|exceeded) (?:your |the )?(?:[\w-]+ ){0,3}(?:limit|quota|allowance)|(?:quota|credits?|premium requests?) (?:has been |are )?(?:exceeded|exhausted|used up)|out of (?:credits|premium requests)/i
  if (!limit.test(text) && !exhausted.test(text)) return ''
  const time = text.match(/(?:try again|resets?)(?: at| on)?\s+(?:[^\n]{0,40}?\bat\s+)?(\d{1,2})(?::([0-5]\d))?\s*(am|pm)\b/i)
  const reset = time && +time[1] >= 1 && +time[1] <= 12
    ? ' It resets at ' + Number(time[1]) + ':' + (time[2] || '00') + ' ' + time[3].toUpperCase() + '.' : ''
  return names[agent] + ' reached its usage limit.' + reset
}

function finish(job, status, at, usageError = '') {
  job.ended = job.lastActivity = at
  job.need = null
  if (status === 'failed') {
    const message = usageError || usageMessage(job.agent, job.result)
    if (message) {
      job.status = 'failed'
      job.now = job.result = message
      return
    }
  }
  if (status === 'done' && /[?？]\s*[*_]*\s*$/.test(job.result)) {
    job.need = { kind: 'question', text: job.result.trim().split(/\n\s*\n/).pop() }
  }
  job.status = job.need ? 'needs-you' : status
  job.now = job.need ? short(job.need.text) : { stopped: 'Stopped', failed: 'Failed', done: 'Finished' }[status]
}

function describe(name, input) {
  const file = string(input.file_path || input.path || input.notebook_path)
  const base = path.win32.basename(file)
  const cmd = string(input.command)
  switch (name) {
    case 'Read': return ['read', 'Read ' + (base || 'a file'), file]
    case 'Edit': case 'MultiEdit': case 'Write': case 'NotebookEdit':
      return ['edit', (name === 'Write' ? 'Wrote ' : 'Edited ') + (base || 'a file'),
        string(input.diff || input.content) || (input.old_string != null
          ? '-' + string(input.old_string) + '\n+' + string(input.new_string) : JSON.stringify(input)), file]
    case 'Glob': case 'Grep': case 'WebSearch':
      return ['search', 'Searched for ' + string(input.pattern || input.query), JSON.stringify(input)]
    case 'WebFetch': return ['read', 'Read a web page', string(input.url)]
    case 'Agent': case 'Task':
      return ['handoff', 'Asked a helper to ' + (string(input.description) || 'work on the task'), string(input.prompt)]
    case 'list_subagents': case 'mcp__tesseract__list_subagents':
      return ['handoff', 'Listed available subagents', JSON.stringify(input)]
    case 'start_subagent': case 'mcp__tesseract__start_subagent':
      return ['handoff', 'Started subagent ' + (string(input.title) || string(input.agent) || ''), JSON.stringify(input)]
    case 'wait_for_subagents': case 'mcp__tesseract__wait_for_subagents':
      return ['handoff', 'Waited for subagents', JSON.stringify(input)]
    case 'Bash': case 'PowerShell': case 'command_execution': {
      if (/\b(?:handoff|mission-control[\\/].*helper)\b/i.test(cmd)) return ['handoff', 'Handed work to a helper', cmd]
      if (/\b(?:npm (?:run )?test|yarn test|pnpm test|pytest|jest|vitest|node --test|go test|cargo test)\b/i.test(cmd)) {
        return ['run', 'Ran the tests', cmd]
      }
      const search = cmd.match(/\b(?:rg|grep|Select-String)\s+(?:-\S+\s+)*["']?([^"'\s]+)/i)
      if (search) return ['search', 'Searched for ' + search[1], cmd]
      const read = cmd.match(/\b(?:cat|Get-Content|type)\s+(?:-\S+\s+)*["']?([^"'\s]+)/i)
      if (read) return ['read', 'Read ' + path.win32.basename(read[1]), cmd]
      return ['run', string(input.description) || 'Ran a command', cmd]
    }
    case 'ToolSearch': return ['search', 'Looked up its tools', JSON.stringify(input)]
    default: return ['run', 'Used ' + name.replace(/_/g, ' '), JSON.stringify(input)]
  }
}

// Tokens read again from the cache are left out: they are cheap and would swamp the total.
// Claude reports cache writes apart from input_tokens; Codex counts cached reads inside it.
const newInput = u => Math.max(0, u.input_tokens + (u.cache_creation_input_tokens || 0) - (u.cached_input_tokens || 0))

function parser(job, changed = () => {}, session = () => {}, events = {}) {
  const calls = new Map(), refused = new Set()
  const previous = { ...job.usage }
  let failed = false, usageError = job.status === 'failed' ? usageMessage(job.agent, job.result) : ''
  function checkLimit(text) {
    const message = usageMessage(job.agent, text)
    if (message.length > usageError.length) usageError = message
  }
  function step(kind, text, detail, ok = null) {
    job.now = short(text)
    if (kind === 'say' && ok) appendMessage(job, 'assistant', detail, job.lastActivity)
    const item = { at: job.lastActivity, kind, text: job.now, detail: limit(detail), ok }
    const dropped = addStep(job, item)
    if (dropped) {
      for (const [id, call] of calls) if (call === dropped) calls.delete(id)
    }
    return item
  }
  function say(text) {
    text = answerText(job, string(text))
    if (!string(text).trim()) return
    if (job.agent === 'claude') checkLimit(text)
    job.result = text
    step('say', text, text, true)
  }
  function error(text) {
    failed = true
    checkLimit(text)
    job.result = string(text) || 'The agent reported an error'
    step('error', job.result, job.result, false)
  }
  function tool(id, name, input) {
    const [kind, text, detail, file] = describe(name, input)
    const item = step(kind, text, detail)
    if (id) calls.set(id, item)
    if (file && !job.filesChanged.includes(file)) job.filesChanged.push(file)
    return item
  }
  function output(item, data, ok) {
    item.ok = ok
    if (data) item.detail = limit(item.detail + '\n' + data)
  }
  function usage(u, cost) {
    if (Number.isFinite(u?.input_tokens)) job.usage.input = previous.input += newInput(u)
    if (Number.isFinite(u?.output_tokens)) job.usage.output = previous.output += u.output_tokens
    // Tokens are counted per answer, the cost for the whole run.
    if (Number.isFinite(cost)) job.usage.costUsd = (previous.costUsd || 0) + cost
  }
  function claude(row) {
    events.host?.row(row)
    if (row.subtype === 'permission_denied') refused.add(row.tool_use_id)
    if (validId(row.session_id)) session(row.session_id)
    if (row.type === 'rate_limit_event') events.limits?.(row.rate_limit_info?.unifiedWindows)
    if (row.type === 'system' && row.model) events.model?.(row.model)
    if (row.type === 'assistant' && !row.parent_tool_use_id) events.model?.(row.message?.model)
    if (row.type === 'result') {
      if (events.model && !job.reportedModel && row.modelUsage) {
        const ids = Object.keys(row.modelUsage)
        if (ids.length === 1) events.model(ids[0])
      }
      usage(row.usage, row.total_cost_usd)
      if (row.is_error || (row.subtype && row.subtype !== 'success')) {
        error(row.result || row.errors?.[0])
      } else if (string(row.result)) job.result = answerText(job, row.result) || job.result
      return
    }
    if (row.type !== 'assistant' && row.type !== 'user') return
    const content = row.message?.content
    if (!Array.isArray(content)) return
    for (const block of content) {
      if (block?.type === 'text' && row.type === 'assistant') say(block.text)
      if (block?.type === 'tool_use' && string(block.name)) tool(block.id, block.name, block.input || {})
      if (block?.type === 'tool_result') {
        const item = calls.get(block.tool_use_id)
        calls.delete(block.tool_use_id)
        if (!item) continue
        output(item, Array.isArray(block.content)
          ? block.content.map(c => string(c?.text)).join('\n') : string(block.content), !block.is_error)
        if (block.is_error && (refused.delete(block.tool_use_id) || row.toolDenialKind
          || (Array.isArray(row.tool_result_meta) && row.tool_result_meta.some(m => m?.id === block.tool_use_id && m.non_execution_kind === 'permission-rule')))) {
          item.blocked = true
          item.text = short('Blocked: ' + item.text)
        }
      }
    }
  }
  function codex(row) {
    if (row.type === 'thread.started' && validId(row.thread_id)) session(row.thread_id)
    if (row.type === 'turn.completed') usage(row.usage)
    if (row.type === 'turn.failed' || row.type === 'error') error(row.error?.message || row.message)
    const item = row.item
    if (!item || !['item.started', 'item.completed'].includes(row.type)) return
    const done = row.type === 'item.completed'
    const ok = !['failed', 'declined'].includes(item.status) && (item.exit_code == null || item.exit_code === 0)
    switch (item.type) {
      case 'agent_message': if (done) say(item.text); break
      // Codex reports warnings as error items; only turn.failed or a top-level error ends the job.
      case 'error': if (!/deprecated/i.test(item.message)) step('error', string(item.message), string(item.message), false); break
      case 'file_change':
        if (done && Array.isArray(item.changes)) for (const change of item.changes) {
          if (!string(change?.path)) continue
          const known = job.filesChanged.includes(change.path)
          const edit = tool(null, change.kind === 'add' ? 'Write' : 'Edit', change)
          if (change.kind === 'delete') edit.text = job.now = 'Deleted ' + path.win32.basename(change.path)
          edit.ok = ok
          if (!ok && !known) job.filesChanged = job.filesChanged.filter(file => file !== change.path)
          if (item.status === 'declined') Object.assign(edit, { blocked: true, text: short('Blocked: ' + edit.text) })
        }
        break
      case 'command_execution': case 'mcp_tool_call': case 'web_search': case 'collab_tool_call': {
        const name = { web_search: 'WebSearch', collab_tool_call: 'Agent' }[item.type] || string(item.tool) || item.type
        const call = calls.get(item.id) || tool(item.id, name, item)
        if (done) {
          calls.delete(item.id)
          output(call, string(item.aggregated_output) || JSON.stringify(item.result || item.error), ok)
          if (item.status === 'declined') {
            call.blocked = true
            call.text = short('Blocked: ' + call.text)
          }
        }
        break
      }
    }
  }
  function live({ key, kind, text, detail, ok, done, blocked, file }) {
    if (kind === 'say') {
      text = detail = answerText(job, detail, !done)
      if (!text) return
    }
    text = short((blocked ? 'Blocked: ' : '') + text)
    const item = calls.get(key) || step(kind, text, detail)
    if (kind === 'say' && done && ok) appendMessage(job, 'assistant', detail, item.at)
    Object.assign(item, { text, detail: limit(detail), ok, ...(blocked ? { blocked } : {}) })
    job.now = text
    if (done) calls.delete(key)
    else calls.set(key, item)
    if (file && !job.filesChanged.includes(file)) job.filesChanged.push(file)
  }
  // Gemini and Copilot, already put into this shape by talk.js.
  function talk(row) {
    if (row.type === 'session') return validId(row.id) && session(row.id)
    if (row.type === 'step') return live(row)
    if (row.type === 'usage') {
      job.usage.input += row.usage.input
      job.usage.output += row.usage.output
    }
    if (row.type !== 'result') return
    if (row.ok) job.result = answerText(job, row.text)
    else error(row.error)
  }
  // The rows of a Gemini helper's log.
  const gemini = job.agent === 'gemini' && !events.host && require('./gemini').createStream({
    session,
    step: live,
    result({ text, ok, error: reason, usage: counts }) {
      job.usage.input = previous.input + counts.input
      job.usage.output = previous.output + counts.output
      if (ok) job.result = text
      else error(reason)
    }
  })
  function record(row) {
    if (events.host && job.agent !== 'claude') {
      if (!row || typeof row !== 'object') return
      job.lastActivity = now()
      const add = ['codex', 'free'].includes(job.agent) ? codex : talk
      // Text put together from pieces can hold a secret that no single piece showed.
      for (const next of events.host.row(row)) {
        const event = events.sanitize ? JSON.parse(JSON.stringify(next, events.sanitize)) : next
        if (event.type === 'title') setTitle(job, event.title)
        else add(event)
      }
      return changed()
    }
    if (!row || (!gemini && typeof row.type !== 'string')) return
    job.lastActivity = job.source === 'terminal' && Number.isFinite(Date.parse(row.timestamp))
      ? new Date(row.timestamp).toISOString() : now()
    if (job.agent === 'claude') claude(row)
    if (gemini) {
      gemini.push(row)
      const step = row.step_update
      const params = step?.tool_info?.parameters
      const file = params?.Path || params?.path || params?.AbsolutePath || params?.file_path
      if (step?.step_type === 'tool' && /^(?:edit|write|replace|multi_replace|sed|notebook_edit)/.test(step.tool_name)
        && string(file) && !job.filesChanged.includes(file)) job.filesChanged.push(file)
    }
    if (job.agent === 'codex' || job.agent === 'free') codex(row)
    changed()
  }
  const stream = lines(line => {
    if (job.agent === 'copilot' && !events.host) {
      checkLimit(line)
      job.lastActivity = now()
      if (line.trim()) step('say', line, line, true)
      changed()
      return
    }
    let row
    try { row = JSON.parse(line.replace(/^\uFEFF/, ''), events.sanitize) } catch {
      checkLimit(line)
      if (job.source === 'handoff' && line.trim()) step('say', line, line, true)
      return
    }
    record(row)
  })
  return {
    write: stream.write, flush: stream.end, record, blocked: id => refused.add(id),
    get usageError() { return usageError },
    end(code = 0, stderr = '', stopped = false, at = now()) {
      stream.end()
      if (!stopped && code !== 0 && !failed) error(stderr.trim() || 'The agent exited with code ' + code)
      if (failed) checkLimit(stderr)
      finish(job, stopped ? 'stopped' : failed ? 'failed' : 'done', at, usageError)
      keepAnswer(job)
    }
  }
}

module.exports = { describe, newInput, parser, createJob, lines, short, limit, now, finish, addStep, capSteps }
