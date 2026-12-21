'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { execFile } = require('node:child_process')
const { createEngine } = require('../src/engine/jobs')

function fixture(t, git = execFile) {
  const home = fs.mkdtempSync(path.join(__dirname, 'projects-'))
  const options = { home, data: path.join(home, 'data'), agents: [], execFile: git }
  const engine = createEngine(options)
  t.after(() => {
    engine.close()
    if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  return { api: engine.api, home, options }
}

test('newProject rejects forbidden characters, reserved Windows names and ambiguous endings', async t => {
  const { api, home } = fixture(t)
  for (const name of [null, 1, [], {}, '', ' ', '.', '..', 'a..b', 'hello.', 'hello ', 'x. ', 'x .',
    'a\tb', 'a\0b', 'a\nb', ...[...'<>"|:?*'].map(c => 'a' + c + 'b'), 'con', 'PRN.txt', 'cOn .txt',
    'AUX', 'nul.TXT', 'com1', 'COM9.py', 'Lpt3.log', 'LPT¹', 'COM²', 'CONOUT$', 'CONIN$']) {
    assert.equal((await api.newProject(name)).ok, false, JSON.stringify(name))
  }
  assert.ok(!fs.existsSync(path.join(home, 'dev')))
})

test('newProject rejects path escapes, absolute paths, nested paths and invalid root settings', async t => {
  const { api, home } = fixture(t)
  for (const root of [null, true, [], 'relative', '../parent', home + '\0']) {
    assert.equal(api.saveSettings({ projectsFolder: root }).projectsFolder, path.join(home, 'dev'))
  }
  for (const name of ['../outside', '..\\outside', 'a/b', 'a\\b', '\\\\host\\dir', 'C:other', path.join(home, 'outside')]) {
    assert.equal((await api.newProject(name)).ok, false)
  }
  assert.deepEqual(fs.readdirSync(home), ['data'])
})

test('newProject creates a Git repository once, remembers its folder and never overwrites', async t => {
  const { api, home, options } = fixture(t)
  const root = path.join(home, 'new projects')
  api.saveSettings({ projectsFolder: root })
  const name = 'A & B', project = path.join(root, name)
  const results = await Promise.all([api.newProject(name), api.newProject(name)])
  assert.deepEqual(results[0], { ok: true, path: project })
  assert.equal(results[1].ok, false)
  assert.match(results[1].error, /exists/)
  assert.equal((await api.changes(project)).isGit, true)
  fs.mkdirSync(path.join(root, 'existing'))
  fs.writeFileSync(path.join(root, 'existing', 'keep'), 'unchanged')
  assert.equal((await api.newProject('existing')).ok, false)
  assert.deepEqual(fs.readdirSync(path.join(root, 'existing')), ['keep'])
  assert.equal(fs.readFileSync(path.join(root, 'existing', 'keep'), 'utf8'), 'unchanged')
  const reopened = createEngine(options)
  assert.equal(reopened.api.state().settings.projectsFolder, root)
  assert.deepEqual(reopened.api.state().projects, [{ name, path: project, isGit: true }])
  reopened.close()
})

test('failed git init is reported without registering a project or deleting files', async t => {
  const { api, home } = fixture(t, (_file, _args, { cwd }, done) => {
    fs.writeFileSync(path.join(cwd, 'keep'), 'unchanged')
    done(Error('Git not installed'))
  })
  const result = await api.newProject('demo')
  assert.equal(result.ok, false)
  assert.match(result.error, /Git/)
  assert.deepEqual(api.state().projects, [])
  assert.ok(fs.existsSync(path.join(home, 'dev', 'demo', 'keep')))
})
