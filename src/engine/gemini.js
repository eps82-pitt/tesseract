'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { validId } = require('./agents')
const { short, limit } = require('./parse')

const safeValue = value => typeof value === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$/.test(value)
const effortOrder = ['none', 'low', 'medium', 'high', 'xhigh', 'max']
const knownEfforts = /(?:^|-)(?:low|medium|high|xhigh|max)$/i
const string = value => typeof value === 'string' ? value : ''
const count = value => Number.isFinite(value) && value > 0 ? value : 0
const testCmd = /\b(?:npm (?:run )?test|yarn test|pnpm test|pytest|jest|vitest|node --test|go test|cargo test)\b/i

function modelId(id, effort) {
  if (!safeValue(id)) throw Error('Invalid Gemini model')
  if (effort != null && effort !== '') {
    const level = String(effort).toLowerCase()
    if (!safeValue(level)) throw Error('Invalid Gemini effort')
    return id + '-' + level
  }
  return knownEfforts.test(id) ? id : id + '-high'
}

function parseModels(text) {
  if (typeof text !== 'string') return []
  const byName = new Map()
  for (const line of text.split(/\r?\n/)) {
    const tab = line.indexOf('\t')
    if (tab === -1) continue
    const rawId = line.slice(0, tab).trim()
    const rawLabel = line.slice(tab + 1).trim()
    if (!safeValue(rawId) || !rawLabel) continue
    const match = rawLabel.match(/^(.+?)\s+\(([^)]+)\)$/)
    if (!match) {
      if (!byName.has(rawLabel)) byName.set(rawLabel, { id: rawId, name: rawLabel, note: '', efforts: [] })
      continue
    }
    const name = match[1].trim()
    const dash = rawId.lastIndexOf('-')
    if (dash <= 0) continue
    const baseId = rawId.slice(0, dash)
    const effort = rawId.slice(dash + 1).toLowerCase()
    if (!name || !safeValue(baseId) || !safeValue(effort)) continue
    let entry = byName.get(name)
    if (!entry) {
      entry = { id: baseId, name, note: '', efforts: [] }
      byName.set(name, entry)
    }
    if (!entry.efforts.includes(effort)) entry.efforts.push(effort)
  }
  // Gemini lists them in no useful order. Unknown levels go last.
  const rank = effort => (effortOrder.indexOf(effort) + 1) || Infinity
  for (const entry of byName.values()) entry.efforts.sort((a, b) => rank(a) === rank(b) ? 0 : rank(a) - rank(b))
  return [...byName.values()]
}

function parseUsage(json) {
  let data = json
  if (typeof data === 'string') {
    try { data = JSON.parse(data) } catch { return {} }
  }
  const groups = data?.command?.data?.groups
  if (!Array.isArray(groups)) return {}
  const out = {}
  const map = { '5h': 'five_hour', weekly: 'weekly' }
  for (const group of groups) {
    if (!Array.isArray(group?.buckets)) continue
    for (const bucket of group.buckets) {
      const key = map[bucket?.window]
      if (!key) continue
      const remaining = bucket.remaining_fraction
      const resetsAt = Date.parse(bucket.reset_time)
      if (!Number.isFinite(remaining) || remaining < 0 || remaining > 1 || !Number.isFinite(resetsAt)) continue
      out[key] = { usedPercent: Number(((1 - remaining) * 100).toFixed(6)), resetsAt }
    }
  }
  return out
}

// Gemini can only list and search through commands. These run in a shell, so everything but plain names and text is refused.
// shortcut: no quoted folders, backslashes or quotes in the text; widen it if real tasks need them.
const folder = String.raw`(?!\S*\.\.)[\w.][\w.\\/-]*`
const folders = folder + '(?: ' + folder + ')*'
const looking = new RegExp('^(?:ls(?: ' + folder + ')?'
  + '|git ls-files(?: -co --exclude-standard)?(?: ' + folders + ')?'
  + '|git grep(?: --untracked)?(?: -[nilwFE]+)*' + String.raw` '[\w.:/*()\[\]+=,@#][\w .:/*()\[\]+=,@#-]*'` + '(?: -- ' + folders + ')?)$')
const onlyLooks = command => looking.test(command)

// A Codex parent can refer Gemini to its own user-level instructions. Never trust
// imports from the project, or grant access to the whole configuration folder.
function importedInstruction(home, file) {
  if (!home || !file) return false
  const dir = path.join(home, '.codex')
  const name = path.basename(file)
  if (!/^[\w-]+\.md$/i.test(name) || file !== path.join(dir, name)) return false
  try {
    const config = path.join(dir, 'AGENTS.md')
    const stat = fs.lstatSync(file)
    if (!fs.lstatSync(dir).isDirectory() || !fs.lstatSync(config).isFile() || !stat.isFile() || stat.nlink !== 1) return false
    return fs.readFileSync(config, 'utf8').split(/\r?\n/).some(line => line.trim() === '@' + file)
  } catch { return false }
}

function describeTool(name, info) {
  const tool = string(name || info?.name)
  const params = info?.parameters && typeof info.parameters === 'object' ? info.parameters : {}
  const file = string(params.Path || params.path || params.AbsolutePath || params.file_path)
  const base = file ? path.win32.basename(file) : ''
  const cmd = string(params.CommandLine || params.command)
  switch (tool) {
    case 'read_file': case 'view_file': case 'read_resource': case 'read_browser_page':
      return { kind: 'read', text: 'Read ' + (base || 'a file'), detail: file }
    case 'list_dir':
      return { kind: 'read', text: 'Read ' + (base || 'a folder'), detail: file }
    case 'read_url_content':
      return { kind: 'read', text: 'Read a web page', detail: string(params.Url || params.url) }
    case 'edit_file': case 'replace_file_content': case 'multi_replace_file_content':
    case 'sed_file': case 'notebook_edit':
      return { kind: 'edit', text: 'Edited ' + (base || 'a file'),
        detail: string(params.diff || params.Replacement) || file || JSON.stringify(params) }
    case 'write_file': case 'write_to_file':
      return { kind: 'edit', text: 'Wrote ' + (base || 'a file'),
        detail: string(params.Content || params.content) || file }
    case 'run_command': case 'send_command_input': case 'command_status':
      if (testCmd.test(cmd)) return { kind: 'run', text: 'Ran the tests', detail: cmd }
      return { kind: 'run', text: string(params.description) || 'Ran a command', detail: cmd }
    case 'grep_search': case 'find_by_name': case 'search_web':
      return { kind: 'search',
        text: 'Searched for ' + (string(params.query || params.pattern || params.Query || params.Pattern) || 'files'),
        detail: JSON.stringify(params) }
    case 'invoke_subagent': case 'run_workflow': case 'swarm': case 'send_message':
      return { kind: 'handoff', text: 'Asked a helper to work on the task',
        detail: string(params.Prompt || params.Message) || JSON.stringify(params) }
    default:
      return { kind: 'run', text: tool ? 'Used ' + tool.replace(/_/g, ' ') : 'Ran a command',
        detail: JSON.stringify(params) }
  }
}

function createStream(callbacks = {}) {
  const texts = new Map()
  const tools = new Map()
  let lastSession = ''

  function emitSession(id) {
    if (validId(id) && id !== lastSession) {
      lastSession = id
      callbacks.session?.(id)
    }
  }

  function push(row) {
    if (!row || typeof row !== 'object') return
    if (row.event === 'init') {
      emitSession(row.conversation_id)
      return
    }
    if (row.event === 'step_update') {
      const update = row.step_update
      if (!update || typeof update !== 'object' || update.step_index == null) return
      emitSession(update.conversation_id)
      const key = String(update.step_index)
      const done = update.state === 'DONE'
      if (update.step_type === 'tool') {
        const info = update.tool_info
        const described = describeTool(update.tool_name, info)
        const base = tools.get(key) || described
        const extra = string(info?.output || info?.error)
          || (info?.output != null ? JSON.stringify(info.output) : '')
          || (info?.error != null ? JSON.stringify(info.error) : '')
        const detail = done && extra ? (base.detail ? base.detail + '\n' + extra : extra) : base.detail
        const ok = done ? !(info?.error || update.status === 'ERROR') : null
        if (done) tools.delete(key)
        else tools.set(key, base)
        callbacks.step?.({ key, kind: base.kind, text: short(base.text), detail: limit(detail), ok, done })
        return
      }
      if (update.step_type === 'agent_response') {
        const next = (texts.get(key) || '') + string(update.text_delta)
        if (done) texts.delete(key)
        else if (next) texts.set(key, next)
        if (!next.trim()) return
        callbacks.step?.({ key, kind: 'say', text: short(next), detail: limit(next),
          ok: done ? true : null, done })
      }
      return
    }
    if (row.event === 'result') {
      const res = row.result
      if (!res || typeof res !== 'object') return
      emitSession(res.conversation_id)
      const ok = res.status === 'SUCCESS'
      const text = string(res.response)
      const error = ok ? '' : (string(res.error) || text || 'Gemini reported an error')
      const u = res.usage
      // Cache reads are reported separately and excluded; thinking tokens count with output.
      const usage = { input: count(u?.input_tokens), output: count(u?.output_tokens) + count(u?.thinking_tokens), costUsd: null }
      callbacks.result?.({ text, ok, error, usage })
    }
  }

  return { push }
}

module.exports = { parseModels, modelId, parseUsage, createStream, describeTool, onlyLooks, importedInstruction }
