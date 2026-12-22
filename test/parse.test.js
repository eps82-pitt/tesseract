'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const { parser, createJob } = require('../src/engine/parse')

function fixture(agent) {
  const job = createJob('id', 'app', agent, 'dir', 'First line\nNext')
  const ids = []
  const stream = parser(job, undefined, id => ids.push(id))
  function send(...rows) {
    const data = Buffer.from(rows.map(r => typeof r === 'string' ? r : JSON.stringify(r)).join('\r\n'))
    for (const byte of data) stream.write(Buffer.from([byte]))
    stream.end()
  }
  return { job, ids, stream, send }
}

test('Claude finishes normally when a command was refused', () => {
  const { job, send } = fixture('claude')
  send({ type: 'result', result: 'All set.', permission_denials: [{ tool_name: 'Bash' }] })
  assert.equal(job.status, 'done')
  assert.equal(job.need, null)
})

test('Claude preserves each call, pairs tool results and detects the final question', () => {
  const { job, ids, send } = fixture('claude')
  send('diagnostic', 'null', '{bad', { type: 'system', session_id: 'abc-123' },
    { type: 'assistant', message: { content: [
      { type: 'thinking' },
      { type: 'tool_use', id: '1', name: 'Read', input: { file_path: 'dir/feed.js' } },
      { type: 'tool_use', id: '2', name: 'Read', input: { file_path: 'dir/feed.js' } },
      { type: 'tool_use', id: '3', name: 'Grep', input: { pattern: 'login' } },
      { type: 'tool_use', id: '4', name: 'Edit', input: { file_path: 'C:\\dir\\feed.js', old_string: 'a', new_string: 'b' } },
      { type: 'tool_use', id: '5', name: 'Bash', input: { command: 'npm test' } },
      { type: 'tool_use', id: '6', name: 'Agent', input: { description: 'check files' } },
      { type: 'text', text: 'Help? 🍎' }
    ] } },
    { type: 'user', message: { content: [
      { type: 'tool_result', tool_use_id: '2', content: 'oops', is_error: true },
      { type: 'tool_result', tool_use_id: '1', content: [{ type: 'text', text: 'café' }] }
    ] } },
    { type: 'result', result: 'Continue?', permission_denials: [{ tool_name: 'Bash' }],
      usage: { input_tokens: 5, cache_creation_input_tokens: 15, cache_read_input_tokens: 900, output_tokens: 10 }, total_cost_usd: 0.1 })
  assert.equal(job.title, 'First line')
  assert.deepEqual(ids, ['abc-123'])
  assert.deepEqual(job.steps.map(s => s.kind), ['read', 'read', 'search', 'edit', 'run', 'handoff', 'say'])
  assert.equal(job.steps[1].ok, false)
  assert.match(job.steps[0].detail, /café/)
  assert.equal(job.steps[2].text, 'Searched for login')
  assert.equal(job.steps[3].text, 'Edited feed.js')
  assert.equal(job.steps[4].text, 'Ran the tests')
  assert.equal(job.steps[6].text, 'Help? 🍎')
  assert.deepEqual(job.usage, { input: 20, output: 10, costUsd: 0.1 })
  assert.equal(job.status, 'needs-you')
  assert.deepEqual(job.need, { kind: 'question', text: 'Continue?' })
})

test('Codex pairs lifecycle events, tracks edits, usage, final question and UTF-8 fragments', () => {
  const { job, ids, send } = fixture('codex')
  const command = { id: 'x', type: 'command_execution', command: 'node --test' }
  send({ type: 'thread.started', thread_id: 'xyz' }, 'logging only',
    { type: 'item.started', item: command },
    { type: 'item.completed', item: { ...command, exit_code: 1, aggregated_output: 'failed ❌' } },
    { type: 'item.completed', item: { type: 'file_change', changes: [
      { path: 'a b.md', kind: 'add' }, { path: 'index.js', kind: 'update' }
    ] } },
    { type: 'item.completed', item: { type: 'agent_message', text: 'Ready.\n\nShall I go on?' } },
    { type: 'turn.completed', usage: { input_tokens: 100, cached_input_tokens: 50, output_tokens: 22 } })
  assert.deepEqual(ids, ['xyz'])
  assert.equal(job.steps.length, 4)
  assert.equal(job.steps[0].ok, false)
  assert.match(job.steps[0].detail, /failed ❌/)
  assert.deepEqual(job.filesChanged, ['a b.md', 'index.js'])
  assert.deepEqual(job.usage, { input: 50, output: 22, costUsd: null })
  assert.deepEqual(job.need, { kind: 'question', text: 'Shall I go on?' })
  assert.equal(job.status, 'needs-you')
})

test('Copilot preserves plain text, empty lines, CRLF and final unterminated line', () => {
  const { job, send } = fixture('copilot')
  send('done 👩🏽‍💻', '', 'Question? No.')
  assert.equal(job.result, 'done 👩🏽‍💻\n\nQuestion? No.')
  assert.equal(job.status, 'done')
  assert.equal(job.canReply, false)
})

test('Copilot text hides the subagent token while it is still running', () => {
  const job = createJob('id', 'app', 'copilot', 'dir', 'Hi')
  const stream = parser(job, undefined, undefined, { sanitize: (key, value) => typeof value === 'string' ? value.replaceAll('secret', '[hidden]') : value })
  stream.write('token secret\n')
  assert.equal(job.result, 'token [hidden]')
  assert.equal(JSON.stringify(job).includes('secret'), false)
})

test('error events are failures and long step detail ends on a UTF-8 boundary', () => {
  const { job, stream } = fixture('codex')
  stream.record({ type: 'item.completed', item: { type: 'command_execution', command: 'a', aggregated_output: '🚦'.repeat(6000) } })
  stream.record({ type: 'turn.failed', error: { message: 'Could not finish?' } })
  stream.end(1)
  assert.equal(job.status, 'failed')
  assert.equal(job.need, null)
  assert.equal(job.result, 'Could not finish?')
  assert.ok(Buffer.byteLength(job.steps[0].detail) <= 20480)
  assert.ok(!job.steps[0].detail.includes('\uFFFD'))
})

test('live steps keep the first 50 and last 450 with stable IDs and matching tool output', () => {
  const { job, stream } = fixture('claude')
  for (let i = 1; i <= 1200; i++) {
    stream.record({ type: 'assistant', message: { content: [
      { type: 'tool_use', id: String(i), name: 'Read', input: { file_path: i + '.txt' } }
    ] } })
  }
  assert.equal(job.steps.length, 500)
  assert.deepEqual(job.steps.slice(49, 51).map(s => s.id), ['50', '751'])
  assert.equal(job.steps.at(-1).id, '1200')
  stream.record({ type: 'user', message: { content: ['1', '51', '1200'].map(id =>
    ({ type: 'tool_result', tool_use_id: id, content: 'output ' + id })) } })
  assert.equal(job.steps[0].detail, '1.txt\noutput 1')
  assert.equal(job.steps.at(-1).detail, '1200.txt\noutput 1200')
  assert.equal(job.steps.length, 500)
})

test('an oversized unterminated record does not swallow the following event', () => {
  const { stream, job } = fixture('codex')
  const chunk = Buffer.alloc(65536, 120)
  for (let i = 0; i < 140; i++) stream.write(chunk)
  stream.write(Buffer.from('\n{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}'))
  stream.end()
  assert.equal(job.result, 'ok')
})

test('Codex setup warnings do not fail a job, a failed turn does', () => {
  const warning = { type: 'item.completed', item: { id: 'w', type: 'error', message: '`[features].multi_agent` is deprecated.' } }
  const good = fixture('codex')
  good.send(warning, { type: 'item.completed', item: { id: 'a', type: 'agent_message', text: 'All done' } })
  good.stream.end(0)
  assert.equal(good.job.status, 'done')
  assert.equal(good.job.result, 'All done')
  assert.equal(good.job.steps.length, 1)
  const bad = fixture('codex')
  bad.send(warning, { type: 'turn.failed', error: { message: 'You hit your usage limit' } })
  bad.stream.end(1)
  assert.equal(bad.job.status, 'failed')
  assert.equal(bad.job.result, 'Codex reached its usage limit.')
})

test('limits are shown for failed Claude and Copilot jobs, never inferred from a successful answer', () => {
  const claude = fixture('claude')
  claude.send({ type: 'result', is_error: true, result: "You've hit your limit · resets 6pm (America/New_York)" })
  assert.equal(claude.job.result, 'Claude reached its usage limit. It resets at 6:00 PM.')
  const copilot = fixture('copilot')
  copilot.stream.write(Buffer.from('You have exceeded your premium request allowance.\nnoise'))
  copilot.stream.end(1)
  assert.equal(copilot.job.now, 'Copilot reached its usage limit.')
  const success = fixture('copilot')
  success.send('The rate limit test passed.')
  assert.equal(success.job.result, 'The rate limit test passed.')
})
