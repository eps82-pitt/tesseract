'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { createStore } = require('../src/engine/store')
const { command, talkSettings } = require('../src/engine/agents')
const { settings } = require('../src/engine/settings')
const { createJob, parser } = require('../src/engine/parse')

const models = { valid: () => true }
const base = { claudeMode: 'acceptEdits', codexMode: 'workspace-write', geminiMode: 'accept-edits', copilotEdits: true }
const line = (agent, options, session = null) => command(agent, { ...base, ...options }, session, null, models, [], { disableBuiltin: true }).join(' ')
const folders = ["C:\\it's here\\a b", 'D:\\two']

test('other folders reach every agent, also when a Codex or free session continues', () => {
  for (const agent of ['claude', 'gemini', 'copilot']) {
    assert.match(line(agent, { folders }), /--add-dir C:\\it's here\\a b --add-dir D:\\two/, agent)
    assert.doesNotMatch(line(agent, {}), /--add-dir/)
  }
  for (const agent of ['codex', 'free']) {
    for (const session of [null, 'abc']) {
      assert.ok(line(agent, { folders }, session).includes("sandbox_workspace_write.writable_roots=['''C:/it's here/a b''','''D:/two''']"), agent)
    }
    assert.doesNotMatch(line(agent, { folders, codexMode: 'read-only' }), /writable_roots/)
  }
})

test('allow everything reaches every agent, and nothing gets it by default', () => {
  const flags = { claude: /--permission-mode bypassPermissions/, gemini: /--dangerously-skip-permissions/, copilot: /--allow-all(?= |$)/ }
  for (const [agent, flag] of Object.entries(flags)) {
    assert.match(line(agent, { everything: true }), flag)
    assert.doesNotMatch(line(agent, {}), flag)
  }
  for (const agent of ['codex', 'free']) {
    const access = options => { const { sandbox, ask } = talkSettings(agent, { ...base, ...options }); return [sandbox, ask] }
    assert.deepEqual(access({ everything: true }), ['danger-full-access', false])
    assert.deepEqual(access({}), ['workspace-write', true])
    assert.deepEqual(access({ codexMode: 'read-only' }), ['read-only', false])
  }
})

test('project access is off at first, checked when saved and kept after a restart', t => {
  const home = fs.mkdtempSync(path.join(__dirname, 'access-'))
  t.after(() => fs.rmSync(home, { recursive: true, force: true }))
  const project = path.join(home, 'dev', 'demo')
  fs.mkdirSync(path.join(project, '.git'), { recursive: true })
  createStore(home)
  const open = () => settings(home, home, models)
  const config = open()
  assert.equal(config.values.projects[project], undefined)
  config.save({ projects: { [project]: { allowEverything: 'yes', folders: ['relative', 3, 'C:\\a"b', home, home] } } })
  assert.deepEqual(config.values.projects[project], { folders: [home] })
  config.save({ projects: { [project]: { allowEverything: true } } })
  assert.deepEqual(open().values.projects[project], { folders: [home], allowEverything: true })
})

test('Allow everything per agent is off at first, kept after a restart and undone when saving fails', t => {
  const home = fs.mkdtempSync(path.join(__dirname, 'access-'))
  t.after(() => fs.rmSync(home, { recursive: true, force: true }))
  const open = () => settings(home, home, models)
  const modes = ({ values: { claudeMode, codexMode, geminiMode, copilotEdits } }) => [claudeMode, codexMode, geminiMode, copilotEdits]
  const config = open()
  assert.deepEqual(modes(config), ['auto', 'workspace-write', 'auto', true])
  config.save({ copilotEdits: false })
  assert.equal(open().values.copilotEdits, false)
  config.save({ claudeMode: 'everything', codexMode: 'everything', geminiMode: 'everything', copilotEdits: 'everything' })
  assert.deepEqual(modes(open()), Array(4).fill('everything'))
  config.save({ claudeMode: 'auto', codexMode: 'read-only', geminiMode: 'plan', copilotEdits: true })
  const blocker = path.join(home, 'settings.json.tmp')
  fs.mkdirSync(blocker)
  assert.throws(() => config.save({ claudeMode: 'everything', copilotEdits: 'everything' }))
  assert.deepEqual(modes(config), ['auto', 'read-only', 'plan', true])
  fs.rmdirSync(blocker)
  assert.deepEqual(modes(open()), ['auto', 'read-only', 'plan', true])
})

test('a command Codex declined shows as blocked', () => {
  const job = createJob('1', 'app', 'codex', 'C:\\x', 'work')
  const stream = parser(job)
  const item = { id: 'a', type: 'command_execution', command: 'del x', status: 'declined', exit_code: null, aggregated_output: '' }
  stream.write(Buffer.from(JSON.stringify({ type: 'item.completed', item }) + '\n'))
  assert.deepEqual([job.steps[0].ok, job.steps[0].blocked], [false, true])
})
