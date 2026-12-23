'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { createAccounts, order } = require('../src/engine/accounts')

function fixture(t, options = {}) {
  const data = fs.mkdtempSync(path.join(__dirname, 'accounts-'))
  const calls = []
  let seq = 0
  const accounts = createAccounts({
    data,
    env: { CLAUDECODE: '1', PATH: process.env.PATH },
    execFile: options.execFile || ((file, args, opts, done) => {
      calls.push({ file, args, opts })
      done(null, '', '')
    }),
    copilotConnected: options.copilotConnected,
    timeoutMs: options.timeoutMs,
    uuid: () => `11111111-1111-4111-8111-00000000000${++seq}`
  })
  t.after(() => {
    if (path.dirname(data) === __dirname) fs.rmSync(data, { recursive: true, force: true, maxRetries: 3 })
  })
  return { data, accounts, calls }
}

test('status returns services in exact order with copilot before github and strips secrets', async t => {
  const secretToken = 'gho_SuperSecretTokenValue1234567890'
  const { accounts, calls } = fixture(t, {
    copilotConnected: true,
    execFile(file, args, opts, done) {
      if (file === 'claude') {
        assert.equal(opts.env.CLAUDECODE, undefined)
        return done(null, JSON.stringify({ loggedIn: true, email: 'user@example.com', subscriptionType: 'max', token: secretToken }))
      }
      if (file === 'codex') return done(null, `Logged in using ChatGPT ${secretToken}`)
      if (file === 'agy') return done(null, '')
      if (file === 'gh' && args.includes('--json')) {
        return done(null, JSON.stringify({
          hosts: { 'github.com': [
            { state: 'success', active: false, login: 'second-user', token: secretToken },
            { state: 'success', active: true, login: 'main-user', token: secretToken }
          ] }
        }))
      }
      done(Error('unexpected'), '', '')
    }
  })
  const rows = await accounts.status()
  assert.deepEqual(rows.map(r => r.agent), ['claude', 'codex', 'gemini', 'copilot', 'grok', 'perplexity', 'kimi', 'opencode', 'github'])
  assert.deepEqual([...order].sort(), rows.map(r => r.agent).filter(id => order.includes(id)).sort())
  assert.equal(rows[0].state, 'connected')
  assert.equal(rows[0].account, 'user@example.com')
  assert.equal(rows[0].plan, 'max')
  assert.equal(rows[1].state, 'connected')
  assert.equal(rows[2].state, 'connected')
  assert.equal(rows[3].state, 'connected')
  assert.equal(rows.at(-1).state, 'connected')
  assert.equal(rows.at(-1).account, 'main-user')
  assert.deepEqual(rows.at(-1).accounts, ['second-user', 'main-user'])
  assert.equal(JSON.stringify(rows).includes(secretToken), false)
  assert.equal(calls.length, 0)
})

test('github falls back to text status without token lines and signed-out states are reported safely', async t => {
  const secretToken = 'ghp_AnotherSecretTokenValue987654321'
  const { accounts } = fixture(t, {
    execFile(file, args, opts, done) {
      if (file === 'claude') return done(Object.assign(Error('raw secret ' + secretToken), { code: 1 }), JSON.stringify({ loggedIn: false }))
      if (file === 'codex') return done(Object.assign(Error(secretToken), { code: 1 }), '', secretToken)
      if (file === 'agy') return done(Object.assign(Error(secretToken), { code: 1 }), '', secretToken)
      if (file === 'gh' && args.includes('--json')) return done(Object.assign(Error('unknown flag'), { code: 1 }), '', 'unknown flag: --json')
      if (file === 'gh') {
        return done(null, [
          'github.com',
          '  Logged in to github.com account octocat (keyring)',
          `  - Token: ${secretToken}`,
          `  - Active account: true`
        ].join('\n'))
      }
      done(Error('unexpected'), '', '')
    }
  })
  const rows = await accounts.status()
  assert.equal(rows[0].state, 'signed-out')
  assert.equal(rows[1].state, 'signed-out')
  assert.equal(rows[2].state, 'signed-out')
  assert.equal(rows[3].state, 'unknown')
  assert.equal(rows.at(-1).state, 'connected')
  assert.equal(rows.at(-1).account, 'octocat')
  const serialized = JSON.stringify(rows)
  assert.equal(serialized.includes(secretToken), false)
  assert.equal(serialized.includes('keyring'), false)
})

test('status treats missing binaries and timeouts as unknown', async t => {
  const { accounts } = fixture(t, {
    timeoutMs: 30,
    execFile(file, args, opts, done) {
      if (file === 'claude') return done(Object.assign(Error('missing'), { code: 'ENOENT' }))
      // Never call done to verify the timeout guard fires.
    }
  })
  const rows = await accounts.status()
  assert.ok(rows.every(r => r.state === 'unknown'))
})

test('command returns sign-in, sign-out and switch descriptions with profile env', t => {
  const { data, accounts } = fixture(t)
  const added = accounts.add('claude', 'Work')
  assert.equal(added.ok, true)
  const expectedDir = path.join(data, 'accounts', 'claude', added.profile.id)
  assert.deepEqual(accounts.command('claude', 'signin', added.profile.id), {
    file: 'claude', args: ['auth', 'login'], env: { CLAUDE_CONFIG_DIR: expectedDir }
  })
  assert.deepEqual(accounts.command('claude', 'signout', 'default'), {
    file: 'claude', args: ['auth', 'logout'], env: {}
  })
  assert.deepEqual(accounts.command('codex', 'signin', 'default'), {
    file: 'codex', args: ['login'], env: {}
  })
  assert.deepEqual(accounts.command('codex', 'signout', 'default'), {
    file: 'codex', args: ['logout'], env: {}
  })
  assert.deepEqual(accounts.command('gemini', 'signin'), { file: 'agy', args: ['login'], env: {} })
  assert.deepEqual(accounts.command('gemini', 'signout'), { file: 'agy', args: ['logout'], env: {} })
  assert.deepEqual(accounts.command('copilot', 'signin', 'default'), { file: 'copilot', args: ['login'], env: {} })
  assert.throws(() => accounts.command('copilot', 'signout'), /sign-out/)
  assert.deepEqual(accounts.command('github', 'signin'), { file: 'gh', args: ['auth', 'login', '--web'], env: {} })
  assert.deepEqual(accounts.command('github', 'signout'), { file: 'gh', args: ['auth', 'logout'], env: {} })
  assert.deepEqual(accounts.command('github', 'switch', 'octocat'), {
    file: 'gh', args: ['auth', 'switch', '--user', 'octocat'], env: {}
  })
  assert.throws(() => accounts.command('github', 'switch', '--evil'), /username/)
})

test('profiles add, rename, choose, persist and remove safely while protecting default and links', t => {
  const { data, accounts } = fixture(t)
  const a1 = accounts.add('codex', 'Personal')
  assert.equal(a1.ok, true)
  const dir1 = path.join(data, 'accounts', 'codex', a1.profile.id)
  assert.equal(fs.existsSync(dir1), true)
  assert.deepEqual(accounts.choose('codex', a1.profile.id), {
    ok: true, active: a1.profile.id, env: { CODEX_HOME: dir1 }
  })
  assert.equal(accounts.rename('codex', a1.profile.id, 'Side project').ok, true)
  assert.equal(accounts.rename('codex', 'default', 'Nope').ok, false)
  assert.equal(accounts.remove('codex', 'default').ok, false)
  assert.equal(accounts.add('gemini', 'Extra').ok, false)

  const reloaded = createAccounts({ data, execFile: (_, __, ___, d) => d(null, '', '') })
  assert.equal(reloaded.list().find(r => r.agent === 'codex').active, a1.profile.id)
  assert.equal(reloaded.list().find(r => r.agent === 'codex').profiles[1].name, 'Side project')

  // Reject removal when the profile directory has been replaced with a junction/symlink.
  const outside = path.join(data, 'outside')
  fs.mkdirSync(outside)
  fs.rmSync(dir1, { recursive: true })
  fs.symlinkSync(outside, dir1, 'junction')
  assert.throws(() => reloaded.profileEnv('codex', a1.profile.id), /linked/)
  assert.equal(reloaded.choose('codex', a1.profile.id).ok, false)
  const blocked = reloaded.remove('codex', a1.profile.id)
  assert.equal(blocked.ok, false)
  assert.equal(fs.existsSync(outside), true)

  fs.unlinkSync(dir1)
  fs.mkdirSync(dir1)
  const removed = reloaded.remove('codex', a1.profile.id)
  assert.deepEqual(removed, { ok: true, active: 'default' })
  assert.equal(fs.existsSync(dir1), false)
  assert.equal(reloaded.list().find(r => r.agent === 'codex').profiles.length, 1)
})
