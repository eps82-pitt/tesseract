'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { replaceFile } = require('./store')

const maxLength = 512

function writeAtomic(file, data) {
  fs.mkdirSync(path.dirname(file), { recursive: true })
  const tmp = file + '.tmp'
  fs.writeFileSync(tmp, data, { mode: 0o600 })
  replaceFile(tmp, file)
}

// One API key, encrypted by Windows for this user.
function createKey({ file, name, safeStorage }) {
  const canEncrypt = () => typeof safeStorage?.isEncryptionAvailable === 'function' && safeStorage.isEncryptionAvailable()
  function hasKey() {
    const stat = fs.statSync(file, { throwIfNoEntry: false })
    return Boolean(stat?.isFile() && stat.size > 0)
  }
  function saveKey(key) {
    if (typeof key !== 'string' || !key.trim() || key.length > maxLength || /[\r\n\0]/.test(key)) {
      return { ok: false, error: 'Enter a valid ' + name + ' API key.' }
    }
    if (!canEncrypt()) return { ok: false, error: 'Encryption is not available on this computer, so the key was not saved.' }
    try {
      const encrypted = safeStorage.encryptString(key.trim())
      if (!(encrypted instanceof Uint8Array)) return { ok: false, error: 'Could not encrypt the API key.' }
      writeAtomic(file, encrypted)
      return { ok: true, saved: true }
    } catch { return { ok: false, error: 'Could not save the API key.' } }
  }
  function removeKey() {
    fs.rmSync(file, { force: true })
    return { ok: true, saved: false }
  }
  function readKey() {
    if (!hasKey()) return null
    if (!canEncrypt()) throw Error('Encryption is not available on this computer.')
    try {
      const decrypted = safeStorage.decryptString(fs.readFileSync(file))
      if (typeof decrypted !== 'string' || !decrypted) throw Error('empty')
      return decrypted
    } catch { throw Error('Could not decrypt the saved ' + name + ' key.') }
  }
  return { hasKey, saveKey, removeKey, readKey }
}

module.exports = { createKey, writeAtomic }
