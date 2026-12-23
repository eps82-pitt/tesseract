'use strict'

// Plays the agent's side of the conversation in talk.js for a fake child process: Codex's app server, or the
// Agent Client Protocol for Gemini and Copilot. Claude and other tools are left alone.
module.exports = function play(child) {
  const line = child.args.join(' ')
  const codex = /\bapp-server\b/.test(line)
  if (!codex && !/--acp\b/.test(line) && child.args[0] !== 'acp' && child.args.at(-1) !== 'stdio') return child
  const send = row => child.stdout.write(JSON.stringify(row) + '\n')
  let buffer = '', id = 100, thread = codex ? 'thread' : 'session', prompt
  Object.assign(child, { sent: [], prompts: [], answers: new Map(),

    say(text) {
      if (codex) return send({ method: 'item/completed', params: { threadId: thread, item: { type: 'agentMessage', id: 'm' + ++id, text } } })
      child.update({ sessionUpdate: 'agent_message_chunk', messageId: 'm' + ++id, content: { type: 'text', text } })
    },
    update: update => send({ method: 'session/update', params: { sessionId: thread, update } }),
    notify: (method, params) => send({ method, params: { threadId: thread, turnId: 'turn', ...params } }),
    ask(method, params) {
      send({ id: ++id, method, params })
      return id
    },
    complete({ error, usage, stopReason = 'end_turn' } = {}) {
      if (!codex) return send({ id: prompt, ...(error ? { error: { message: error } } : { result: { stopReason, usage } }) })
      if (usage) child.notify('thread/tokenUsage/updated', { tokenUsage: { last: usage } })
      child.notify('turn/completed', { turn: { id: 'turn', status: error ? 'failed' : 'completed', error: error ? { message: error } : null } })
    } })
  const replies = {
    initialize: () => ({ authMethods: [{ id: 'cached_token' }], agentCapabilities: { sessionCapabilities: { resume: {} } } }),
    'thread/start': () => ({ thread: { id: thread } }),
    'thread/resume': params => ({ thread: { id: thread = params.threadId } }),
    'turn/start': () => ({ turn: { id: 'turn' } }),
    'turn/steer': () => ({ turnId: 'turn' }),
    'session/new': () => ({ sessionId: thread }),
    'session/resume': params => { thread = params.sessionId; return {} },
    '_session/steering': () => ({ outcome: 'injected' })
  }
  child.stdin.on('data', chunk => {
    buffer += chunk
    const lines = buffer.split('\n')
    buffer = lines.pop()
    for (const text of lines) {
      const row = JSON.parse(text)
      child.sent.push(row)
      if (!row.method) { child.answers.set(row.id, row.result || row.error); continue }
      const content = row.params?.input || row.params?.prompt
      if (content) child.prompts.push(content[0].text)
      if (row.method === 'session/prompt') prompt = row.id
      else if (row.id !== undefined) send({ id: row.id, result: replies[row.method]?.(row.params) || {} })
    }
  })
  child.params = method => child.sent.findLast(row => row.method === method)?.params
  return child
}
