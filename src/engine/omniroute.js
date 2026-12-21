'use strict'

const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { cleanEnv, findCli, launch } = require('./agents')
const { replaceFile } = require('./store')

const defaultPort = 20128
const defaultHost = '127.0.0.1'
const idleMs = 10 * 60 * 1000
const maxModels = 200
const maxKeyLen = 512

const validModelId = id =>
  typeof id === 'string' && !id.includes('..') && /^[a-zA-Z0-9][a-zA-Z0-9._/:+-]{0,127}$/.test(id)

function redact(text, secret) {
  const out = String(text ?? '')
  return secret ? out.split(secret).join('[redacted]') : out
}

function sameOrInside(target, folder, windows) {
  const t = windows ? path.win32.resolve(target).toLowerCase() : path.resolve(target)
  const f = windows ? path.win32.resolve(folder).toLowerCase() : path.resolve(folder)
  const rel = (windows ? path.win32.relative : path.relative)(f, t)
  return rel === '' || (!path.isAbsolute(rel) && rel !== '..' && !rel.startsWith('..' + (windows ? '\\' : path.sep)))
}

function codexConfig(baseUrl) {
  return [
    'model_provider = "omniroute"',
    '',
    '[model_providers.omniroute]',
    `base_url = ${JSON.stringify(baseUrl)}`,
    'env_key = "OMNIROUTE_API_KEY"',
    'requires_openai_auth = false',
    'wire_api = "responses"',
    ''
  ].join('\n')
}

function writeAtomic(file, data) {
  fs.mkdirSync(path.dirname(file), { recursive: true })
  const tmp = file + '.tmp'
  fs.writeFileSync(tmp, data, { mode: 0o600 })
  replaceFile(tmp, file)
}

function createOmniRoute({
  data,
  home,
  env = process.env,
  windows = process.platform === 'win32',
  spawn,
  fetch,
  safeStorage,
  port = defaultPort,
  hostArgs = ['serve', '--no-open'],
  // OmniRoute's own default listens on every network without a key.
  hostEnv = { HOST: defaultHost, HOSTNAME: defaultHost, API_HOST: defaultHost, OMNIROUTE_SERVER_HOST: defaultHost,
    REQUIRE_API_KEY: 'true', OMNIROUTE_MEMORY_MB: '512' },
  idleMs: idleLimit = idleMs,
  readyTimeoutMs = 60000,
  pollIntervalMs = 250,
  probeTimeoutMs = 1500,
  now = () => Date.now(),
  setTimer = setTimeout,
  clearTimer = clearTimeout,
  isLocalOnly,
  interfaces = () => os.networkInterfaces(),
  // On Windows the child is cmd.exe, so ending only it would leave the server running.
  kill = child => windows && Number.isSafeInteger(child.pid)
    ? spawn(path.join(env.SystemRoot || 'C:\\Windows', 'System32', 'taskkill.exe'), ['/PID', String(child.pid), '/T', '/F'],
      { windowsHide: true, stdio: 'ignore' })
    : child.kill()
}) {
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw Error('Invalid OmniRoute port.')
  const baseUrl = `http://${defaultHost}:${port}/v1`
  const codexHome = path.join(data, 'omniroute-codex')
  const keyFile = path.join(data, 'omniroute-key.bin')

  let owned = null
  let users = 0
  let idleTimer = null
  let starting = null
  let closed = false

  function assertSafeCodexHome() {
    if (home && sameOrInside(codexHome, path.join(home, '.codex'), windows)) {
      throw Error('OmniRoute must use its own Codex config folder, never ~/.codex.')
    }
    if (fs.lstatSync(codexHome, { throwIfNoEntry: false })?.isSymbolicLink()) {
      throw Error('OmniRoute Codex config folder cannot be a link.')
    }
  }

  function writeConfig() {
    assertSafeCodexHome()
    const file = path.join(codexHome, 'config.toml')
    writeAtomic(file, codexConfig(baseUrl))
    return { ok: true, codexHome, file }
  }

  function findCommand() {
    return findCli('omniroute', env, windows) || null
  }

  function hasKey() {
    const stat = fs.statSync(keyFile, { throwIfNoEntry: false })
    return Boolean(stat?.isFile() && stat.size > 0)
  }

  function saveKey(key) {
    if (typeof key !== 'string' || !key.trim() || key.length > maxKeyLen || /[\r\n\0]/.test(key)) {
      return { ok: false, error: 'Enter a valid OmniRoute API key.' }
    }
    const trimmed = key.trim()
    if (!safeStorage || typeof safeStorage.isEncryptionAvailable !== 'function'
      || !safeStorage.isEncryptionAvailable()) {
      return { ok: false, error: 'Encryption is not available on this computer, so the key was not saved.' }
    }
    try {
      const encrypted = safeStorage.encryptString(trimmed)
      if (!encrypted || !(encrypted instanceof Uint8Array || Buffer.isBuffer(encrypted))) {
        return { ok: false, error: 'Could not encrypt the API key.' }
      }
      writeAtomic(keyFile, encrypted)
      return { ok: true, saved: true }
    } catch (err) {
      return { ok: false, error: redact(err?.message || 'Could not save the API key.', trimmed) }
    }
  }

  function removeKey() {
    fs.rmSync(keyFile, { force: true })
    return { ok: true, saved: false }
  }

  function readKey() {
    if (!hasKey()) return null
    if (!safeStorage || typeof safeStorage.isEncryptionAvailable !== 'function'
      || !safeStorage.isEncryptionAvailable()) {
      throw Error('Encryption is not available on this computer.')
    }
    try {
      const decrypted = safeStorage.decryptString(fs.readFileSync(keyFile))
      if (typeof decrypted !== 'string' || !decrypted) throw Error('empty')
      return decrypted
    } catch {
      throw Error('Could not decrypt the saved OmniRoute key.')
    }
  }

  function childEnv(baseEnv = env) {
    assertSafeCodexHome()
    const key = readKey()
    if (!key) throw Error('Save an OmniRoute API key before running Free models.')
    return {
      ...cleanEnv(baseEnv),
      CODEX_HOME: codexHome,
      OMNIROUTE_API_KEY: key
    }
  }

  function clearIdle() {
    if (idleTimer != null) {
      clearTimer(idleTimer)
      idleTimer = null
    }
  }

  function scheduleIdle() {
    clearIdle()
    if (closed || !owned || users > 0) return
    idleTimer = setTimer(() => {
      idleTimer = null
      if (users === 0 && owned) stop()
    }, idleLimit)
  }

  function stopOwned(proc = owned) {
    if (!proc) return false
    if (owned === proc) owned = null
    clearIdle()
    try { kill(proc) } catch { /* Already exited. */ }
    return true
  }

  function stop() {
    return { ok: true, stopped: stopOwned() }
  }

  async function probe(url = baseUrl) {
    const controller = typeof AbortController === 'function' ? new AbortController() : null
    const timer = controller ? setTimer(() => controller.abort(), probeTimeoutMs) : null
    try {
      const res = await fetch(url + '/models', {
        method: 'GET',
        redirect: 'error',
        ...(controller ? { signal: controller.signal } : {})
      })
      return Boolean(res && Number.isFinite(res.status) && res.status >= 200 && res.status < 500)
    } catch {
      return false
    } finally {
      if (timer != null) clearTimer(timer)
    }
  }

  async function checkExternalLocalOnly() {
    if (typeof isLocalOnly === 'function') return Boolean(await isLocalOnly(port))
    const all = interfaces() || {}
    const addresses = []
    for (const list of Object.values(all)) {
      for (const entry of list || []) {
        if (!entry || entry.internal) continue
        if (entry.family === 'IPv4' || entry.family === 4) addresses.push(entry.address)
      }
    }
    for (const address of addresses) {
      if (await probe(`http://${address}:${port}/v1`)) return false
    }
    return true
  }

  function sleep(ms) {
    return new Promise(resolve => setTimer(resolve, ms))
  }

  async function doStart() {
    if (closed) return { ok: false, error: 'OmniRoute manager is closed.' }
    if (await probe()) {
      if (owned) return { ok: true, owned: true, external: false, baseUrl }
      const localOnly = await checkExternalLocalOnly()
      if (!localOnly) {
        return {
          ok: false,
          error: 'Another OmniRoute server is answering beyond 127.0.0.1. Refusing to use it.'
        }
      }
      return { ok: true, owned: false, external: true, baseUrl }
    }
    const file = findCommand()
    if (!file) return { ok: false, error: 'OmniRoute is not installed.' }
    const childEnvironment = {
      ...cleanEnv(env),
      ...hostEnv,
      PORT: String(port)
    }
    let child
    let exited = false
    let spawnErr = null
    try {
      child = launch(spawn, file, [...hostArgs], data, childEnvironment, windows)
    } catch (err) {
      return { ok: false, error: err?.message || 'Could not start OmniRoute.' }
    }
    child.stdout?.resume()
    child.stderr?.resume()
    owned = child
    const onExit = () => {
      exited = true
      if (owned === child) {
        owned = null
        clearIdle()
      }
    }
    const onError = err => {
      spawnErr = err
      exited = true
      if (owned === child) {
        owned = null
        clearIdle()
      }
    }
    child?.on?.('exit', onExit)
    child?.on?.('error', onError)

    const deadline = now() + readyTimeoutMs
    while (now() < deadline) {
      if (closed || exited) {
        stopOwned(child)
        return { ok: false, error: spawnErr?.message || 'OmniRoute stopped before it was ready.' }
      }
      if (await probe()) {
        if (!await checkExternalLocalOnly()) {
          stopOwned(child)
          return { ok: false, error: 'OmniRoute was reachable from your network, so it was stopped.' }
        }
        if (users === 0) scheduleIdle()
        return { ok: true, owned: true, external: false, baseUrl }
      }
      await sleep(pollIntervalMs)
    }
    stopOwned(child)
    return { ok: false, error: 'OmniRoute did not answer in time.' }
  }

  function start() {
    if (!starting) {
      starting = doStart().finally(() => { starting = null })
    }
    return starting
  }

  async function acquire() {
    users++
    clearIdle()
    const res = await start()
    if (!res.ok) {
      users = Math.max(0, users - 1)
      if (users === 0 && owned) scheduleIdle()
    }
    return res
  }

  function release() {
    users = Math.max(0, users - 1)
    if (users === 0 && owned) scheduleIdle()
    return { users }
  }

  async function models() {
    let key = null
    try { key = readKey() }
    catch (err) { return { ok: false, models: [], error: err.message } }
    const controller = typeof AbortController === 'function' ? new AbortController() : null
    const timer = controller ? setTimer(() => controller.abort(), probeTimeoutMs) : null
    try {
      const headers = key ? { Authorization: 'Bearer ' + key } : {}
      const res = await fetch(baseUrl + '/models', {
        method: 'GET',
        headers,
        redirect: 'error',
        ...(controller ? { signal: controller.signal } : {})
      })
      if (!res?.ok) {
        return { ok: false, models: [], error: redact(`Could not list models (HTTP ${res?.status ?? 'error'}).`, key) }
      }
      const body = await res.json()
      const seen = new Set()
      const list = []
      for (const item of Array.isArray(body?.data) ? body.data : []) {
        const id = item?.id
        if (!validModelId(id) || (key && id.includes(key)) || seen.has(id)) continue
        seen.add(id)
        list.push({ id, name: id })
        if (list.length >= maxModels) break
      }
      return { ok: true, models: list }
    } catch (err) {
      return { ok: false, models: [], error: redact(err?.message || 'Could not reach OmniRoute.', key) }
    } finally {
      if (timer != null) clearTimer(timer)
    }
  }

  function status() {
    return {
      installed: Boolean(findCommand()),
      running: Boolean(owned),
      users,
      keySaved: hasKey(),
      codexHome,
      baseUrl
    }
  }

  function close() {
    closed = true
    stopOwned()
  }

  return {
    findCommand,
    writeConfig,
    saveKey,
    removeKey,
    hasKey,
    childEnv,
    start,
    stop,
    close,
    acquire,
    release,
    models,
    status
  }
}

module.exports = { createOmniRoute, validModelId, defaultPort, idleMs, maxModels, codexConfig }
