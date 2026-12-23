'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { readJson, writeJson } = require('./store')
const { askClaude, askCopilot, askExtra } = require('./askmodels')
const { freeModels, validModelId } = require('./omniroute')
const { isExtra, freeInOpenCode } = require('./extra')
const { sortEfforts } = require('./savings')

// Even a locally edited cache must not introduce cmd.exe syntax or CLI switches.
const safeValue = value => typeof value === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$/.test(value)
const label = value => typeof value === 'string' ? value : ''

function clean(items, valid = safeValue) {
  if (!Array.isArray(items)) return []
  return items.filter(item => valid(item?.id)).map(item => ({
    id: item.id, name: label(item.name).slice(0, 60) || item.id, note: '',
    efforts: Array.isArray(item.efforts) ? sortEfforts(item.efforts.filter(safeValue)) : [],
    ...(item.older === true && { older: true }), ...(item.paid === true && { paid: true })
  }))
}

// Strongest first, as on each maker's own model page (2026-12-21).
const families = {
  claude: ['fable|mythos', 'opus', 'sonnet', 'haiku'],
  gemini: ['neon', 'carbon', 'helium', 'hydrogen', 'argon']
}
// These list models of many makers, which are easier to find from A to Z.
const mixed = ['copilot', 'perplexity', 'opencode']
// "Auto", then type by type, each with its newest version first. The other tools list their strongest type first.
function inOrder(agent, items) {
  const version = m => m.name.match(/\d+(\.\d+)*/)?.[0] || ''
  const type = m => m.name.replace(version(m), '').toLowerCase()
  const types = [...new Set(items.map(type))]
  if (mixed.includes(agent)) types.sort((a, b) => a.localeCompare(b, 'en', { numeric: true }))
  const rank = m => {
    if (!families[agent]) return types.indexOf(type(m))
    const at = families[agent].findIndex(names => RegExp(names, 'i').test(m.name))
    return at < 0 ? families[agent].length : at
  }
  return [...items].sort((a, b) => (b.id === 'auto') - (a.id === 'auto') || rank(a) - rank(b) || version(b).localeCompare(version(a), 'en', { numeric: true })
    || /mythos/i.test(a.name) - /mythos/i.test(b.name))
}

// gpt-6.3-astra becomes "6.3 Astra".
function shortName(slug) {
  const [, version, type] = slug.match(/^gpt-([\d.]+)-(.+)$/) || []
  return type && version + ' ' + type.split('-').map(word => word[0]?.toUpperCase() + word.slice(1)).join(' ')
}

function codexModels(file) {
  const entries = readJson(file)?.models
  const models = []
  if (Array.isArray(entries)) for (const entry of entries) {
    if (entry?.visibility !== 'list' || !safeValue(entry.slug)) continue
    const levels = entry.supported_reasoning_levels
    models.push({ id: entry.slug, name: shortName(entry.slug) || label(entry.display_name) || entry.slug, note: label(entry.description),
      efforts: Array.isArray(levels) ? sortEfforts(levels.map(level => level?.effort).filter(safeValue)) : [] })
  }
  return models.length ? models : [{ id: 'default', name: 'Default', note: '', efforts: [] }]
}

// gpt-6.2-sol and gpt-6-sol are one type; only the highest version of each is offered.
function newest(models, field = 'id') {
  const best = new Map()
  for (const model of models) {
    const [, before, version, after] = model[field].match(/^(\D*)([\d.]+)(.*)$/) || [, model[field], '0', '']
    const type = before + '*' + after, old = best.get(type)
    if (!old || version.localeCompare(old.version, 'en', { numeric: true }) > 0) best.set(type, { model, version })
  }
  const keep = new Set([...best.values()].map(b => b.model))
  return models.filter(m => keep.has(m))
}

function createModels(home, jobs, refresh, data) {
  const file = path.join(home, '.codex', 'models_cache.json')
  // Used until Claude Code has listed the account's models. Versions the names pointed to on 2026-12-21.
  // A job that reports a newer one updates its name.
  const claude = ['Opus 5.6', 'Sonnet 5.6', 'Fable 5.2', 'Haiku 5.5'].map(name => ({
    id: name.split(' ')[0].toLowerCase(), name, note: '', efforts: ['low', 'medium', 'high', 'xhigh', 'max'],
    ...(name.startsWith('Fable') && { paid: true })
  }))
  const copilot = [{ id: 'auto', name: 'Auto', note: '', efforts: [] }]
  // What each account's tool listed last, by "agent/profile".
  const saved = data && path.join(data, 'models.json')
  const found = Object.fromEntries(Object.entries(saved && readJson(saved) || {}).map(([key, items]) => [key, clean(items, isExtra(key.split('/')[0]) ? validModelId : safeValue)]))
  let account = { chosen: () => ({}), profile: () => 'default', codexHome: () => null }
  const key = agent => agent + '/' + account.profile(agent)
  let codex, stamp
  const free = freeModels.map(m => ({ ...m, note: '', efforts: [] }))
  function askGemini({ file, run, env }) {
    return new Promise(resolve => {
      run(file, ['models'], { env, windowsHide: true, timeout: 15000, maxBuffer: 65536 },
        (err, text) => resolve({ models: err ? [] : require('./gemini').parseModels(String(text)) }))
    })
  }
  // Asks the signed-in account which models it has. The last answer stays if this fails.
  async function load(agent, options, force) {
    const ask = { claude: askClaude, gemini: askGemini, copilot: askCopilot }[agent] || isExtra(agent) && askExtra, id = key(agent)
    if (!ask || !options.file || agent === 'copilot' && found[id] && !force) return
    // Asking starts a session in the agent's own history, so it happens once per sign-in.
    if (isExtra(agent) && found[id] && !force) return { models: found[id] }
    const result = await ask({ ...options, agent, data })
    const items = clean(result.models, isExtra(agent) ? validModelId : safeValue)
    if (items.length) {
      found[id] = items
      try { if (saved) writeJson(saved, found) } catch { /* Asked again next time. */ }
    }
    refresh()
    return result
  }
  // Older versions and models that may cost extra are off until the user turns them on.
  function options(agent, items = inOrder(agent, all(agent))) {
    const chosen = account.chosen()
    const current = agent === 'codex' ? newest(items) : ['grok', 'perplexity', 'kimi'].includes(agent) && newest(items, 'name')
    return items.map(item => {
      const older = current ? !current.includes(item) : !!item.older
      const free = agent === 'opencode' && freeInOpenCode(item.id)
      return { ...item, older, ...(free && { free }), paid: !!item.paid, on: chosen[agent + '/' + item.id] ?? !(older || item.paid || free) }
    })
  }
  const list = agent => options(agent).filter(m => m.on).map(({ id, name, note, efforts }) => ({ id, name, note, efforts }))
  // For a subagent without a chosen model: never one that may charge extra, unless nothing else is on.
  // A to Z says nothing about strength, so there the tool's own first model counts.
  const standard = agent => (options(agent, mixed.includes(agent) ? all(agent) : undefined).find(m => m.on && !m.paid) || list(agent)[0])?.id
  const shown = item => list(item.agent).some(m => m.id === item.model)
  // Older versions stay valid so replies to earlier jobs keep their model.
  function all(agent) {
    if (agent === 'claude') return found[key(agent)] || claude
    if (agent === 'copilot') return found[key(agent)] || copilot
    if (agent === 'gemini' || isExtra(agent)) return found[key(agent)] || []
    if (agent === 'free') return free
    if (agent !== 'codex') return []
    let stat
    const folder = account.codexHome(), file = path.join(folder || path.join(home, '.codex'), 'models_cache.json')
    try { stat = fs.statSync(file) } catch { /* Cache unavailable. */ }
    const next = file + (stat ? [stat.mtimeMs, stat.ctimeMs, stat.size, stat.ino].join('/') : '')
    if (!codex || next !== stamp) {
      codex = codexModels(file)
      stamp = next
    }
    return codex
  }
  function valid({ agent, model, effort }, used = false) {
    // Replies to tasks of another account keep their model too.
    const others = Object.entries(found).filter(([id]) => id.startsWith(agent + '/')).flatMap(([, items]) => items)
    // What a stored task already ran with stays usable for its replies.
    if (used) return validModelId(model) && (!effort || safeValue(effort))
    return [...all(agent), ...(agent === 'claude' ? claude : agent === 'copilot' ? copilot : []), ...others]
      .some(m => m.id === model && (effort == null || effort === '' || m.efforts.includes(effort)))
  }
  function rename(item, id) {
    const [, type, major, minor = '0'] = id.match(/^claude-([a-z]+)-(\d+)(?:-(\d{1,2})(?!\d))?/) || []
    const [name, version] = item.name.split(' ')
    const next = major + '.' + minor
    if (type !== item.id || next.localeCompare(version, 'en', { numeric: true }) <= 0) return
    item.name = name + ' ' + next
    return true
  }
  function reported(job, id) {
    const item = all('claude').find(m => m.id === job.model)
    if (!item || !safeValue(id) || id === item.id) return
    job.reportedModel = id
    if (rename(item, id)) refresh()
  }
  for (const job of [...jobs.values()].sort((a, b) => a.lastActivity.localeCompare(b.lastActivity))) {
    const item = all('claude').find(m => m.id === job.model)
    if (item && job.agent === 'claude' && safeValue(job.reportedModel)) rename(item, job.reportedModel)
  }
  return { list, options, standard, shown, valid, reported, load,
    connect(links) { account = links },
    start() { fs.watchFile(file, { persistent: false }, refresh) },
    close() { fs.unwatchFile(file, refresh) }
  }
}

module.exports = { createModels }
