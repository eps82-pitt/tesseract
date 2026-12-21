'use strict'

const net = require('node:net')

const MAX_INPUT_BYTES = 1024 * 1024
const MAX_RESPONSE_BYTES = 2 * 1024 * 1024
const REQUEST_TIMEOUT_MS = 60000

const TOOLS = [
  {
    name: 'list_subagents',
    description: 'List enabled, installed agents available as subagents with their models, strengths, and remaining usage limits.',
    inputSchema: {
      type: 'object',
      properties: {},
      additionalProperties: false
    }
  },
  {
    name: 'start_subagent',
    description: 'Start a subagent task in the background and return its ID immediately.',
    inputSchema: {
      type: 'object',
      properties: {
        agent: { type: 'string', description: 'Agent ID: claude, codex, gemini, or copilot.' },
        model: { type: 'string', description: 'Optional model ID from list_subagents.' },
        effort: { type: 'string', description: 'Optional reasoning effort supported by the chosen model.' },
        title: { type: 'string', description: 'Short plain-English title for the subtask.' },
        task: { type: 'string', description: 'Full self-contained instructions with all needed context.' },
        readOnly: { type: 'boolean', description: 'Run the subagent without write access.' }
      },
      required: ['agent', 'title', 'task'],
      additionalProperties: false
    }
  },
  {
    name: 'wait_for_subagents',
    description: 'Wait up to 45 seconds for the given subagent IDs to finish and return their status, last message, and changed files.',
    inputSchema: {
      type: 'object',
      properties: {
        ids: {
          type: 'array',
          items: { type: 'string' },
          minItems: 1,
          maxItems: 10,
          description: 'Subagent task IDs returned by start_subagent.'
        }
      },
      required: ['ids'],
      additionalProperties: false
    }
  }
]

const VALID_CALLS = new Set(['list_subagents', 'start_subagent', 'wait_for_subagents'])

function callPipe(call, args) {
  const pipe = process.env.MC_SUBAGENT_PIPE
  const token = process.env.MC_SUBAGENT_TOKEN
  if (!pipe || !token) {
    return Promise.resolve({ ok: false, error: 'Subagent connection is not configured for this task.' })
  }
  if (!VALID_CALLS.has(call)) {
    return Promise.resolve({ ok: false, error: 'Unknown subagent call.' })
  }
  return new Promise(resolve => {
    let settled = false
    let buf = ''
    let bytes = 0
    const finish = res => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      socket.destroy()
      resolve(res)
    }
    const socket = net.createConnection(pipe)
    socket.setEncoding('utf8')
    const timer = setTimeout(() => finish({ ok: false, error: 'Timed out waiting for Tesseract.' }), REQUEST_TIMEOUT_MS)
    socket.on('error', () => finish({ ok: false, error: 'Could not reach Tesseract for subagent control.' }))
    socket.on('connect', () => {
      const payload = JSON.stringify({ token, call, args: args && typeof args === 'object' ? args : {} }) + '\n'
      if (Buffer.byteLength(payload) > MAX_INPUT_BYTES) {
        return finish({ ok: false, error: 'Subagent request is too large.' })
      }
      socket.write(payload)
    })
    socket.on('data', chunk => {
      bytes += Buffer.byteLength(chunk)
      if (bytes > MAX_RESPONSE_BYTES) {
        return finish({ ok: false, error: 'Subagent response exceeded size limit.' })
      }
      buf += chunk
      const nl = buf.indexOf('\n')
      if (nl === -1) return
      const line = buf.slice(0, nl).trim()
      try {
        const parsed = JSON.parse(line)
        if (parsed && typeof parsed === 'object' && typeof parsed.ok === 'boolean') {
          finish(parsed)
        } else {
          finish({ ok: false, error: 'Invalid response from Tesseract.' })
        }
      } catch {
        finish({ ok: false, error: 'Malformed response from Tesseract.' })
      }
    })
    socket.on('end', () => {
      if (!settled) finish({ ok: false, error: 'Connection closed before a response was received.' })
    })
  })
}

function sendJson(obj) {
  process.stdout.write(JSON.stringify(obj) + '\n')
}

async function handleMcpMessage(msg) {
  if (!msg || typeof msg !== 'object' || Array.isArray(msg)) {
    return sendJson({ jsonrpc: '2.0', id: null, error: { code: -32600, message: 'Invalid Request' } })
  }
  const hasId = Object.hasOwn(msg, 'id') && msg.id !== undefined
  const { id, method, params } = msg
  if (!hasId) return
  if (method === 'initialize') {
    const protocolVersion = typeof params?.protocolVersion === 'string' ? params.protocolVersion : '2024-11-05'
    return sendJson({
      jsonrpc: '2.0',
      id,
      result: {
        protocolVersion,
        capabilities: { tools: {} },
        serverInfo: { name: 'tesseract-subagents', version: '1.0.0' }
      }
    })
  }
  if (method === 'ping') {
    return sendJson({ jsonrpc: '2.0', id, result: {} })
  }
  if (method === 'tools/list') {
    return sendJson({ jsonrpc: '2.0', id, result: { tools: TOOLS } })
  }
  if (method === 'tools/call') {
    const name = params?.name
    const args = params?.arguments
    if (!VALID_CALLS.has(name)) {
      return sendJson({ jsonrpc: '2.0', id, error: { code: -32602, message: 'Unknown tool' } })
    }
    const response = await callPipe(name, args)
    if (!response.ok) {
      return sendJson({
        jsonrpc: '2.0',
        id,
        result: {
          content: [{ type: 'text', text: response.error || 'Subagent request failed.' }],
          isError: true
        }
      })
    }
    return sendJson({
      jsonrpc: '2.0',
      id,
      result: {
        content: [{ type: 'text', text: JSON.stringify(response.result, null, 2) }],
        isError: false
      }
    })
  }
  return sendJson({ jsonrpc: '2.0', id, error: { code: -32601, message: 'Method not found' } })
}

function runMcp() {
  let pending = ''
  let skipping = false
  let chain = Promise.resolve()
  process.stdin.setEncoding('utf8')
  process.stdin.on('data', chunk => {
    const parts = chunk.split('\n')
    for (let i = 0; i < parts.length; i++) {
      if (Buffer.byteLength(pending) + Buffer.byteLength(parts[i]) > MAX_INPUT_BYTES) {
        skipping = true
      }
      if (!skipping) pending += parts[i]
      if (i === parts.length - 1) break
      const line = pending.replace(/\r$/, '').trim()
      const wasSkipping = skipping
      pending = ''
      skipping = false
      if (wasSkipping) {
        sendJson({ jsonrpc: '2.0', id: null, error: { code: -32600, message: 'Message too large' } })
        continue
      }
      if (!line) continue
      let msg
      try { msg = JSON.parse(line) }
      catch {
        sendJson({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'Parse error' } })
        continue
      }
      chain = chain.then(() => handleMcpMessage(msg)).catch(() => {})
    }
  })
  process.stdin.on('end', () => {
    chain.finally(() => process.exit(0))
  })
}

function readStdin() {
  return new Promise((resolve, reject) => {
    if (process.stdin.isTTY) return resolve('')
    let buf = ''
    let bytes = 0
    process.stdin.setEncoding('utf8')
    process.stdin.on('data', chunk => {
      bytes += Buffer.byteLength(chunk)
      if (bytes > MAX_INPUT_BYTES) {
        process.stdin.destroy()
        return reject(Error('Input too large'))
      }
      buf += chunk
    })
    process.stdin.on('end', () => resolve(buf))
    process.stdin.on('error', reject)
  })
}

async function runCli(call, rest) {
  let args = {}
  if (call === 'start_subagent' || call === 'wait_for_subagents') {
    const raw = rest.length === 1 && rest[0] !== '-' ? rest[0] : (rest.length === 0 || rest[0] === '-') ? await readStdin() : null
    if (raw != null) {
      const trimmed = raw.trim()
      if (!trimmed && call === 'wait_for_subagents') {
        args = {}
      } else if (trimmed) {
        try { args = JSON.parse(trimmed) }
        catch {
          process.stderr.write(JSON.stringify({ ok: false, error: 'Arguments must be valid JSON.' }) + '\n')
          process.exit(1)
        }
      }
    } else if (call === 'wait_for_subagents') {
      args = { ids: rest }
    } else {
      process.stderr.write(JSON.stringify({ ok: false, error: 'Pass a single JSON argument or pipe JSON on stdin.' }) + '\n')
      process.exit(1)
    }
  }
  const response = await callPipe(call, args)
  if (!response.ok) {
    process.stdout.write(JSON.stringify({ ok: false, error: response.error || 'Subagent request failed.' }) + '\n')
    process.exit(1)
  }
  process.stdout.write(JSON.stringify(response.result, null, 2) + '\n')
}

function main() {
  const argv = process.argv.slice(2)
  if (!argv.length || argv[0] === '--mcp') return runMcp()
  const [call, ...rest] = argv
  if (!VALID_CALLS.has(call)) {
    process.stderr.write(JSON.stringify({ ok: false, error: 'Unknown command. Use list_subagents, start_subagent, wait_for_subagents, or --mcp.' }) + '\n')
    process.exit(1)
  }
  runCli(call, rest).catch(() => {
    process.stderr.write(JSON.stringify({ ok: false, error: 'Could not run subagent command.' }) + '\n')
    process.exit(1)
  })
}

if (require.main === module) main()

module.exports = { TOOLS, callPipe }
