'use strict'

const { saveContext } = require('../src/engine/savings')
const { askForTitle } = require('../src/engine/titles')
const { askForReports } = require('../src/engine/reports')
const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { EventEmitter } = require('node:events')
const { PassThrough } = require('node:stream')
const { setTimeout: wait } = require('node:timers/promises')
const { createEngine } = require('../src/engine/jobs')
const { createApprovals, rulesFor } = require('../src/engine/approvals')

const rule = (toolName, ruleContent) => [{ type: 'addRules', behavior: 'allow', destination: 'session', rules: [{ toolName, ruleContent }] }]
const request = (id, command, suggestions = rule('Bash', command)) => ({ type: 'control_request', request_id: id,
  request: { subtype: 'can_use_tool', tool_name: 'Bash', tool_use_id: 'tool-' + id, input: { command },
    permission_suggestions: suggestions, decision_reason: 'This command requires approval' } })
const rows = stream => (stream.read()?.toString() || '').trim().split('\n').filter(Boolean).map(line => JSON.parse(line))
const answers = stream => rows(stream).map(row => row.response?.response)

function fixture(t) {
  const home = fs.mkdtempSync(path.join(__dirname, 'approvals-'))
  const project = path.join(home, 'dev', 'demo')
  fs.mkdirSync(path.join(project, '.git'), { recursive: true })
  fs.mkdirSync(path.join(home, 'npm'))
  fs.writeFileSync(path.join(home, 'npm', 'claude.cmd'), '')
  const children = [], notices = []
  const spawn = (file, args, options) => {
    const child = Object.assign(new EventEmitter(), { file, args, options, pid: 1200 + children.length,
      stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough() })
    child.send = row => child.stdout.write(JSON.stringify(row) + '\n')
    children.push(child)
    return child
  }
  const open = () => createEngine({ data: path.join(home, 'data'), home, env: { APPDATA: home, Path: home }, windows: true,
    spawn, notify: notice => notices.push(notice) })
  const engine = open()
  t.after(() => {
    engine.close()
    if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  const { id } = engine.api.start({ project, agent: 'claude', model: 'opus', prompt: 'work' })
  const child = children[0]
  assert.equal(rows(child.stdin)[0].message.content, 'work' + saveContext + askForTitle + askForReports)
  const use = (tool, command) => child.send({ type: 'assistant', message: { content: [
    { type: 'tool_use', id: tool, name: 'Bash', input: { command, description: 'Do ' + command } }] } })
  const result = (tool, content, bad, more) => child.send({ type: 'user', message: { content: [
    { type: 'tool_result', tool_use_id: tool, content, is_error: bad }] }, ...more })
  return { ...engine, open, id, child, notices, use, result, job: () => engine.api.job(id) }
}

test('a request waits for the user, runs after Allow once, and Deny lets the session go on', t => {
  const { api, id, child, notices, use, result, job } = fixture(t)
  use('tool-1', 'npm view vite')
  child.send(request('1', 'npm view vite', rule('Bash', 'npm view *')))
  child.send(request('2', 'rm -rf dist', []))
  assert.equal(job().status, 'running')
  assert.deepEqual({ ...job().need, text: '' }, { kind: 'approval', id: '1', tool: 'Bash', text: '', command: 'npm view vite',
    reason: 'This command requires approval', rule: 'Bash(npm view *)' })
  assert.deepEqual(notices.map(n => n.status), ['needs-you'])
  assert.deepEqual(rows(child.stdin), [])
  for (const bad of [{ id, request: '1', choice: 'yes' }, { id: 'x', request: '1', choice: 'once' }, { id, request: '9', choice: 'once' }, null]) {
    assert.equal(api.answerPermission(bad).ok, false)
  }
  assert.equal(api.answerPermission({ id, request: '1', choice: 'once' }).ok, true)
  assert.deepEqual(answers(child.stdin), [{ behavior: 'allow', updatedInput: { command: 'npm view vite' } }])
  assert.equal(api.answerPermission({ id, request: '1', choice: 'once' }).ok, false)
  result('tool-1', '7.0.0', false)

  assert.equal(job().need.id, '2')
  use('tool-2', 'rm -rf dist')
  api.answerPermission({ id, request: '2', choice: 'deny' })
  const [denied] = answers(child.stdin)
  assert.equal(denied.behavior, 'deny')
  assert.match(denied.message, /user denied/)
  assert.equal(job().need, null)
  result('tool-2', denied.message, true)
  use('tool-3', 'npm run build')
  result('tool-3', 'exit 1', true)
  const [ran, blocked, failed] = job().steps
  assert.deepEqual([ran.ok, ran.blocked], [true, undefined])
  assert.deepEqual([blocked.ok, blocked.blocked, blocked.text], [false, true, 'Blocked: Do rm -rf dist'])
  assert.deepEqual([failed.ok, failed.blocked], [false, undefined])

  child.send({ type: 'result', result: 'Finished.' })
  assert.equal(child.stdin.writableEnded, true)
  child.emit('close', 0)
  assert.equal(job().status, 'done')
})

test('refusals Claude decides itself show as blocked too', t => {
  const { child, use, result, job } = fixture(t)
  use('a', 'one')
  child.send({ type: 'system', subtype: 'permission_denied', tool_use_id: 'a' })
  result('a', 'denied', true)
  use('b', 'two')
  result('b', 'denied', true, { tool_result_meta: [{ id: 'b', non_execution_kind: 'permission-rule' }] })
  assert.deepEqual(job().steps.map(s => s.blocked), [true, true])
})

test('a task waiting for permission when Tesseract closes is stopped, not stuck', t => {
  const { open, id, child } = fixture(t)
  child.send(request('1', 'npm view vite'))
  const again = open()
  t.after(() => again.close())
  assert.equal(again.api.job(id).status, 'stopped')
  assert.equal(again.api.job(id).need, null)
})

function host(options = {}) {
  const stdin = new PassThrough(), shown = [], blocked = []
  return { stdin, shown, blocked, ...createApprovals({ stdin, readOnly: false, copyOf: '', show: need => shown.push(need),
    blocked: id => blocked.push(id), ...options }) }
}

test('a file request is listed by its path', () => {
  const { row, shown } = host()
  row({ type: 'control_request', request_id: '1', request: { subtype: 'can_use_tool', tool_name: 'Write', input: { file_path: 'C:\\a.txt', content: 'x' } } })
  assert.equal(shown[0].text, 'Allow Write? C:\\a.txt')
})

test('no answer denies with a message instead of hanging', async () => {
  const { row, stdin, shown, blocked, answer } = host({ wait: 10 })
  row(request('1', 'npm view vite'))
  await wait(40)
  const [denied] = answers(stdin)
  assert.equal(denied.behavior, 'deny')
  assert.match(denied.message, /Nobody answered/)
  assert.equal(shown.at(-1), null)
  assert.deepEqual(blocked, ['tool-1'])
  assert.equal(answer('1', 'once').ok, false)
})

test('Always allow saves the narrow rule: through Claude, or in the project itself for a branch copy', t => {
  const normal = host()
  normal.row(request('1', 'graphify query "x"', rule('Bash', 'graphify query:*')))
  assert.equal(normal.answer('1', 'always').ok, true)
  assert.deepEqual(answers(normal.stdin)[0].updatedPermissions, [{ type: 'addRules', behavior: 'allow', destination: 'localSettings',
    rules: [{ toolName: 'Bash', ruleContent: 'graphify query:*' }] }])

  const project = fs.mkdtempSync(path.join(__dirname, 'approvals-'))
  t.after(() => fs.rmSync(project, { recursive: true, force: true }))
  const file = path.join(project, '.claude', 'settings.local.json')
  fs.mkdirSync(path.dirname(file))
  fs.writeFileSync(file, JSON.stringify({ model: 'x', permissions: { deny: ['Bash(rm:*)'], allow: ['Read'] } }))
  const copy = host({ copyOf: project })
  for (const id of ['1', '2']) {
    copy.row(request(id, 'git push', rule('Bash', 'git push:*')))
    assert.equal(copy.answer(id, 'always').ok, true)
  }
  assert.deepEqual(JSON.parse(fs.readFileSync(file, 'utf8')),
    { model: 'x', permissions: { deny: ['Bash(rm:*)'], allow: ['Read', 'Bash(git push:*)'] } })
  assert.equal(answers(copy.stdin)[0].updatedPermissions[0].destination, 'session')
  fs.writeFileSync(file, '{broken')
  copy.row(request('3', 'git pull'))
  assert.equal(copy.answer('3', 'always').ok, false)
  assert.equal(fs.readFileSync(file, 'utf8'), '{broken')
  assert.equal(answers(copy.stdin)[0].behavior, 'allow')
})

test('rules never cover a whole tool or commands that run other code', () => {
  const saved = (command, tool, content, more) => rulesFor({ tool_name: tool, input: { command }, permission_suggestions: rule(tool, content), ...more })
    .map(r => r.toolName + ':' + r.ruleContent)
  assert.deepEqual(saved('graphify query "a"', 'PowerShell', 'graphify query *'), ['PowerShell:graphify query *'])
  assert.deepEqual(saved('rtk git diff', 'Bash', 'rtk git diff *'), ['Bash:rtk git diff *'])
  for (const wide of [undefined, '', '*', 'git *', 'python:*', 'python -c *', 'node *', 'rtk git *x*', 'rtk python *', 'npm run *', 'rm -rf *', 'npx foo *']) {
    assert.deepEqual(saved('git log -3', 'Bash', wide), ['Bash:git log -3'], String(wide))
    assert.deepEqual(saved('a | b', 'Bash', wide), [], String(wide))
  }
  assert.deepEqual(saved('git log', 'Bash', 'git log:*', { suppress_always_allow_rule: true }), [])
  assert.deepEqual(saved(null, 'Read', '//c/Users/me/notes/**'), ['Read://c/Users/me/notes/**'])
  assert.deepEqual(saved(null, 'Read', '//c/Users/me/**'), [])
  assert.deepEqual(saved(null, 'Edit', '//c/Users/me/notes/**'), [])
})

test('read-only tasks cannot leave plan mode or edit, and unknown requests are answered', () => {
  const { row, stdin, shown } = host({ readOnly: true })
  for (const tool_name of ['ExitPlanMode', 'Write']) {
    row({ type: 'control_request', request_id: tool_name, request: { subtype: 'can_use_tool', tool_name, input: {} } })
  }
  assert.deepEqual(answers(stdin).map(a => a.behavior), ['deny', 'deny'])
  row({ type: 'control_request', request_id: 'x', request: { subtype: 'other' } })
  assert.equal(rows(stdin)[0].response.subtype, 'error')
  assert.deepEqual(shown, [])
})

test('the channel stays open while Claude has background work, and cancelled requests disappear', async () => {
  const { row, stdin, shown, answer } = host({ grace: 10 })
  const tasks = list => row({ type: 'system', subtype: 'background_tasks_changed', tasks: list })
  tasks([{ task_id: '1' }, { task_id: '2', ambient: true }])
  row({ type: 'result' })
  assert.equal(stdin.writableEnded, false)
  tasks([])
  row({ type: 'assistant' })
  await wait(30)
  row(request('1', 'npm view vite'))
  row({ type: 'control_cancel_request', request_id: '1' })
  assert.equal(shown.at(-1), null)
  assert.equal(answer('1', 'once').ok, false)
  assert.equal(stdin.writableEnded, false)
  tasks([])
  await wait(30)
  assert.equal(stdin.writableEnded, true)
})
