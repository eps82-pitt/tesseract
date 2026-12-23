'use strict'

const { saveContext } = require('../src/engine/savings')
const { askForTitle } = require('../src/engine/titles')
const { askForReports } = require('../src/engine/reports')
const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { EventEmitter, once } = require('node:events')
const { spawn } = require('node:child_process')
const { PassThrough } = require('node:stream')
const { setTimeout: wait } = require('node:timers/promises')
const { createEngine } = require('../src/engine/jobs')
const { createModels } = require('../src/engine/models')
const { command, discover, launch } = require('../src/engine/agents')
const { createJob, finish, now } = require('../src/engine/parse')
const { createStore } = require('../src/engine/store')
const play = require('./fixtures/agent')

function expanded(child) {
  return child.args.at(-1).replace(/"%(MC_ARG_\d+)%"/g, (part, key) => {
    const value = child.options.env[key]
    return path.isAbsolute(value) ? part : value
  })
}

function fixture(t, { onSpawn } = {}) {
  const home = fs.mkdtempSync(path.join(__dirname, 'engine-'))
  const data = path.join(home, 'data')
  const project = path.join(home, 'dev', 'space & folder')
  const other = path.join(home, 'dev', 'other')
  const files = path.join(home, '.claude', 'projects', 'dir')
  const jobsDir = path.join(home, '.claude', 'mission-control', 'jobs')
  for (const dir of [path.join(project, '.git'), other, files, jobsDir, path.join(home, 'npm')]) {
    fs.mkdirSync(dir, { recursive: true })
  }
  const write = (dir, name, text) => fs.writeFileSync(path.join(dir, name), text)
  for (const name of ['claude', 'copilot', 'codex', 'code']) write(home, 'npm/' + name + '.cmd', '')
  write(home, 'copilot.exe', '')
  const children = [], updates = [], notices = [], engines = []
  function spawn(file, args, options) {
    onSpawn?.()
    const child = Object.assign(new EventEmitter(), { file, args, options, pid: 1200 + children.length,
      stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough() })
    child.send = row => child.stdout.write(JSON.stringify(row) + '\n')
    children.push(play(child))
    queueMicrotask(() => child.emit('spawn'))
    return child
  }
  const env = { APPDATA: home, Path: home, CLAUDECODE: '1', claude_code_test: 'x', OTHER: 'ok' }
  const open = () => {
    const engine = createEngine({ data, home, env, windows: true, spawn, pickFolder: async () => other,
      update: update => updates.push(structuredClone(update)), notify: job => notices.push(job.id) })
    engines.push(engine)
    return engine
  }
  t.after(() => {
    for (const engine of engines) engine.close()
    if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  return { ...open(), home, data, jobsDir, files, project, env, write, other, open, children, updates, notices }
}

test('saving usage respects explicit effort, opt-out and saved automatic selection', t => {
  const { api, project, children, open } = fixture(t)
  const start = effort => api.start({ project, agent: 'claude', model: 'opus', effort, prompt: 'Review the project' })
  const first = start('')
  assert.equal(api.job(first.id).effort, 'medium')
  assert.equal(api.state().settings.modelByProject[project].effort, '')
  assert.ok(JSON.parse(children[0].stdin.read()).message.content.includes(saveContext))
  assert.equal(api.job(start('xhigh').id).effort, 'xhigh')
  api.saveSettings({ saveUsage: false })
  assert.equal(api.job(start('').id).effort, 'medium')
  assert.ok(!JSON.parse(children[2].stdin.read()).message.content.includes(saveContext))
  assert.equal(open().api.state().settings.saveUsage, false)
})

test('repeated failures alert once, stay steerable and recover without ending the task', t => {
  const { api, project, children, notices } = fixture(t)
  const { id } = api.start({ project, agent: 'claude', model: 'opus', prompt: 'Review' })
  const read = (n, ok) => {
    children[0].send({ type: 'assistant', message: { content: [
      { type: 'tool_use', id: String(n), name: 'Read', input: { file_path: n + '.js' } }] } })
    children[0].send({ type: 'user', message: { content: [
      { type: 'tool_result', tool_use_id: String(n), is_error: !ok, content: ok ? 'Found' : 'file does not exist' }] } })
  }
  for (let i = 0; i < 7; ++i) read(i, false)
  assert.equal(api.job(id).stuck.count, 7)
  assert.equal(api.job(id).status, 'running')
  assert.equal(api.job(id).need, null)
  assert.deepEqual(notices, [id])
  read(8, true)
  assert.equal(api.job(id).stuck, undefined)
  for (let i = 9; i < 14; ++i) read(i, false)
  assert.equal(api.job(id).stuck.count, 5)
  assert.deepEqual(notices, [id])
  children[0].emit('close', 1)
  assert.equal(api.job(id).stuck, undefined)
})

test('search finds live and archived conversation turns after step eviction, excluding tool output', async t => {
  const { api, project, children, open } = fixture(t)
  const { id } = api.start({ project, agent: 'codex', model: 'default', prompt: 'First' })
  const child = children[0]
  const tools = n => {
    for (let i = 0; i < n; i++) child.notify('item/completed', {item:{
      id: 't' + i, type:'commandExecution', command:'tool-only-word', status:'completed', exitCode:0 }})
  }
  tools(55)
  child.say('Previous answer')
  assert.equal((await api.reply({ id, text: 'Follow-up phrase' })).ok, true)
  assert.deepEqual((await api.searchJobs('follow-UP')).ids, [id])
  tools(510)
  child.say('Final answer')
  child.complete()
  child.emit('close', 0)
  const next = open().api
  assert.equal(next.state().jobs[0].messages, undefined)
  assert.deepEqual(next.job(id).messages.map(m => m.text), ['Previous answer', 'Follow-up phrase', 'Final answer'])
  assert.deepEqual((await next.searchJobs('Previous answer')).ids, [id])
  assert.deepEqual((await next.searchJobs('follow-up phrase')).ids, [id])
  assert.deepEqual((await next.searchJobs('tool-only-word')).ids, [])
})

test('known projects only, strict settings, job ID checks and no shell injection', async t => {
  const { api, project, other, env, children, home } = fixture(t)
  assert.deepEqual(api.state().projects, [{ name: path.basename(project), path: project, isGit: true }])
  assert.equal(discover(env, true).find(a => a.id === 'copilot').file, path.join(env.APPDATA, 'npm/copilot.cmd'))
  assert.equal(api.state().agents.find(a => a.id === 'gemini').note, 'Not set up yet')
  const defaults = api.state().settings
  const settings = api.saveSettings({ claudeMode: 'bypassPermissions', theme: 'light', notify: 1,
    textSize: 'x', defaultAgent: 'toString', unknown: true })
  assert.deepEqual(settings, { ...defaults, theme: 'light', textSize: 'normal', notify: true, defaultAgent: 'claude',
    claudeMode: 'auto', maxRunning: 3, projectsFolder: path.join(home, 'dev'), modelByProject: {} })
  const valid = { agent: 'claude', model: 'opus', project, prompt: 'hello' }
  for (const bad of [null, { project: other }, { prompt: '\n' }, { prompt: {} }, { agent: 'constructor' },
    { agent: 'gemini' }, { agent: 'claude & exit' }, { model: undefined }, { model: 'auto' },
    { model: 'opus&exit' }, { effort: ['low'] }, { effort: 'high | exit' }, { effort: 'unknown' }]) {
    assert.equal(api.start(bad && { ...valid, ...bad }).ok, false)
  }
  assert.equal(api.reply({ id: 'nope', text: 'x' }).ok, false)
  assert.equal(api.remove('../test').ok, false)
  assert.equal((await api.stop(1200)).ok, false)
  assert.deepEqual(api.changes(other).files, [])
  assert.equal(api.diff(other, 'a').text, '')
  assert.equal((await api.openIn(other, 'vscode')).ok, false)
  assert.equal((await api.openIn(project, 'shell')).ok, false)
  assert.equal(children.length, 0)
  assert.throws(() => command('claude', 'auto', 'abc & whoami'))
  assert.throws(() => command('codex', 'auto', '-x'))
  assert.throws(() => command('claude', 'manual'))
  assert.deepEqual(await api.addProject(), { ok: true, path: other })
  assert.equal(api.removeProject(other).ok, true)
  assert.ok(fs.existsSync(other))
})

test('picker remembers valid choices per project and reports the Claude version without changing replies', async t => {
  const { api, project, other, children, open } = fixture(t)
  const agents = api.state().agents
  const claude = agents.find(a => a.id === 'claude')
  assert.deepEqual(claude.models.map(m => m.id), ['opus', 'sonnet', 'haiku'])
  assert.deepEqual(claude.models[0].efforts, ['low', 'medium', 'high', 'xhigh', 'max'])
  assert.deepEqual(agents.find(a => a.id === 'gemini').models, [])
  const auto = agents.find(a => a.id === 'copilot').models
  assert.deepEqual(auto.map(m => m.id), ['auto'])
  const choice = { agent: 'claude', model: 'sonnet', effort: 'xhigh' }
  const { id } = api.start({ project, ...choice, prompt: 'go' })
  assert.match(expanded(children[0]), /--model sonnet --effort xhigh --allowedTools Bash\(node --test:\*\),.* --disallowedTools Agent,Task,AskUserQuestion"/)
  children[0].send({ type: 'system', subtype: 'init', session_id: 'abc', model: 'claude-sonnet-6-1' })
  children[0].send({ type: 'rate_limit_event', rate_limit_info: { unifiedWindows: {
    five_hour: { utilization: 0.21, resetsAt: Math.floor(Date.now() / 1000) + 5000 }
  } } })
  assert.equal(api.state().usage.limits.claude.windows[0].usedPercent, 21)
  children[0].emit('close', 0)
  assert.equal(api.job(id).model, 'sonnet')
  assert.equal(api.job(id).effort, 'xhigh')
  assert.deepEqual(api.state().settings.modelByProject, { [project]: choice })
  api.saveSettings({ modelByProject: { [project]: { ...choice, model: 'wrong' }, [other]: choice } })
  const restart = open().api
  assert.deepEqual(restart.state().settings.modelByProject, { [project]: choice })
  assert.equal(restart.state().agents[0].models[1].name, 'Sonnet 6.1')
  await restart.addProject()
  const next = { agent: 'copilot', model: 'auto', effort: '' }
  restart.saveSettings({ modelByProject: { [other]: next, [project]: next } })
  assert.equal(restart.reply({ id, text: 'go again' }).ok, true)
  assert.match(expanded(children[1]), /--model sonnet --effort xhigh --resume abc --allowedTools .* --disallowedTools Agent,Task,AskUserQuestion"/)
  assert.deepEqual(restart.state().settings.modelByProject[project], next)
  restart.removeProject(other)
  assert.deepEqual(restart.state().settings.modelByProject, { [project]: next })
})

test('Codex cache order, safe choices, reload, queued revalidation and resume flags', t => {
  const { home, api, project, children, write } = fixture(t)
  const models = () => api.state().agents.find(a => a.id === 'codex').models
  assert.deepEqual(models(), [{ id: 'default', name: 'Default', note: '', efforts: [] }])
  const dir = path.join(home, '.codex')
  fs.mkdirSync(dir)
  const item = { slug: 'gpt-5.4', visibility: 'list', display_name: 'GPT 5.4', description: 'Example',
    supported_reasoning_levels: [{ effort: 'high' }, { effort: 'xhigh' }, { effort: '%PATH%' }, null] }
  const save = entries => write(dir, 'models_cache.json', JSON.stringify({ models: entries }))
  save([null, item, { ...item, visibility: 'hide', slug: 'hidden' }, { ...item, slug: 'a&exit' },
    { ...item, slug: '--option' }, { slug: 'gpt-5', visibility: 'list' },
    { slug: 'gpt-5.10-sol', visibility: 'list' }, { slug: 'gpt-5.9-sol', visibility: 'list' }])
  assert.deepEqual(models(), [
    { id: 'gpt-5.4', name: 'GPT 5.4', note: 'Example', efforts: ['high', 'xhigh'] },
    { id: 'gpt-5.10-sol', name: '5.10 Sol', note: '', efforts: [] }
  ])
  const input = { project, agent: 'codex', prompt: 'go', model: 'gpt-5.4', effort: 'high' }
  for (const bad of [{ model: 'hidden' }, { model: 'default' }, { model: 'a&exit' }, { effort: '%PATH%' },
    { model: 'gpt-5' }, { effort: 'low' }, { agent: 'copilot', model: 'auto' }]) {
    assert.equal(api.start({ ...input, ...bad }).ok, false)
  }
  assert.equal(children.length, 0)
  api.saveSettings({ maxRunning: 1 })
  const { id } = api.start(input)
  assert.equal(children[0].params('thread/start').model, 'gpt-5.4')
  assert.equal(children[0].params('turn/start').effort, 'high')
  const queued = api.start(input)
  save([{ slug: 'different', visibility: 'list' }])
  children[0].emit('close', 0)
  assert.equal(api.job(queued.id).status, 'failed')
  // A reply keeps the model its task ran with, also when another account does not list it.
  assert.equal(children.length, 1)
  assert.equal(api.reply({ id, text: 'again' }).ok, true)
  assert.equal(children[1].params('thread/resume').threadId, 'thread')
  assert.equal(children[1].params('thread/resume').model, 'gpt-5.4')
  assert.equal(children[1].params('turn/start').effort, 'high')
})

test('prompt only on stdin, constrained environment, same-job resume, throttling and usage', async t => {
  const { api, project, children, updates, notices } = fixture(t)
  const prompt = 'one & echo %PATH% | ^ " 🚀\nline two' + 'p'.repeat(500)
  const { id } = api.start({ project, agent: 'claude', model: 'opus', prompt })
  const child = children[0]
  assert.match(child.file, /cmd.exe$/)
  assert.match(expanded(child), /Bash\(npm test:\*\).*PowerShell\(rtk npm test:\*\)/)
  assert.equal(expanded(child).replace(/ --allowedTools .*(?= --dis)/, ''), '""%MC_LAUNCHER%" -p --output-format stream-json --input-format stream-json --permission-prompt-tool stdio --verbose --permission-mode auto --model opus --effort medium --disallowedTools Agent,Task,AskUserQuestion"')
  assert.equal(JSON.parse(child.stdin.read()).message.content, prompt + saveContext + askForTitle + askForReports)
  assert.equal(child.options.cwd, project)
  assert.equal(child.options.env.MISSION_CONTROL_JOB, id)
  assert.equal(child.options.env.OTHER, 'ok')
  assert.equal(child.options.env.claude_code_test, undefined)
  assert.equal(child.options.env.CLAUDECODE, undefined)
  assert.equal(api.remove(id).ok, false)
  child.send({ type: 'system', session_id: 'abc-123' })
  for (let i = 0; i < 50; i++) child.send({ type: 'assistant', message: { content: [{ type: 'text', text: 'hi' }] } })
  child.send({ type: 'result', result: 'r'.repeat(400) + '\n\nReady?', usage: { input_tokens: 10, output_tokens: 20 } })
  assert.equal(api.state().jobs[0].prompt, prompt)
  child.emit('close', 0)
  await wait(235)
  assert.equal(updates.length, 1)
  assert.deepEqual(updates[0].job.steps, [])
  assert.equal(updates[0].job.prompt.length, 300)
  assert.equal(updates[0].job.result.length, 300)
  assert.equal(api.job(id).prompt, prompt)
  assert.ok(!('sessionId' in api.job(id)))
  assert.equal(api.job(id).steps.length, 50)
  assert.equal(updates[0].job.status, 'needs-you')
  assert.equal(updates[0].job.canReply, true)
  assert.deepEqual(notices, [id])
  api.saveSettings({ notify: false, claudeMode: 'plan' })
  assert.equal(api.reply({ id, text: prompt }).ok, true)
  assert.equal(api.state().jobs[0].steps.length, 51)
  assert.match(expanded(children[1]), /plan --model opus --effort medium --resume abc-123 --disallowedTools Agent,Task,AskUserQuestion"$/)
  assert.equal(JSON.parse(children[1].stdin.read()).message.content, prompt)
  children[1].send({ type: 'result', result: 'OK', usage: { input_tokens: 3, output_tokens: 2 } })
  children[1].emit('close', 0)
  assert.equal(api.state().jobs.length, 1)
  assert.equal(api.state().jobs[0].result, 'OK')
  assert.deepEqual(api.state().usage.today.claude, { jobs: 1, tokens: 35 })
  assert.deepEqual(notices, [id])
  assert.equal(api.remove(id).ok, true)
  assert.equal(api.state().jobs.length, 0)
})

test('Codex resume, recovery after restart, stop only the chosen Windows process tree', async t => {
  const { api, project, children, open } = fixture(t)
  const { id } = api.start({ project, agent: 'codex', model: 'default', prompt: 'test' })
  assert.match(expanded(children[0]), /app-server -c agents.enabled=false"/)
  assert.deepEqual(children[0].params('thread/start'), { cwd: project, sandbox: 'workspace-write', approvalPolicy: 'on-request' })
  const restarted = open().api
  assert.equal(restarted.state().jobs[0].status, 'stopped')
  assert.equal(restarted.reply({ id, text: 'more' }).ok, true)
  assert.deepEqual(children[1].params('thread/resume'), { threadId: 'thread', excludeTurns: true, cwd: project, sandbox: 'workspace-write', approvalPolicy: 'on-request' })
  const other = restarted.start({ project, agent: 'copilot', model: 'auto', prompt: 'work' })
  assert.match(expanded(children[2]), /--model auto"$/)
  const result = restarted.stop(id)
  assert.match(children[3].file, /taskkill.exe$/)
  assert.deepEqual(children[3].args, ['/PID', '1201', '/T', '/F'])
  children[3].emit('close', 0)
  children[1].emit('close', 1)
  assert.equal((await result).ok, true)
  assert.equal(restarted.state().jobs.find(j => j.id === id).status, 'stopped')
  assert.equal(restarted.state().jobs.find(j => j.id === other.id).status, 'running')
  children[2].emit('error', Error('Could not start'))
  assert.equal(restarted.state().jobs.find(j => j.id === other.id).status, 'failed')
})

test('handoffs preserve parenting, recover stale jobs and stay removed without modifying originals', async t => {
  const { api, watcher, project, jobsDir, write, open } = fixture(t)
  const data = { id: 'helper-1', helper: 'copilot', title: 'Check', folder: project, status: 'running',
    started: now(), parent: 'main-job' }
  write(jobsDir, 'helper-1.json', JSON.stringify(data))
  await watcher.scan()
  const job = api.state().jobs[0]
  assert.equal(job.parentId, 'main-job')
  assert.equal(job.canReply, false)
  assert.equal(job.status, 'running')
  await watcher.scan(Date.now() + 7201000)
  assert.equal(api.state().jobs[0].result, 'Stopped without finishing')
  assert.equal(api.state().jobs[0].status, 'failed')
  write(jobsDir, 'helper-1.json', JSON.stringify({ ...data, status: 'done', result: 'ok', ended: now() }))
  await watcher.scan()
  assert.equal(api.state().jobs[0].result, 'ok')
  api.remove(data.id)
  const reboot = open()
  await reboot.watcher.scan()
  assert.equal(reboot.api.state().jobs.length, 0)
  assert.ok(fs.existsSync(path.join(jobsDir, 'helper-1.json')))
})

test('terminal reads the tail only, skips app and old sessions, ignores unknown records', async t => {
  const { api, watcher, project, files, children, write } = fixture(t)
  api.start({ project, agent: 'claude', model: 'opus', prompt: 'hello' })
  children[0].send({ type: 'system', session_id: 'app-session' })
  const row = { type: 'user', cwd: project, timestamp: now(), message: { content: 'Recent request' } }
  const billing = { id: 'same-message', usage: { input_tokens: 18, output_tokens: 5 } }
  const text = [JSON.stringify({ ...row, message: { content: 'Old prompt' } }), 'x'.repeat(540000),
    'noise', '{}', JSON.stringify(row), JSON.stringify({ type: 'assistant', message: { ...billing, content: [] } }),
    JSON.stringify({ type: 'assistant', cwd: project,
      message: { ...billing, content: [{ type: 'text', text: 'Which file?' }], stop_reason: 'end_turn' } })].join('\n')
  for (const name of ['app-session', 'plain', 'old']) write(files, name + '.jsonl', text)
  fs.utimesSync(path.join(files, 'old.jsonl'), new Date(0), new Date(0))
  await watcher.scan()
  assert.equal(api.state().jobs.length, 2)
  const job = api.state().jobs.find(j => j.source === 'terminal')
  assert.equal(job.title, 'Recent request')
  assert.equal(job.need.kind, 'question')
  assert.deepEqual(job.steps, [])
  assert.equal(api.job(job.id).steps[0].detail, 'Which file?')
  assert.deepEqual(job.usage, { input: 18, output: 5, costUsd: null })
  assert.equal(job.canReply, false)
  assert.equal(api.reply({ id: job.id, text: 'no' }).ok, false)
})

test('attachments survive queued starts and replies, with paths outside the cmd command line', t => {
  const { api, project, data, children } = fixture(t)
  const image = api.attach({ name: 'photo & %x%.PNG', data: new Uint8Array([1, 2]) }).file
  const note = api.attach({ name: 'summary.txt', data: Buffer.from('hello') }).file
  assert.equal(image.image, true)
  assert.equal(note.image, false)
  const dir = path.join(data, 'attachments')
  const fresh = () => [image, note].map(({ name }) => api.attach({ name, data: Buffer.from('ok') }).file.id)
  const photoPath = path.join(dir, image.id + '.PNG')
  const files = [image.id, note.id]
  const task = { agent: 'codex', model: 'default', project, prompt: 'read these', files }
  for (const bad of [null, 'string', [photoPath], ['../file'], Array(11).fill(note.id)]) {
    assert.equal(api.start({ ...task, files: bad }).ok, false)
  }
  assert.equal(children.length, 0)
  api.saveSettings({ maxRunning: 1 })
  const first = api.start({ ...task, agent: 'claude', model: 'sonnet', files: fresh() })
  const { id } = api.start(task)
  assert.match(expanded(children[0]), /--add-dir "%MC_ARG_\d+%"/)
  assert.ok(Object.values(children[0].options.env).includes(path.join(dir, first.id)))
  children[0].emit('close', 0)
  const folder = path.join(dir, id)
  const notePath = path.join(folder, note.id + '.txt')
  const suffix = '\n\nAttached files:\n' + image.name + ': ' + path.join(folder, image.id + '.PNG') + '\nsummary.txt: ' + notePath
  assert.deepEqual(children[1].prompts, [task.prompt + saveContext + askForTitle + askForReports + suffix])
  assert.deepEqual(children[1].params('turn/start').input[1], { type: 'localImage', path: path.join(folder, image.id + '.PNG') })
  children[1].complete()
  children[1].emit('close', 0)
  api.start({ ...task, agent: 'copilot', model: 'auto', files: fresh() })
  assert.match(expanded(children[2]), /--add-dir "%MC_ARG_\d+%"/)
  assert.deepEqual(children[2].params('session/prompt').prompt[1], { type: 'image', mimeType: 'image/png', data: Buffer.from('ok').toString('base64') })
  assert.equal(api.reply({ id, text: 'again', files: ['unknown'] }).ok, false)
  assert.equal(api.reply({ id, text: 'again', files }).ok, false)
  const next = fresh()
  assert.equal(api.reply({ id, text: 'again', files: next }).ok, true)
  children[2].emit('close', 0)
  const replyPath = children[3].params('turn/start').input[1].path
  assert.ok(replyPath.endsWith(next[0] + '.PNG'))
  assert.notEqual(path.dirname(replyPath), folder)
  assert.equal(children[3].prompts[0], 'again\n\nAttached files:\n' + image.name + ': ' + replyPath +
    '\nsummary.txt: ' + path.join(path.dirname(replyPath), next[1] + '.txt'))
  for (const child of children) {
    assert.ok(!expanded(child).includes(dir))
    assert.ok(!expanded(child).includes(image.name))
  }
})

test('attachments can be sent again when the agent could not be started', t => {
  let broken = true
  const { api, project, children } = fixture(t, { onSpawn() { if (broken) throw Error('Blocked') } })
  const file = api.attach({ name: 'note.txt', data: Buffer.from('hello') }).file.id
  const task = { agent: 'codex', model: 'default', project, prompt: 'read this', files: [file] }
  assert.equal(api.start(task).ok, false)
  broken = false
  assert.ok(api.start(task).id)
  assert.match(children.at(-1).prompts[0], /note\.txt: /)
})

test('failed app and handoff jobs use the limit message in full records and row previews', async t => {
  const { api, project, jobsDir, children, write, watcher } = fixture(t)
  const message = "You've hit your usage limit. Upgrade your plan or try again at 5:12 PM."
  const row = { type: 'turn.failed', error: { message } }
  const { id } = api.start({ project, agent: 'codex', model: 'default', prompt: 'go' })
  children[0].say('stray')
  children[0].complete({ error: message })
  children[0].emit('close', 1)
  for (const [key, log] of [['json', JSON.stringify(row)], ['plain', message]]) {
    write(jobsDir, key + '.json', JSON.stringify({ id: key, helper: 'codex', folder: project, title: 'p',
      started: now(), status: 'failed', result: 'last stray line' }))
    write(jobsDir, key + '.log', 'setup\n' + log + '\nlast stray line')
  }
  await watcher.scan()
  const expected = 'Codex reached its usage limit. It resets at 5:12 PM.'
  for (const key of [id, 'json', 'plain']) {
    const summary = api.state().jobs.find(job => job.id === key)
    assert.equal(summary.status, key === id ? 'needs-you' : 'failed')
    if (key === id) assert.equal(summary.need.kind, 'limit')
    assert.equal(summary.now, expected)
    assert.equal(summary.result, expected)
    assert.equal(api.job(key).result, expected)
  }
})

test('only latest 300 finished jobs retained', t => {
  const { data } = fixture(t)
  const store = createStore(data)
  for (let i = 0; i < 302; i++) {
    const job = createJob('job-' + i, 'app', 'claude', 'p', 'msg')
    finish(job, 'done', new Date(i).toISOString())
    store.jobs.set(job.id, job)
  }
  assert.equal(store.prune(), 2)
  assert.equal(store.jobs.size, 300)
  assert.ok(!store.jobs.has('job-1'))
})

test('300 stored jobs load as summaries and details are read only on demand', t => {
  const { data, open } = fixture(t)
  const store = createStore(data)
  for (let i = 0; i < 300; i++) {
    const job = createJob('job-' + i, ['app', 'terminal', 'handoff'][i % 3], 'claude', 'p', 'p'.repeat(601))
    job.result = 'r'.repeat(602)
    job.steps = Array.from({ length: i ? 3 : 601 }, (_, j) => ({ id: String(j + 1), detail: 'details' }))
    finish(job, 'done', now())
    store.save(job)
  }
  const { api } = open()
  const { jobs } = api.state()
  assert.equal(jobs.length, 300)
  assert.ok(jobs.every(j => !j.steps.length && j.prompt.length === 300 && j.result.length === 300))
  const full = api.job('job-0')
  assert.equal(full.prompt.length, 601)
  assert.equal(full.result.length, 602)
  assert.equal(full.steps.length, 500)
  assert.equal(full.steps[50].id, '152')
  assert.equal(api.job('../settings'), null)
  assert.equal(api.job({}), null)
  full.result = 'updated on disk'
  store.save(full)
  assert.equal(api.job(full.id).result, full.result)
  assert.ok(api.state().jobs.every(j => !j.steps.length))
})

test('handoff logs stream bounded steps, refresh independently and keep full answers on disk', async t => {
  const { api, watcher, jobsDir, project, write } = fixture(t)
  const job = { id: 'helper', helper: 'copilot', folder: project, title: 'p'.repeat(450),
    started: now(), status: 'running' }
  write(jobsDir, 'helper.json', JSON.stringify(job))
  const log = Array.from({ length: 600 }, (_, i) => i + ' ' + '🚦'.repeat(50)).join('\r\n')
  write(jobsDir, 'helper.log', log)
  await watcher.scan()
  assert.deepEqual(api.state().jobs[0].steps, [])
  const steps = api.job(job.id).steps
  const live = api.state().jobs[0].steps
  assert.equal(live.length, 500)
  assert.ok(live.every(s => !('detail' in s)))
  assert.equal(steps.length, 500)
  assert.match(steps[49].detail, /^49 /)
  assert.match(steps[50].detail, /^150 /)
  assert.ok(steps.every(s => !s.detail.includes('\ufffd')))
  write(jobsDir, 'helper.log', log + '\nextra')
  await watcher.scan()
  assert.equal(api.job(job.id).steps.at(-1).detail, 'extra')
  write(jobsDir, 'helper.json', JSON.stringify({ ...job, status: 'done', result: 'r'.repeat(800) }))
  await watcher.scan()
  const summary = api.state().jobs[0]
  assert.deepEqual(summary.steps, [])
  assert.equal(summary.result.length, 300)
  assert.equal(summary.prompt.length, 300)
  assert.equal(api.job(job.id).result.length, 800)
  assert.equal(api.job(job.id).steps.length, 500)
})

test('only app jobs take slots, and changes to maxRunning drain the queue in order', async t => {
  const { api, watcher, project, files, jobsDir, write, children, running } = fixture(t)
  for (const maxRunning of [0, 1.5, '2', 9, true]) assert.equal(api.saveSettings({ maxRunning }).maxRunning, 3)
  api.saveSettings({ maxRunning: 1 })
  write(files, 'external.jsonl', JSON.stringify({ type: 'user', cwd: project, message: { content: 'hello' } }))
  write(jobsDir, 'helper.json', JSON.stringify({ id: 'helper', helper: 'claude', folder: project,
    title: 'hello', started: now(), status: 'running' }))
  await watcher.scan()
  assert.equal(api.state().jobs.filter(j => j.status === 'running').length, 2)
  const start = prompt => api.start({ agent: 'claude', model: 'haiku', project, prompt }).id
  const ids = ['one', 'two'.repeat(150), 'three', 'four', 'five'].map(start)
  assert.equal(running(), 1)
  assert.equal(children.length, 1)
  assert.equal(api.job(ids[1]).now, 'Waiting for a free slot')
  assert.equal(api.state().jobs.find(j => j.id === ids[1]).prompt.length, 300)
  assert.equal(api.remove(ids[1]).ok, false)
  assert.equal((await api.stop(ids[2])).ok, true)
  assert.equal(api.job(ids[2]).status, 'stopped')
  assert.equal(children.length, 1)
  api.saveSettings({ maxRunning: 2 })
  assert.equal(JSON.parse(children[1].stdin.read()).message.content, 'two'.repeat(150) + saveContext + askForTitle + askForReports)
  api.saveSettings({ maxRunning: 1 })
  children[0].emit('close', 0)
  assert.equal(children.length, 2)
  children[1].emit('error', Error('Failed'))
  assert.equal(JSON.parse(children[2].stdin.read()).message.content, 'four' + saveContext + askForTitle + askForReports)
  api.saveSettings({ maxRunning: 8 })
  assert.equal(JSON.parse(children[3].stdin.read()).message.content, 'five' + saveContext + askForTitle + askForReports)
})

test('queued replies restore history and sandbox, queued jobs restart stopped', t => {
  const { api, project, children, open } = fixture(t)
  api.saveSettings({ maxRunning: 1 })
  const start = () => api.start({ agent: 'codex', model: 'default', project, prompt: 'go' }).id
  const id = start()
  children[0].say('answer')
  children[0].complete()
  children[0].emit('close', 0)
  start()
  assert.equal(api.reply({ id, text: 'next' }).ok, true)
  assert.equal(api.job(id).status, 'queued')
  assert.deepEqual(api.state().jobs.find(j => j.id === id).steps, [])
  assert.equal(api.reply({ id, text: 'duplicate' }).ok, false)
  const queued = start()
  children[1].emit('close', 0)
  assert.deepEqual(children[2].prompts, ['next'])
  assert.equal(children[2].params('thread/resume').sandbox, 'workspace-write')
  assert.deepEqual(api.job(id).steps.map(s => s.detail), ['answer', 'next'])
  assert.equal(api.job(queued).status, 'queued')
  const restart = open()
  assert.equal(restart.api.state().settings.maxRunning, 1)
  assert.equal(restart.api.job(queued).status, 'stopped')
  assert.equal(restart.api.job(id).status, 'stopped')
  assert.equal(restart.running(), 0)
  assert.equal(children.length, 3)
})

test('stopAll cancels queued work before closing active children can free a slot', async t => {
  const { api, project, children, stopAll } = fixture(t)
  const ids = Array.from({ length: 5 }, () => api.start({ project, agent: 'claude', model: 'sonnet', prompt: 'go' }).id)
  assert.equal(children.length, 3)
  const stopped = stopAll()
  for (const child of children.slice(3)) child.emit('close', 0)
  for (const child of children.slice(0, 3)) child.emit('close', 1)
  assert.equal(await stopped, true)
  assert.equal(children.length, 6)
  assert.ok(ids.every(id => api.job(id).status === 'stopped'))
})

test('cmd shim passes folders with special characters to Codex exactly',
  { skip: process.platform !== 'win32' }, async t => {
    const { home, project, write } = fixture(t)
    fs.mkdirSync(path.join(home, '.codex'))
    write(home, '.codex/models_cache.json', JSON.stringify({ models: [
      { slug: 'gpt-5.4', visibility: 'list', supported_reasoning_levels: [{ effort: 'high' }] }
    ] }))
    write(project, 'codex.cmd', '@echo off\r\n@"%MC_NODE%" -e "console.log(JSON.stringify(process.argv.slice(1)))" -- %*\r\n')
    const folder = 'C:\\100% ! ^ %PATH% & (notes)'
    const args = command('codex', { folders: [folder] }, 'session-id', { agent: 'codex', model: 'gpt-5.4', effort: 'high' },
      createModels(home, new Map(), () => {}))
    const child = launch(spawn, path.join(project, 'codex.cmd'), args, project,
      { ...process.env, MC_NODE: process.execPath }, true)
    let output = ''
    child.stdout.on('data', chunk => { output += chunk })
    child.stdin.end()
    const [code] = await once(child, 'close')
    assert.equal(code, 0)
    assert.deepEqual(JSON.parse(output), ['app-server', '-c',
      "sandbox_workspace_write.writable_roots=['''C:/100% ! ^ %PATH% & (notes)''']"])
  })
