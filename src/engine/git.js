'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { limit } = require('./parse')
const { cleanEnv } = require('./agents')

const maxDiff = 200 * 1024
const device = /^(con|prn|aux|nul|conin\$|conout\$|clock\$|(?:com|lpt)[0-9¹²³]) *(\.|$)/i

// Never sent to an agent as an attachment. The user can still see and edit these files.
const sensitive = name => /(^|[\\/])(?:\.env[^\\/]*|\.npmrc|\.netrc|\.git-credentials|\.credentials\.json|auth\.json|tokens?\.json|omniroute-key\.bin|hosts\.ya?ml|credentials[^\\/]*\.json|id_(?:rsa|ed25519|ecdsa)|[^\\/]*\.(?:pem|key|pfx|p12))$/i.test(name)

function safeFile(root, file) {
  if (typeof file !== 'string' || !file || /[<>:"|?*\x00-\x1f]/.test(file) || path.win32.isAbsolute(file)) return null
  const parts = file.split(/[\\/]/)
  if (parts.some(p => !p || /[. ]$/.test(p) || /^(\.git|git~\d+)$/i.test(p) || device.test(p))) return null
  const targetFile = path.resolve(root, ...parts)
  const relative = path.relative(root, targetFile)
  if (!relative || path.isAbsolute(relative) || relative.startsWith('..' + path.sep)) return null
  let target = root
  try {
    if (!fs.lstatSync(root).isDirectory()) return null
    for (const part of parts) {
      target = path.join(target, part)
      // Deleted files can still have a junction or a link in their parent path.
      const stat = fs.lstatSync(target, { throwIfNoEntry: false })
      if (!stat) break
      if (target === targetFile ? !stat.isFile() || stat.nlink > 1 : !stat.isDirectory()) return null
    }
  } catch { return null }
  return parts.join('/')
}

function gitEnv(env, root) {
  if (!fs.lstatSync(root).isDirectory() || fs.lstatSync(path.join(root, '.git'), { throwIfNoEntry: false })?.isSymbolicLink()) {
    throw Error('Choose a project without a linked Git folder.')
  }
  const result = cleanEnv(env)
  for (const key of Object.keys(result)) {
    if (/^GIT_(DIR|WORK_TREE|COMMON_DIR|INDEX_FILE|OBJECT_DIRECTORY|CONFIG_COUNT|CONFIG_PARAMETERS)$/i.test(key)) delete result[key]
  }
  // A folder opened inside a different repository must not operate on its parent.
  return { ...result, GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'core.longpaths', GIT_CONFIG_VALUE_0: 'true',
    GIT_CEILING_DIRECTORIES: path.dirname(root), GIT_TERMINAL_PROMPT: '0' }
}

function redact(text) {
  return text.replace(/([a-z][\w+.-]*:\/\/)[^/\r\n]*@/gi, '$1')
    .replace(/([a-z][\w+.-]*:\/\/[^\s'"]*?)[?#][^\s'"]*/gi, '$1')
    .replace(/(^|[\s'"])[^/\s]+@(?=[\w.-]+:)/g, '$1')
}

function failure(err) {
  const text = redact(err.message).trim()
  return { ok: false, error: limit(text || 'Git could not complete the request.', 600) }
}

function pullRequest(remote, branch, defaultBranch) {
  const match = remote.match(/^(?:(?:https?|ssh|git):\/\/)?github\.com[/:]([\w.-]+)\/([\w.-]+?)(?:\.git)?\/?$/i)
  if (!match || !branch || branch === defaultBranch || (!defaultBranch && /^(main|master)$/.test(branch))) return ''
  return 'https://github.com/' + match[1] + '/' + match[2] + '/compare/' + encodeURIComponent(branch) + '?expand=1'
}

function tracked(body) {
  const rows = body.split('\0'), files = new Map()
  let i = 0
  while (rows[i]?.startsWith(':')) {
    const code = rows[i++].split(' ').pop()[0]
    const from = rows[i++]
    const name = code === 'R' ? rows[i++] : from
    const status = { A: 'added', D: 'deleted', R: 'renamed' }[code] || 'modified'
    files.set(name, { path: name, status, additions: 0, deletions: 0, from })
  }
  while (rows[i]) {
    const [, add, del, file] = rows[i++].match(/^([0-9-]+)\t([0-9-]+)\t([\s\S]*)$/) || []
    if (!file) i++ // -z gives a rename two separate path fields.
    const entry = files.get(file || rows[i++])
    if (entry) {
      entry.additions = Number(add) || 0
      entry.deletions = Number(del) || 0
    }
  }
  return files
}

async function additions(file) {
  let count = 0, last
  try {
    for await (const chunk of fs.createReadStream(file)) {
      if (chunk.includes(0)) return 0
      for (let i = chunk.indexOf(10); i !== -1; i = chunk.indexOf(10, i + 1)) count++
      last = chunk.at(-1)
    }
    return count + Number(last != null && last !== 10)
  } catch { return 0 }
}

function createGit(execFile, env) {
  const run = (cwd, args, { patch, input, timeout = 10000 } = {}) => new Promise((resolve, reject) => {
    const child = execFile('git', ['--no-optional-locks', '--literal-pathspecs', '-c', 'core.quotePath=false', ...args],
      { cwd, env: gitEnv(env, cwd), windowsHide: true, encoding: 'buffer', timeout,
        maxBuffer: patch ? maxDiff + 4 : 16 * 1024 * 1024 }, (err, stdout, stderr) => {
        if (err && !(patch && (err.code === 1 || err.code === 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER'))) {
          reject(Error(err.killed ? 'Git timed out.' : err.code === 'ENOENT' && fs.existsSync(cwd) ? 'Git is not installed. Install it from git-scm.com, then restart Tesseract.' : stderr?.toString() || stdout?.toString() || 'Git could not complete the request.'))
        } else resolve(stdout.toString('utf8'))
      })
    child?.stdin?.on('error', () => {}).end(input)
  })
  const diffArgs = ['diff', '--no-ext-diff', '--no-textconv', '--no-color', '--find-renames', '--relative']
  async function index(root) {
    const head = await run(root, ['rev-parse', '--verify', 'HEAD']).then(() => true, () => false)
    const [body, others] = await Promise.all([
      head ? run(root, [...diffArgs, '--raw', '--numstat', '-z', 'HEAD', '--', '.']) : '',
      run(root, ['ls-files', '-z', '--others', '--exclude-standard', ...(head ? [] : ['--cached']), '--', '.'])
    ])
    const files = tracked(body)
    for (const name of others.split('\0')) {
      if (name && safeFile(root, name) && fs.existsSync(path.join(root, name))) {
        files.set(name, { path: name, status: 'added', additions: 0, deletions: 0 })
      }
    }
    return files
  }

  async function changedFiles(root) {
    const files = []
    const entries = await index(root)
    for (const { from, ...file } of entries.values()) {
      if (!from) file.additions = await additions(path.join(root, file.path))
      files.push(file)
    }
    return files.sort((a, b) => a.path.localeCompare(b.path, 'en', { numeric: true }))
  }

  async function inProgress(root) {
    const dir = (await run(root, ['rev-parse', '--absolute-git-dir'])).trim()
    return ['MERGE_HEAD', 'rebase-apply', 'rebase-merge', 'REBASE_HEAD'].some(file => fs.existsSync(path.join(dir, file)))
  }
  async function checkOperation(root) {
    if (await inProgress(root)) throw Error('Finish the merge or rebase first.')
  }

  async function branchInfo(root) {
    const read = (...args) => run(root, args).then(text => text.trim(), () => '')
    const branch = await read('symbolic-ref', '-q', '--short', 'HEAD')
    const ref = 'refs/heads/' + branch
    const info = branch && (await run(root, ['for-each-ref',
      '--format=%(upstream:short)%00%(upstream:remotename)%00%(upstream:remoteref)', ref])).trim()
    const [upstream, remoteName = 'origin', destination] = info.split('\0')
    const name = remoteName || 'origin'
    const prefix = 'refs/remotes/' + name + '/'
    const [url, head, counts] = await Promise.all([
      read('remote', 'get-url', '--push', '--', name),
      read('symbolic-ref', '-q', prefix + 'HEAD'),
      upstream ? read('rev-list', '--left-right', '--count', 'HEAD...' + upstream, '--')
        : read('rev-list', '--count', 'HEAD', '--not', '--remotes', '--')
    ])
    const [ahead, behind = 0] = counts.split(/\s+/).map(Number)
    const remote = redact(url)
    const pullRequestUrl = pullRequest(remote, branch, head.slice(prefix.length))
    return { name, destination, state: { branch: branch || 'HEAD', detached: !branch, ahead, behind,
      upstream, remote, pullRequestUrl } }
  }

  async function commit({ project, files, message }) {
    if (typeof message !== 'string' || !message.trim() || message.includes('\0')) throw Error('Enter a commit message.')
    if (!Array.isArray(files) || !files.length) throw Error('Choose files to commit.')
    await checkOperation(project)
    const entries = await index(project)
    const selected = new Set()
    for (const file of files) {
      const name = safeFile(project, file)
      const entry = entries.get(name)
      if (!entry || (entry.from && !safeFile(project, entry.from))) throw Error('Choose a changed file inside the project.')
      if (entry.from && entries.has(entry.from) && !files.includes(entry.from)) {
        throw Error(name + ' was renamed and a new file has its old name, ' + entry.from + '. Choose both.')
      }
      if (entry.from) selected.add(entry.from)
      selected.add(name)
    }
    // Already staged deletions (including git mv sources) no longer match git add.
    const cached = new Set((await run(project, ['ls-files', '-z', '--cached'])).split('\0'))
    if ([...selected].some(name => !safeFile(project, name))) throw Error('The selected files changed. Review them again.')
    const stage = [...selected].filter(name => cached.has(name) || fs.existsSync(path.join(project, name)))
    if (stage.length) await run(project, ['add', '-A', '--', ...stage])
    await run(project, ['commit', '--only', '-F', '-', '--', ...selected], { input: message })
    return { ok: true }
  }

  return {
    init(root) { return run(root, ['init', '-q']) },
    async gitState(root) {
      try {
        if (!fs.lstatSync(path.join(root, '.git'), { throwIfNoEntry: false })) {
          return { ok: true, isGit: false, branch: '', files: [], detached: false, ahead: 0, behind: 0,
            upstream: '', remote: '', pullRequestUrl: '' }
        }
        const [{ state }, files, busy] = await Promise.all([branchInfo(root), changedFiles(root), inProgress(root)])
        return { ok: true, isGit: true, files, inProgress: busy, ...state }
      } catch (err) { return failure(err) }
    },
    async commit(input) {
      try { return await commit(input) } catch (err) { return failure(err) }
    },
    async newBranch({ project, name }) {
      try {
        if (typeof name !== 'string' || !name || name.startsWith('-') || name.includes('\0')) throw Error('Enter a branch name.')
        await checkOperation(project)
        const checked = await run(project, ['check-ref-format', '--branch', name])
        if (checked.trim() !== name) throw Error('Choose a valid branch name.')
        await run(project, ['switch', '-c', name])
        return { ok: true }
      } catch (err) { return failure(err) }
    },
    async push(root) {
      try {
        const { name, destination, state } = await branchInfo(root)
        if (state.detached) throw Error('Switch to a branch before pushing.')
        if (!/^[\w][\w./-]*$/.test(name) || (state.upstream && !destination?.startsWith('refs/heads/'))) {
          throw Error('Choose a remote branch to push to.')
        }
        // An explicit refspec avoids force or mirror defaults from repository configuration.
        const args = state.upstream ? [name, 'HEAD:' + destination] : ['-u', 'origin', 'HEAD']
        await run(root, ['-c', 'remote.' + name + '.mirror=false', 'push', ...args], { timeout: 120000 })
        return { ok: true, pullRequestUrl: state.pullRequestUrl }
      } catch (err) {
        if (/non-fast-forward|fetch first|\[rejected\]/i.test(err.message)) {
          return { ok: false, error: 'The remote has newer commits. Pull those changes before pushing again.' }
        }
        return failure(err)
      }
    },
    async changes(root) {
      try {
        const [files, branch] = await Promise.all([changedFiles(root),
          run(root, ['symbolic-ref', '--short', '-q', 'HEAD']).catch(() => 'HEAD')])
        return { isGit: true, branch: branch.trim(), files }
      } catch { return { isGit: false, branch: '', files: [] } }
    },
    async diff(root, file) {
      try {
        const name = safeFile(root, file)
        if (!name) return { text: '' }
        const entry = (await index(root)).get(name)
        if (!entry || (entry.from && !safeFile(root, entry.from))) return { text: '' }
        const args = entry.from
          ? [...diffArgs, 'HEAD', '--', ...new Set([entry.from, name])]
          : ['diff', '--no-ext-diff', '--no-textconv', '--no-color', '--no-index', '--', '/dev/null', name]
        return { text: limit(await run(root, args, { patch: true }), maxDiff) }
      } catch { return { text: '' } }
    }
  }
}

module.exports = { sensitive, createGit, safeFile, tracked, gitEnv }
