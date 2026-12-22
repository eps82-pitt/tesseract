'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { execFile, execFileSync } = require('node:child_process')
const { createGit, safeFile } = require('../src/engine/git')

function repo(t) {
  const root = fs.mkdtempSync(path.join(__dirname, 'git-'))
  t.after(() => {
    if (path.dirname(root) === __dirname) fs.rmSync(root, { recursive: true, force: true, maxRetries: 3 })
  })
  const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8', windowsHide: true }).trim()
  git('init', '-q', '-b', 'demo')
  git('config', 'core.autocrlf', 'false')
  git('config', 'user.name', 'Test')
  git('config', 'user.email', 'test@example.org')
  git('config', 'commit.gpgsign', 'false')
  const write = (file, data) => fs.writeFileSync(path.join(root, file), data)
  return { root, git, write }
}

test('staged, unstaged, deleted, renamed and untracked files with spaces', async t => {
  const { root, git, write } = repo(t)
  write('old file.txt', 'same\n')
  write('changed.txt', 'one\ntwo\n')
  write('gone.txt', 'gone\n')
  git('add', '.')
  // Use an immutable tree as the comparison base without making a commit.
  const tree = git('write-tree')
  const review = createGit((file, args, options, done) =>
    execFile(file, args.map(a => a === 'HEAD' && !args.includes('symbolic-ref') ? tree : a), options, done), process.env)
  git('mv', 'old file.txt', 'new file.txt')
  write('changed.txt', 'one\nthree\nfour\n')
  fs.unlinkSync(path.join(root, 'gone.txt'))
  write('staged.txt', 'staged\n')
  git('add', 'staged.txt')
  write('新 file.txt', 'abc\ndef')
  const { branch, isGit, files } = await review.changes(root)
  assert.equal(isGit, true)
  assert.equal(branch, 'demo')
  assert.deepEqual(files.sort((a,b) => a.path < b.path ? -1 : 1), [
    { path: 'changed.txt', status: 'modified', additions: 2, deletions: 1 },
    { path: 'gone.txt', status: 'deleted', additions: 0, deletions: 1 },
    { path: 'new file.txt', status: 'renamed', additions: 0, deletions: 0 },
    { path: 'staged.txt', status: 'added', additions: 1, deletions: 0 },
    { path: '新 file.txt', status: 'added', additions: 2, deletions: 0 }
  ])
  assert.match((await review.diff(root, 'new file.txt')).text, /rename from old file.txt\r?\nrename to new file.txt/)
  assert.match((await review.diff(root, '新 file.txt')).text, /\+abc\r?\n\+def/)
  assert.match((await review.diff(root, 'gone.txt')).text, /-gone/)
  assert.match((await review.diff(root, 'changed.txt')).text, /\+four/)
})

test('commit selects literal paths, includes both rename paths and preserves unrelated staged content', async t => {
  const { root: project, git, write } = repo(t)
  const api = createGit(execFile, process.env)
  write('old name', 'original\n')
  write('other', 'start\n')
  write('gone', 'delete me\n')
  git('add', '.')
  git('commit', '-qm', 'base')
  git('mv', 'old name', 'new name')
  write('other', 'staged\n')
  git('add', 'other')
  write('other', 'unstaged\n')
  write('-file & test', 'new\n')
  fs.unlinkSync(path.join(project, 'gone'))
  const message = 'Selected & reviewed\n\nSecond line'
  const commit = files => api.commit({ project, files, message })
  for (const files of [[], ['.'], ['../outside'], ['other', '.git/config'], ['missing'], ['other:stream']]) {
    assert.equal((await commit(files)).ok, false)
  }
  // A new file under the old name must not slip in unseen.
  write('old name', 'private\n')
  assert.match((await commit(['new name'])).error, /Choose both/)
  fs.unlinkSync(path.join(project, 'old name'))
  assert.deepEqual(await commit(['new name', '-file & test', 'gone']), { ok: true })
  assert.equal(git('log', '-1', '--format=%B'), message)
  assert.equal(git('ls-tree', '-r', '--name-only', 'HEAD'), '-file & test\nnew name\nother')
  assert.equal(git('show', 'HEAD:other'), 'start')
  assert.equal(git('show', ':other'), 'staged')
  assert.equal(git('diff', '--cached', '--name-only'), 'other')
  assert.equal(git('diff', '--name-only'), 'other')
})

test('new branch validates names, honors hooks and blocks commits and switches during merge or rebase', async t => {
  const { root: project, git, write } = repo(t)
  const api = createGit(execFile, process.env)
  const branch = name => api.newBranch({ project, name })
  const commit = () => api.commit({ project, files: ['a'], message: 'first' })
  write('a', 'hello')
  for (const name of ['bad name', '-f', '', '../bad', 'ref..name']) assert.equal((await branch(name)).ok, false)
  for (const marker of ['MERGE_HEAD', 'rebase-merge', 'rebase-apply']) {
    write('.git/' + marker, '')
    assert.match((await branch('feature')).error, /merge or rebase/)
    assert.match((await commit()).error, /merge or rebase/)
    assert.equal((await api.gitState(project)).inProgress, true)
    fs.unlinkSync(path.join(project, '.git', marker))
  }
  assert.equal((await api.gitState(project)).inProgress, false)
  git('config', 'core.hooksPath', '.git/hooks')
  write('.git/hooks/pre-commit', '#!/bin/sh\necho "hook blocked" >&2\nexit 1\n')
  fs.chmodSync(path.join(project, '.git/hooks/pre-commit'), 0o755)
  assert.match((await commit()).error, /hook blocked/)
  fs.unlinkSync(path.join(project, '.git/hooks/pre-commit'))
  assert.deepEqual(await commit(), { ok: true })
  assert.deepEqual(await branch('feature/demo'), { ok: true })
  assert.equal((await api.gitState(project)).branch, 'feature/demo')
  git('switch', '--detach', '-q')
  assert.equal((await api.gitState(project)).detached, true)
  assert.equal((await api.push(project)).ok, false)
})

test('push creates upstream, advances it and refuses a non-fast-forward update', async t => {
  const { root, git, write } = repo(t)
  const api = createGit(execFile, process.env)
  const remote = path.join(root, '.git', 'remote.git')
  git('init', '-q', '--bare', remote)
  git('remote', 'add', 'origin', remote)
  write('a', 'first')
  git('add', 'a')
  git('commit', '-qm', 'one')
  const before = await api.gitState(root)
  assert.equal(before.upstream, '')
  assert.equal(before.ahead, 1)
  assert.deepEqual(await api.push(root), { ok: true, pullRequestUrl: '' })
  assert.equal((await api.gitState(root)).upstream, 'origin/demo')
  write('a', 'second')
  git('commit', '-qam', 'two')
  assert.equal((await api.gitState(root)).ahead, 1)
  assert.equal((await api.push(root)).ok, true)
  const second = git('rev-parse', 'HEAD')
  assert.equal(git('--git-dir', remote, 'rev-parse', 'demo'), second)
  git('switch', '-qc', 'diverged', 'HEAD~1')
  git('branch', '--set-upstream-to=origin/demo')
  write('a', 'different')
  git('commit', '-qam', 'diverged')
  const state = await api.gitState(root)
  assert.deepEqual([state.ahead, state.behind], [1, 1])
  git('config', 'remote.origin.push', '+HEAD:refs/heads/demo')
  const result = await api.push(root)
  assert.equal(result.ok, false)
  assert.match(result.error, /remote has newer commits/i)
  assert.equal(git('--git-dir', remote, 'rev-parse', 'demo'), second)
})

test('GitHub state strips credentials and query strings and links only non-default branches', async t => {
  const { root, git } = repo(t)
  const api = createGit(execFile, process.env)
  git('remote', 'add', 'origin', 'https://somebody:private%40key@github.com/team/demo.git?token=hidden')
  const state = await api.gitState(root)
  assert.equal(state.remote, 'https://github.com/team/demo.git')
  assert.equal(state.pullRequestUrl, 'https://github.com/team/demo/compare/demo?expand=1')
  assert.doesNotMatch(JSON.stringify(state), /somebody|private|hidden/)
  git('remote', 'set-url', 'origin', 'git@github.com:team/demo.git')
  assert.equal((await api.gitState(root)).pullRequestUrl, state.pullRequestUrl)
  git('branch', '-m', 'main')
  assert.equal((await api.gitState(root)).pullRequestUrl, '')
})

test('unborn branch, diff byte limit, binary file and non-repository', async t => {
  const { root, git, write } = repo(t)
  const review = createGit(execFile, process.env)
  write('staged.txt', 'new\n')
  git('add', 'staged.txt')
  write('big.txt', '€'.repeat(100000))
  write('bin', Buffer.from([0, 20, 30]))
  const { files } = await review.changes(root)
  assert.equal(files.length, 3)
  assert.equal(files.find(f => f.path === 'bin').additions, 0)
  assert.match((await review.diff(root, 'staged.txt')).text, /new file mode/)
  const { text } = await review.diff(root, 'big.txt')
  assert.ok(Buffer.byteLength(text) <= 204800 && Buffer.byteLength(text) >= 204795)
  assert.ok(!text.includes('\uFFFD'))
  assert.equal((await review.changes(path.join(root, 'nonexistent'))).isGit, false)
})

test('diff rejects traversal, absolute paths, pathspecs and junctions before running Git', async t => {
  const { root } = repo(t)
  const sub = path.join(root, 'sub')
  fs.mkdirSync(sub)
  fs.symlinkSync(root, path.join(sub, 'outside'), 'junction')
  let calls = 0
  const review = createGit(() => { calls++; throw Error() }, process.env)
  for (const file of [null, ['a'], '', '..\\x', '../other', '/etc/passwd', 'C:\\files\\x', 'C:other',
    '\\\\host\\x', 'foo\0bar', ':(glob)*', '.git/config', 'outside/a', 'outside/missing']) {
    assert.equal(safeFile(sub, file), null)
    assert.deepEqual(await review.diff(sub, file), { text: '' })
  }
  assert.equal(calls, 0)
})
