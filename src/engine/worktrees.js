'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { cleanEnv } = require('./agents')

const maxBranchLen = 100
const maxSegmentLen = 40
const reservedWin = /^(con|prn|aux|nul|conin\$|conout\$|clock\$|(?:com|lpt)[1-9¹²³])(\.|$)/i

function safeSegment(value, fallback = 'task', maxLen = maxSegmentLen) {
  const cleaned = String(value ?? '')
    .normalize('NFKD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .replace(/^\.+|\.+$/g, '')
    .slice(0, maxLen)
    .replace(/[-.]+$/g, '')
    .replace(/(?:\.lock)+$/i, '')
    .replace(/[-.]+$/g, '')
  const base = cleaned || fallback
  return reservedWin.test(base) ? ('t-' + base).slice(0, maxLen) : base
}

function formatDate(date) {
  const d = date instanceof Date ? date : new Date(date ?? Date.now())
  if (!Number.isFinite(d.getTime())) return new Date().toISOString().slice(0, 10)
  return d.toISOString().slice(0, 10)
}

function trimBranch(name, limit = maxBranchLen) {
  return name.slice(0, limit).replace(/[/.-]+$/g, '').replace(/\.lock(?=\/|$)/gi, '') || 'task'
}

function makeTaken(existing) {
  if (typeof existing === 'function') return name => Boolean(existing(name))
  if (!existing) return () => false
  const lower = new Set([...existing].map(name => String(name).toLowerCase()))
  return name => lower.has(name.toLowerCase())
}

function branchName(pattern, { agent, title, date, existing } = {}) {
  const raw = typeof pattern === 'string' && pattern.trim() ? pattern : '{agent}/{title}'
  const tokens = {
    agent: safeSegment(agent, 'agent', 24),
    title: safeSegment(title, 'task', maxSegmentLen),
    date: formatDate(date)
  }
  const parts = raw.split('/').map(part => {
    const filled = part.replace(/\{(agent|title|date)\}/g, (_, key) => tokens[key])
    const literal = part.match(/^\{(agent|title|date)\}$/) ? filled : safeSegment(filled, '', maxBranchLen)
    return literal
  }).filter(Boolean)
  const base = trimBranch(parts.length ? parts.join('/') : 'task')
  const taken = makeTaken(existing)
  if (!taken(base)) return base
  for (let n = 2; n < 10000; n++) {
    const suffix = '-' + n
    const candidate = trimBranch(base, maxBranchLen - suffix.length) + suffix
    if (!taken(candidate)) return candidate
  }
  throw Error('Could not choose a unique branch name.')
}

function folderName(project, id) {
  return safeSegment(project, 'project', 24) + '-' + safeSegment(id, 'task', 8)
}

function isLink(target) {
  return Boolean(fs.lstatSync(target, { throwIfNoEntry: false })?.isSymbolicLink())
}

function assertSafeDir(root, dir) {
  if (typeof root !== 'string' || !root || root.includes('\0')
    || typeof dir !== 'string' || !dir || dir.includes('\0')) {
    throw Error('Invalid worktree folder path.')
  }
  const rootAbs = path.resolve(root)
  const dirAbs = path.resolve(dir)
  if (isLink(rootAbs)) throw Error('The worktrees folder cannot be a link.')
  const rel = path.relative(rootAbs, dirAbs)
  if (!rel || path.isAbsolute(rel) || rel === '..' || rel.startsWith('..' + path.sep)) {
    throw Error('Worktree folder is outside the worktrees root.')
  }
  const parts = rel.split(path.sep)
  if (parts.some(p => !p || p === '.' || p === '..' || reservedWin.test(p))) {
    throw Error('Worktree folder name is not allowed.')
  }
  let current = rootAbs
  for (const part of parts) {
    current = path.join(current, part)
    if (isLink(current)) throw Error('Refusing to use a linked folder inside worktrees.')
  }
  return dirAbs
}

function plural(count, one, many) {
  return count + ' ' + (count === 1 ? one : many)
}

function createWorktrees({ execFile, env = process.env, worktreesRoot, now = () => Date.now() }) {
  function run(cwd, args) {
    return new Promise((resolve, reject) => {
      execFile('git', ['--no-optional-locks', '-c', 'core.quotePath=false', '-c', 'core.longpaths=true', ...args],
        { cwd, env: { ...cleanEnv(env), GIT_TERMINAL_PROMPT: '0' }, windowsHide: true,
          encoding: 'utf8', timeout: 30000, maxBuffer: 8 * 1024 * 1024 },
        (err, stdout, stderr) => {
          if (err) {
            err.stdout = String(stdout ?? '')
            err.stderr = String(stderr ?? '')
            reject(err)
          } else {
            resolve({ stdout: String(stdout ?? ''), stderr: String(stderr ?? '') })
          }
        })
    })
  }

  async function inProgress(cwd) {
    const { stdout } = await run(cwd, ['rev-parse', '--git-dir'])
    const gitDir = path.resolve(cwd, stdout.trim())
    if (fs.existsSync(path.join(gitDir, 'MERGE_HEAD'))) return 'merge'
    if (fs.existsSync(path.join(gitDir, 'rebase-merge'))
      || fs.existsSync(path.join(gitDir, 'rebase-apply'))) return 'rebase'
    return null
  }

  async function repoInfo(folder) {
    const top = await run(folder, ['rev-parse', '--show-toplevel']).then(r => r.stdout.trim(), () => null)
    if (!top) return null
    const [prefixRes, headRes, branchRes] = await Promise.all([
      run(folder, ['rev-parse', '--show-prefix']).catch(() => ({ stdout: '' })),
      run(folder, ['rev-parse', '--verify', 'HEAD']).catch(() => null),
      run(folder, ['symbolic-ref', '--short', '-q', 'HEAD']).catch(() => null)
    ])
    return {
      top,
      prefix: prefixRes.stdout.trim(),
      hasCommits: Boolean(headRes),
      head: headRes?.stdout.trim() || null,
      branch: branchRes?.stdout.trim() || null
    }
  }

  async function dirtyLines(cwd, ignored = false) {
    const { stdout } = await run(cwd, ['status', '--porcelain', '-uall', ...(ignored ? ['--ignored=matching'] : [])])
    return stdout.split(/\r?\n/).filter(Boolean)
  }

  async function create({ project, id, title, agent, pattern, confirmed = true }) {
    try {
      if (typeof project !== 'string' || !project || isLink(project)) {
        return { ok: false, error: 'Project folder is invalid or a link.' }
      }
      if (!fs.existsSync(project)) return { ok: false, error: 'Project folder does not exist.' }
      const info = await repoInfo(project)
      if (!info) return { ok: false, error: fs.existsSync(path.join(project, '.git')) ? 'Git could not open this repository. Check that Git is installed.' : 'This folder is not a Git repository.' }
      if (!info.hasCommits) {
        return { ok: false, error: 'This repository has no commits yet. Make a first commit before creating a branch copy.' }
      }
      const rootAbs = path.resolve(worktreesRoot)
      if (isLink(rootAbs)) return { ok: false, error: 'The worktrees folder cannot be a link.' }
      fs.mkdirSync(rootAbs, { recursive: true })
      const name = folderName(path.basename(project), id)
      const worktreePath = assertSafeDir(rootAbs, path.join(rootAbs, name))
      if (fs.existsSync(worktreePath)) {
        return { ok: false, error: 'A branch copy for this task already exists.' }
      }
      const [statusLines, refs] = await Promise.all([
        dirtyLines(info.top),
        run(info.top, ['for-each-ref', '--format=%(refname:short)', 'refs/heads'])
      ])
      if (statusLines.length && !confirmed) {
        return { ok: false, needsConfirm: true, error: 'Uncommitted changes in the main folder will not be carried over.' }
      }
      const existing = new Set(refs.stdout.split(/\r?\n/).filter(Boolean))
      const branch = branchName(pattern, { agent, title, date: now(), existing })
      await run(info.top, ['worktree', 'add', '-b', branch, '--', worktreePath, 'HEAD'])
      const subParts = info.prefix ? info.prefix.split('/').filter(Boolean) : []
      const folder = subParts.length ? assertSafeDir(rootAbs, path.join(worktreePath, ...subParts)) : worktreePath
      const hasUncommitted = statusLines.length > 0
      return {
        ok: true,
        path: worktreePath,
        folder,
        branch,
        baseCommit: info.head,
        baseBranch: info.branch,
        prefix: info.prefix,
        hasUncommitted,
        warning: hasUncommitted ? 'Uncommitted changes in the main folder were not carried over.' : ''
      }
    } catch (err) {
      return { ok: false, error: err.stderr?.trim() || err.message || 'Could not create branch copy.' }
    }
  }

  async function status({ worktree, branch, project, baseBranch } = {}) {
    let target
    try { target = assertSafeDir(worktreesRoot, worktree) }
    catch (err) { return { ok: false, error: err.message } }
    if (!fs.existsSync(target)) {
      return { ok: true, missing: true, uncommitted: 0, unmerged: 0, branch: branch || null }
    }
    const info = await repoInfo(target)
    if (!info) return { ok: true, missing: true, uncommitted: 0, unmerged: 0, branch: branch || null }
    if (branch && info.branch !== branch) {
      return { ok: false, error: 'The task branch changed. Switch the copy back to its original branch before removal.' }
    }
    const [lines, compareRef] = await Promise.all([
      dirtyLines(target, true),
      project ? run(project, ['rev-parse', '--verify', 'HEAD']).then(r => r.stdout.trim(), () => null)
        : Promise.resolve(baseBranch || null)
    ])
    if (project && !compareRef) return { ok: false, error: 'Could not check the main commit. The copy was kept.' }
    let unmerged = 0
    if (info.hasCommits && compareRef) {
      const count = await run(target, ['rev-list', '--count', compareRef + '..HEAD']).catch(() => null)
      if (!count || !/^\d+$/.test(count.stdout.trim())) return { ok: false, error: 'Could not check for unmerged commits.' }
      unmerged = Number(count.stdout.trim())
    }
    return { ok: true, missing: false, uncommitted: lines.length, unmerged, branch: info.branch || branch || null }
  }

  async function merge({ worktree, project, branch } = {}) {
    let target
    try { target = assertSafeDir(worktreesRoot, worktree) }
    catch (err) { return { ok: false, error: err.message } }
    if (typeof project !== 'string' || !project || isLink(project)) {
      return { ok: false, error: 'Project folder is invalid or a link.' }
    }
    if (!fs.existsSync(target)) return { ok: false, error: 'The branch copy folder is missing.' }
    const mainInfo = await repoInfo(project)
    if (!mainInfo) return { ok: false, error: 'The main folder is not a Git repository.' }
    if (!mainInfo.hasCommits) return { ok: false, error: 'The main repository has no commits yet.' }
    const busy = await inProgress(mainInfo.top)
    if (busy) return { ok: false, error: `A ${busy} is already in progress in the main folder. Finish or abort it first.` }
    if (!mainInfo.branch) {
      return { ok: false, error: 'The main folder is not on a branch (detached HEAD). Switch to a branch before merging.' }
    }
    const beforeLines = await dirtyLines(mainInfo.top)
    if (beforeLines.length > 0) {
      return { ok: false, error: 'The main folder has uncommitted changes. Commit or stash them before merging.' }
    }
    const wtInfo = await repoInfo(target)
    if (!wtInfo) return { ok: false, error: 'The branch copy is no longer a valid Git worktree.' }
    // Agents often leave their work uncommitted, and a merge would silently skip it.
    if (branch && branch !== wtInfo.branch) return { ok: false, error: 'The task branch changed. Check the branch copy first.' }
    const waiting = await dirtyLines(target)
    if (waiting.length) {
      return { ok: false, needsCommit: true, uncommitted: waiting.length,
        error: `This task has ${plural(waiting.length, 'uncommitted change', 'uncommitted changes')}. Commit in the task's copy first, or that work would be left out.` }
    }
    const branchToMerge = branch || wtInfo.branch
    if (!branchToMerge || branchToMerge.startsWith('-')) {
      return { ok: false, error: 'Could not determine which branch to merge.' }
    }
    try {
      await run(mainInfo.top, ['check-ref-format', '--branch', branchToMerge])
    } catch {
      return { ok: false, error: 'Invalid branch name.' }
    }
    try {
      const { stdout } = await run(mainInfo.top, ['merge', '--no-edit', '--no-overwrite-ignore', '--', 'refs/heads/' + branchToMerge])
      return { ok: true, branch: mainInfo.branch, merged: branchToMerge, alreadyMerged: /already up to date/i.test(stdout) }
    } catch (err) {
      const conflict = Boolean(await inProgress(mainInfo.top) === 'merge')
      if (conflict) await run(mainInfo.top, ['merge', '--abort']).catch(() => {})
      const [afterHead, afterBusy, afterLines, afterBranch] = await Promise.all([
        run(mainInfo.top, ['rev-parse', '--verify', 'HEAD']).then(r => r.stdout.trim(), () => null),
        inProgress(mainInfo.top).catch(() => 'unknown'),
        dirtyLines(mainInfo.top).catch(() => null),
        run(mainInfo.top, ['symbolic-ref', '--short', '-q', 'HEAD']).then(r => r.stdout.trim(), () => null)
      ])
      const verified = afterBranch === mainInfo.branch && afterHead === mainInfo.head && !afterBusy && Array.isArray(afterLines) && afterLines.length === 0
      const message = conflict
        ? (verified
          ? 'Merge conflict — aborted so the main folder is unchanged.'
          : `Merge conflict. Check ${mainInfo.top} for branch ${mainInfo.branch}, commit ${mainInfo.head}, a clean status and no pending merge.`)
        : (err.stderr?.trim() || err.message || 'Merge failed.')
      return { ok: false, conflict, verified, error: message }
    }
  }

  async function remove({ worktree, project, branch, baseBranch, confirmed = false } = {}) {
    let target
    try { target = assertSafeDir(worktreesRoot, worktree) }
    catch (err) { return { ok: false, error: err.message } }
    if (project && (typeof project !== 'string' || isLink(project))) {
      return { ok: false, error: 'Project folder is invalid or a link.' }
    }
    const state = await status({ worktree: target, branch, project, baseBranch })
    if (!state.ok) return state
    if (state.missing) {
      if (project && fs.existsSync(project)) await run(project, ['worktree', 'prune']).catch(() => {})
      return { ok: true, missing: true }
    }
    if (!confirmed && (state.uncommitted > 0 || state.unmerged > 0)) {
      const parts = []
      if (state.uncommitted > 0) parts.push(plural(state.uncommitted, 'uncommitted change', 'uncommitted changes'))
      if (state.unmerged > 0) parts.push(plural(state.unmerged, 'unmerged commit', 'unmerged commits'))
      return {
        ok: false,
        needsConfirm: true,
        uncommitted: state.uncommitted,
        unmerged: state.unmerged,
        error: `This branch copy has ${parts.join(' and ')}. Confirm removal to delete the copy (the branch will be kept).`
      }
    }
    const owner = project && fs.existsSync(project) ? project : null
    if (!owner) return { ok: false, error: 'Main project folder is required to remove the worktree.' }
    const args = ['worktree', 'remove', ...(confirmed && state.uncommitted > 0 ? ['--force'] : []), '--', target]
    try {
      await run(owner, args)
      return { ok: true, removed: true, branch: state.branch }
    } catch (err) {
      return { ok: false, error: err.stderr?.trim() || err.message || 'Could not remove branch copy.' }
    }
  }

  return {
    branchName: (pattern, info) => branchName(pattern, { date: now(), ...info }),
    create,
    status,
    merge,
    remove
  }
}

module.exports = { createWorktrees, branchName, safeSegment, folderName, assertSafeDir }
