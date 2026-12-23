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
const { execFile, execFileSync } = require('node:child_process')
const { createEngine } = require('../src/engine/jobs')
const { createJob, finish, now } = require('../src/engine/parse')
const { createStore } = require('../src/engine/store')
const { findCli } = require('../src/engine/agents')
const { createLimits } = require('../src/engine/limits')

const play = require('./fixtures/agent')

const choice = { agent: 'claude', model: 'opus', effort: 'low' }
const codex = { agent: 'codex', model: 'default', effort: '' }
const iso = ms => new Date(ms).toISOString()

function setup(t, extra = {}) {
  const home = fs.mkdtempSync(path.join(__dirname, 'settings-'))
  const data = path.join(home, 'data')
  const project = path.join(home, 'project')
  fs.mkdirSync(project)
  const children = [], notices = [], engines = [], terminals = [], opened = [], logins = []
  const env = { Path: home, LOCALAPPDATA: home, APPDATA: home, CODEX_HOME: 'inherited', OMNIROUTE_API_KEY: 'inherited' }
  for (const tool of ['claude.cmd', 'codex.cmd', 'agy.exe', 'copilot.cmd', 'npm.cmd', 'gh.exe', 'winget.exe',
    'omniroute.cmd', 'pwsh.exe', 'cursor.cmd']) fs.writeFileSync(path.join(home, tool), '')
  function spawn(file, args, options) {
    const child = Object.assign(new EventEmitter(), { file, args, options, pid: 3456,
      stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(), kill() {} })
    child.send = row => child.stdout.write(JSON.stringify(row) + '\n')
    child.end = (code = 0) => child.emit('close', code)
    children.push(extra.silent > children.length ? child : play(child))
    queueMicrotask(() => {
      child.emit('spawn')
      if (options.env.MISSION_CONTROL_JOB && options.env.MISSION_CONTROL_JOB !== 'usage') return
      const line = args.join(' ')
      if (line === 'models') child.stdout.write('gemini-test-high\tGemini Test (High)\ngemini-test-low\tGemini Test (Low)')
      else if (line === 'usage --json') child.send({ command: { data: { groups: [{ buckets: [
        { window: '5h', remaining_fraction: 0.37, reset_time: iso(Date.now() + 3600000) }
      ] }] } } })
      else if (line.includes('auth status --json')) child.send({ loggedIn: true, email: 'a@example.org', token: 'fake-private' })
      else if (line.includes('--version')) child.stdout.write('1.0.0')
      else if (line.includes('view')) child.stdout.write('1.1.0')
      else if (line.includes('show')) child.stdout.write('Version: 1.2.0')
      child.end()
    })
    return child
  }
  const pty = { spawn(file, args, options) {
    const terminal = { file, args, options, onData() {}, onExit(fn) { this.exit = fn }, kill() {},
      write(text) { this.text = text } }
    terminals.push(terminal)
    return terminal
  } }
  const open = () => {
    if (extra.useGit) env.Path = home + ';' + process.env.Path
    const engine = createEngine({ data, home, env, windows: true, spawn, pty, execFile, windowOpen: () => false,
      pickFolder: async () => project, notify: job => notices.push(job), loginItem: on => logins.push(on),
      openFolder: async folder => { opened.push(folder) }, ...extra })
    engines.push(engine)
    return engine
  }
  t.after(() => {
    for (const engine of engines) engine.close()
    if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  const engine = open()
  const task = (options = {}) => engine.api.start({ project, prompt: 'Task title', ...choice, ...options })
  return { ...engine, project, home, data, env, children, open, notices, terminals, task, opened, logins }
}

test('bridge arity, validated defaults, shortcuts, startup and filtered JSON round trip', async t => {
  let exported, imported
  const { api, home, project, open, logins } = setup(t, { packaged: true,
    saveExport(text) { exported = JSON.parse(text); return true }, readImport: () => imported })
  await api.addProject()
  for (const [name, argc] of Object.entries({ accounts: 0, accountAction: 1, freeModels: 1, projectSettings: 1,
    limitChoice: 1, worktree: 1, clearHistory: 0, searchJobs: 1, exportSettings: 1, importSettings: 0, versions: 0, restartToUpdate: 0, answerPermission: 1, pickFolder: 0, refreshModels: 0, removeReport: 1 })) {
    assert.equal(api[name].length, argc, name)
    if (argc) assert.equal((await api[name](null)).ok, false)
  }
  const initial = api.state().settings
  assert.deepEqual(api.saveSettings({ instructions: 'x'.repeat(4001), enabledAgents: [], historySize: 7, maxRunning: 12,
    shell: home, editor: home, terminalFontSize: 25, accent: 'unknown', onLimit: 'switch', codexMode: 'full',
    warnAt: 96, quietHours: { from: '24:00' }, defaultChoice: { ...choice, model: '--bad' } }), initial)
  const changed = api.saveSettings({ instructions: 'x'.repeat(4000), theme: 'system', density: 'compact',
    accent: 'teal', startHidden: true, openAtLogin: true, closeAction: 'tray', terminalFontSize: 24,
    shell: 'pwsh', editor: 'cursor', shortcuts: { file: 'ctrl+shift+p' } })
  assert.deepEqual(logins, [true])
  assert.equal(changed.shortcuts.file, 'Ctrl+Shift+P')
  for (const file of ['Ctrl+S', 'Ctrl+V', 'Alt+F4', 'Win+R', 'K', 'Ctrl+Alt+Delete']) {
    assert.deepEqual(api.saveSettings({ shortcuts: { file } }), changed)
  }
  assert.equal(api.saveSettings({ shortcuts: { file: null } }).shortcuts.file, 'Ctrl+P')
  assert.deepEqual(open().api.state().settings, api.state().settings)
  assert.equal(api.projectSettings({ project: home, values: {} }).ok, false)
  api.projectSettings({ project, values: { runCommand: 'npm test', instructions: 'project', secret: 'bad' } })
  assert.equal((await api.exportSettings({})).ok, true)
  assert.equal(JSON.stringify(exported).includes(home), false)
  await api.exportSettings({ includeProjects: true })
  assert.equal(exported.projects[project].runCommand, 'npm test')
  imported = JSON.stringify({ theme: 'light', apiKey: 'bad', accounts: ['bad'], shortcuts: { arbitrary: 'bad' },
    projects: { [home]: { instructions: 'bad' }, [project]: { key: 'bad', branchPerTask: true } },
    handoffs: { first: 'copilot', extra: 'bad' }, notifications: { sound: false, key: 'bad' }, warnAt: 'off' })
  const result = await api.importSettings()
  assert.equal(result.settings.theme, 'light')
  assert.equal(result.settings.warnAt, 'off')
  assert.equal(JSON.stringify(result.settings).includes('bad'), false)
  assert.equal(result.settings.projects[project].branchPerTask, true)
  assert.equal(result.settings.projects[home], undefined)
  const all = { claudeMode: 'everything', codexMode: 'everything', geminiMode: 'everything', copilotEdits: 'everything' }
  const mine = { claudeMode: 'acceptEdits', codexMode: 'read-only', geminiMode: 'plan', copilotEdits: false }
  const kept = ({ settings: s }) => Object.fromEntries(Object.keys(all).map(key => [key, s[key]]))
  api.saveSettings(mine)
  imported = JSON.stringify({ ...all, projects: { [project]: { allowEverything: true, folders: [home], allowedCommands: [{ agent: 'codex', command: 'x' }] } } })
  const safe = await api.importSettings()
  assert.deepEqual(kept(safe), mine)
  assert.equal(safe.settings.projects[project].allowEverything, undefined)
  assert.equal(safe.settings.projects[project].folders, undefined)
  api.saveSettings({ claudeMode: 'everything' })
  assert.equal(kept(await api.importSettings()).claudeMode, 'everything')
  imported = '[1]'
  assert.equal((await api.importSettings()).ok, false)
})

test('profiles stay with replies, account removal waits for logout, commands use installed tools only', async t => {
  const { api, data, project, task, children, terminals } = setup(t, { appVersion: '2.0.0' })
  await api.addProject()
  // Leaves out the questions about the account's models.
  const work = n => children.filter(c => c.options.env.MISSION_CONTROL_JOB !== 'usage')[n]
  const action = (action, profile) => api.accountAction({ agent: 'claude', action, profile, name: 'Work' })
  const { id: profile } = action('add').profile
  const folder = path.join(data, 'accounts', 'claude', profile)
  assert.equal(action('choose', profile).active, profile)
  assert.equal(action('signin', profile).ok, true)
  assert.equal(terminals[0].options.env.CLAUDE_CONFIG_DIR, folder)
  assert.match(terminals[0].args, /auth login/)
  terminals[0].exit({ exitCode: 0 })
  const { id } = task()
  assert.equal(api.job(id).profile, profile)
  assert.equal(action('remove', profile).ok, false)
  work(0).send({ type: 'system', session_id: 'session' })
  work(0).send({ type: 'rate_limit_event', rate_limit_info: { unifiedWindows: {
    five_hour: { utilization: 0.5, resetsAt: Date.now() / 1000 + 3600 }
  } } })
  work(0).end()
  assert.equal(api.state().usage.limits.claude.profile, profile)
  assert.equal(api.state().usage.limits.claude.windows[0].usedPercent, 50)
  action('choose', 'default')
  assert.equal(api.state().usage.limits.claude.windows.length, 0)
  api.reply({ id, text: 'more' })
  assert.equal(work(1).options.env.CLAUDE_CONFIG_DIR, folder)
  work(1).end()
  const rows = await api.accounts()
  assert.deepEqual(rows.map(row => row.agent), ['claude', 'codex', 'gemini', 'copilot',
    'grok', 'perplexity', 'kimi', 'opencode', 'free', 'github'])
  assert.equal(rows[0].account, 'a@example.org')
  assert.doesNotMatch(JSON.stringify(rows), /fake-private/)
  assert.doesNotMatch(JSON.stringify(api.state()), /example\.org/)
  assert.equal(action('remove', profile).ok, true)
  assert.equal(fs.existsSync(folder), true)
  terminals.at(-1).exit({ exitCode: 1 })
  assert.equal(fs.existsSync(folder), true)
  action('remove', profile)
  terminals.at(-1).exit({ exitCode: 0 })
  assert.equal(fs.existsSync(folder), false)
  assert.equal(api.reply({ id, text: 'more' }).ok, false)
  assert.equal(api.accountAction({ agent: 'github', action: 'switch', name: 'x & dir' }).ok, false)
  assert.equal(api.accountAction({ agent: 'gemini', action: 'add', name: 'X' }).ok, false)
  const copilot = api.accountAction({ agent: 'copilot', action: 'add', name: 'Work' }).profile.id
  const remove = { agent: 'copilot', action: 'remove', profile: copilot }
  assert.equal(api.accountAction(remove).needsSignOut, true)
  assert.equal(api.accountAction({ ...remove, action: 'removeSignedOut' }).ok, true)
  const versions = await api.versions()
  assert.equal(versions.appVersion, '2.0.0')
  assert.ok(versions.tools.every(tool => tool.updateAvailable))
  assert.ok(children.some(c => c.options.env.MC_LAUNCHER?.endsWith('npm.cmd')))
  assert.equal(api.accountAction({ agent: 'codex', action: 'update' }).ok, true)
  assert.match(terminals.at(-1).args, /install -g/)
  assert.equal(api.job(id).project, project)
})

test('defaults, instructions, permission levels, handoff controls and explicit run command', async t => {
  const { api, project, children, terminals } = setup(t)
  await api.addProject()
  api.saveSettings({ defaultChoice: choice, instructions: 'global', handoffs: { first: 'copilot' },
    codexMode: 'read-only', copilotEdits: false })
  api.projectSettings({ project, values: { instructions: 'local', runCommand: 'npm test' } })
  const { id } = api.start({ project, prompt: 'work' })
  assert.equal(api.job(id).prompt, 'work')
  assert.equal(api.job(id).title, 'work')
  assert.equal(JSON.parse(children[0].stdin.read()).message.content, 'Standing instructions from the user:\nglobal\n\nlocal\n\nwork' + saveContext + askForTitle + askForReports)
  assert.equal(children[0].options.env.MISSION_CONTROL_HANDOFF, 'off')
  children[0].send({ type: 'system', session_id: 'session' })
  children[0].end()
  api.saveSettings({ enabledAgents: ['claude', 'codex'] })
  api.reply({ id, text: 'more' })
  assert.equal(JSON.parse(children[1].stdin.read()).message.content, 'more')
  assert.equal(children[1].options.env.MISSION_CONTROL_HANDOFF, 'off')
  children[1].end()
  const helper = { agent: 'copilot', model: 'auto', project, prompt: 'check' }
  assert.equal(api.start(helper).ok, false)
  api.saveSettings({ enabledAgents: ['codex', 'copilot'] })
  api.start(helper)
  assert.match(children[2].args.at(-1), /--deny-tool=write/)
  api.projectSettings({ project, values: { defaultChoice: codex } })
  api.start({ project, prompt: 'test' })
  assert.equal(children[3].params('thread/start').sandbox, 'read-only')
  assert.equal(api.termOpen({ project, cols: 80, rows: 24, shell: 'pwsh', run: true }).ok, true)
  assert.equal(terminals[0].text, 'npm test\r')
  assert.match(terminals[0].file, /pwsh.exe$/)
  assert.equal(api.termOpen({ project, cols: 80, rows: 24, shell: 'evil.exe' }).ok, false)
  assert.equal((await api.openIn(project, 'cursor')).ok, true)
  assert.equal((await api.openIn(project, 'C:\\evil.exe')).ok, false)
})

test('Gemini discovery, grouping, usage, streamed steps, tokens and conversation resume', async t => {
  const { api, env, home, start, children, project } = setup(t, { windowOpen: () => true })
  const root = path.join(home, 'Microsoft', 'WinGet')
  const pkg = path.join(root, 'Packages', 'Google.AntigravityCLI_x')
  fs.mkdirSync(pkg, { recursive: true })
  fs.writeFileSync(path.join(pkg, 'agy.exe'), '')
  assert.equal(findCli('agy', { ...env, Path: '' }, true), path.join(pkg, 'agy.exe'))
  fs.mkdirSync(path.join(root, 'Links'))
  fs.writeFileSync(path.join(root, 'Links', 'agy.exe'), '')
  assert.equal(findCli('agy', { ...env, Path: '' }, true), path.join(root, 'Links', 'agy.exe'))
  assert.equal(findCli('agy', env, true), path.join(home, 'agy.exe'))
  await api.addProject()
  await start()
  const agent = api.state().agents.find(a => a.id === 'gemini')
  assert.ok(agent.available)
  assert.deepEqual(agent.models[0].efforts, ['low', 'high'])
  assert.equal(api.state().usage.limits.gemini.windows[0].usedPercent, 63)
  api.saveSettings({ geminiMode: 'accept-edits' })
  const { id } = api.start({ project, agent: 'gemini', model: 'gemini-test', prompt: 'Fix it' })
  const child = children.at(-1)
  assert.deepEqual(child.args, ['acp'])
  assert.deepEqual(child.params('session/set_mode'), { sessionId: 'session', modeId: 'accept-edits' })
  assert.deepEqual(child.params('session/set_model'), { sessionId: 'session', modelId: 'gemini-test-low' })
  assert.equal(child.prompts[0], 'Work alone: do not start other agents or conversations in any way. If the task asks for that, say it is turned off.\n\nFix it' + saveContext + askForReports)
  const tool = { toolCallId: 'a', kind: 'read', name: 'view_file', title: 'File calc.py', rawInput: { Path: 'C:\\demo\\calc.py' } }
  const edited = { ...tool, toolCallId: 'b', kind: 'edit', name: 'write_file' }
  for (const call of [tool, edited]) {
    child.update({ sessionUpdate: 'tool_call', status: 'in_progress', ...call })
    child.update({ sessionUpdate: 'tool_call_update', status: 'completed', ...call })
  }
  child.say('Fixed it.')
  child.complete({ usage: { inputTokens: 17111, outputTokens: 355, thoughtTokens: 133, cachedReadTokens: 9 } })
  child.end()
  const job = api.job(id)
  assert.deepEqual(job.steps.map(s => s.kind), ['read', 'edit', 'say'])
  assert.deepEqual(job.usage, { input: 17111, output: 488, costUsd: null })
  assert.deepEqual(job.filesChanged, ['C:\\demo\\calc.py'])
  assert.equal(api.state().usage.today.gemini.tokens, 17599)
  api.reply({ id, text: 'more' })
  assert.equal(children.at(-1).params('session/resume').sessionId, 'session')
})

test('limits wait a minute past reset across restart, resume the same profile and stop automatically after three', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: Date.now() })
  const { api, open, task, children, close } = setup(t)
  await api.addProject()
  const action = (action, profile) => api.accountAction({ agent: 'claude', action, name: 'Work', profile })
  const profile = action('add').profile.id
  action('choose', profile)
  api.saveSettings({ onLimit: 'wait' })
  const { id } = task()
  function exhaust() {
    const child = children.at(-1)
    child.send({ type: 'system', session_id: 'same-session' })
    child.send({ type: 'rate_limit_event', rate_limit_info: { unifiedWindows: {
      five_hour: { utilization: 1, resetsAt: (Date.now() + 60000) / 1000 }
    } } })
    child.send({ type: 'result', is_error: true, result: 'Usage limit reached' })
    child.end(1)
  }
  exhaust()
  assert.equal(api.job(id).notBefore, iso(Date.now() + 120000))
  assert.equal(api.job(id).status, 'queued')
  action('choose', 'default')
  await api.clearHistory()
  close()
  const next = open()
  await next.start()
  const resumed = next.api
  for (let i = 1; i <= 3; i++) {
    assert.equal(resumed.job(id).continuations, i)
    t.mock.timers.tick(119999)
    assert.equal(resumed.job(id).status, 'queued')
    t.mock.timers.tick(1)
    assert.equal(resumed.job(id).status, 'running')
    const child = children.at(-1)
    assert.ok(child.options.env.CLAUDE_CONFIG_DIR.endsWith(profile))
    assert.ok(Object.values(child.options.env).includes('same-session'))
    assert.equal(resumed.state().usage.limits.claude.profile, 'default')
    exhaust()
  }
  assert.equal(resumed.job(id).need.kind, 'limit')
  assert.equal(resumed.job(id).status, 'needs-you')
  assert.equal(resumed.limitChoice({ id, choice: 'another' }).prompt.startsWith('Task title\n\n'), true)
  assert.equal(resumed.job(id).status, 'stopped')
  assert.equal(resumed.limitChoice({ id, choice: 'wait' }).ok, false)
})

test('A Copilot task without a session waits as a linked new task, missing resets ask, stop never retries', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: new Date(2026, 11, 21, 17, 0).getTime() })
  const { api, project, children, task } = setup(t, { silent: 1 })
  await api.addProject()
  const { id } = api.start({ project, prompt: 'Review it', agent: 'copilot', model: 'auto' })
  children[0].stderr.write('Out of credits. Try again at 5:01 PM.')
  children[0].end(1)
  assert.equal(api.job(id).need.kind, 'limit')
  const next = api.limitChoice({ id, choice: 'wait' })
  assert.notEqual(id, next.id)
  assert.equal(api.job(next.id).parentId, id)
  t.mock.timers.tick(120000)
  assert.equal(children[1].prompts[0], 'Review it\n\nSome of this may already be done; check the folder first' + saveContext + askForTitle + askForReports)
  children[1].end()
  api.saveSettings({ onLimit: 'wait' })
  const second = task().id
  children[2].stderr.write('Quota exceeded')
  children[2].end(1)
  assert.equal(api.job(second).need.kind, 'limit')
  assert.equal(api.limitChoice({ id: second, choice: 'wait' }).ok, false)
  assert.equal(api.limitChoice({ id: second, choice: 'stop' }).ok, true)
  api.saveSettings({ onLimit: 'stop' })
  const third = task().id
  children[3].stderr.write('Too many requests')
  children[3].end(1)
  assert.equal(api.job(third).status, 'stopped')
  assert.equal(api.job(third).need, null)
})

test('warnings ignore initial readings and duplicates, quiet hours delay only unresolved requests', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: new Date(2026, 11, 21, 23, 58).getTime() })
  const { api, task, children, notices } = setup(t)
  await api.addProject()
  api.saveSettings({ notifications: { sound: false, finished: false } })
  task()
  const reset = Date.now() / 1000 + 3600
  function sample(used, resetsAt) {
    children[0].send({ type: 'rate_limit_event', rate_limit_info: { unifiedWindows: {
      five_hour: { utilization: used, resetsAt }
    } } })
  }
  sample(0.99, reset)
  assert.equal(notices.length, 0)
  sample(0.5, reset + 300)
  sample(0.8, reset + 300)
  sample(0.9, reset + 300)
  assert.equal(notices.length, 1)
  assert.equal(notices[0].status, 'warning')
  assert.equal(notices[0].silent, true)
  children[0].end()
  api.saveSettings({ quietHours: { enabled: true, from: '23:00', to: '00:01' } })
  task()
  children[1].send({ type: 'result', result: 'Which file?' })
  children[1].end()
  task()
  children[2].end(1)
  assert.equal(notices.length, 1)
  t.mock.timers.tick(180000)
  assert.deepEqual(notices.map(n => n.status), ['warning', 'needs-you'])
})

test('old samples migrate to default, Codex reads only the selected profile and Gemini polls every five minutes', async t => {
  t.mock.timers.enable({ apis: ['Date', 'setInterval'], now: Date.now() })
  const { home, data } = setup(t)
  const file = path.join(data, 'limits.json')
  const at = Date.now(), resetsAt = at + 3600000
  fs.writeFileSync(file, JSON.stringify({ 'codex.primary': [{ usedPercent: 10, at, resetsAt, minutes: 300 }] }))
  const dir = path.join(data, 'accounts', 'codex', 'second')
  fs.mkdirSync(path.join(dir, 'sessions'), { recursive: true })
  fs.writeFileSync(path.join(dir, 'sessions', 'test.jsonl'), JSON.stringify({ type: 'event_msg', timestamp: iso(at),
    payload: { type: 'token_count', rate_limits: { primary: { used_percent: 90, resets_at: resetsAt / 1000, window_minutes: 300 } } } }))
  let selected = 'default', polls = 0
  const limits = createLimits({ home, data, windowOpen: () => true, enabled: a => a !== 'copilot', refresh() {},
    profile: agent => agent === 'codex' ? selected : 'default', profileEnv: () => ({ CODEX_HOME: dir }),
    askGemini() { polls++ } })
  t.after(() => limits.close())
  assert.equal(limits.state().codex.windows[0].usedPercent, 10)
  selected = 'second'
  await limits.start()
  assert.equal(limits.state().codex.windows[0].usedPercent, 90)
  assert.deepEqual(Object.keys(JSON.parse(fs.readFileSync(file))).sort(), ['codex/default.primary', 'codex/second.primary'])
  assert.equal(polls, 1)
  t.mock.timers.tick(300000)
  assert.equal(polls, 2)
})

const freeId = require('../src/engine/omniroute').freeModels[0].id

test('Free models use a separate Codex home and a child-only key, rechecking project consent on replies', async t => {
  const secret = 'simulated-key'
  const safeStorage = { isEncryptionAvailable: () => true, encryptString: s => Buffer.from(s).reverse(),
    decryptString: b => Buffer.from(b).reverse().toString() }
  let dashboard = 0
  const { api, project, data, children, terminals, task } = setup(t, { safeStorage, isLocalOnly: async () => true,
    openDashboard: () => dashboard++, fetch: async (_url, opts) => {
      if (opts.headers) assert.equal(opts.headers.Authorization, 'Bearer ' + secret)
      return { ok: true, status: 200, json: async () => ({ data: [{ id: freeId }, { id: 'openrouter/auto' }, { id: secret }, { id: 'bad&cmd' }] }) }
    } })
  await api.addProject()
  const request = { agent: 'free', model: freeId, project, prompt: 'hello' }
  assert.equal((await api.freeModels({ action: 'install' })).ok, true)
  assert.match(terminals[0].args, /install -g --ignore-scripts --include=optional omniroute/)
  const free = () => api.state().agents.find(a => a.id === 'free').available
  assert.equal(free(), false)
  assert.equal((await api.freeModels({ action: 'save', key: secret })).keySaved, true)
  assert.equal(free(), true)
  await api.freeModels({ action: 'dashboard' })
  assert.equal(dashboard, 1)
  const list = await api.freeModels({ action: 'test' })
  assert.deepEqual(list.models.map(m => m.id), [freeId])
  assert.equal((await api.start(request)).ok, false)
  api.projectSettings({ project, values: { allowFreeModels: true } })
  // OmniRoute lists services the user never set up, and auto may choose any of them.
  for (const model of ['auto', 'openrouter/auto']) assert.equal((await api.start({ ...request, model })).ok, false)
  const { id } = await api.start(request)
  const child = children[0]
  assert.equal(child.options.env.CODEX_HOME, path.join(data, 'omniroute-codex'))
  assert.equal(child.options.env.OMNIROUTE_API_KEY, secret)
  assert.doesNotMatch(child.args.join(' '), /simulated-key/)
  assert.equal(child.prompts[0], 'hello' + saveContext + askForTitle + askForReports)
  assert.equal(child.params('thread/start').model, freeId)
  assert.match(fs.readFileSync(path.join(data, 'omniroute-codex', 'config.toml'), 'utf8'), /model_provider = "omniroute"/)
  child.say('accidental echo ' + secret)
  child.say('done')
  child.complete({ usage: { inputTokens: 90, outputTokens: 10 } })
  child.end()
  assert.deepEqual(api.state().usage.today.free, { tokens: 100, jobs: 1, week: { tokens: 100, jobs: 1 } })
  assert.equal(api.state().usage.limits.free.note, 'Free limits vary by service')
  assert.equal(api.job(id).result, 'done')
  assert.ok(!JSON.stringify(api.job(id)).includes(secret))
  assert.ok(!fs.readFileSync(path.join(data, 'jobs', id + '.json'), 'utf8').includes(secret))
  api.projectSettings({ project, values: { allowFreeModels: false } })
  assert.equal((await api.reply({ id, text: 'again' })).ok, false)
  assert.ok(!JSON.stringify(api.state()).includes(secret))
  task()
  assert.equal(children[1].options.env.OMNIROUTE_API_KEY, undefined)
  assert.equal(children[1].options.env.CODEX_HOME, undefined)
  assert.equal((await api.freeModels({ action: 'remove' })).keySaved, false)
})


test('branch copy starts only after dirty warning, routes workspace operations, commits, merges and removes safely', async t => {
  const { project, api, data, children, task, terminals, opened } = setup(t, { useGit: true })
  const git = (...args) => execFileSync('git', args, { cwd: project, encoding: 'utf8', windowsHide: true }).trim()
  git('init', '-q', '-b', 'main')
  git('config', 'user.email', 'test@example.org')
  git('config', 'user.name', 'Test User')
  fs.writeFileSync(path.join(project, 'file'), 'before')
  git('add', 'file')
  git('commit', '-qm', 'seed')
  await api.addProject()
  api.projectSettings({ project, values: { branchPerTask: true, branchName: 'task/{title}' } })
  fs.writeFileSync(path.join(project, 'file'), 'local changes')
  const warning = await task()
  assert.equal(warning.needsConfirm, true, JSON.stringify(warning))
  assert.equal(children.length, 0)
  const { id } = await task({ confirmed: true })
  const job = api.job(id)
  const folder = path.join(data, 'worktrees', 'project-' + id.slice(0, 8))
  assert.equal(job.folder, folder)
  assert.equal(job.worktree.branch, 'task/task-title')
  assert.equal(children[0].options.cwd, folder)
  assert.equal(children[0].options.env.GIT_CONFIG_KEY_0, 'core.longpaths')
  assert.equal((await api.worktree({ id, action: 'remove' })).ok, false)
  assert.equal((await api.files(folder)).files[0], 'file')
  const read = api.readFile(folder, 'file')
  assert.equal(read.text, 'before')
  assert.equal(api.writeFile({ project: folder, path: 'file', text: 'after', stamp: read.stamp }).ok, true)
  assert.equal((await api.changes(folder)).files[0].path, 'file')
  assert.match((await api.diff(folder, 'file')).text, /\+after/)
  assert.equal(api.termOpen({ project: folder, cols: 80, rows: 24, shell: 'pwsh' }).ok, true)
  assert.equal(terminals[0].options.cwd, folder)
  assert.equal(terminals[0].options.env.OMNIROUTE_API_KEY, 'inherited')
  await api.openIn(folder, 'explorer')
  assert.deepEqual(opened, [folder])
  children[0].end()
  const action = action => api.worktree({ id, action })
  assert.equal((await action('merge')).ok, false)
  assert.equal(api.readFile(project, 'file').text, 'local changes')
  fs.writeFileSync(path.join(project, 'file'), 'before')
  assert.equal((await action('merge')).needsCommit, true)
  const head = git('rev-parse', 'HEAD')
  fs.writeFileSync(path.join(folder, '.env'), 'KEY=1')
  assert.match((await action('commitAndMerge')).error, /\.env may contain/)
  assert.equal(git('rev-parse', 'HEAD'), head)
  fs.unlinkSync(path.join(folder, '.env'))
  assert.equal((await action('commitAndMerge')).ok, true)
  assert.equal(api.readFile(project, 'file').text, 'after')
  assert.equal(git('log', '-1', '--format=%s'), job.title)
  fs.writeFileSync(path.join(folder, 'keep'), 'uncommitted')
  assert.equal((await action('confirmRemove')).ok, false)
  assert.equal((await action('remove')).needsConfirm, true)
  assert.ok(fs.existsSync(path.join(folder, 'keep')))
  assert.equal((await action('confirmRemove')).ok, true)
  assert.equal(fs.existsSync(folder), false)
  assert.ok(git('branch', '--list', job.worktree.branch))
  assert.equal(api.termOpen({ project: folder, cols: 80, rows: 24 }).ok, false)
})

test('retention is applied before startup pruning, search uses full records, clear preserves active and external files', async t => {
  const { api, data, project, home, open } = setup(t)
  await api.addProject()
  api.saveSettings({ historySize: 1000 })
  const store = createStore(data)
  for (let i = 0; i < 305; i++) {
    const job = createJob('record-' + i, 'app', 'claude', project, 'prefix'.repeat(60) + i)
    job.result = 'truncated'.repeat(50) + (i === 0 ? 'Needle' : '')
    finish(job, 'done', now())
    store.save(job)
  }
  const next = open().api
  assert.equal(next.state().jobs.length, 305)
  assert.ok(next.state().jobs.every(j => j.result.length <= 300 && !j.steps.length))
  assert.deepEqual(await next.searchJobs('needle'), { ok: true, ids: ['record-0'] })
  assert.deepEqual((await next.searchJobs('prefix304')).ids, ['record-304'])
  next.saveSettings({ historySize: 100 })
  assert.equal(next.state().jobs.length, 100)
  next.saveSettings({ maxRunning: 1 })
  for (const prompt of ['one', 'two']) next.start({ ...choice, project, prompt })
  const original = path.join(home, '.claude', 'projects', 'test', 'external.jsonl')
  fs.mkdirSync(path.dirname(original), { recursive: true })
  fs.writeFileSync(original, 'untouched')
  fs.writeFileSync(path.join(project, 'keep'), 'untouched')
  assert.equal(next.clearHistory().count, 100)
  assert.deepEqual(next.state().jobs.map(j => j.status).sort(), ['queued', 'running'])
  assert.equal(fs.readFileSync(original, 'utf8'), 'untouched')
  assert.equal(fs.readFileSync(path.join(project, 'keep'), 'utf8'), 'untouched')
})


test('secret-looking files stay visible to the user but are never attached for an agent', async t => {
  const { api, project } = setup(t)
  await api.addProject()
  const { safeFile } = require('../src/engine/git')
  for (const name of ['.env.local', 'auth.json', 'credentials-dev.json', 'private.pem', 'tokens.json', 'omniroute-key.bin']) {
    assert.equal(safeFile(project, name), name)
    assert.equal(api.attach({ name, data: Buffer.alloc(0) }).ok, false)
  }
  assert.equal(api.readFile(project, '../accounts.json').ok, false)
})

test('revoking permission while OmniRoute starts prevents launch and leaks no login environment', async t => {
  const gate = Promise.withResolvers()
  const safeStorage = { isEncryptionAvailable: () => true, encryptString: () => Buffer.from('opaque'),
    decryptString: () => 'simulated' }
  const { api, project, children } = setup(t, { safeStorage, isLocalOnly: () => gate.promise,
    fetch: async () => ({ status: 200 }) })
  await api.addProject()
  await api.freeModels({ action: 'save', key: 'simulated' })
  api.projectSettings({ project, values: { allowFreeModels: true } })
  const result = api.start({ project, agent: 'free', model: freeId, prompt: 'review' })
  api.projectSettings({ project, values: { allowFreeModels: false } })
  gate.resolve(true)
  assert.equal((await result).ok, false)
  assert.equal(children.length, 0)
})

test('legacy settings, project overrides, invalid choices and source-only startup survive reopening', async t => {
  const { home, data, project, open, logins } = setup(t)
  fs.writeFileSync(path.join(data, 'settings.json'), JSON.stringify({ projects: [project], settings: {
    theme: 'light', textSize: 'large', notify: false, defaultAgent: 'codex', claudeMode: 'plan', maxRunning: 5,
    modelByProject: { [project]: codex }, unknown: home
  } }))
  const { api } = open()
  const saved = api.state().settings
  assert.deepEqual(saved.modelByProject[project], codex)
  assert.equal(saved.notify, false)
  assert.equal(saved.claudeMode, 'plan')
  assert.equal(saved.historySize, 300)
  assert.equal(saved.unknown, undefined)
  api.saveSettings({ openAtLogin: true, enabledAgents: ['copilot', 'claude', 'nope'], branchPerTask: true })
  api.projectSettings({ project, values: { branchPerTask: false, defaultChoice: choice } })
  const next = open().api.state().settings
  assert.deepEqual(next.enabledAgents, ['claude', 'copilot'])
  assert.equal(next.projects[project].branchPerTask, false)
  assert.equal(next.branchPerTask, true)
  assert.deepEqual(next.projects[project].defaultChoice, choice)
  assert.deepEqual(logins, [])
})

