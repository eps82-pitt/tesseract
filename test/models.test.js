'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { EventEmitter } = require('node:events')
const { PassThrough } = require('node:stream')
const { createEngine } = require('../src/engine/jobs')
const { command } = require('../src/engine/agents')
const { createModels } = require('../src/engine/models')

const efforts = ['low', 'high']
const claudeList = [
  { value: 'default', displayName: 'Default' },
  { value: 'opus', displayName: 'Opus 5.6', supportedEffortLevels: efforts },
  { value: 'fable', displayName: 'Fable 5.2', supportedEffortLevels: efforts },
  { value: 'claude-opus-5-5', displayName: 'Opus 5.5', overflow: true, supportedEffortLevels: efforts },
  { value: 'claude-mythos-5-2', displayName: 'Mythos 5.2', overflow: true },
  { value: 'claude-mythos-5-1', displayName: 'Mythos 5.1', overflow: true },
  { value: 'bad&exit', displayName: 'Bad' }
]
const auto = { configOptions: [{ category: 'mode', options: [{ value: 'plan', name: 'Plan' }] }] }

function setup(t, answers = {}) {
  const home = fs.mkdtempSync(path.join(__dirname, 'models-'))
  const data = path.join(home, 'data'), project = path.join(home, 'dev', 'demo')
  fs.mkdirSync(path.join(project, '.git'), { recursive: true })
  const files = Object.fromEntries(['claude', 'codex', 'copilot'].map(name => [name, path.join(home, name + '.exe')]))
  files.gemini = path.join(home, 'agy.exe')
  const asked = [], tasks = [], engines = []
  const reply = { claude: { models: claudeList }, copilot: { result: auto }, gemini: 'gemini-x-high\tGemini X (High)', state: {}, ...answers }
  function spawn(file, args, options) {
    const child = Object.assign(new EventEmitter(), { file, args, options, pid: 1, stdin: new PassThrough(), stdout: new PassThrough(),
      stderr: new PassThrough(), kill() {} })
    const send = row => child.stdout.write(JSON.stringify(row) + '\n')
    const agent = Object.keys(files).find(name => files[name] === file)
    if (options.env.MISSION_CONTROL_JOB && options.env.MISSION_CONTROL_JOB !== 'usage') { tasks.push(child); return child }
    const line = args.join(' ')
    if (line.includes('--input-format') || line.includes('--acp')) {
      asked.push(agent)
      let ended = false
      child.stdin.on('end', () => { ended = true; child.emit('close', 0) })
      child.stdin.on('data', chunk => String(chunk).trim().split('\n').forEach(text => {
        const row = JSON.parse(text)
        assert.equal(ended, false)
        if (agent === 'claude') return reply.claude && send({ type: 'control_response', response: { response: reply.claude } })
        send(row.id === 1 ? { id: 1, result: {} } : { id: 2, ...reply.copilot })
      }))
      return child
    }
    queueMicrotask(() => {
      if (line === 'models') child.stdout.write(reply.gemini)
      if (line.includes('auth status')) child.stdout.write(JSON.stringify({ loggedIn: reply.state.claude !== 'out' }))
      child.emit('close', agent === 'codex' && reply.state.codex === 'out' ? 1 : 0)
    })
    return child
  }
  const open = () => {
    const engine = createEngine({ data, home, env: { Path: home }, windows: true, spawn, execFile() {}, windowOpen: () => false,
      agents: Object.entries(files).map(([id, file]) => ({ id, name: id, available: true, note: '', file })) })
    for (const file of Object.values(files)) fs.writeFileSync(file, '')
    engines.push(engine)
    return engine
  }
  t.after(() => {
    for (const engine of engines) engine.close()
    fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  const engine = open()
  const ids = (agent, from = engine) => from.api.state().agents.find(a => a.id === agent).models.map(m => m.id)
  return { ...engine, open, ids, reply, asked, tasks, project, home }
}

test('each account shows its own models, with paid and older ones off until turned on', async t => {
  const { api, ids, open, project, tasks } = setup(t)
  assert.deepEqual(ids('claude'), ['opus', 'sonnet', 'haiku'])
  assert.equal((await api.refreshModels()).ok, true)
  assert.deepEqual(ids('claude'), ['opus'])
  assert.deepEqual(api.state().agents[0].options, [
    { id: 'fable', name: 'Fable 5.2', on: false, older: false, paid: true },
    { id: 'claude-mythos-5-2', name: 'Mythos 5.2', on: false, older: false, paid: true },
    { id: 'claude-mythos-5-1', name: 'Mythos 5.1', on: false, older: true, paid: true },
    { id: 'opus', name: 'Opus 5.6', on: true, older: false, paid: false },
    { id: 'claude-opus-5-5', name: 'Opus 5.5', on: false, older: true, paid: false }
  ])
  const start = model => api.start({ project, agent: 'claude', model, prompt: 'go' })
  assert.match(start('fable').error, /Settings > Agents/)
  assert.equal(start('bad&exit').ok, false)
  api.saveSettings({ models: { 'claude/fable': true, 'claude/claude-opus-5-5': true, 'claude/opus': false, 'x/y': true, 'claude/a&b': true, 'claude/z': 1 } })
  assert.deepEqual(api.state().settings.models, { 'claude/fable': true, 'claude/claude-opus-5-5': true, 'claude/opus': false })
  assert.deepEqual(ids('claude'), ['fable', 'claude-opus-5-5'])
  assert.equal(start('opus').ok, false)
  assert.equal(start('claude-opus-5-5').ok, true)
  assert.ok(tasks[0].args.join(' ').includes('--model claude-opus-5-5'))
  // The last list and choices are there at once next time.
  assert.deepEqual(ids('claude', open()), ['fable', 'claude-opus-5-5'])
})

test('Gemini models go from strongest to lightest, with unknown ones last', async t => {
  const names = ['Hydrogen', 'New', 'Carbon', 'Helium', 'Neon']
  const { api, ids } = setup(t, { gemini: names.map(n => 'gemini-' + n.toLowerCase() + '-high\tGemini ' + n + ' (High)').join('\n') })
  await api.refreshModels()
  assert.deepEqual(ids('gemini'), ['gemini-neon', 'gemini-carbon', 'gemini-helium', 'gemini-hydrogen', 'gemini-new'])
})

test('models of many makers go from A to Z with the newest version first, and efforts from low to high', async t => {
  const names = ['GPT 9', 'Claude Opus 5.5', 'GPT 10', 'Auto', 'Claude Opus 5.6']
  const { api, ids, home } = setup(t, { copilot: { result: { models: { availableModels: names.map(name => ({ modelId: name.toLowerCase().replaceAll(' ', '-'), name })) } } } })
  fs.mkdirSync(path.join(home, '.codex'), { recursive: true })
  const levels = ['ultra', 'new', 'high', 'low', 'persistent', 'medium'].map(effort => ({ effort }))
  fs.writeFileSync(path.join(home, '.codex', 'models_cache.json'), JSON.stringify({ models: ['gpt-6.3-astra', 'gpt-6.2-sol', 'gpt-6.1-terra', 'gpt-6.1-sol', 'gpt-6-astra']
    .map(slug => ({ slug, visibility: 'list', supported_reasoning_levels: levels })) }))
  await api.refreshModels()
  assert.deepEqual(ids('copilot'), ['auto', 'claude-opus-5.6', 'claude-opus-5.5', 'gpt-10', 'gpt-9'])
  const codex = api.state().agents.find(a => a.id === 'codex')
  assert.deepEqual(codex.options.map(m => m.name), ['6.3 Astra', '6 Astra', '6.2 Sol', '6.1 Sol', '6.1 Terra'])
  assert.deepEqual(codex.models[0].efforts, ['low', 'medium', 'high', 'ultra', 'persistent', 'new'])
})

test('a subagent without a chosen model gets the first one of the tool, also where the menu goes from A to Z', t => {
  const data = fs.mkdtempSync(path.join(__dirname, 'models-'))
  t.after(() => fs.rmSync(data, { recursive: true, force: true }))
  const items = ['Zeta 2', 'Alpha 1'].map(name => ({ id: name.replace(' ', '-'), name }))
  fs.writeFileSync(path.join(data, 'models.json'), JSON.stringify({ 'opencode/default': items }))
  const models = createModels(data, new Map(), () => {}, data)
  assert.deepEqual(models.list('opencode').map(m => m.name), ['Alpha 1', 'Zeta 2'])
  assert.equal(models.standard('opencode'), 'Zeta-2')
  assert.equal(models.standard('claude'), 'opus')
})

test('Copilot offers more than Auto only when the plan allows it, and is asked once', async t => {
  const { api, start, ids, reply, asked, open } = setup(t)
  await start()
  await new Promise(done => setTimeout(done, 20))
  assert.deepEqual(ids('copilot'), ['auto'])
  reply.copilot = { result: { configOptions: [{ category: 'model', options: [
    { value: 'auto', name: 'Auto' }, { group: 'a', name: 'A', options: [{ value: 'gpt-9', name: 'GPT 9' }, { value: 'x y', name: 'Bad' }] }
  ] }] } }
  await open().start()
  await new Promise(done => setTimeout(done, 20))
  assert.equal(asked.filter(a => a === 'copilot').length, 1)
  await api.refreshModels()
  assert.deepEqual(ids('copilot'), ['auto', 'gpt-9'])
  reply.copilot = { result: { models: { availableModels: [{ modelId: 'gpt-10', name: 'GPT 10' }] } } }
  await api.refreshModels()
  assert.deepEqual(ids('copilot'), ['auto', 'gpt-10'])
  const args = model => command('copilot', {}, null, model && { agent: 'copilot', model }, { valid: () => true }).join(' ')
  assert.match(args('gpt-10'), /--model gpt-10/)
  assert.match(args(null), /--model auto/)
})

test('signed-out agents are marked, and a failed question keeps the last list', async t => {
  const { api, ids, reply } = setup(t)
  const out = () => api.state().agents.filter(a => a.signedOut).map(a => a.id)
  await api.refreshModels()
  assert.deepEqual(out(), [])
  Object.assign(reply, { state: { claude: 'out', codex: 'out' }, copilot: { error: { code: -32000 } }, claude: {}, gemini: '' })
  await api.refreshModels()
  assert.deepEqual(out(), ['claude', 'codex', 'copilot'])
  assert.deepEqual([ids('claude'), ids('gemini')], [['opus'], ['gemini-x']])
  Object.assign(reply, { state: {}, copilot: { result: auto } })
  await api.refreshModels()
  assert.deepEqual(out(), [])
})
