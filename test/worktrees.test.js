'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { execFile, execFileSync } = require('node:child_process')
const { createWorktrees, branchName, folderName } = require('../src/engine/worktrees')

function setup(t) {
  const base = fs.mkdtempSync(path.join(__dirname, 'wt-'))
  const repo = path.join(base, 'repo')
  const worktreesRoot = path.join(base, 'worktrees')
  fs.mkdirSync(repo)
  t.after(() => {
    if (path.dirname(base) === __dirname) fs.rmSync(base, { recursive: true, force: true, maxRetries: 3 })
  })
  const git = (cwd, ...args) => execFileSync('git', args, { cwd, encoding: 'utf8', windowsHide: true }).trim()
  const init = (branch = 'main') => {
    git(repo, 'init', '-q', '-b', branch)
    git(repo, 'config', 'user.email', 'test@example.com')
    git(repo, 'config', 'user.name', 'Test User')
    git(repo, 'config', 'core.autocrlf', 'false')
  }
  const commit = (cwd, file, text, msg = 'commit') => {
    const full = path.join(cwd, file)
    fs.mkdirSync(path.dirname(full), { recursive: true })
    fs.writeFileSync(full, text)
    git(cwd, 'add', file)
    git(cwd, 'commit', '-q', '-m', msg)
  }
  const manager = createWorktrees({
    execFile,
    env: process.env,
    worktreesRoot,
    now: () => Date.parse('2026-12-21T12:00:00Z')
  })
  return { base, repo, worktreesRoot, git, init, commit, manager }
}

test('branchName handles patterns, uniqueness, long, non-English and reserved names', () => {
  const date = Date.parse('2026-12-21T12:00:00Z')
  assert.equal(branchName('{agent}/{title}', { agent: 'Claude', title: 'Fix login bug', date }), 'claude/fix-login-bug')
  assert.equal(branchName('{date}/{agent}/{title}-{date}', { agent: 'codex', title: 'Café', date }), '2026-12-21/codex/cafe-2026-12-21')
  assert.equal(branchName('{agent}/{title}', { agent: 'claude', title: '修复登录问题', date }), 'claude/task')
  assert.equal(branchName('{agent}/{title}', { agent: 'claude', title: 'CON', date }), 'claude/t-con')
  assert.equal(branchName('{agent}/{title}', { agent: 'PRN', title: 'LPT1', date }), 't-prn/t-lpt1')
  assert.equal(branchName('{agent}/{title}', { agent: 'claude', title: 'a'.repeat(200), date }).length <= 100, true)
  const bad = branchName('{agent}/{title}', { agent: 'claude', title: '../foo@{1}.lock', date })
  assert.ok(!bad.includes('..') && !bad.includes('@{') && !bad.endsWith('.lock'))

  const existing = new Set(['Claude/Fix-Login'])
  assert.equal(branchName('{agent}/{title}', { agent: 'claude', title: 'fix login', date, existing }), 'claude/fix-login-2')
  existing.add('claude/fix-login-2')
  assert.equal(branchName('{agent}/{title}', { agent: 'claude', title: 'fix login', date, existing }), 'claude/fix-login-3')
  assert.equal(folderName('CON', 'nul'), 't-con-t-nul')
})

test('create, state, merge and remove preserve branch and warn on dirty main folder', async t => {
  const { repo, git, init, commit, manager } = setup(t)
  init()
  commit(repo, 'app.txt', 'v1\n', 'initial')
  fs.writeFileSync(path.join(repo, 'dirty.txt'), 'unsaved\n')

  const created = await manager.create({ project: repo, id: 'job1', agent: 'claude', title: 'Add feature' })
  assert.equal(created.ok, true)
  assert.equal(created.branch, 'claude/add-feature')
  assert.equal(created.baseBranch, 'main')
  assert.equal(created.hasUncommitted, true)
  assert.match(created.warning, /not carried over/i)
  assert.equal(fs.existsSync(path.join(created.folder, 'dirty.txt')), false)
  assert.equal(fs.existsSync(path.join(created.folder, 'app.txt')), true)

  const dup = await manager.create({ project: repo, id: 'job2', agent: 'claude', title: 'Add feature' })
  assert.equal(dup.ok, true)
  assert.equal(dup.branch, 'claude/add-feature-2')

  fs.writeFileSync(path.join(created.folder, 'wip.txt'), 'draft\n')
  commit(created.folder, 'feature.txt', 'hello\n', 'add feature')
  const st = await manager.status({ worktree: created.path, project: repo })
  assert.deepEqual(st, { ok: true, missing: false, uncommitted: 1, unmerged: 1, branch: 'claude/add-feature' })

  const dirtyMerge = await manager.merge({ worktree: created.path, project: repo })
  assert.equal(dirtyMerge.ok, false)
  assert.match(dirtyMerge.error, /uncommitted/i)

  fs.unlinkSync(path.join(repo, 'dirty.txt'))
  const before = git(repo, 'rev-parse', 'HEAD')
  const unsaved = await manager.merge({ worktree: created.path, project: repo })
  assert.equal(unsaved.ok, false)
  assert.equal(unsaved.needsCommit, true)
  assert.equal(git(repo, 'rev-parse', 'HEAD'), before)
  fs.unlinkSync(path.join(created.folder, 'wip.txt'))
  const merged = await manager.merge({ worktree: created.path, project: repo })
  assert.equal(merged.ok, true)
  assert.equal(merged.branch, 'main')
  assert.equal(fs.readFileSync(path.join(repo, 'feature.txt'), 'utf8'), 'hello\n')

  fs.writeFileSync(path.join(created.folder, 'wip.txt'), 'draft\n')
  const refuse = await manager.remove({ worktree: created.path, project: repo })
  assert.equal(refuse.ok, false)
  assert.equal(refuse.needsConfirm, true)
  assert.match(refuse.error, /1 uncommitted change/)

  const removed = await manager.remove({ worktree: created.path, project: repo, confirmed: true })
  assert.equal(removed.ok, true)
  assert.equal(fs.existsSync(created.path), false)
  assert.match(git(repo, 'branch', '--list', created.branch), /claude\/add-feature/)

  const clean = await manager.remove({ worktree: dup.path, project: repo })
  assert.equal(clean.ok, true)
})

test('remove refuses unmerged commits until confirmed and handles missing folders', async t => {
  const { repo, git, init, commit, manager } = setup(t)
  init()
  commit(repo, 'a.txt', 'one\n')
  const wt = await manager.create({ project: repo, id: 'u1', agent: 'codex', title: 'Work' })
  commit(wt.folder, 'b.txt', 'two\n')
  const refuse = await manager.remove({ worktree: wt.path, project: repo })
  assert.equal(refuse.ok, false)
  assert.equal(refuse.needsConfirm, true)
  assert.equal(refuse.unmerged, 1)
  assert.match(refuse.error, /1 unmerged commit/)

  const ok = await manager.remove({ worktree: wt.path, project: repo, confirmed: true })
  assert.equal(ok.ok, true)
  assert.ok(git(repo, 'branch', '--list', wt.branch).includes(wt.branch))

  const wt2 = await manager.create({ project: repo, id: 'u2', agent: 'codex', title: 'Gone' })
  fs.rmSync(wt2.path, { recursive: true, force: true })
  const missing = await manager.status({ worktree: wt2.path, project: repo })
  assert.equal(missing.missing, true)
  assert.equal((await manager.remove({ worktree: wt2.path, project: repo })).ok, true)
})

test('merge aborts on conflict and verifies main folder is unchanged', async t => {
  const { repo, git, init, commit, manager } = setup(t)
  init()
  commit(repo, 'shared.txt', 'base\n', 'base')
  const wt = await manager.create({ project: repo, id: 'c1', agent: 'claude', title: 'Conflict' })
  commit(wt.folder, 'shared.txt', 'from-branch\n', 'branch edit')
  commit(repo, 'shared.txt', 'from-main\n', 'main edit')
  const beforeHead = git(repo, 'rev-parse', 'HEAD')

  const res = await manager.merge({ worktree: wt.path, project: repo })
  assert.equal(res.ok, false)
  assert.equal(res.conflict, true)
  assert.equal(res.verified, true)
  assert.equal(git(repo, 'rev-parse', 'HEAD'), beforeHead)
  assert.equal(git(repo, 'status', '--porcelain'), '')
  assert.equal(fs.existsSync(path.join(repo, '.git', 'MERGE_HEAD')), false)
  assert.equal(fs.readFileSync(path.join(repo, 'shared.txt'), 'utf8'), 'from-main\n')

  fs.writeFileSync(path.join(repo, '.git', 'MERGE_HEAD'), beforeHead + '\n')
  const busy = await manager.merge({ worktree: wt.path, project: repo })
  assert.equal(busy.ok, false)
  assert.match(busy.error, /merge.*in progress/i)
  fs.unlinkSync(path.join(repo, '.git', 'MERGE_HEAD'))

  fs.mkdirSync(path.join(repo, '.git', 'rebase-merge'))
  const rebasing = await manager.merge({ worktree: wt.path, project: repo })
  assert.equal(rebasing.ok, false)
  assert.match(rebasing.error, /rebase.*in progress/i)
})

test('handles no commits, detached HEAD and subfolder projects', async t => {
  const { repo, git, init, commit, manager } = setup(t)
  init()
  const empty = await manager.create({ project: repo, id: 'e1', agent: 'claude', title: 'Empty' })
  assert.equal(empty.ok, false)
  assert.match(empty.error, /no commits/i)

  commit(repo, 'sub/file.txt', 'hi\n', 'initial')
  const sub = path.join(repo, 'sub')
  const subWt = await manager.create({ project: sub, id: 's1', agent: 'claude', title: 'Sub' })
  assert.equal(subWt.ok, true)
  assert.equal(subWt.prefix, 'sub/')
  assert.equal(subWt.folder, path.join(subWt.path, 'sub'))
  assert.equal(fs.readFileSync(path.join(subWt.folder, 'file.txt'), 'utf8'), 'hi\n')

  const head = git(repo, 'rev-parse', 'HEAD')
  git(repo, 'checkout', '-q', '--detach', head)
  const detached = await manager.create({ project: repo, id: 'd1', agent: 'codex', title: 'Detached' })
  assert.equal(detached.ok, true)
  assert.equal(detached.baseBranch, null)
  assert.equal(detached.baseCommit, head)
  const mergeDetached = await manager.merge({ worktree: detached.path, project: repo })
  assert.equal(mergeDetached.ok, false)
  assert.match(mergeDetached.error, /detached/i)
})

test('refuses paths outside worktrees root and links', async t => {
  const { base, repo, worktreesRoot, init, commit, manager } = setup(t)
  init()
  commit(repo, 'a.txt', 'x\n')
  const outside = path.join(base, 'outside')
  fs.mkdirSync(outside)
  assert.equal((await manager.status({ worktree: outside })).ok, false)
  assert.equal((await manager.merge({ worktree: outside, project: repo })).ok, false)
  assert.equal((await manager.remove({ worktree: outside, project: repo, confirmed: true })).ok, false)

  fs.mkdirSync(worktreesRoot, { recursive: true })
  const link = path.join(worktreesRoot, 'linked')
  fs.symlinkSync(outside, link, 'junction')
  assert.equal((await manager.status({ worktree: link })).ok, false)
  assert.equal((await manager.remove({ worktree: link, project: repo, confirmed: true })).ok, false)

  const repoLink = path.join(base, 'repo-link')
  fs.symlinkSync(repo, repoLink, 'junction')
  assert.equal((await manager.create({ project: repoLink, id: 'l1', agent: 'claude', title: 'Link' })).ok, false)
})

test('ignored task files require confirmation and switching the task branch blocks merge', async t => {
  const { repo, init, commit, manager, git } = setup(t)
  init()
  commit(repo, '.gitignore', 'ignored\n')
  const copy = await manager.create({ project: repo, id: 'safe', agent: 'codex', title: 'Safety' })
  fs.writeFileSync(path.join(copy.folder, 'ignored'), 'keep')
  const input = { project: repo, worktree: copy.path, branch: copy.branch }
  assert.equal((await manager.remove(input)).needsConfirm, true)
  assert.ok(fs.existsSync(path.join(copy.folder, 'ignored')))
  git(copy.folder, 'switch', '-qc', 'moved')
  assert.equal((await manager.merge(input)).ok, false)
  assert.equal((await manager.remove({ ...input, confirmed: true })).ok, false)
  assert.ok(fs.existsSync(path.join(copy.folder, 'ignored')))
  assert.equal(git(repo, 'branch', '--show-current'), 'main')
})

