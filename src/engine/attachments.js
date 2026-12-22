'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { randomUUID } = require('node:crypto')
const { sensitive } = require('./git')
const { replaceFile } = require('./store')
const { imageType } = require('./files')

const maxSize = 20 * 1024 * 1024
const maxAge = 30 * 24 * 3600000
const fail = error => ({ ok: false, error })

function createAttachments(data, pickFiles) {
  const dir = path.join(data, 'attachments')
  const copies = new Map()

  function clean(folder = dir) {
    try {
      if (!fs.lstatSync(folder).isDirectory()) return
      for (const name of fs.readdirSync(folder)) {
        if (!/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}(?:\.[a-z0-9]{1,12})?$/i.test(name)) continue
        const file = path.join(folder, name)
        const stat = fs.lstatSync(file)
        if (folder === dir && stat.isDirectory()) {
          clean(file)
          if (!fs.readdirSync(file).length) fs.rmdirSync(file)
        }
        if (stat.isFile() && Date.now() - stat.mtimeMs > maxAge) fs.unlinkSync(file)
      }
    } catch { /* A missing folder or locked copy can wait until next start. */ }
  }

  function attach(input) {
    const { name, data } = input || {}
    if (typeof name !== 'string' || !name.trim() || sensitive(name) || name.length > 255 || /[\\/\x00-\x1f]/.test(name)
      || !(data instanceof Uint8Array)) return fail('Choose a file with a valid name.')
    if (data.byteLength > maxSize) return fail('Each attachment must be 20 MB or smaller.')
    const id = randomUUID()
    const ext = path.extname(name)
    const target = path.join(dir, id + (/^\.[a-z0-9]{1,12}$/i.test(ext) ? ext : ''))
    try {
      fs.mkdirSync(dir, { recursive: true })
      if (!fs.lstatSync(dir).isDirectory()) return fail('Choose a safe attachments folder.')
      fs.writeFileSync(target, data, { flag: 'wx', mode: 0o600 })
      const file = { id, name, image: !!imageType(name) }
      copies.set(id, { ...file, path: target })
      return { ok: true, file }
    } catch { return fail('Could not save the attachment.') }
  }

  async function pick() {
    try {
      const paths = await pickFiles()
      if (paths.length > 10) return fail('Choose up to 10 files.')
      const files = []
      for (const source of paths) {
        if (sensitive(source)) return fail('Choose a file without credentials.')
        const stat = await fs.promises.lstat(source)
        if (!stat.isFile()) return fail('Choose regular files.')
        if (stat.size > maxSize) return fail('Each attachment must be 20 MB or smaller.')
        const result = attach({ name: path.basename(source), data: await fs.promises.readFile(source) })
        if (!result.ok) return result
        files.push(result.file)
      }
      return { ok: true, files }
    } catch { return fail('Could not open the selected files.') }
  }

  function resolve(ids = []) {
    if (!Array.isArray(ids) || ids.length > 10) throw Error('Choose up to 10 files.')
    const files = []
    if (new Set(ids).size !== ids.length) throw Error('Choose each file only once.')
    for (const id of ids) {
      const file = copies.get(id)
      if (!file || !fs.lstatSync(dir, { throwIfNoEntry: false })?.isDirectory()) throw Error('Attach the file again.')
      const stat = fs.lstatSync(file.path, { throwIfNoEntry: false })
      if (!stat?.isFile() || stat.nlink > 1 || stat.size > maxSize) throw Error('Attach the file again.')
      files.push(file)
    }
    return files
  }

  function move(files, messageId) {
    if (!files.length) return []
    const folder = path.join(dir, messageId)
    fs.mkdirSync(folder, { mode: 0o700 })
    return files.map(file => {
      const target = path.join(folder, path.basename(file.path))
      replaceFile(file.path, target)
      const moved = { ...file, path: target }
      copies.set(file.id, moved)
      return moved
    })
  }

  // Until the agent has started, the same files can be sent again.
  function sent(files) {
    for (const file of files) copies.delete(file.id)
  }

  return { attach, pick, resolve, move, sent, clean }
}

module.exports = { createAttachments }
