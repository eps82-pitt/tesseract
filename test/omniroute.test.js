'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const fs = require('node:fs')
const path = require('node:path')
const { createOmniRoute, validModelId, freeModels } = require('../src/engine/omniroute')

function fakeStorage(available = true) {
  return {
    isEncryptionAvailable: () => available,
    encryptString: s => Buffer.from('enc:' + Buffer.from(s, 'utf8').toString('base64')),
    decryptString: buf => Buffer.from(buf.toString('utf8').slice(4), 'base64').toString('utf8')
  }
}

function setup(t, opts = {}) {
  const base = fs.mkdtempSync(path.join(__dirname, 'omni-'))
  const data = opts.data || path.join(base, 'data')
  const home = opts.home || path.join(base, 'home')
  const binDir = path.join(base, 'bin')
  fs.mkdirSync(data, { recursive: true })
  fs.mkdirSync(home, { recursive: true })
  fs.mkdirSync(binDir, { recursive: true })
  t.after(() => {
    if (path.dirname(base) === __dirname) fs.rmSync(base, { recursive: true, force: true, maxRetries: 3 })
  })
  const installCli = () => {
    const file = path.join(binDir, process.platform === 'win32' ? 'omniroute.cmd' : 'omniroute')
    fs.writeFileSync(file, '#!/bin/sh\n', { mode: 0o755 })
    return file
  }
  const spawned = []
  const killed = []
  const timers = new Map()
  let nextTimer = 1
  let currentTime = 0
  const env = { PATH: binDir, CLAUDECODE: '1', SystemRoot: process.env.SystemRoot || 'C:\\Windows' }

  const makeSpawn = () => (file, args, options) => {
    const child = new EventEmitter()
    child.file = file
    child.args = args
    child.options = options
    child.kill = () => { killed.push(child); child.emit('exit', 0) }
    spawned.push(child)
    opts.onSpawn?.(child)
    return child
  }

  const manager = createOmniRoute({
    data: opts.data || data,
    home,
    env: opts.env || env,
    windows: opts.windows ?? (process.platform === 'win32'),
    spawn: opts.spawn || makeSpawn(),
    fetch: opts.fetch || (async () => { throw Error('ECONNREFUSED') }),
    safeStorage: opts.safeStorage ?? fakeStorage(true),
    hostArgs: opts.hostArgs,
    hostEnv: opts.hostEnv,
    isLocalOnly: opts.isLocalOnly,
    interfaces: opts.interfaces || (() => ({})),
    now: () => currentTime,
    setTimer: (fn, ms) => {
      if (ms < 5000 && opts.instantPoll !== false) {
        const id = nextTimer++
        setImmediate(() => {
          if (!timers.delete(id)) return
          currentTime += ms
          fn()
        })
        timers.set(id, { fn, at: currentTime + ms })
        return id
      }
      const id = nextTimer++
      timers.set(id, { fn, at: currentTime + ms })
      return id
    },
    clearTimer: id => timers.delete(id),
    idleMs: opts.idleMs ?? 10 * 60 * 1000,
    readyTimeoutMs: opts.readyTimeoutMs ?? 2000,
    pollIntervalMs: 100
  })

  function advance(ms) {
    currentTime += ms
    for (const [id, entry] of [...timers.entries()]) {
      if (entry.at <= currentTime) {
        timers.delete(id)
        entry.fn()
      }
    }
  }

  return { base, data, home, binDir, installCli, spawned, killed, manager, advance }
}

test('finds command and writes separate Codex config never under ~/.codex', t => {
  const { home, data, installCli, manager } = setup(t)
  assert.equal(manager.findCommand(), null)
  const cli = installCli()
  assert.equal(manager.findCommand(), cli)

  const written = manager.writeConfig()
  assert.equal(written.ok, true)
  assert.equal(written.codexHome, path.join(data, 'omniroute-codex'))
  assert.equal(fs.existsSync(path.join(home, '.codex')), false)
  const toml = fs.readFileSync(written.file, 'utf8')
  assert.match(toml, /model_provider = "omniroute"/)
  assert.match(toml, /base_url = "http:\/\/127\.0\.0\.1:20128\/v1"/)
  assert.match(toml, /env_key = "OMNIROUTE_API_KEY"/)
  assert.match(toml, /requires_openai_auth = false/)
  assert.match(toml, /wire_api = "responses"/)
  assert.match(toml, /\[windows\]\r?\nsandbox = "unelevated"/)
  const catalog = JSON.parse(fs.readFileSync(path.join(written.codexHome, 'models.json'), 'utf8'))
  assert.deepEqual(catalog.models.map(m => m.slug), freeModels.map(m => m.id))

  const bad = setup(t, { home, data: path.join(home, '.codex') })
  assert.throws(() => bad.manager.writeConfig(), /never ~\/\.codex/)
})

test('stores key with safeStorage, refuses without encryption, and never leaks key', async t => {
  const secret = 'sk-super-secret-omniroute-key-12345'
  const unavail = setup(t, { safeStorage: fakeStorage(false) })
  const refused = unavail.manager.saveKey(secret)
  assert.equal(refused.ok, false)
  assert.ok(!JSON.stringify(refused).includes(secret))
  assert.equal(unavail.manager.hasKey(), false)

  const fetch = async (url, init) => {
    assert.equal(init.headers.Authorization, 'Bearer ' + secret)
    throw Error('upstream echoed ' + secret)
  }
  const { manager, data } = setup(t, { fetch })
  const saved = manager.saveKey(secret)
  assert.deepEqual(saved, { ok: true, saved: true })
  assert.equal(manager.hasKey(), true)
  assert.ok(!fs.readFileSync(path.join(data, 'omniroute-key.bin'), 'utf8').includes(secret))

  const st = manager.status()
  assert.equal(st.keySaved, true)
  assert.ok(!JSON.stringify(st).includes(secret))

  const env = manager.childEnv({ PATH: 'x', CLAUDECODE: '1' })
  assert.equal(env.OMNIROUTE_API_KEY, secret)
  assert.equal(env.CODEX_HOME, path.join(data, 'omniroute-codex'))
  assert.equal(env.CLAUDECODE, undefined)

  const list = await manager.models()
  assert.equal(list.ok, false)
  assert.ok(!list.error.includes(secret))
  assert.match(list.error, /\[redacted\]/)

  assert.deepEqual(manager.removeKey(), { ok: true, saved: false })
  assert.equal(manager.hasKey(), false)
  assert.throws(() => manager.childEnv({}), /Save an OmniRoute API key/)
})

test('starts once on 127.0.0.1, counts users, and stops owned server after 10 idle minutes', async t => {
  let checks = 0
  let up = false
  const fetch = async url => {
    assert.match(url, /^http:\/\/127\.0\.0\.1:20128\//)
    checks++
    if (!up) throw Error('ECONNREFUSED')
    return { ok: true, status: 200 }
  }
  const { installCli, spawned, killed, manager, advance } = setup(t, {
    fetch,
    onSpawn: () => { queueMicrotask(() => { up = true }) }
  })
  installCli()
  const [a, b] = await Promise.all([manager.acquire(), manager.acquire()])
  assert.equal(a.ok, true)
  assert.equal(b.ok, true)
  assert.equal(a.owned, true)
  assert.equal(spawned.length, 1)
  assert.equal(spawned[0].options.env.HOST, '127.0.0.1')
  assert.equal(spawned[0].options.env.PORT, '20128')
  for (const name of ['HOSTNAME', 'API_HOST', 'OMNIROUTE_SERVER_HOST']) assert.equal(spawned[0].options.env[name], '127.0.0.1')
  assert.equal(spawned[0].options.env.REQUIRE_API_KEY, 'true')
  assert.match(spawned[0].args.join(' '), /serve --no-open/)
  assert.equal(spawned[0].options.env.CLAUDECODE, undefined)
  assert.ok(!spawned[0].args.join(' ').includes('sk-'))
  assert.ok(checks >= 2)
  assert.equal(manager.status().users, 2)

  manager.release()
  advance(10 * 60 * 1000)
  assert.equal(killed.length, 0)

  manager.release()
  advance(9 * 60 * 1000)
  assert.equal(killed.length, 0)

  // Re-acquiring before idle timeout cancels the stop.
  await manager.acquire()
  advance(5 * 60 * 1000)
  assert.equal(killed.length, 0)
  manager.release()
  advance(10 * 60 * 1000)
  assert.equal(killed.length, 1)
})

test('uses external server only if it answers on 127.0.0.1 only and never stops it', async t => {
  const exposed = setup(t, {
    fetch: async () => ({ ok: true, status: 200 }),
    interfaces: () => ({ eth0: [{ family: 'IPv4', internal: false, address: '192.168.1.20' }] })
  })
  exposed.installCli()
  const refused = await exposed.manager.start()
  assert.equal(refused.ok, false)
  assert.match(refused.error, /127\.0\.0\.1/)
  assert.equal(exposed.spawned.length, 0)

  const localOnly = setup(t, {
    fetch: async url => {
      if (url.includes('127.0.0.1')) return { ok: true, status: 401 }
      throw Error('ECONNREFUSED')
    },
    interfaces: () => ({ eth0: [{ family: 'IPv4', internal: false, address: '192.168.1.20' }] })
  })
  const ok = await localOnly.manager.acquire()
  assert.equal(ok.ok, true)
  assert.equal(ok.external, true)
  assert.equal(ok.owned, false)
  assert.equal(localOnly.spawned.length, 0)
  localOnly.manager.release()
  localOnly.advance(15 * 60 * 1000)
  assert.deepEqual(localOnly.manager.stop(), { ok: true, stopped: false })
  localOnly.manager.close()
})

test('offers only the tested models, whatever OmniRoute lists', async t => {
  const ids = ['auto', 'cxa/gpt', 'nvidia/other', freeModels[0].id, freeModels[0].id]
  const { manager } = setup(t, {
    fetch: async () => ({ ok: true, status: 200, json: async () => ({ data: ids.map(id => ({ id })) }) })
  })
  assert.deepEqual(await manager.models(), { ok: true, models: [freeModels[0]] })
  assert.equal(validModelId('openai/gpt-5:free'), true)
  assert.equal(validModelId('bad;rm -rf'), false)
})

test('stops only owned process on early exit or timeout and honors hostArgs/hostEnv', async t => {
  const custom = setup(t, {
    hostArgs: ['--host', '127.0.0.1'],
    hostEnv: { CUSTOM_BIND: '127.0.0.1' },
    fetch: async () => { throw Error('ECONNREFUSED') }
  })
  custom.installCli()
  const timedOut = await custom.manager.start()
  assert.equal(timedOut.ok, false)
  assert.match(timedOut.error, /did not answer/i)
  assert.equal(custom.killed.length, 1)
  assert.equal(custom.spawned[0].options.env.CUSTOM_BIND, '127.0.0.1')
  assert.match(custom.spawned[0].args.join(' '), /--host 127\.0\.0\.1/)

  const early = setup(t, {
    fetch: async () => { throw Error('ECONNREFUSED') },
    onSpawn: child => { queueMicrotask(() => child.emit('exit', 1)) }
  })
  early.installCli()
  const failed = await early.manager.start()
  assert.equal(failed.ok, false)
  assert.match(failed.error, /stopped before/i)
  assert.equal(early.manager.status().running, false)
})

test('a slow server of its own is waited for, and an unknown server gets no key', async t => {
  // An unknown server first, then ours. Later it misses two checks.
  const answers = [404, 401, 0, 0, 401]
  const slow = setup(t, { fetch: async () => { const status = answers.shift(); if (!status) throw Error('slow'); return { ok: true, status } } })
  slow.installCli()
  assert.equal((await slow.manager.start()).owned, true)
  assert.equal((await slow.manager.start()).owned, true)
  assert.equal(slow.spawned.length, 1)
  slow.manager.stop()
})

test('stops a server it started when the network can reach it, ending the whole tree', async t => {
  let up = false
  const calls = []
  const spawn = (file, args) => {
    const child = Object.assign(new EventEmitter(), { pid: 4321, kill() { assert.fail('Must end the tree') } })
    calls.push([path.win32.basename(file), args])
    up = true
    return child
  }
  const { installCli, manager } = setup(t, { windows: true, spawn, isLocalOnly: () => false,
    fetch: async () => { if (!up) throw Error('ECONNREFUSED'); return { ok: true, status: 401 } } })
  installCli()
  const res = await manager.start()
  assert.equal(res.ok, false)
  assert.match(res.error, /network/)
  assert.deepEqual(calls.at(-1), ['taskkill.exe', ['/PID', '4321', '/T', '/F']])
  assert.equal(manager.status().running, false)
})
