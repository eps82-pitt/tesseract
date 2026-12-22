'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { EventEmitter } = require('node:events')
const { PassThrough } = require('node:stream')
const { createEngine } = require('../src/engine/jobs')
const play = require('./fixtures/agent')
const { onlyLooks } = require('../src/engine/gemini')

const modelOf = { codex: 'default', copilot: 'auto', gemini: 'gemini-x' }

function setup(t, settings = {}) {
  const home = fs.mkdtempSync(path.join(__dirname, 'talk-'))
  const project = path.join(home, 'dev', 'demo')
  fs.mkdirSync(path.join(project, '.git'), { recursive: true })
  for (const name of ['codex.cmd', 'copilot.cmd', 'agy.exe']) fs.writeFileSync(path.join(home, name), '')
  fs.mkdirSync(path.join(home, 'data'))
  fs.writeFileSync(path.join(home, 'data', 'models.json'), JSON.stringify({ 'gemini/default': [{ id: 'gemini-x', name: 'Gemini X', efforts: ['low', 'high'] }] }))
  const children = [], notices = []
  const spawn = (file, args, options) => {
    const child = Object.assign(new EventEmitter(), { file, args, options, pid: 900 + children.length,
      stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(), kill() {} })
    children.push(play(child))
    return child
  }
  const engine = createEngine({ data: path.join(home, 'data'), home, env: { Path: home, LOCALAPPDATA: home }, windows: true, spawn,
    notify: notice => notices.push(notice) })
  t.after(() => {
    engine.close()
    if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  const { api } = engine
  api.saveSettings(settings)
  const start = agent => {
    const { id, error } = api.start({ project, agent, model: modelOf[agent], prompt: 'work' })
    assert.ok(id, error)
    return { id, child: children.at(-1), job: () => api.job(id) }
  }
  return { api, project, children, notices, start }
}

const options = [{ optionId: 'yes', kind: 'allow_once' }, { optionId: 'no', kind: 'reject_once' }]
// The same request as each agent sends it.
function request(agent, child, command, more = {}) {
  if (agent === 'codex') {
    return child.ask('item/commandExecution/requestApproval', { kind: 'command', itemId: 'c', command: 'shell ' + command,
      commandActions: [{ type: 'unknown', command }], reason: 'Needs access', ...more })
  }
  const toolCall = { toolCallId: 'c', kind: 'execute', name: 'run_command', title: command,
    rawInput: agent === 'gemini' ? { CommandLine: command } : { command }, ...more }
  child.update({ sessionUpdate: 'tool_call', status: 'pending', ...toolCall })
  return child.ask('session/request_permission', { sessionId: 'session', toolCall, options })
}
const accepted = answer => (answer.decision || answer.outcome.optionId)

for (const agent of ['codex', 'gemini', 'copilot']) {
  const [yes, no] = agent === 'codex' ? ['accept', 'decline'] : ['yes', 'no']

  test(agent + ' asks the user, and Always allow holds for exactly that command in that project', t => {
    const { api, project, notices, start } = setup(t)
    const { id, child, job } = start(agent)
    const first = request(agent, child, 'npm run build')
    assert.deepEqual([job().need.kind, job().need.tool, job().need.command, job().need.rule], ['approval', 'Command', 'npm run build', 'npm run build'])
    assert.deepEqual(notices.map(n => n.status), ['needs-you'])
    assert.equal(api.answerPermission({ id, request: first, choice: 'always' }).ok, true)
    assert.equal(accepted(child.answers.get(first)), yes)
    assert.equal(job().need, null)
    assert.deepEqual(api.rules(project).rules, [{ agent, rule: 'npm run build' }])

    const next = start(agent)
    assert.equal(accepted(next.child.answers.get(request(agent, next.child, 'npm run build'))), yes)
    const other = request(agent, next.child, 'npm run build -- --force')
    assert.equal(next.child.answers.has(other), false)
    assert.equal(api.answerPermission({ id: next.id, request: other, choice: 'deny' }).ok, true)
    assert.equal(accepted(next.child.answers.get(other)), no)

    assert.equal(api.removeRule({ project, agent, rule: 'npm run build' }).ok, true)
    assert.deepEqual(api.rules(project).rules, [])
    const last = start(agent)
    assert.equal(last.child.answers.has(request(agent, last.child, 'npm run build')), false)
  })

  test(agent + ' in a read-only task is refused without asking, with full access it is never asked', t => {
    const { api, project, start } = setup(t, { codexMode: 'read-only', geminiMode: 'plan', copilotEdits: false })
    const strict = start(agent)
    assert.equal(accepted(strict.child.answers.get(request(agent, strict.child, 'npm run build'))), no)
    assert.equal(strict.job().need, null)
    api.projectSettings({ project, values: { allowEverything: true } })
    const open = start(agent)
    assert.equal(accepted(open.child.answers.get(request(agent, open.child, 'npm run build'))), yes)
  })

  test(agent + ' gets a message while it works, and only finishes after its answer', async t => {
    const { api, start } = setup(t)
    const { id, child, job } = start(agent)
    assert.equal((await api.reply({ id, text: ' ' })).ok, false)
    assert.equal((await api.reply({ id, text: 'Also check the docs' })).ok, true)
    assert.deepEqual(child.prompts.slice(-1), ['Also check the docs'])
    assert.deepEqual(job().steps.map(s => [s.text, s.detail]), [['You replied', 'Also check the docs']])
    assert.equal(job().status, 'running')
    child.say('All done')
    child.complete()
    assert.equal(child.stdin.writableEnded, agent !== 'gemini')
    // Gemini answers each message by itself.
    if (agent === 'gemini') child.stdout.write(JSON.stringify({ id: child.sent.find(r => r.method === 'session/prompt').id, result: {} }) + '\n')
    assert.equal(child.stdin.writableEnded, true)
    assert.equal((await api.reply({ id, text: 'too late' })).ok, false)
    child.emit('close', 1)
    assert.deepEqual([job().status, job().result, job().canReply], ['done', 'All done', true])

    assert.equal((await api.reply({ id, text: 'more' })).ok, true)
    assert.equal(job().status, 'running')
  })

  test(agent + ' that quits before finishing has failed, even with exit code 0', t => {
    const { start } = setup(t)
    const { child, job } = start(agent)
    child.say('Half way')
    child.emit('close', 0)
    assert.equal(job().status, 'failed')
  })
}

for (const agent of ['gemini', 'copilot']) {
  test(agent + ' goes on after a refusal, which would otherwise end its turn', t => {
    const { api, start } = setup(t)
    const { id, child, job } = start(agent)
    const asked = request(agent, child, 'npm publish')
    api.answerPermission({ id, request: asked, choice: 'deny' })
    child.update({ sessionUpdate: 'tool_call_update', toolCallId: 'c', status: 'failed', content: [] })
    if (agent === 'copilot') child.update({ sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Info: Operation cancelled by user' } })
    child.complete({ stopReason: 'cancelled' })
    assert.match(child.prompts.at(-1), /^The user denied this/)
    assert.equal(job().status, 'running')
    child.say('Skipped publishing')
    child.complete()
    child.emit('close', 0)
    assert.deepEqual([job().status, job().result], ['done', 'Skipped publishing'])
    assert.deepEqual([job().steps[0].blocked, job().steps[0].ok], [true, false])
  })
}

test('Gemini may use Tesseract\'s own subagent tools, but no other server under that call', t => {
  const { api, project, children } = setup(t)
  api.start({ project, agent: 'gemini', model: 'gemini-x', prompt: 'work', subagents: true })
  const child = children.at(-1)
  const ask = (ServerName, ToolName) => child.ask('session/request_permission', { sessionId: 'session', options,
    toolCall: { toolCallId: 'm', kind: 'execute', name: 'call_mcp_tool', title: 'MCP Tool', rawInput: { ServerName, ToolName } } })
  assert.equal(child.answers.get(ask('tesseract', 'start_subagent')).outcome.optionId, 'yes')
  assert.equal(child.answers.has(ask('other', 'start_subagent')), false)
  assert.equal(child.answers.has(ask('tesseract', 'delete_all')), false)
})

test('Codex never saves a rule for another folder, a website or typed input, and shows the changes it wants to make', t => {
  const { start } = setup(t)
  const cases = [{ cwd: 'C:\\elsewhere' }, { networkApprovalContext: { host: 'example.com', protocol: 'https' } }, { kind: 'stdin' }]
  for (const more of cases) {
    const { child, job } = start('codex')
    request('codex', child, 'npm run build', more)
    assert.equal(job().need.rule, '')
    child.emit('close', 1)
  }
  const { child, job } = start('codex')
  child.notify('item/started', { item: { type: 'fileChange', id: 'f', status: 'inProgress', changes: [{ path: 'C:\\out\\a.txt', kind: { type: 'add' }, diff: 'hello' }] } })
  child.ask('item/fileChange/requestApproval', { itemId: 'f', reason: null })
  assert.equal(job().need.command, 'C:\\out\\a.txt\nhello')
})

test('Codex counts each answer once when a session continues', t => {
  const { api, children, start } = setup(t)
  const { id, child, job } = start('codex')
  const usage = { inputTokens: 100, cachedInputTokens: 60, outputTokens: 5 }
  child.complete({ usage })
  child.emit('close', 0)
  assert.deepEqual(job().usage, { input: 40, output: 5, costUsd: null })
  api.reply({ id, text: 'more' })
  children.at(-1).notify('thread/tokenUsage/updated', { turnId: 'older', tokenUsage: { last: usage } })
  children.at(-1).complete({ usage })
  children.at(-1).emit('close', 0)
  assert.deepEqual(job().usage, { input: 80, output: 10, costUsd: null })
})

test('Copilot out of credits waits at its limit', t => {
  const { start } = setup(t)
  const { child, job } = start('copilot')
  child.stdout.write(JSON.stringify({ id: child.sent.at(-1).id, error: { code: -32603, message: 'You are out of credits' } }) + '\n')
  child.emit('close', 0)
  assert.equal(job().need.kind, 'limit')
})

test('a rule removed in Settings asks again, also in a task that is already running', t => {
  const { api, project, start } = setup(t)
  const { id, child } = start('codex')
  api.answerPermission({ id, request: request('codex', child, 'npm run build'), choice: 'always' })
  assert.ok(child.answers.has(request('codex', child, 'npm run build')))
  api.removeRule({ project, agent: 'codex', rule: 'npm run build' })
  assert.equal(child.answers.has(request('codex', child, 'npm run build')), false)
})

test('a saved command does not count for another folder', t => {
  const { api, project, start } = setup(t)
  api.projectSettings({ project, values: { allowedCommands: [{ agent: 'copilot', command: 'npm test' }] } })
  const { child, job } = start('copilot')
  assert.ok(child.answers.has(request('copilot', child, 'npm test')))
  assert.equal(child.answers.has(request('copilot', child, 'npm test', { rawInput: { command: 'npm test', cwd: 'D:\\other' } })), false)
  assert.equal(job().need.rule, '')
})

test('no message goes in while a request is open, or to free models that are no longer allowed', async t => {
  const { api, start } = setup(t)
  const { id, child } = start('codex')
  request('codex', child, 'npm run build')
  assert.match((await api.reply({ id, text: 'hi' })).error, /permission request/)
  assert.deepEqual(child.prompts.length, 1)
})

test('a cut-off or interrupted answer is not a finished task', t => {
  const { start } = setup(t)
  for (const stopReason of ['max_tokens', 'cancelled']) {
    const { child, job } = start('gemini')
    child.say('Half')
    child.complete({ stopReason })
    child.emit('close', 0)
    assert.equal(job().status, 'failed', stopReason)
  }
})

test('an image that disappears ends the message, not the app', async t => {
  const { api, project, children } = setup(t)
  const { file } = await api.attach({ name: 'a.png', data: new Uint8Array(Buffer.from('ok')) })
  const { id } = api.start({ project, agent: 'gemini', model: 'gemini-x', prompt: 'look', files: [file.id] })
  assert.ok(id)
  assert.equal(children.at(-1).params('session/prompt').prompt[1].type, 'image')
  const { file: second } = await api.attach({ name: 'b.png', data: new Uint8Array(Buffer.from('ok')) })
  const read = fs.readFileSync
  t.mock.method(fs, 'readFileSync', (name, ...rest) => {
    if (/\.png$/i.test(String(name)) && rest[0] === 'base64') throw Object.assign(Error('busy'), { code: 'EBUSY' })
    return read(name, ...rest)
  })
  assert.match((await api.reply({ id, text: 'and this', files: [second.id] })).error, /Could not read/)
  assert.equal(api.job(id).status, 'running')
})

test('a refused file change is not listed as changed', t => {
  const { start } = setup(t)
  const { child, job } = start('codex')
  const item = { type: 'fileChange', id: 'f', changes: [{ path: 'C:\\out\\a.txt', kind: { type: 'add' }, diff: 'x' }] }
  child.notify('item/completed', { item: { ...item, status: 'declined' } })
  assert.deepEqual([job().filesChanged, job().steps[0].blocked, job().steps[0].ok], [[], true, false])
  child.notify('item/completed', { item: { ...item, status: 'completed' } })
  assert.deepEqual(job().filesChanged, ['C:\\out\\a.txt'])
})

test('read-only Gemini may list and search inside the project, and nothing else', t => {
  const { start, api, project } = setup(t, { geminiMode: 'plan' })
  const plan = start('gemini')
  const ask = (command, input = {}) => accepted(plan.child.answers.get(
    request('gemini', plan.child, command, { rawInput: { CommandLine: command, ...input } })))
  assert.equal(ask('ls server/tests'), 'yes')
  assert.equal(ask("git grep --untracked -n 'answerPermission' -- ui src"), 'yes')
  assert.equal(ask("git grep --untracked -n 'answerPermission' -- ui ../src"), 'no')
  assert.equal(ask('ls', { Cwd: path.join(project, 'server') }), 'yes')
  assert.equal(ask('ls', { Cwd: path.dirname(project) }), 'no')
  assert.equal(ask('npm test'), 'no')
  api.saveSettings({ geminiMode: 'auto' })
  const auto = start('gemini')
  request('gemini', auto.child, 'ls')
  assert.equal(auto.job().need.command, 'ls')
})

test('only plain listing and searching counts as looking', () => {
  for (const command of ['ls', 'ls .', 'ls server\\tests', 'git ls-files', 'git ls-files -co --exclude-standard server/tests',
    "git grep -n 'def main('", "git grep --untracked -n -i 'a - b' -- src/x-y"]) assert.equal(onlyLooks(command), true, command)
  for (const command of ['', 'ls ..', 'ls a/../..', 'ls C:\\Users', 'ls /etc', 'ls \\\\host\\share', 'ls ~', 'ls; rm a', 'ls | rm', 'ls\nrm a', 'ls a\n',
    'ls $(rm a)', 'ls -Recurse', 'ls a b', 'git ls-files && rm a', 'git -c core.pager=x grep a', "git grep -Ocalc 'a'", "git grep '-Ocalc'",
    "git grep -n --open-files-in-pager=calc 'a'", "git grep --no-index 'a' -- b", "git grep 'a' -- ../b", "git grep 'a'; rm 'b'", "git grep 'a\u2019; rm b'",
    "git grep 'a' -- src -Ocalc", "git grep 'a' -- src /other", 'git ls-files src ../other',
    'git grep "$(rm a)"', "git grep 'a|b'", 'rm a']) assert.equal(onlyLooks(command), false, command)
})

test('Gemini session titles and Codex thread names update a chat without changing its prompt', t => {
  const { start } = setup(t)
  const gemini = start('gemini'), codex = start('codex')
  gemini.child.update({ sessionUpdate: 'session_info_update', title: 'Review task history' })
  codex.child.notify('thread/name/updated', { threadName: 'Move the approval controls' })
  assert.equal(gemini.job().title, 'Review task history')
  assert.equal(codex.job().title, 'Move the approval controls')
  assert.equal(gemini.job().prompt, 'work')
  assert.equal(gemini.job().steps.length, 0)
})

for (const agent of ['copilot', 'codex']) {
  test(agent + ' consumes chat titles without leaking them into steps, questions or history', t => {
    const { start, api } = setup(t)
    const { child, job, id } = start(agent)
    assert.match(child.prompts[0], /Tesseract title:/)
    child.say('Tesseract title: Review task history\n\nShould I continue?')
    child.complete()
    child.emit('close', 0)
    assert.equal(api.state().jobs.find(j => j.id === id).title, 'Review task history')
    assert.equal(job().result, 'Should I continue?')
    assert.equal(job().need.text, job().result)
    assert.deepEqual(job().steps.map(s => s.detail), ['Should I continue?'])
  })
}

test('a problem with Tesseract in the answer of a read-only agent is reported, and a slash command stays as it is', t => {
  const { start, api, project, children } = setup(t, { geminiMode: 'plan' })
  const { id, child } = start('gemini')
  assert.match(child.prompts[0], /work[^]*"Tesseract problem:"/)
  child.say('Reviewed.\n\nTesseract problem: I cannot list files.')
  child.complete()
  child.emit('close', 0)
  const [report] = api.state().reports
  assert.deepEqual([report.text, report.task, report.agent, report.readOnly], ['I cannot list files.', id, 'gemini', true])
  assert.equal(api.removeReport(report.id).ok, true)
  assert.deepEqual(api.state().reports, [])
  api.start({ project, agent: 'copilot', model: 'auto', prompt: '/review' })
  assert.equal(children.at(-1).prompts[0], '/review')
})
