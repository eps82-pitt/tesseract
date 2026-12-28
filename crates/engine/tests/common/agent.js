// A fake agent. Asked about accounts, versions or models it answers from `<name>.json` next to it. As a task it plays
// Codex's app server or the Agent Client Protocol, and does what the test tells it over a socket.
const fs = require('fs'), net = require('net'), path = require('path')
const [name, ...args] = process.argv.slice(2), line = args.join(' '), job = process.env.MISSION_CONTROL_JOB
const lines = (stream, each) => require('readline').createInterface({ input: stream }).on('line', text => each(JSON.parse(text)))

if (!job || job === 'usage') {
  fs.appendFileSync(path.join(__dirname, 'asked.log'), name + ' ' + line + '\n')
  let known = {}
  try { known = JSON.parse(fs.readFileSync(path.join(__dirname, name + '.json'), 'utf8')) } catch { /* Knows nothing. */ }
  const key = Object.keys(known).find(key => line.includes(key))
  process.stdout.write(key ? known[key] : '', () => process.exit(key ? 0 : 1))
} else {
  const codex = line.includes('app-server'), acp = !codex && name !== 'claude'
  const socket = net.connect(process.env.FAKE_PORT, '127.0.0.1')
  const tell = row => socket.write(JSON.stringify(row) + '\n')
  const send = row => process.stdout.write(JSON.stringify(row) + '\n')
  let thread = codex ? 'thread' : 'session', prompt, id = 0
  tell({ name, args, cwd: process.cwd(), env: process.env })
  const update = update => send({ method: 'session/update', params: { sessionId: thread, update } })
  const notify = (method, params) => send({ method, params: { threadId: thread, turnId: 'turn', ...params } })
  const replies = {
    initialize: () => ({ authMethods: [{ id: 'cached_token' }], agentCapabilities: { sessionCapabilities: { resume: {} }, mcpCapabilities: { http: name !== 'copilot' } } }),
    'thread/start': () => ({ thread: { id: thread } }),
    'thread/resume': params => ({ thread: { id: thread = params.threadId } }),
    'turn/start': () => ({ turn: { id: 'turn' } }),
    'turn/steer': () => ({ turnId: 'turn' }),
    'session/new': () => ({ sessionId: thread }),
    'session/resume': params => { thread = params.sessionId; return {} },
    '_session/steering': () => ({ outcome: 'injected' })
  }
  lines(process.stdin, row => {
    tell({ row })
    if (!codex && !acp || !row.method) return
    if (row.method === 'session/prompt') prompt = row.id
    else if (row.id !== undefined) send({ id: row.id, result: replies[row.method]?.(row.params) || {} })
  }).on('close', () => tell({ ended: true }))
  lines(socket, ({ row, say, change, method, params, complete, error, exit, leave }) => {
    if (row) send(row)
    if (say && codex) notify('item/completed', { item: { type: 'agentMessage', id: 'm' + ++id, text: say } })
    else if (say) update({ sessionUpdate: 'agent_message_chunk', messageId: 'm' + ++id, content: { type: 'text', text: say } })
    if (change) update(change)
    if (method) notify(method, params)
    if (complete && codex) {
      if (complete.usage) notify('thread/tokenUsage/updated', { tokenUsage: { last: complete.usage } })
      notify('turn/completed', { turn: { id: 'turn', status: complete.error ? 'failed' : 'completed', error: complete.error ? { message: complete.error } : null } })
    } else if (complete) {
      send({ id: prompt, ...(complete.error ? { error: { code: -32603, message: complete.error } } : { result: { stopReason: 'end_turn', ...complete } }) })
    }
    // Something that keeps the output open after the agent has ended.
    if (leave) require('child_process').spawn(process.execPath, ['-e', 'setTimeout(() => {}, 8000)'], { stdio: 'inherit', detached: true, cwd: path.parse(__dirname).root }).on('spawn', () => tell({ row: { left: true } })).unref()
    if (error) process.stderr.write(error)
    if (exit !== undefined) process.stdout.write('', () => process.stderr.write('', () => process.exit(exit)))
  })
  // The test is over.
  socket.on('close', () => process.exit(9)).on('error', () => process.exit(9))
}
