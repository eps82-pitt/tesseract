'use strict'

const { createAccounts, order } = require('./accounts')
const { createOmniRoute } = require('./omniroute')
const { checkVersions, toolFor, installCommand } = require('./versions')
const { findCli, cliName, toolRunner, cleanEnv, names } = require('./agents')
const path = require('node:path')
const { isExtra } = require('./extra')
const { createKey } = require('./keys')

const fail = error => ({ ok: false, error })

function createServices({ data, home, agents, env, windows, spawn, execFile, desktop, safeStorage,
  fetch, isLocalOnly, openDashboard, appVersion, jobs, models, refresh, switched, credits, loadModels, recheck, enable }) {
  const files = Object.fromEntries(agents.map(a => [a.id, a.file]))
  for (const name of ['gh', 'npm', 'winget']) {
    files[name === 'gh' ? 'github' : name] = findCli(name, env, windows)
  }
  const run = toolRunner({ data, spawn, execFile, windows })
  const omni = createOmniRoute({ data, home, env, windows, spawn, safeStorage, fetch, isLocalOnly })
  const perplexity = createKey({ file: path.join(data, 'perplexity-key.bin'), name: 'Perplexity', safeStorage })
  const accounts = createAccounts({ data, env, files, execFile: run, extraState: agent => accountState(agent),
    // Copilot saying it is signed out counts more than what worked before.
    copilotConnected: id => knownStates.get('copilot/' + id) !== 'signed-out' && (credits(id) || [...jobs.values()].some(j => j.agent === 'copilot'
      && (j.profile || 'default') === id && j.status === 'done')) })
  const profile = agent => accounts.list().find(a => a.agent === agent)?.active || 'default'
  const removing = new Set()
  const knownStates = new Map()
  function rememberState(row) {
    if (!row?.agent || !row.state) return
    const key = row.agent + '/' + (row.active || 'default')
    // A check that timed out says nothing new.
    if (row.state !== 'unknown' || !knownStates.has(key)) knownStates.set(key, row.state)
  }
  function accountState(agent, id = profile(agent)) {
    if (agent === 'perplexity') return perplexity.hasKey() ? 'connected' : 'signed-out'
    return knownStates.get(agent + '/' + id) || 'unknown'
  }
  // Tools that were installed after Tesseract started.
  function findMissing() {
    return agents.filter(agent => {
      const file = !agent.file && findCli(cliName(agent.id), env, windows)
      if (file) Object.assign(agent, { file, available: true, note: '' })
      if (file) files[agent.id] = file
      return file
    }).map(agent => agent.id)
  }
  function busy(agent, id) {
    return [...jobs.values()].some(j => j.agent === agent && j.profile === id && ['queued', 'running'].includes(j.status))
  }
  function profileEnv(agent, id) {
    if (removing.has(id)) throw Error('That profile is being removed.')
    return accounts.profileEnv(agent, id)
  }
  function status() {
    const { installed, running, keySaved } = omni.status()
    return { installed, running, keySaved }
  }

  function accountAction(input) {
    const { agent, action, profile: id, name } = input || {}
    if (!order.includes(agent) || (id != null && typeof id !== 'string') || (name != null && typeof name !== 'string')) {
      return fail('Choose a known service and profile.')
    }
    if (removing.has(id)) return fail('That profile is being removed.')
    try {
      if (action === 'update') {
        const tool = toolFor(agent, files[agent])
        if (!tool) return fail('This tool does not have an update command.')
        const [program, ...args] = tool.updateCommand.split(' ')
        return desktop.interactive({ file: files[program], args }, 'Update ' + tool.name, refresh)
      }
      if (action === 'install') {
        if (agent === 'github') return fail('This tool cannot be installed from here.')
        if (files[agent]) return fail(names[agent] + ' is already installed.')
        if (!files.winget) return fail('Windows cannot install this by itself. Update App Installer in the Microsoft Store, then try again.')
        enable(agent)
        return desktop.interactive({ file: files.winget, args: installCommand(agent) }, 'Install ' + names[agent], recheck)
      }
      if (agent === 'perplexity' && ['saveKey', 'removeKey'].includes(action)) {
        const result = action === 'saveKey' ? perplexity.saveKey(input.key) : perplexity.removeKey()
        if (!result.ok) return result
        if (action === 'saveKey') enable(agent)
        switched(agent)
        refresh()
        return { ok: true }
      }
      if (action === 'add' || action === 'rename') {
        const result = action === 'add' ? accounts.add(agent, name) : accounts.rename(agent, id, name)
        if (!result.ok) return result
        refresh()
        return { ok: true, profile: result.profile }
      }
      if (action === 'choose' || action === 'switch') {
        if (agent !== 'github') {
          if (!id) return fail('Choose a profile.')
          const result = accounts.choose(agent, id)
          if (!result.ok) return result
          switched(agent)
          refresh()
          return { ok: true, active: result.active }
        }
        return desktop.interactive(accounts.command(agent, 'switch', name || id), 'Switch GitHub account', code => {
          if (code === 0) switched(agent)
          refresh()
        })
      }
      if (agent === 'copilot' && ['remove', 'removeSignedOut'].includes(action)) {
        if (!id || id === 'default' || !accounts.list().find(a => a.agent === agent).profiles.some(p => p.id === id)) {
          return fail('Choose an extra Copilot profile.')
        }
        if (busy(agent, id)) return fail('Finish or stop tasks on this account first.')
        // Copilot has no non-interactive logout command.
        if (action === 'remove') return { ...fail('Sign out in Copilot first, then confirm removal.'), needsSignOut: true }
        const result = accounts.remove(agent, id)
        if (result.ok) {
          switched(agent)
          refresh()
        }
        return result
      }
      if (!['signin', 'signout', 'remove'].includes(action)) return fail('Choose a supported account action.')
      const target = id || profile(agent)
      const row = accounts.list().find(a => a.agent === agent)
      if (!row.profiles.some(p => p.id === target)) return fail('Choose a known account profile.')
      if (action === 'remove' && (!id || target === 'default')) return fail('The default account cannot be removed.')
      if (action !== 'signin' && busy(agent, target)) return fail('Finish or stop tasks on this account first.')
      const cmd = accounts.command(agent, action === 'remove' ? 'signout' : action, target)
      if (action === 'signin') enable(agent)
      const result = desktop.interactive(cmd, row.name + ' account', code => {
        if (action === 'remove') removing.delete(target)
        if (code === 0) {
          try {
            if (action === 'signout') knownStates.set(agent + '/' + target, 'signed-out')
            if (action === 'signin') knownStates.set(agent + '/' + target, 'connected')
            if (action === 'remove' && !busy(agent, target)) accounts.remove(agent, target)
            switched(agent)
          } catch { /* The profile remains listed if removal failed. */ }
        }
        refresh()
      })
      if (result.ok && action === 'remove') removing.add(target)
      return result
    } catch (err) {
      return fail(err.code ? 'Could not change this account.' : err.message)
    }
  }

  async function freeModels(input) {
    const { action, key } = input || {}
    let found = models.list('free')
    try {
      if (action === 'install') {
        const args = ['install', '-g', '--ignore-scripts', '--include=optional', 'omniroute']
        return desktop.interactive({ file: files.npm, args }, 'Install OmniRoute', refresh)
      }
      if (action === 'save' || action === 'remove') {
        const result = action === 'save' ? omni.saveKey(key) : omni.removeKey()
        if (!result.ok) return fail('Could not save the key. Check the key and Windows encryption.')
        refresh()
      } else if (['start', 'dashboard', 'test', 'models'].includes(action)) {
        if (['test', 'models'].includes(action) && !omni.hasKey()) return fail('Save an OmniRoute key first.')
        const result = await omni.start()
        if (!result.ok) return fail(result.error)
        if (action === 'dashboard') await openDashboard()
        if (action === 'test' || action === 'models') {
          const result = await omni.models()
          if (!result.ok) return fail('Could not read models. Check the server and saved key.')
          found = result.models
        }
      } else if (action !== 'status') return fail('Choose a supported Free models action.')
      return { ok: true, ...status(), models: structuredClone(found) }
    } catch { return fail('Could not complete the OmniRoute request.') }
  }

  async function versions() {
    const tools = await checkVersions({ files, execFile: run, env })
    return { ok: true, appVersion, tools }
  }

  async function rows() {
    if (findMissing().length) refresh()
    const rows = await accounts.status()
    for (const row of rows) rememberState(row)
    // Gemini may have been signed in after Tesseract started.
    if (rows.some(r => r.agent === 'gemini' && r.state === 'connected') && !models.list('gemini').length) {
      loadModels('gemini')
    }
    for (const row of rows) if (Object.hasOwn(files, row.agent)) row.installed = !!files[row.agent]
    rows.splice(-1, 0, { agent: 'free', name: 'Free models', ...status() })
    return rows
  }

  function askGemini(done) {
    if (!files.gemini) return
    run(files.gemini, ['usage', '--json'], { env: cleanEnv(env), timeout: 15000, maxBuffer: 65536, windowsHide: true },
      (err, text) => { if (!err) done(text) })
  }

  return { files, run, profile, profileEnv, accountState, rememberState, checkAccount: id => accounts.status(id), findMissing, omni, askGemini, perplexityKey: perplexity.readKey, api: { accounts: rows, accountAction, freeModels, versions } }
}

module.exports = { createServices }
