'use strict'

const crypto = require('node:crypto')
const fs = require('node:fs')
const path = require('node:path')
const { cleanEnv, validId } = require('./agents')
const { extra, isExtra } = require('./extra')
const { readJson, writeJson } = require('./store')

const order = ['claude', 'codex', 'gemini', 'copilot', ...Object.keys(extra), 'github']
const names = { claude: 'Claude', codex: 'Codex', gemini: 'Gemini', copilot: 'Copilot',
  ...Object.fromEntries(Object.entries(extra).map(([id, { name }]) => [id, name])), github: 'GitHub' }
const defaultFiles = { claude: 'claude', codex: 'codex', gemini: 'agy', copilot: 'copilot',
  ...Object.fromEntries(Object.entries(extra).map(([id, { cli }]) => [id, cli])), github: 'gh' }
const profileEnvVars = { claude: 'CLAUDE_CONFIG_DIR', codex: 'CODEX_HOME', copilot: 'COPILOT_HOME' }
const ghUserRe = /^[a-zA-Z0-9][a-zA-Z0-9-]{0,38}$/
const emailRe = /[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}/
const statusTimeoutMs = 15000

function cleanLabel(value) {
  if (typeof value !== 'string') return ''
  const text = value.replace(/[\x00-\x1f\x7f]+/g, ' ').trim().slice(0, 120)
  if (!text) return ''
  if (/^(?:gh[opusr]_|github_pat_|sk-|eyJ)/i.test(text)) return ''
  if (/\b(?:bearer|token|secret|password|api[_-]?key)\b/i.test(text)) return ''
  if (!text.includes('@') && /[A-Za-z0-9+/_-]{32,}/.test(text)) return ''
  return text
}

function cleanName(value) {
  if (typeof value !== 'string') return ''
  const text = value.replace(/[\x00-\x1f\x7f]+/g, '').trim()
  return text && text.length <= 60 ? text : ''
}

function isMissingOrTimeout(err) {
  return !err || err.code === 'ENOENT' || err.code === 'ETIMEDOUT' || err.killed === true
}

function createAccounts({ data, env = {}, execFile, files = {}, copilotConnected = () => false, extraState = () => 'unknown', uuid = crypto.randomUUID, timeoutMs = statusTimeoutMs }) {
  const storeFile = path.join(data, 'accounts.json')
  const accountsRoot = path.join(data, 'accounts')
  const store = {}

  const saved = readJson(storeFile)
  for (const agent of Object.keys(profileEnvVars)) {
    const raw = saved?.[agent]
    const seen = new Set()
    const profiles = []
    if (Array.isArray(raw?.profiles)) {
      for (const item of raw.profiles) {
        const name = cleanName(item?.name)
        if (!name || !validId(item?.id) || item.id === 'default' || seen.has(item.id)) continue
        seen.add(item.id)
        profiles.push({ id: item.id, name })
      }
    }
    const active = seen.has(raw?.active) ? raw.active : 'default'
    store[agent] = { active, profiles }
  }

  const persist = () => writeJson(storeFile, store)
  const binary = agent => files[agent] || defaultFiles[agent]

  function profileDir(agent, profileId) {
    return path.join(accountsRoot, agent, profileId)
  }

  function resolveProfile(agent, profileId) {
    if (!Object.hasOwn(profileEnvVars, agent)) return 'default'
    if (profileId == null || profileId === '' || profileId === 'default') return 'default'
    if (store[agent].profiles.some(p => p.id === profileId)) return profileId
    throw Error('Unknown account profile')
  }

  function profileEnv(agent, profileId) {
    if (!Object.hasOwn(profileEnvVars, agent)) return {}
    const id = profileId === undefined ? store[agent].active : resolveProfile(agent, profileId)
    if (id === 'default') return {}
    const dir = profileDir(agent, id)
    if (isLink(accountsRoot) || isLink(path.dirname(dir)) || isLink(dir)) throw Error('Refused to use a linked account profile.')
    return { [profileEnvVars[agent]]: dir }
  }

  function profilesFor(agent) {
    if (!Object.hasOwn(profileEnvVars, agent)) return [{ id: 'default', name: 'Default' }]
    return [{ id: 'default', name: 'Default' }, ...store[agent].profiles.map(p => ({ ...p }))]
  }

  function list() {
    return order.map(agent => ({
      agent,
      name: names[agent],
      supportsProfiles: Object.hasOwn(profileEnvVars, agent),
      active: Object.hasOwn(profileEnvVars, agent) ? store[agent].active : 'default',
      profiles: profilesFor(agent)
    }))
  }

  function run(agent, args, profileId) {
    return new Promise(resolve => {
      let settled = false
      const finish = value => {
        if (settled) return
        settled = true
        clearTimeout(timer)
        resolve(value)
      }
      const timer = setTimeout(() => finish({ err: { code: 'ETIMEDOUT' }, stdout: '', stderr: '' }), timeoutMs)
      let childEnv
      try { childEnv = cleanEnv({ ...env, ...profileEnv(agent, profileId) }) }
      catch { finish({ err: { code: 'EINVAL' }, stdout: '', stderr: '' }); return }
      try {
        execFile(binary(agent), args, { env: childEnv, windowsHide: true, timeout: timeoutMs, maxBuffer: 64 * 1024 },
          (err, stdout = '', stderr = '') => finish({ err, stdout: String(stdout || ''), stderr: String(stderr || '') }))
      } catch (err) {
        finish({ err, stdout: '', stderr: '' })
      }
    })
  }

  function baseRow(agent, profileId) {
    const active = Object.hasOwn(profileEnvVars, agent)
      ? (profileId === undefined ? store[agent].active : profileId)
      : 'default'
    return { agent, name: names[agent], state: 'unknown', account: '', plan: '', active, profiles: profilesFor(agent) }
  }

  async function checkClaude(profileId) {
    const row = baseRow('claude', profileId)
    const { err, stdout } = await run('claude', ['auth', 'status', '--json'], profileId)
    let json = null
    try { json = JSON.parse(stdout) } catch { /* Non-JSON output is never returned. */ }
    if (json && typeof json === 'object') {
      if (json.loggedIn === true) {
        row.state = 'connected'
        row.account = cleanLabel(json.email)
        row.plan = cleanLabel(json.subscriptionType)
      } else if (json.loggedIn === false) {
        row.state = 'signed-out'
      }
      return row
    }
    if (err && !isMissingOrTimeout(err) && Number.isInteger(err.code) && err.code > 0) row.state = 'signed-out'
    return row
  }

  async function checkCodex(profileId) {
    const row = baseRow('codex', profileId)
    const { err, stdout, stderr } = await run('codex', ['login', 'status'], profileId)
    if (!err) {
      row.state = 'connected'
      const email = (stdout + '\n' + stderr).match(emailRe)?.[0]
      if (email) row.account = cleanLabel(email)
    } else if (!isMissingOrTimeout(err) && Number.isInteger(err.code) && err.code > 0) {
      row.state = 'signed-out'
    }
    return row
  }

  async function checkGemini() {
    const row = baseRow('gemini')
    const { err } = await run('gemini', ['login', '--status'])
    if (!err) row.state = 'connected'
    else if (!isMissingOrTimeout(err) && Number.isInteger(err.code) && err.code > 0) row.state = 'signed-out'
    return row
  }

  function checkCopilot(profileId) {
    const row = baseRow('copilot', profileId)
    const connected = typeof copilotConnected === 'function' ? copilotConnected(row.active) : !!copilotConnected
    row.state = connected ? 'connected' : 'unknown'
    return row
  }

  function parseGhHosts(stdout) {
    let json = null
    try { json = JSON.parse(stdout) } catch { return null }
    const hosts = json?.hosts
    if (!hosts || typeof hosts !== 'object') return null
    const entries = Array.isArray(hosts['github.com']) ? hosts['github.com']
      : Object.values(hosts).find(Array.isArray) || []
    const accounts = []
    for (const entry of entries) {
      if (typeof entry?.login === 'string' && ghUserRe.test(entry.login) && !accounts.includes(entry.login)) {
        accounts.push(entry.login)
      }
    }
    const current = entries.find(e => e?.active) || entries[0]
    const active = current?.state === 'success' ? current : null
    return { state: active ? 'connected' : 'signed-out', account: active?.login && ghUserRe.test(active.login) ? active.login : '', accounts }
  }

  async function checkGithub() {
    const row = baseRow('github')
    row.accounts = []
    const jsonRun = await run('github', ['auth', 'status', '--json', 'hosts'])
    if (!jsonRun.err || jsonRun.stdout) {
      const parsed = parseGhHosts(jsonRun.stdout)
      if (parsed) return { ...row, ...parsed }
    }
    if (jsonRun.err && isMissingOrTimeout(jsonRun.err)) return row
    const textRun = await run('github', ['auth', 'status'])
    const combined = (textRun.stdout + '\n' + textRun.stderr).split(/\r?\n/)
    for (const line of combined) {
      if (/token/i.test(line)) continue
      const match = line.match(/Logged in to [^\s]+ (?:account|as) ([a-zA-Z0-9][a-zA-Z0-9-]{0,38})\b/i)
      if (match && !row.accounts.includes(match[1])) row.accounts.push(match[1])
    }
    if (row.accounts.length) {
      row.state = 'connected'
      row.account = row.accounts[0]
    } else if (textRun.err && !isMissingOrTimeout(textRun.err) && Number.isInteger(textRun.err.code) && textRun.err.code > 0) {
      row.state = 'signed-out'
    }
    return row
  }

  function checkOne(agent, profileId) {
    switch (agent) {
      case 'claude': return checkClaude(profileId)
      case 'codex': return checkCodex(profileId)
      case 'gemini': return checkGemini()
      case 'copilot': return Promise.resolve(checkCopilot(profileId))
      case 'github': return checkGithub()
      default:
        if (isExtra(agent)) return Promise.resolve({ ...baseRow(agent), state: extraState(agent) })
        return Promise.reject(Error('Unknown service'))
    }
  }

  function status(agent, profileId) {
    if (agent !== undefined) return checkOne(agent, profileId)
    return Promise.all(order.map(id => checkOne(id)))
  }

  function command(agent, action, target) {
    const file = binary(agent)
    switch (agent) {
      case 'claude':
        if (action === 'signin') return { file, args: ['auth', 'login'], env: profileEnv('claude', target) }
        if (action === 'signout') return { file, args: ['auth', 'logout'], env: profileEnv('claude', target) }
        break
      case 'codex':
        if (action === 'signin') return { file, args: ['login'], env: profileEnv('codex', target) }
        if (action === 'signout') return { file, args: ['logout'], env: profileEnv('codex', target) }
        break
      case 'gemini':
        if (action === 'signin') return { file, args: ['login'], env: {} }
        if (action === 'signout') return { file, args: ['logout'], env: {} }
        break
      case 'copilot':
        if (action === 'signin') return { file, args: ['login'], env: profileEnv('copilot', target) }
        if (action === 'signout') throw Error('Copilot does not have a sign-out command.')
        break
      case 'github':
        if (action === 'signin') return { file, args: ['auth', 'login', '--web'], env: {} }
        if (action === 'signout') return { file, args: ['auth', 'logout'], env: {} }
        if (action === 'switch') {
          if (typeof target !== 'string' || !ghUserRe.test(target)) throw Error('Invalid GitHub username.')
          return { file, args: ['auth', 'switch', '--user', target], env: {} }
        }
        break
      default:
        if (!isExtra(agent)) throw Error('Unknown service.')
        if (['signin', 'signout'].includes(action) && extra[agent][action]) return { file, args: extra[agent][action], env: {} }
        if (action === 'signout') throw Error(names[agent] + ' does not have a sign-out command.')
    }
    throw Error('Unsupported account action.')
  }

  function isLink(target) {
    const stat = fs.lstatSync(target, { throwIfNoEntry: false })
    return stat ? stat.isSymbolicLink() : false
  }

  function add(agent, name) {
    if (!Object.hasOwn(profileEnvVars, agent)) return { ok: false, error: 'This service does not support extra profiles.' }
    const label = cleanName(name)
    if (!label) return { ok: false, error: 'Enter a profile name (up to 60 characters).' }
    const id = uuid()
    if (!validId(id) || id === 'default' || store[agent].profiles.some(p => p.id === id)) {
      return { ok: false, error: 'Could not create a unique profile ID.' }
    }
    const agentDir = path.join(accountsRoot, agent)
    const dir = path.join(agentDir, id)
    if (isLink(accountsRoot) || isLink(agentDir) || isLink(dir)) {
      return { ok: false, error: 'Refused to use a linked accounts folder.' }
    }
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 })
    const profile = { id, name: label }
    store[agent].profiles.push(profile)
    persist()
    return { ok: true, profile: { ...profile }, env: { [profileEnvVars[agent]]: dir } }
  }

  function rename(agent, profileId, name) {
    if (!Object.hasOwn(profileEnvVars, agent)) return { ok: false, error: 'This service does not support extra profiles.' }
    if (profileId === 'default') return { ok: false, error: 'The default account cannot be renamed.' }
    const profile = store[agent].profiles.find(p => p.id === profileId)
    if (!profile) return { ok: false, error: 'Account profile not found.' }
    const label = cleanName(name)
    if (!label) return { ok: false, error: 'Enter a profile name (up to 60 characters).' }
    profile.name = label
    persist()
    return { ok: true, profile: { ...profile } }
  }

  function choose(agent, profileId) {
    const before = store[agent]?.active
    if (agent === 'github') {
      if (typeof profileId !== 'string' || !ghUserRe.test(profileId)) return { ok: false, error: 'Invalid GitHub username.' }
      return { ok: true, command: command('github', 'switch', profileId) }
    }
    if (!Object.hasOwn(profileEnvVars, agent)) return { ok: false, error: 'This service does not support switching.' }
    try {
      const id = resolveProfile(agent, profileId)
      const env = profileEnv(agent, id)
      store[agent].active = id
      persist()
      return { ok: true, active: id, env }
    } catch {
      store[agent].active = before
      return { ok: false, error: 'Account profile not found.' }
    }
  }

  function remove(agent, profileId) {
    if (!Object.hasOwn(profileEnvVars, agent)) return { ok: false, error: 'This service does not support extra profiles.' }
    if (!profileId || profileId === 'default') return { ok: false, error: 'The default account cannot be removed.' }
    if (!validId(profileId)) return { ok: false, error: 'Invalid account profile ID.' }
    const index = store[agent].profiles.findIndex(p => p.id === profileId)
    if (index === -1) return { ok: false, error: 'Account profile not found.' }

    const agentDir = path.join(accountsRoot, agent)
    const target = path.join(agentDir, profileId)
    // Reject links at every segment before resolving or deleting anything.
    if (isLink(accountsRoot) || isLink(agentDir)) {
      return { ok: false, error: 'Refused to remove a profile inside a linked folder.' }
    }
    const stat = fs.lstatSync(target, { throwIfNoEntry: false })
    if (stat) {
      if (stat.isSymbolicLink() || !stat.isDirectory()) {
        return { ok: false, error: 'Refused to remove a link or non-folder profile path.' }
      }
      const realRoot = fs.realpathSync(accountsRoot)
      const realAgent = fs.realpathSync(agentDir)
      const realTarget = fs.realpathSync(target)
      if (path.dirname(realAgent) !== realRoot || path.basename(realAgent) !== agent
        || path.dirname(realTarget) !== realAgent || path.basename(realTarget) !== profileId) {
        return { ok: false, error: 'Refused to remove a folder outside the accounts directory.' }
      }
      fs.rmSync(realTarget, { recursive: true, force: false })
    }
    store[agent].profiles.splice(index, 1)
    if (store[agent].active === profileId) store[agent].active = 'default'
    persist()
    return { ok: true, active: store[agent].active }
  }

  return { status, command, list, profileEnv, add, rename, choose, remove }
}

module.exports = { order, names, profileEnvVars, cleanLabel, createAccounts }
