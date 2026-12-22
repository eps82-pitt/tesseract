'use strict'

const path = require('node:path')
const fs = require('node:fs')
const { createWorktrees, assertSafeDir, folderName } = require('./worktrees')

const fail = error => ({ ok: false, error })
// Keep in step with the same check in ui/changes.js.
const secret = file => /(^|\/)(\.env[^/]*|[^/]*\.pem|credentials[^/]*\.json)$/i.test(file)

function createCopies({ data, execFile, env, store, config, git, refresh }) {
  const root = path.join(data, 'worktrees')
  const manager = createWorktrees({ execFile, env, worktreesRoot: root })
  const busy = new Set()
  const confirm = new Set()
  let creating = Promise.resolve()

  function valid(job) {
    if (job?.source !== 'app' || !job.worktree || !config.projects.has(job.project)) return false
    const expected = path.join(root, folderName(path.basename(job.project), job.worktree.owner || job.id))
    try {
      return job.folder === expected && job.worktree.path === expected && assertSafeDir(root, expected) === expected
    } catch { return false }
  }

  function known(folder) {
    if (typeof folder !== 'string' || !folder.startsWith(root + path.sep)) return false
    for (const job of store.jobs.values()) if (job.folder === folder && valid(job)) return true
    return false
  }

  function create(job, confirmed) {
    const project = config.values.projects[job.project]
    // Serialize branch selection so simultaneous tasks with the same title get distinct names.
    const result = creating.then(() => manager.create({
      ...job, pattern: project?.branchName || config.values.branchName, confirmed
    }))
    creating = result.catch(() => {})
    return result
  }

  async function commitAndMerge(job, args) {
    const check = await manager.merge(args)
    if (!check.needsCommit) return check
    const state = await git.gitState(job.folder)
    if (!state.ok) return state
    if (state.files.length !== check.uncommitted) return fail('Review all changes in the copy before committing.')
    const secrets = state.files.map(f => f.path).filter(secret)
    if (secrets.length) {
      return fail(secrets.join(', ') + ' may contain passwords or keys, so nothing was committed. Remove or ignore it in the copy, then try again.')
    }
    const result = await git.commit({ project: job.folder, files: state.files.map(f => f.path), message: job.title })
    return result.ok ? manager.merge(args) : result
  }

  async function worktree(input) {
    const { id, action } = input || {}
    const job = store.jobs.get(id)
    if (!valid(job)) return fail('Choose a task with a branch copy.')
    const { folder, project } = job
    const args = { project, worktree: folder, branch: job.worktree.branch, baseBranch: job.worktree.baseBranch }
    // Only reads, so it never holds up a task that is about to start.
    if (action === 'status') return manager.status(args).catch(() => fail('Could not check the branch copy.'))
    if (busy.has(project)) return fail('Wait for the current branch operation to finish.')
    busy.add(project)
    try {
      const linked = [...store.jobs.values()].filter(j => j.folder === folder && valid(j))
      if (linked.some(j => ['queued', 'running'].includes(j.status))) return fail('Finish or stop the task first.')
      if (action === 'merge' || action === 'commitAndMerge') {
        const main = await git.gitState(project)
        if (!main.ok) return main
        if (!args.baseBranch || main.branch !== args.baseBranch) return fail('Switch the main folder back to the original branch first.')
        const result = action === 'merge' ? await manager.merge(args) : await commitAndMerge(job, args)
        refresh()
        return result
      }
      if (!['remove', 'confirmRemove'].includes(action)) return fail('Choose a supported branch action.')
      const confirmed = action === 'confirmRemove' && confirm.delete(id)
      if (action === 'confirmRemove' && !confirmed) return fail('Review the copy before confirming removal.')
      const result = await manager.remove({ ...args, confirmed })
      if (result.needsConfirm) confirm.add(id)
      if (result.ok) {
        for (const item of linked) {
          const full = store.full(item.id)
          if (!full) continue
          delete full.worktree
          delete full.folder
          full.canReply = false
          // Waiting for the limit would go on in the main folder.
          if (full.need?.kind === 'limit') Object.assign(full, { need: null, status: 'stopped' })
          store.save(full)
          store.remember(full)
        }
        refresh()
      }
      return result
    } catch { return fail('Could not complete this branch operation. Check both folders in Git.') }
    finally { busy.delete(project) }
  }

  return { known, valid, create, worktree, busy }
}

module.exports = { createCopies }
