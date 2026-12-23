'use strict'

const { cleanEnv, names, wingetIds, cliName } = require('./agents')
const { extra, isExtra } = require('./extra')

const defaultTimeoutMs = 15000

const tools = [
  { id: 'claude', name: names.claude, binary: 'claude', source: 'claude',
    pkg: '@anthropic-ai/claude-code', updateCommand: 'claude update' },
  { id: 'codex', name: names.codex, binary: 'codex', source: 'npm',
    pkg: '@openai/codex', updateCommand: 'npm install -g @openai/codex@latest' },
  { id: 'gemini', name: names.gemini, binary: 'agy', source: 'winget',
    updateCommand: 'winget upgrade --id Google.AntigravityCLI --exact' },
  { id: 'copilot', name: names.copilot, binary: 'copilot', source: 'npm',
    pkg: '@github/copilot', updateCommand: 'npm install -g @github/copilot@latest' },
  ...Object.entries(extra).filter(([, tool]) => tool.update).map(([id, { name, cli, pkg, update }]) => (
    { id, name, binary: cli, source: 'npm', pkg, updateCommand: update }))
]

const wingetId = id => wingetIds[cliName(id)]
// A tool has to be updated by whatever installed it.
function toolFor(id, file) {
  const tool = tools.find(t => t.id === id)
  return tool && /[\\/]WinGet[\\/]/i.test(file || '')
    ? { ...tool, source: 'winget', updateCommand: 'winget upgrade --id ' + wingetId(id) + ' --exact' } : tool
}
// winget comes with Windows, so this works without Node.js.
const installCommand = id => ['install', '--id', wingetId(id), '--exact', '--source', 'winget']

function parseVersion(text) {
  if (typeof text !== 'string') return null
  const match = text.match(/\bv?(\d+\.\d+(?:\.\d+)?(?:-[0-9A-Za-z.-]+)?)\b/)
  return match ? match[1] : null
}

function parseWingetVersion(text) {
  if (typeof text !== 'string') return null
  const match = text.match(/^\s*Version\s*:\s*v?(\d+\.\d+(?:\.\d+)?(?:-[0-9A-Za-z.-]+)?)\s*$/im)
  return match ? match[1] : null
}

function compareVersions(a, b) {
  const [coreA, preA = ''] = a.split('-', 2)
  const [coreB, preB = ''] = b.split('-', 2)
  const partsA = coreA.split('.').map(Number)
  const partsB = coreB.split('.').map(Number)
  const len = Math.max(partsA.length, partsB.length)
  for (let i = 0; i < len; i++) {
    const diff = (partsA[i] || 0) - (partsB[i] || 0)
    if (diff !== 0) return diff > 0 ? 1 : -1
  }
  if (preA === preB) return 0
  if (!preA) return 1
  if (!preB) return -1
  return preA.localeCompare(preB, 'en', { numeric: true })
}

function runCommand(execFile, file, args, env, timeoutMs) {
  return new Promise(resolve => {
    let settled = false
    const finish = value => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      resolve(value)
    }
    const timer = setTimeout(() => finish(null), timeoutMs)
    try {
      execFile(file, args, { env: cleanEnv(env), windowsHide: true, timeout: timeoutMs, maxBuffer: 64 * 1024 },
        (err, stdout = '') => finish(err ? null : String(stdout || '')))
    } catch {
      finish(null)
    }
  })
}

async function runWithTimeout(fn, timeoutMs) {
  let timer
  try {
    return await Promise.race([
      Promise.resolve().then(fn),
      new Promise(resolve => { timer = setTimeout(() => resolve(null), timeoutMs) })
    ])
  } catch {
    return null
  } finally {
    clearTimeout(timer)
  }
}

async function checkLatest(tool, { execFile, env, files, timeoutMs, claudeLatest }) {
  if (tool.source === 'claude' && typeof claudeLatest === 'function') {
    return parseVersion(await runWithTimeout(claudeLatest, timeoutMs)) || 'Unknown'
  }
  if (tool.source === 'winget') {
    const out = await runCommand(execFile, files.winget || 'winget',
      ['show', '--id', wingetId(tool.id), '--exact', '--accept-source-agreements'], env, timeoutMs)
    return parseWingetVersion(out) || 'Unknown'
  }
  const out = await runCommand(execFile, files.npm || 'npm', ['view', tool.pkg, 'version'], env, timeoutMs)
  return parseVersion(out) || 'Unknown'
}

function checkVersions({ execFile, env = {}, files = {}, timeoutMs = defaultTimeoutMs, claudeLatest } = {}) {
  return Promise.all(tools.filter(({ id }) => !isExtra(id) || files[id]).map(async ({ id }) => {
    const tool = toolFor(id, files[id])
    const [installedOut, latest] = await Promise.all([
      runCommand(execFile, files[tool.id] || tool.binary, ['--version'], env, timeoutMs),
      checkLatest(tool, { execFile, env, files, timeoutMs, claudeLatest })
    ])
    const installed = parseVersion(installedOut) || 'Unknown'
    const updateAvailable = installed !== 'Unknown' && latest !== 'Unknown' && compareVersions(latest, installed) > 0
    return {
      id: tool.id,
      name: tool.name,
      installed,
      latest,
      updateAvailable,
      updateCommand: tool.updateCommand
    }
  }))
}

module.exports = { tools, toolFor, installCommand, parseVersion, parseWingetVersion, compareVersions, checkVersions }
