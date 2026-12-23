'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { EventEmitter } = require('node:events')
const { PassThrough } = require('node:stream')
const { createEngine } = require('../src/engine/jobs')
const { askExtra } = require('../src/engine/askmodels')
const { args, environment } = require('../src/engine/extra')
const { autoEffort } = require('../src/engine/savings')
const play = require('./fixtures/agent')

const models = { grok: 'grok-4.6', perplexity: 'perplexity-agent/perplexity/sonar', kimi: 'kimi-k3', opencode: 'openrouter/a/b' }
function setup(t, settings = {}) {
  const home = fs.mkdtempSync(path.join(__dirname, 'extra-')), data = path.join(home, 'data')
  const project = path.join(home, 'dev', 'demo')
  fs.mkdirSync(path.join(project, '.git'), { recursive: true })
  for (const name of ['grok.exe', 'kimi.exe', 'opencode.exe', 'winget.exe']) fs.writeFileSync(path.join(home, name), '')
  fs.mkdirSync(data)
  fs.writeFileSync(path.join(data, 'models.json'), JSON.stringify({ ...Object.fromEntries(Object.entries(models).map(([agent, id]) =>
    [agent + '/default', [{ id, name: 'Model 1', efforts: agent === 'grok' ? ['low', 'medium', 'high'] : [] }]])),
  'opencode/default': [{ id: models.opencode, name: 'B' }, { id: 'opencode/big-pickle', name: 'Big Pickle' }] }))
  const children = [], terminals = []
  const spawn = (file, args, options) => {
    const child = Object.assign(new EventEmitter(), { file, args, options, pid: 900 + children.length,
      stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(), kill() {} })
    children.push(play(child))
    return child
  }
  const pty = { spawn(file, args) { terminals.push([file, args].flat().join(' ')); return { onData() {}, onExit() {}, write() {}, resize() {}, kill() {} } } }
  const safeStorage = { isEncryptionAvailable: () => true, encryptString: text => Buffer.from(text).reverse(), decryptString: data => Buffer.from(data).reverse().toString() }
  const engine = createEngine({ data, home, env: { Path: home, LOCALAPPDATA: home }, windows: true, spawn, pty, safeStorage })
  t.after(() => { engine.close(); fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 }) })
  const { api } = engine
  api.saveSettings(settings)
  const start = (agent, more) => {
    const { id, error } = api.start({ project, agent, model: models[agent], prompt: 'Review the project', ...more })
    assert.ok(id, error)
    return { id, child: children.at(-1), job: () => api.job(id) }
  }
  return { api, home, project, data, children, terminals, start }
}
const options = [{ optionId: 'yes', kind: 'allow_once' }, { optionId: 'no', kind: 'reject_once' }]
const ask = (child, toolCall) => child.ask('session/request_permission', { sessionId: 'session', toolCall: { toolCallId: 'c', ...toolCall }, options })
const picked = answer => answer.outcome.optionId

for (const agent of ['grok', 'kimi', 'opencode', 'perplexity']) {
  test(agent + ' runs a task, asks before commands and stays read-only when told to', t => {
    const { api, project, start } = setup(t)
    if (agent === 'perplexity') assert.equal(api.accountAction({ agent, action: 'saveKey', key: 'pplx-secret' }).ok, true)
    const { child, job } = start(agent)
    assert.equal(child.params('session/set_config_option')[agent === 'grok' ? 'configId' : 'value'], agent === 'grok' ? 'reasoning_effort' : models[agent])
    ask(child, { kind: 'execute', title: 'npm test', rawInput: { command: 'npm test' } })
    assert.equal(job().need.command, 'npm test')
    api.answerPermission({ id: job().id, request: job().need.id, choice: 'deny' })
    child.say('Looks fine')
    child.complete()
    child.emit('close', 0)
    assert.equal(job().result, 'Looks fine')

    api.saveSettings({ [agent + 'Mode']: 'read-only' })
    const plan = start(agent).child
    const edit = { kind: 'edit', title: 'a.txt', locations: [{ path: path.join(project, 'a.txt') }] }
    assert.equal(picked(plan.answers.get(ask(plan, edit))), 'no')
  })
}

test('Kimi edits inside the project without asking, and nowhere else', t => {
  const { project, start } = setup(t)
  const { child, job } = start('kimi')
  const at = (...files) => ask(child, { kind: 'edit', title: 'Edit', locations: files.map(file => ({ path: file })) })
  assert.equal(picked(child.answers.get(at(path.join(project, 'a.txt')))), 'yes')
  at(path.join(project, 'a.txt'), path.join(project, '..', 'b.txt'))
  assert.equal(job().need.tool, 'Edit')
})

test('a command cannot pass itself off as a subagent tool', t => {
  const { start } = setup(t)
  const { child, job } = start('opencode', { subagents: true })
  assert.equal(picked(child.answers.get(ask(child, { kind: 'other', title: 'tesseract_list_subagents', rawInput: {} }))), 'yes')
  ask(child, { kind: 'execute', title: 'tesseract_list_subagents', rawInput: {} })
  assert.ok(job().need)
})

test('modes always reach the tools, also over their own settings', () => {
  assert.match(args('grok', { mode: 'edits' }).join(' '), /--permission-mode acceptEdits agent/)
  assert.match(args('grok', { mode: 'read-only' }).join(' '), /--permission-mode default --deny Edit --deny Write --deny Bash agent/)
  const config = mode => JSON.parse(environment('opencode', mode).OPENCODE_CONFIG_CONTENT)
  assert.deepEqual([config('edits').permission.edit, config('edits').permission.bash], ['allow', 'ask'])
  assert.deepEqual([config('read-only').permission.edit, config('read-only').agent.build.permission.bash], ['deny', 'deny'])
  assert.equal(environment('opencode', 'edits', 'key').PERPLEXITY_API_KEY, undefined)
})

test('the Perplexity key is stored encrypted, shown nowhere and needed to start', t => {
  const { api, project, data, children, start } = setup(t)
  const state = () => api.state().agents.find(a => a.id === 'perplexity')
  assert.equal(state().signedOut, true)
  assert.match(api.start({ project, agent: 'perplexity', model: models.perplexity, prompt: 'x' }).error, /API key/)
  assert.equal(api.accountAction({ agent: 'perplexity', action: 'saveKey', key: ' ' }).ok, false)
  assert.equal(api.accountAction({ agent: 'perplexity', action: 'saveKey', key: 'pplx-secret' }).ok, true)
  assert.equal(state().connected, true)
  assert.ok(!fs.readFileSync(path.join(data, 'perplexity-key.bin'), 'utf8').includes('pplx-secret'))
  const { child, job } = start('perplexity')
  assert.equal(child.options.env.PERPLEXITY_API_KEY, 'pplx-secret')
  child.say('The key is pplx-secret')
  assert.ok(!JSON.stringify(job()).includes('pplx-secret'))
  api.accountAction({ agent: 'perplexity', action: 'removeKey' })
  assert.equal(state().signedOut, true)
  start('opencode')
  assert.equal(children.at(-1).options.env.PERPLEXITY_API_KEY, undefined)
})

test('free OpenCode models start off, and installing an agent turns it on', t => {
  const { api, home, terminals } = setup(t, { enabledAgents: ['claude'] })
  assert.deepEqual(api.state().agents.find(a => a.id === 'opencode').models.map(m => m.id), [models.opencode])
  assert.match(api.accountAction({ agent: 'grok', action: 'install' }).error, /already installed/)
  assert.equal(api.accountAction({ agent: 'grok', action: 'signin' }).ok, true)
  assert.ok(terminals[0].includes(path.join(home, 'grok.exe')))
  assert.deepEqual(api.state().settings.enabledAgents, ['claude', 'grok'])
})

test('models, efforts and a missing sign-in are read from the agent', async () => {
  const run = (agent, replies) => askExtra({ agent, file: 'x', data: __dirname, env: {}, windows: false, spawn() {
    const child = Object.assign(new EventEmitter(), { stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(), kill() {} })
    child.stdin.on('data', text => { for (const line of String(text).trim().split('\n')) {
      const { id, method } = JSON.parse(line)
      child.stdout.write(JSON.stringify({ id, ...replies[method] }) + '\n')
    } }).on('end', () => child.emit('close', 0))
    return child
  } })
  const signedOut = { error: { code: -32000 } }
  assert.deepEqual(await run('grok', { initialize: { result: { authMethods: [{ id: 'grok.com' }] } } }), { models: [], signedOut: true })
  assert.deepEqual(await run('kimi', { initialize: { result: {} }, 'session/new': signedOut }), { models: [], signedOut: true })
  const modelState = { availableModels: [{ modelId: 'g', name: 'G', _meta: { reasoningEfforts: [{ id: 'high' }, { id: 'low' }] } }] }
  assert.deepEqual(await run('grok', { initialize: { result: { authMethods: [{ id: 'cached_token' }], _meta: { modelState } } },
    authenticate: { result: {} }, 'session/new': { result: { sessionId: 's' } } }), { models: [{ id: 'g', name: 'G', efforts: ['low', 'high'] }] })
  assert.deepEqual((await run('perplexity', { initialize: { result: {} }, 'session/new': { result: { configOptions: [
    { category: 'model', options: [{ value: 'perplexity-agent/x', name: 'Perplexity Agent / Sonar' }] }] } } })).models, [{ id: 'perplexity-agent/x', name: 'Sonar', efforts: [] }])
})

test('Auto picks the effort from the request', () => {
  const all = ['low', 'medium', 'high', 'xhigh', 'max']
  const cases = { low: ['Fix the typo in the README', 'rename foo to bar', 'What is the port number?', 'change the color to blue'],
    medium: ['Fix the login bug', 'Add a dark mode switch to settings', 'Review the project', 'ajoute un bouton pour exporter'],
    high: ['Debug why the whole app freezes under load', 'Refactor authentication and migrate the entire codebase'] }
  for (const [level, texts] of Object.entries(cases)) for (const text of texts) assert.equal(autoEffort(all, text), level, text)
  assert.equal(autoEffort(['low', 'medium'], cases.high[0]), 'medium')
  assert.equal(autoEffort([], 'x'), '')
  assert.equal(autoEffort(all, 'commit it', 'high'), 'high')
})

test('a harder reply raises an Auto effort, and an effort the user chose stays', t => {
  const { api, start } = setup(t)
  const run = effort => {
    const { id, child, job } = start('grok', { prompt: 'rename foo to bar', effort })
    child.complete()
    child.emit('close', 0)
    assert.equal(api.reply({ id, text: 'Now refactor the entire codebase' }).ok, true)
    return job().effort
  }
  assert.equal(run(''), 'high')
  assert.equal(run('low'), 'low')
})
