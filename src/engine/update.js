'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { createHash } = require('node:crypto')
const { Readable } = require('node:stream')
const { pipeline } = require('node:stream/promises')
const { compareVersions } = require('./versions')

const repo = 'eps82-pitt/tesseract'
const every = 6 * 3600000

function createUpdater({ data, fetch, version, changed }) {
  const dir = path.join(data, 'updates')
  let text = 'Updates install by themselves.', ready = null, busy = null, timer, closed = false

  function set(next) {
    if (closed) return
    text = next
    changed()
  }
  async function get(url, accept, ms) {
    const res = await fetch(url, { headers: { Accept: accept, 'User-Agent': 'Tesseract' }, signal: AbortSignal.timeout(ms) })
    if (!res.ok) throw Error('GitHub answered ' + res.status)
    return res
  }
  // Checked again right before it runs, so a changed or half-written file never does.
  function verified({ file, hash }) {
    let fd
    try {
      fd = fs.openSync(file, 'r')
      const sum = createHash('sha256'), part = Buffer.alloc(4 * 1024 * 1024)
      for (let size; (size = fs.readSync(fd, part)) > 0;) sum.update(part.subarray(0, size))
      return sum.digest('hex') === hash
    } catch { return false } finally { if (fd != null) fs.closeSync(fd) }
  }

  async function download({ tag, name, hash }) {
    const next = tag.slice(1), found = { file: path.join(dir, name), hash, version: next }
    if (!verified(found)) {
      ready = null
      set('Downloading version ' + next + '…')
      fs.rmSync(dir, { recursive: true, force: true })
      fs.mkdirSync(dir, { recursive: true })
      const res = await get('https://github.com/' + repo + '/releases/download/' + tag + '/' + name, 'application/octet-stream', 30 * 60000)
      await pipeline(Readable.fromWeb(res.body), fs.createWriteStream(found.file))
      if (!verified(found)) throw Error('Downloaded file does not match')
    }
    ready = found
    set('Version ' + next + ' is ready and installs when you quit.')
  }

  async function look() {
    let release
    try { release = await (await get('https://api.github.com/repos/' + repo + '/releases/latest', 'application/vnd.github+json', 30000)).json() } catch {
      return ready ? undefined : set('Could not check for updates. Check your connection.')
    }
    const tag = release?.tag_name
    if (!/^v\d+\.\d+\.\d+$/.test(tag)) return
    if (compareVersions(tag.slice(1), version) <= 0) {
      ready = null
      fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 })
      return set('Up to date. Updates install by themselves.')
    }
    const name = 'Tesseract-Setup-' + tag.slice(1) + '.exe'
    const hash = release.assets?.find(a => a.name === name)?.digest?.match(/^sha256:([0-9a-f]{64})$/)?.[1]
    if (hash) return { tag, name, hash }
  }

  // Answers once the newest version is known. The download goes on in the background.
  function check() {
    if (!busy) {
      const found = look().catch(() => {})
      const done = found.then(next => next && !closed && download(next))
        .catch(() => set('Could not download the update. Tesseract will try again later.'))
        .finally(() => { busy = null })
      busy = { found, done }
    }
    return busy.found
  }

  return {
    check,
    finished: () => busy?.done,
    state: () => ({ ready: !!ready, version: ready?.version, text }),
    installer: () => ready && verified(ready) ? ready.file : null,
    start() {
      check()
      timer = setInterval(check, every)
    },
    close() {
      closed = true
      clearInterval(timer)
    }
  }
}

module.exports = { createUpdater }
