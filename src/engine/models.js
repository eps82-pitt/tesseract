'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { readJson } = require('./store')

// Even a locally edited cache must not introduce cmd.exe syntax or CLI switches.
const safeValue = value => typeof value === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$/.test(value)
const label = value => typeof value === 'string' ? value : ''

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
      efforts: Array.isArray(levels) ? levels.map(level => level?.effort).filter(safeValue) : [] })
  }
  return models.length ? models : [{ id: 'default', name: 'Default', note: '', efforts: [] }]
}

// gpt-6.2-sol and gpt-6-sol are one type; only the highest version of each is offered.
function newest(models) {
  const best = new Map()
  for (const model of models) {
    const [, before, version, after] = model.id.match(/^(\D*)([\d.]+)(.*)$/) || [, model.id, '0', '']
    const type = before + '*' + after, old = best.get(type)
    if (!old || version.localeCompare(old.version, 'en', { numeric: true }) > 0) best.set(type, { model, version })
  }
  const keep = new Set([...best.values()].map(b => b.model))
  return models.filter(m => keep.has(m))
}

function createModels(home, jobs, refresh) {
  const file = path.join(home, '.codex', 'models_cache.json')
  // Versions the names pointed to on 2026-12-21. A job that reports a newer one updates its name.
  const claude = ['Fable 5.2', 'Opus 5.6', 'Sonnet 5.6', 'Haiku 5.5'].map(name => ({
    id: name.split(' ')[0].toLowerCase(), name, note: '', efforts: ['low', 'medium', 'high', 'xhigh', 'max']
  }))
  const copilot = [{ id: 'auto', name: 'Auto', note: 'The student plan does not include model selection.', efforts: [] }]
  let codex, stamp, gemini = [], free = []
  const auto = { id: 'auto', name: 'Auto', note: '', efforts: [] }
  function setFree(entries) {
    free = entries.filter(m => m.id !== 'auto').map(m => ({ ...m, note: '', efforts: [] }))
    refresh()
  }
  function loadGemini(file, execFile, env) {
    if (!file) return
    return new Promise(resolve => {
      execFile(file, ['models'], { env, windowsHide: true, timeout: 15000, maxBuffer: 65536 }, (err, text) => {
        if (!err) gemini = require('./gemini').parseModels(String(text))
        resolve()
      })
    })
  }
  const list = agent => agent === 'codex' ? newest(all(agent)) : all(agent)
  // Older versions stay valid so replies to earlier jobs keep their model.
  function all(agent) {
    if (agent === 'claude') return claude
    if (agent === 'copilot') return copilot
    if (agent === 'gemini') return gemini
    if (agent === 'free') return [auto, ...free]
    if (agent !== 'codex') return []
    let stat
    try { stat = fs.statSync(file) } catch { /* Cache unavailable. */ }
    const next = stat && [stat.mtimeMs, stat.ctimeMs, stat.size, stat.ino].join('/')
    if (!codex || next !== stamp) {
      codex = codexModels(file)
      stamp = next
    }
    return codex
  }
  function valid({ agent, model, effort }) {
    const item = all(agent).find(m => m.id === model)
    return !!item && (effort == null || effort === '' || item.efforts.includes(effort))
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
    const item = claude.find(m => m.id === job.model)
    if (!item || !safeValue(id) || id === item.id) return
    job.reportedModel = id
    if (rename(item, id)) refresh()
  }
  for (const job of [...jobs.values()].sort((a, b) => a.lastActivity.localeCompare(b.lastActivity))) {
    const item = claude.find(m => m.id === job.model)
    if (item && job.agent === 'claude' && safeValue(job.reportedModel)) rename(item, job.reportedModel)
  }
  return { list, valid, reported, setFree, loadGemini,
    start() { fs.watchFile(file, { persistent: false }, refresh) },
    close() { fs.unwatchFile(file, refresh) }
  }
}

module.exports = { createModels }
