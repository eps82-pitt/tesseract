'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { execFile, execFileSync } = require('node:child_process')
const { createEngine } = require('../src/engine/jobs')
const { safeFile } = require('../src/engine/git')

async function fixture(t, options = {}) {
  const home = fs.mkdtempSync(path.join(__dirname, 'workspace-'))
  const project = path.join(home, 'project')
  const data = path.join(home, 'data')
  fs.mkdirSync(project)
  const engine = createEngine({ home, data, execFile, agents: [], windowOpen: () => false,
    pickFolder: async () => project, ...options })
  t.after(() => {
    engine.close()
    if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  await engine.api.addProject()
  const write = (name, text) => fs.writeFileSync(path.join(project, name), text)
  const git = (...args) => execFileSync('git', args, { cwd: project, windowsHide: true })
  return { ...engine, home, data, project, write, git }
}

test('workspace bridge checks arity, project membership, device names, streams and junctions', async t => {
  const { api, home, project, write } = await fixture(t)
  const methods = { files: 1, readFile: 2, writeFile: 1, search: 1, termOpen: 1, termInput: 1, termClose: 1,
    termResize: 1, terminals: 0, attach: 1, pickFiles: 0, closeNow: 0, gitState: 1, commit: 1, push: 1, newBranch: 1 }
  for (const [name, count] of Object.entries(methods)) assert.equal(api[name].length, count, name)
  for (const name of ['files', 'readFile', 'gitState', 'push']) assert.equal((await api[name](home)).ok, false)
  for (const name of ['writeFile', 'search', 'termOpen', 'commit', 'newBranch']) {
    assert.equal((await api[name]({ project: home })).ok, false)
    assert.equal((await api[name](null)).ok, false)
  }
  write('a', 'inside')
  fs.writeFileSync(path.join(home, 'b'), 'outside')
  fs.symlinkSync(home, path.join(project, 'link'), 'junction')
  fs.linkSync(path.join(home, 'b'), path.join(project, 'hardlink'))
  for (const file of ['link/b', 'hardlink', '../b', 'a:stream', 'a::$DATA', '.git/config', 'NUL', 'aux.txt',
    'CON .txt', 'COM1', 'lpt².txt', 'a.', 'CONOUT$', 'dir/prn', 'dir/.. /b', '\\\\?\\C:\\file']) {
    assert.equal(safeFile(project, file), null, file)
    assert.equal(api.readFile(project, file).ok, false)
    assert.equal(api.writeFile({ project, path: file, text: 'bad', stamp: 'x' }).ok, false)
  }
  assert.deepEqual((await api.files(project)).files, ['a'])
  assert.deepEqual((await api.search({ project, text: 'outside', matchCase: false })).results, [])
  assert.equal(fs.readFileSync(path.join(home, 'b'), 'utf8'), 'outside')
})

test('save preserves BOM and CRLF, detects stale reads and keeps originals on rename failure', async t => {
  const { api, project, write } = await fixture(t)
  const file = path.join(project, 'a')
  const read = () => api.readFile(project, 'a')
  const save = (stamp, text) => api.writeFile({ project, path: 'a', stamp, text })
  write('a', '\uFEFFone\r\ntwo\r\n')
  const original = read()
  assert.equal(original.text, 'one\r\ntwo\r\n')
  const next = save(original.stamp, 'three\nfour\n')
  assert.equal(next.ok, true)
  assert.equal(next.stamp, read().stamp)
  assert.equal(fs.readFileSync(file, 'utf8'), '\uFEFFthree\r\nfour\r\n')
  write('a', 'external change')
  assert.equal(save(next.stamp, 'oops').conflict, true)
  assert.equal(read().text, 'external change')
  const rename = t.mock.method(fs, 'renameSync', () => { throw Error('locked') })
  assert.equal(save(read().stamp, 'oops').ok, false)
  rename.mock.restore()
  assert.deepEqual(fs.readdirSync(project), ['a'])
  assert.equal(read().text, 'external change')
  assert.equal(save(read().stamp, 'chosen overwrite').ok, true)
  assert.equal(read().text, 'chosen overwrite')
  fs.unlinkSync(file)
  assert.equal(save(next.stamp, 'oops').ok, false)
  assert.equal(fs.existsSync(file), false)
})

test('invalid UTF-8, binary, large files and images are read only', async t => {
  const { api, project, write } = await fixture(t)
  for (const [file, data, kind] of [
    ['invalid', Buffer.from([0xc0, 0xff]), 'binary'], ['zero', 'a\0b', 'binary'],
    ['large', Buffer.alloc(1024 * 1024 + 1), 'large'], ['preview.png', Buffer.from([1, 2, 3]), 'image'],
    ['large.png', Buffer.alloc(5 * 1024 * 1024 + 1), 'large']
  ]) {
    write(file, data)
    const result = api.readFile(project, file)
    assert.equal(result.kind, kind)
    if (kind === 'image') assert.equal(result.url, 'data:image/png;base64,AQID')
    assert.equal(api.writeFile({ project, path: file, stamp: result.stamp, text: 'change' }).ok, false)
  }
})

for (const repo of [false, true]) test('literal text search and lazy file list, Git=' + repo, async t => {
  const { api, project, write, git } = await fixture(t)
  if (repo) git('init', '-q')
  fs.mkdirSync(path.join(project, 'sub folder'))
  fs.mkdirSync(path.join(project, 'node_modules'))
  write('.gitignore', 'ignored\nnode_modules/\n')
  write('ignored', '-a.b')
  write('node_modules/dep', '-a.b')
  write('sub folder/tracked', 'first\r\n-A.B\r\n-axb')
  write('deleted', 'missing')
  if (repo) git('add', 'sub folder', 'deleted')
  fs.unlinkSync(path.join(project, 'deleted'))
  write('untracked', '-a.b' + 'x'.repeat(500))
  const listing = await api.files(project)
  assert.equal(listing.truncated, false)
  assert.deepEqual(listing.files.sort(), ['.gitignore', ...(repo ? [] : ['ignored']), 'sub folder/tracked', 'untracked'])
  const search = matchCase => api.search({ project, text: '-a.b', matchCase })
  const found = await search(false)
  assert.equal(found.ok, true, found.error)
  assert.equal(found.results.length, 2)
  assert.deepEqual(found.results.find(r => r.line === 2), { path: 'sub folder/tracked', line: 2, text: '-A.B' })
  assert.equal(found.results.find(r => r.line === 1).text.length, 300)
  assert.equal((await search(true)).results.length, 1)
  write('many', '-a.b\n'.repeat(1100))
  const many = await search(true)
  assert.equal(many.truncated, true)
  assert.equal(many.results.length, 1000)
})

test('picker and paste enforce attachment limits, copy content and expire only old copies', async t => {
  let paths
  const { api, project, data, write, start } = await fixture(t, { pickFiles: async () => paths })
  write('photo.png', 'example')
  paths = [path.join(project, 'photo.png')]
  const picked = await api.pickFiles()
  assert.equal(picked.files[0].image, true)
  const dir = path.join(data, 'attachments')
  const old = path.join(dir, picked.files[0].id + '.png')
  write('photo.png', 'changed')
  assert.equal(fs.readFileSync(old, 'utf8'), 'example')
  fs.utimesSync(old, new Date(0), new Date(0))
  paths = Array(11).fill(paths[0])
  assert.equal((await api.pickFiles()).ok, false)
  for (const input of [null, { name: '../file', data: Buffer.alloc(0) }, { name: 'x', data: [1] },
    { name: 'large', data: Buffer.alloc(20 * 1024 * 1024 + 1) }]) assert.equal(api.attach(input).ok, false)
  const fresh = api.attach({ name: 'name.bad&ext', data: Buffer.from('ok') }).file
  await start()
  assert.deepEqual(fs.readdirSync(dir), [fresh.id])
})

test('terminal batches events, applies backpressure, restores UTF-8 and kills only its own shell', async t => {
  const shells = [], events = []
  const pty = { spawn(file, args, options) {
    const shell = {
      file, args, options, killed: 0,
      onData(fn) { this.data = fn }, onExit(fn) { this.exit = fn },
      pause() { this.paused = true }, resume() { this.paused = false },
      write(data) { this.input = data }, resize(cols, rows) { this.size = [cols, rows] },
      kill() { this.killed++; this.exit({ exitCode: 7 }) }
    }
    shells.push(shell)
    return shell
  } }
  const { api, project, close } = await fixture(t, {
    env: { CLAUDECODE: '1', CLAUDE_CODE_X: '1', KEEP: 'yes' }, pty, update: event => events.push(event)
  })
  events.length = 0
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const open = () => api.termOpen({ project, cols: 80, rows: 24 })
  assert.equal(api.termOpen({ project, cols: -1, rows: 10 }).ok, false)
  const { id } = open()
  const other = open()
  const shell = shells[0]
  assert.match(shell.file, /powershell\.exe$/)
  assert.deepEqual(shell.args, ['-NoLogo'])
  assert.equal(shell.options.cwd, project)
  assert.deepEqual(shell.options.env, { KEEP: 'yes' })
  assert.equal(api.termInput({ id, data: '\x03' }).ok, true)
  assert.equal(shell.input, '\x03')
  assert.equal(api.termResize({ id, cols: 20, rows: 10 }).ok, true)
  assert.deepEqual(shell.size, [20, 10])
  assert.equal(api.termResize({ id, cols: 0, rows: 10 }).ok, false)
  shell.data('a')
  shell.data('b')
  assert.equal(events.length, 0)
  t.mock.timers.tick(16)
  assert.deepEqual(events, [{ type: 'term', id, data: 'ab' }])
  shell.data('中'.repeat(360000))
  assert.equal(shell.paused, true)
  t.mock.timers.tick(16)
  assert.equal(shell.paused, false)
  const buffer = api.terminals()[0].buffer
  assert.ok(Buffer.byteLength(buffer) <= 204800 && buffer.length > 68000 && !buffer.includes('\ufffd'))
  for (let i = 2; i < 8; i++) assert.equal(open().ok, true)
  assert.equal(open().ok, false)
  shell.data('end')
  assert.equal(api.termClose(id).ok, true)
  assert.equal(api.termClose(id).ok, false)
  assert.equal(api.termInput({ id, data: 'x' }).ok, false)
  assert.equal(shells[1].killed, 0)
  assert.equal(api.terminals()[0].id, other.id)
  assert.deepEqual(events.slice(-2), [{ type: 'term', id, data: 'end' }, { type: 'term-exit', id, code: 7 }])
  close()
  assert.ok(shells.every(item => item.killed === 1))
})

test('saving retries while Windows briefly locks the file, and still reports a lasting problem', t => {
  const { replaceFile } = require('../src/engine/store')
  let calls = 0
  const rename = t.mock.method(fs, 'renameSync', () => {
    if (++calls < 3) throw Object.assign(Error('locked'), { code: 'EPERM' })
  })
  replaceFile('a', 'b')
  assert.equal(calls, 3)
  rename.mock.mockImplementation(() => { throw Object.assign(Error('full'), { code: 'ENOSPC' }) })
  assert.throws(() => replaceFile('a', 'b'), { code: 'ENOSPC' })
})

test('an unanswered chat is running only while its program is open', async t => {
  const { createWatcher } = require('../src/engine/watch')
  const home = fs.mkdtempSync(path.join(__dirname, 'workspace-'))
  t.after(() => fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 }))
  const chats = path.join(home, '.claude', 'projects', 'demo'), open = path.join(home, '.claude', 'sessions')
  fs.mkdirSync(chats, { recursive: true })
  fs.mkdirSync(open)
  const row = JSON.stringify({ type: 'user', cwd: home, timestamp: new Date().toISOString(), message: { content: 'ok' } }) + '\n'
  for (const id of ['live', 'closed', 'crashed', 'fresh', 'interrupted']) {
    const file = path.join(chats, id + '.jsonl')
    fs.writeFileSync(file, row)
    const at = Date.now() / 1000 - (id === 'fresh' ? 60 : 600)
    fs.utimesSync(file, at, at)
  }
  fs.writeFileSync(path.join(open, '1.json'), JSON.stringify({ pid: process.pid, sessionId: 'live' }))
  fs.writeFileSync(path.join(open, '2.json'), JSON.stringify({ pid: 2 ** 31 - 1, sessionId: 'crashed' }))
  fs.writeFileSync(path.join(open, '3.json'), '{half')
  const chat = status => fs.writeFileSync(path.join(open, '4.json'), JSON.stringify({ pid: process.pid, sessionId: 'interrupted', status }))
  chat('idle')
  const store = { ignored: new Set(), sessions: new Map(), jobs: new Map() }
  const watcher = createWatcher(home, store, job => job && store.jobs.set(job.id, job))
  const status = () => Object.fromEntries([...store.jobs.values()].map(j => [j.id.slice(9), j.status]))
  await watcher.scan()
  assert.deepEqual(status(), { live: 'running', closed: 'stopped', crashed: 'stopped', fresh: 'running', interrupted: 'stopped' })
  chat('busy')
  await watcher.scan()
  assert.equal(status().interrupted, 'running')
  fs.rmSync(path.join(open, '1.json'))
  await watcher.scan()
  assert.equal(status().live, 'stopped')
})

test('a finished update keeps its output until its tab is closed, and only a running one blocks closing', () => {
  const { createTerminals } = require('../src/engine/terminals')
  const events = [], codes = [], shells = []
  const pty = { spawn: () => {
    const shell = { onData(fn) { this.data = fn }, onExit(fn) { this.exit = fn }, kill() { assert.fail('Already ended') } }
    shells.push(shell)
    return shell
  } }
  const terms = createTerminals({ env: {}, pty, update: e => events.push(e) })
  const open = () => terms.termOpen({ project: 'p', cols: 80, rows: 24 }, { file: 'npm', args: [], name: 'Update', onExit: c => codes.push(c) })
  const { id } = open()
  assert.equal(terms.working(), 1)
  shells[0].data('added 1 package')
  shells[0].exit({ exitCode: 1 })
  assert.equal(terms.working(), 0)
  assert.deepEqual(codes, [1])
  assert.match(terms.terminals()[0].buffer, /added 1 package[^]*error \(code 1\)/)
  assert.deepEqual(events.at(-1), { type: 'term-exit', id, code: 1, keep: true })
  assert.equal(terms.termInput({ id, data: 'x' }).ok, true)
  for (let i = 1; i < 8; i++) open()
  assert.equal(open().ok, true, 'a finished tab makes room')
  assert.equal(terms.terminals().some(t => t.id === id), false)
})
