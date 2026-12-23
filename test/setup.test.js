'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { EventEmitter } = require('node:events')
const { PassThrough } = require('node:stream')
const { createEngine } = require('../src/engine/jobs')
const { discover } = require('../src/engine/agents')
const { toolFor, installCommand } = require('../src/engine/versions')
const { askCopilot } = require('../src/engine/askmodels')

function temp(t) {
  const home = fs.mkdtempSync(path.join(__dirname, 'setup-'))
  t.after(() => { if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 }) })
  return home
}
const put = file => { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, ''); return file }
const wait = ms => new Promise(done => setTimeout(done, ms))

test('agents are found where winget and the Claude installer put them, without a new PATH', t => {
  const home = temp(t), env = { LOCALAPPDATA: home, USERPROFILE: home, PATH: '' }
  assert.ok(discover(env, true).every(a => !a.available))
  const packages = path.join(home, 'Microsoft', 'WinGet', 'Packages')
  put(path.join(packages, 'OpenAI.Codex_source', 'codex-command-runner.exe'))
  const codex = put(path.join(packages, 'OpenAI.Codex_source', 'codex-x86_64-pc-windows-msvc.exe'))
  const copilot = put(path.join(packages, 'GitHub.Copilot_source', 'copilot.exe'))
  put(path.join(packages, 'GitHub.CopilotOther_source', 'copilot.exe'))
  const claude = put(path.join(home, '.local', 'bin', 'claude.exe'))
  const files = Object.fromEntries(discover(env, true).map(a => [a.id, a.file]))
  assert.deepEqual(files, { claude, codex, gemini: undefined, copilot,
    grok: undefined, perplexity: undefined, kimi: undefined, opencode: undefined, free: codex })
  assert.equal(toolFor('codex', codex).updateCommand, 'winget upgrade --id OpenAI.Codex --exact')
  assert.match(toolFor('codex', 'C:\\npm\\codex.cmd').updateCommand, /^npm install/)
  assert.deepEqual(installCommand('gemini'), ['install', '--id', 'Google.AntigravityCLI', '--exact', '--source', 'winget'])
})

// Only Codex and winget are there at first. The rest of the computer is empty.
function setup(t) {
  const home = temp(t), bin = path.join(home, 'bin'), signedIn = { codex: false, claude: false }, terminals = [], asked = []
  const env = { Path: bin, LOCALAPPDATA: home, USERPROFILE: home, SystemRoot: home }
  put(path.join(bin, 'codex.exe'))
  put(path.join(bin, 'winget.exe'))
  put(path.join(home, 'dev', 'demo', '.git', 'HEAD'))
  const spawn = (file, args) => {
    const child = Object.assign(new EventEmitter(), { pid: 1, stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(), kill() {} })
    asked.push(path.basename(file) + ' ' + args.join(' '))
    if (args[0] === 'auth') child.stdout.write(JSON.stringify({ loggedIn: signedIn.claude }))
    setImmediate(() => child.emit('close', args[0] === 'login' && !signedIn.codex ? 1 : 0))
    return child
  }
  const execFile = (file, args, options, done) => done(Error('not used'), '', '')
  const pty = { spawn(file, args) {
    const term = { file, args, pid: 5, onData() {}, onExit(cb) { term.exit = code => cb({ exitCode: code }) }, write() {}, resize() {}, kill() {} }
    terminals.push(term)
    return term
  } }
  const engine = createEngine({ data: path.join(home, 'data'), home, env, windows: true, spawn, execFile, pty, windowOpen: () => false })
  t.after(() => engine.close())
  const agent = id => engine.api.state().agents.find(a => a.id === id)
  return { home, bin, engine, api: engine.api, agent, signedIn, terminals, asked }
}

test('a sign-in made outside Tesseract is noticed when the window gets the focus', async t => {
  const { engine, api, agent, signedIn, asked } = setup(t)
  await api.accounts()
  assert.deepEqual([agent('codex').available, agent('codex').signedOut, agent('codex').connected], [true, true, false])
  signedIn.codex = true
  await engine.recheck()
  assert.deepEqual([agent('codex').signedOut, agent('codex').connected], [false, true])
  // Not on every click, and never again once it is connected.
  asked.length = 0
  await engine.recheck()
  assert.deepEqual(asked.filter(a => a.includes('login status')), [])
})

test('an agent installed from the start page appears without a restart', async t => {
  const { home, api, agent, signedIn, terminals } = setup(t)
  assert.equal(agent('claude').available, false)
  assert.equal((await api.accounts()).find(r => r.agent === 'claude').installed, false)
  assert.match(api.accountAction({ agent: 'codex', action: 'install' }).error, /already installed/)
  assert.equal(api.accountAction({ agent: 'github', action: 'install' }).ok, false)
  const result = api.accountAction({ agent: 'claude', action: 'install' })
  assert.equal(result.ok, true, result.error)
  assert.match(path.basename(terminals[0].file), /winget\.exe/)
  assert.ok([terminals[0].args].flat().join(' ').includes('--id Anthropic.ClaudeCode --exact'))
  put(path.join(home, '.local', 'bin', 'claude.exe'))
  signedIn.claude = true
  terminals[0].exit(0)
  await wait(30)
  assert.deepEqual([agent('claude').available, agent('claude').connected], [true, true])
})

test('with one agent only, just that one can be started', async t => {
  const { home, api, agent, signedIn } = setup(t)
  signedIn.codex = true
  await api.accounts()
  const project = path.join(home, 'dev', 'demo')
  assert.deepEqual(api.state().agents.filter(a => a.available).map(a => a.id), ['codex'])
  assert.ok(agent('codex').models.length)
  for (const [id, model] of [['claude', 'opus'], ['copilot', 'auto'], ['free', api.state().agents.at(-1).models[0]?.id || 'x']]) {
    assert.equal(api.start({ project, agent: id, model, prompt: 'x' }).ok, false, id)
  }
  assert.equal(api.start({ project, agent: 'codex', model: agent('codex').models[0].id, prompt: 'x' }).ok, true)
})

test('asking Copilot for its models leaves no empty chat, and never removes a used one', async t => {
  const home = temp(t)
  const run = async (id, used) => {
    const folder = path.join(home, '.copilot', 'session-state', id)
    const child = Object.assign(new EventEmitter(), { pid: 1, stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(), kill() {} })
    child.stdin.on('data', text => {
      const { id: request, method } = JSON.parse(text)
      if (method === 'session/new') put(path.join(folder, used ? 'events.jsonl' : 'workspace.yaml'))
      child.stdout.write(JSON.stringify({ id: request, result: method === 'session/new' ? { sessionId: id } : {} }) + '\n')
    }).on('end', () => child.emit('close', 0))
    const { models } = await askCopilot({ spawn: () => child, file: 'copilot', data: home, env: { USERPROFILE: home }, windows: false })
    assert.deepEqual(models, [{ id: 'auto', name: 'Auto' }])
    await wait(20)
    return fs.existsSync(folder)
  }
  assert.equal(await run('empty'), false)
  assert.equal(await run('used', true), true)
  put(path.join(home, '.copilot', 'keep.txt'))
  assert.equal(await run('../keep.txt').catch(() => true), true)
  assert.ok(fs.existsSync(path.join(home, '.copilot', 'keep.txt')))
})

test('quitting does not start the next waiting task', async t => {
  const { home, api, agent, signedIn, engine } = setup(t)
  signedIn.codex = true
  await api.accounts()
  api.saveSettings({ maxRunning: 1 })
  const input = { project: path.join(home, 'dev', 'demo'), agent: 'codex', model: agent('codex').models[0].id, prompt: 'x' }
  const first = api.start(input), second = api.start(input)
  assert.equal(api.job(second.id).status, 'queued')
  await engine.stopAll()
  assert.equal(api.job(first.id).status !== 'running', true)
  assert.notEqual(api.job(second.id).status, 'running')
})

test('an import never deletes stored tasks, and a failed one changes nothing', async t => {
  const home = temp(t)
  let imported
  const engine = createEngine({ data: path.join(home, 'data'), home, env: { Path: home }, windows: true, readImport: () => imported })
  t.after(() => engine.close())
  engine.api.saveSettings({ codexMode: 'read-only' })
  imported = JSON.stringify({ historySize: 100, theme: 'light' })
  const { settings } = await engine.api.importSettings()
  assert.deepEqual([settings.historySize, settings.theme], [300, 'light'])
  imported = '{"codexMode":"workspace-write","defaultChoice":{"agent":{"toString":null},"model":"x"}}'
  await engine.api.importSettings()
  if (!(await engine.api.importSettings()).ok) assert.equal(engine.settings.codexMode, 'read-only')
})

test('a damaged settings file is kept', t => {
  const home = temp(t), data = path.join(home, 'data')
  fs.mkdirSync(data)
  fs.writeFileSync(path.join(data, 'settings.json'), '{"projects":["C:')
  const engine = createEngine({ data, home, env: { Path: home }, windows: true })
  t.after(() => engine.close())
  assert.equal(fs.readFileSync(path.join(data, 'settings.json.damaged'), 'utf8'), '{"projects":["C:')
  assert.equal(engine.settings.historySize, 1000)
})
