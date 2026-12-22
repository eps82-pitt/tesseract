'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { spawn } = require('node:child_process')
const { isUtf8 } = require('node:buffer')
const { randomUUID, createHash } = require('node:crypto')
const { safeFile, gitEnv } = require('./git')
const { replaceFile } = require('./store')

const mb = 1024 * 1024
const images = new Map(Object.entries({
  '.png': 'png', '.jpg': 'jpeg', '.jpeg': 'jpeg', '.gif': 'gif', '.webp': 'webp',
  '.bmp': 'bmp', '.avif': 'avif', '.ico': 'x-icon', '.svg': 'svg+xml'
}))
const imageType = name => images.get(path.extname(name).toLowerCase())
const fail = error => ({ ok: false, error })

function snapshot(project, file) {
  try {
    const name = safeFile(project, file)
    if (!name) return fail('Choose a file inside the project.')
    const target = path.join(project, name)
    const stat = fs.lstatSync(target, { bigint: true })
    if (!stat.isFile()) return fail('Choose an existing file.')
    const type = imageType(name)
    const result = { ok: true, stamp: [stat.ino, stat.size, stat.mtimeNs, stat.ctimeNs].join('/') }
    if (stat.size > (type ? 5 : 1) * mb) return { ...result, kind: 'large' }
    const data = fs.readFileSync(target)
    result.stamp += '/' + createHash('sha256').update(data).digest('hex')
    if (type) return { ...result, kind: 'image', url: 'data:image/' + type + ';base64,' + data.toString('base64') }
    if (!isUtf8(data) || data.includes(0)) return { ...result, kind: 'binary' }
    return { ...result, kind: 'text', text: data.toString('utf8') }
  } catch { return fail('Could not read the file. Check that it still exists.') }
}

function readFile(project, file) {
  const result = snapshot(project, file)
  if (result.kind === 'text') result.text = result.text.replace(/^\uFEFF/, '')
  return result
}

function writeFile({ project, path: file, text, stamp }) {
  if (typeof text !== 'string' || !text.isWellFormed() || text.includes('\0') || typeof stamp !== 'string') {
    return fail('Choose a text file and read it before saving.')
  }
  const original = snapshot(project, file)
  const conflict = { ...fail('The file changed on disk. Reload it before saving.'), conflict: true }
  if (!original.ok) return original
  if (stamp !== original.stamp) return conflict
  if (original.kind !== 'text') return fail('Only text files up to 1 MB can be saved here.')
  const ending = original.text.match(/\r\n?|\n/)?.[0] || '\n'
  const content = (original.text.startsWith('\uFEFF') ? '\uFEFF' : '') + text.replace(/\r\n?|\n/g, ending)
  if (Buffer.byteLength(content) > mb) return fail('The file is larger than 1 MB.')
  const name = safeFile(project, file)
  if (!name) return conflict
  const target = path.join(project, name)
  const temp = path.join(path.dirname(target), '.' + randomUUID() + '.tmp')
  let created = false
  try {
    const mode = fs.lstatSync(target).mode & 0o777
    const fd = fs.openSync(temp, 'wx', mode)
    created = true
    try { fs.writeFileSync(fd, content) } finally { fs.closeSync(fd) }
    if (snapshot(project, name).stamp !== stamp) return conflict
    replaceFile(temp, target)
    created = false
    return { ok: true, stamp: snapshot(project, name).stamp }
  } catch { return fail('Could not save the file. Check the folder permissions.') }
  finally {
    if (created) {
      try { fs.unlinkSync(temp) } catch { /* Windows may still have the temporary file open. */ }
    }
  }
}

async function* walk(root, folder = '') {
  const entries = await fs.promises.opendir(path.join(root, folder))
  for await (const entry of entries) {
    if (/^(\.git|node_modules)$/i.test(entry.name)) continue
    const name = folder + entry.name
    if (entry.isDirectory()) yield* walk(root, name + '/')
    else if (entry.isFile()) yield name
  }
}

// Stop reading at the result cap, even for a repository with millions of matches.
async function* records(project, env, args, separator) {
  const child = spawn('git', ['--no-optional-locks', '--literal-pathspecs', ...args], {
    cwd: project, env: gitEnv(env, project), windowsHide: true, stdio: ['ignore', 'pipe', 'ignore']
  })
  const done = new Promise(resolve => {
    child.once('error', () => resolve(-1))
    child.once('close', resolve)
  })
  let pending = ''
  try {
    for await (const chunk of child.stdout.setEncoding('utf8')) {
      const parts = chunk.split(separator)
      for (let i = 0; i < parts.length; i++) {
        if (pending.length < 65536) pending += parts[i]
        if (i === parts.length - 1) break
        yield pending
        pending = ''
      }
    }
    if (pending) yield pending
    const code = await done
    if (code !== 0 && !(code === 1 && args[0] === 'grep')) throw Error('Git failed')
  } finally {
    if (child.exitCode === null) child.kill()
  }
}

async function* names(project, env, repo) {
  const source = repo ? records(project, env, ['ls-files', '-z', '--cached', '--others', '--exclude-standard'], '\0')
    : walk(project)
  for await (const name of source) {
    if (name && safeFile(project, name) === name && fs.existsSync(path.join(project, name))) yield name
  }
}

function createFiles(env) {
  const repository = project => fs.existsSync(path.join(project, '.git'))
  async function files(project) {
    const files = new Set()
    try {
      for await (const name of names(project, env, repository(project))) {
        files.add(name)
        if (files.size > 20000) break
      }
      return { ok: true, files: [...files].slice(0, 20000), truncated: files.size > 20000 }
    } catch { return fail('Could not list the project files.') }
  }

  async function search({ project, text, matchCase }) {
    if (typeof text !== 'string' || !text || /[\r\n\0]/.test(text) || typeof matchCase !== 'boolean') {
      return fail('Enter a single line of text to search for.')
    }
    // Windows limits how long a command can be, and the file names need most of that.
    if (text.length > 2000) return fail('Search for 2,000 characters or fewer.')
    const repo = repository(project)
    const args = ['grep', '-n', '-I', '-z', '--no-color', '--no-heading', '--no-break', '--fixed-strings',
      ...(repo ? ['--untracked'] : ['--no-index', '--exclude-standard']), ...(matchCase ? [] : ['-i']), '-e', text, '--']
    const results = []
    let batch = [], length = 0
    async function grep() {
      for await (const row of records(project, env, [...args, ...batch], '\n')) {
        const [file, line, content] = row.split('\0')
        if (!line || content == null || !safeFile(project, file)) continue
        if (results.length === 1000) return true
        results.push({ path: file, line: Number(line), text: content.replace(/\r$/, '').slice(0, 300) })
      }
      batch = []
      length = 0
      return false
    }
    try {
      // Limit Git to checked paths even if a tracked parent became a junction.
      for await (const name of names(project, env, repo)) {
        batch.push(name)
        length += name.length + 3
        if (length >= 24000 && await grep()) return { ok: true, results, truncated: true }
      }
      const truncated = batch.length > 0 && await grep()
      return { ok: true, results, truncated }
    } catch { return fail('Could not search the project files.') }
  }

  return { files, readFile, writeFile, search }
}

module.exports = { createFiles, imageType }
