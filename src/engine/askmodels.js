'use strict'

const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { launch, killTree, validId } = require('./agents')
const { args: extraArgs } = require('./extra')

// Starts a tool, talks to it over JSON lines and ends it. No model runs and nothing is charged.
function ask({ spawn, file, data, env, windows }, args, first, next, closed = () => {}) {
  return new Promise(resolve => {
    let buffer = '', ended = false, settled = false
    let child
    try { child = launch(spawn, file, args, data, env, windows) } catch { return resolve() }
    const send = row => child.stdin.write(JSON.stringify(row) + '\n')
    const finish = value => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      child.stdin.end()
      setTimeout(() => { if (!ended) killTree(spawn, child, env, windows) }, 3000).unref()
      resolve(value)
    }
    const timer = setTimeout(finish, 20000)
    timer.unref()
    child.stdin.on('error', () => {})
    child.stderr.resume()
    child.once('error', () => { ended = true; finish() })
    child.once('close', () => { ended = true; finish(); closed() })
    child.stdout.setEncoding('utf8').on('data', chunk => {
      if (settled) return
      buffer += chunk
      if (buffer.length > 4 * 1024 * 1024) return finish()
      const lines = buffer.split('\n')
      buffer = lines.pop()
      for (const line of lines) {
        let row
        try { row = JSON.parse(line) } catch { continue }
        const value = row && next(row, send)
        if (value) return finish(value)
      }
    })
    send(first)
  })
}

const rows = value => Array.isArray(value) ? value.filter(row => row && typeof row === 'object') : []

// The same list Claude Code's own model menu uses.
async function askClaude(options) {
  const result = await ask(options, ['-p', '--output-format', 'stream-json', '--input-format', 'stream-json', '--verbose',
    '--no-session-persistence', '--strict-mcp-config'],
  { type: 'control_request', request_id: 'models', request: { subtype: 'initialize' } },
  row => row.type === 'control_response' && { models: rows(row.response?.response?.models) })
  const models = (result?.models || []).filter(m => m.value !== 'default')
  // Claude Code also puts current models without an alias, such as Mythos, among the older ones.
  const split = m => String(m.displayName).split(' ')
  const replaced = m => models.some(o => split(o)[0] === split(m)[0]
    && String(split(o)[1]).localeCompare(String(split(m)[1]), 'en', { numeric: true }) > 0)
  return { models: models.map(m => ({
    id: m.value, name: m.displayName, efforts: m.supportedEffortLevels, older: m.overflow === true && replaced(m),
    // Outside a terminal Claude Code charges usage credits for these without asking if the plan does not include them.
    paid: /fable|mythos/i.test(m.value + ' ' + m.resolvedModel)
  })) }
}

// Copilot keeps every chat, also one without a message. This removes only that empty one.
function removeEmptyChat(id, env) {
  if (!validId(id)) return
  const folder = path.join(env.COPILOT_HOME || path.join(env.USERPROFILE || os.homedir(), '.copilot'), 'session-state', id)
  try {
    // Anything beyond what Copilot makes for a new chat, or a folder in use, stays.
    const items = fs.lstatSync(folder).isDirectory() ? fs.readdirSync(folder, { withFileTypes: true }) : [{}]
    const empty = item => item.isDirectory?.() ? ['checkpoints', 'files', 'research'].includes(item.name) && !fs.readdirSync(path.join(folder, item.name)).length
      : /^(workspace\.yaml|\.workspace-fork\.lock|inuse\.\d+\.(lock|hold))$/.test(item.name)
    if (items.every(empty)) fs.rmSync(folder, { recursive: true, maxRetries: 3 })
  } catch { /* An empty chat stays in Copilot's list. */ }
}

// Copilot lists models only for plans that let the user choose.
async function askCopilot(options) {
  let chat
  const result = await ask(options, ['--acp', '--stdio', '--no-auto-update', '--disable-builtin-mcps'],
    { jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: 1, clientCapabilities: {} } },
    (row, send) => {
      if (row.id === 1) {
        if (row.error) return { failed: true }
        send({ jsonrpc: '2.0', id: 2, method: 'session/new', params: { cwd: options.data, mcpServers: [] } })
      }
      if (row.id === 2) chat = row.result?.sessionId
      return row.id === 2 && row
    }, () => removeEmptyChat(chat, options.env))
  // -32000 is "sign in first" in this protocol.
  if (result?.error?.code === -32000) return { models: [], signedOut: true }
  if (!result?.result) return { models: [] }
  const option = rows(result.result.configOptions).find(o => o.category === 'model')
  const listed = [
    ...rows(result.result.models?.availableModels).map(m => ({ id: m.modelId, name: m.name })),
    ...rows(option?.options).flatMap(o => o.options ? rows(o.options) : [o]).map(o => ({ id: o.value, name: o.name }))
  ]
  return { models: [{ id: 'auto', name: 'Auto' }, ...listed.filter((m, i) => m.id !== 'auto' && listed.findIndex(o => o.id === m.id) === i)] }
}

const levels = ['minimal', 'low', 'medium', 'high', 'xhigh', 'max']
// The other agents list their models once a session starts, which also shows whether they are signed in.
async function askExtra(options) {
  const { agent } = options
  let first
  const open = send => send({ jsonrpc: '2.0', id: 2, method: 'session/new', params: { cwd: options.data, mcpServers: [] } })
  const result = await ask(options, extraArgs(agent, { mode: 'read-only' }),
    { jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: 1, clientCapabilities: {} } },
    (row, send) => {
      if (row.id === 1) {
        if (row.error) return row
        first = row.result
        if (agent !== 'grok') open(send)
        else if (!rows(first?.authMethods).some(m => m.id === 'cached_token')) return { error: { code: -32000 } }
        else send({ jsonrpc: '2.0', id: 3, method: 'authenticate', params: { methodId: 'cached_token', _meta: { headless: true } } })
      }
      if (row.id === 3) {
        if (row.error) return { error: { code: -32000 } }
        open(send)
      }
      return row.id === 2 && row
    })
  if (result?.error?.code === -32000) return { models: [], signedOut: true }
  if (!result?.result) return { models: [] }
  const option = rows(result.result.configOptions).find(o => o.category === 'model')
  const listed = rows(option?.options).flatMap(o => o.options ? rows(o.options) : [o]).map(o => ({ id: o.value, name: o.name }))
  const native = [result.result.models, first?._meta?.modelState].map(m => rows(m?.availableModels)).find(m => m.length) || []
  const efforts = id => rows(native.find(m => m.modelId === id)?._meta?.reasoningEfforts).map(e => e.id)
    .filter(e => levels.includes(e)).sort((a, b) => levels.indexOf(a) - levels.indexOf(b))
  return { models: (listed.length ? listed : native.map(m => ({ id: m.modelId, name: m.name })))
    // "Perplexity Agent / Sonar" is under the Perplexity heading already.
    .map(m => ({ id: m.id, name: agent === 'perplexity' ? String(m.name).split(/\s*\/\s*/).pop() : m.name, efforts: efforts(m.id) })) }
}

module.exports = { askClaude, askCopilot, askExtra }
