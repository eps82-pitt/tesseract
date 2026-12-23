'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { modes, names } = require('./agents')
const { extra, isExtra, modeKey } = require('./extra')
const { readJson, writeJson } = require('./store')

const { parseClock } = require('./rules')
const { validModelId } = require('./omniroute')

const shortcuts = {
  newTask: 'Ctrl+N', settings: 'Ctrl+,', terminal: 'Ctrl+' + String.fromCharCode(96),
  file: 'Ctrl+P', search: 'Ctrl+Shift+F', save: 'Ctrl+S'
}
// 'everything' is not a mode of any tool: effectiveOptions in jobs.js turns it into the launch option.
const choices = {
  claudeMode: [...modes, 'everything'], codexMode: ['workspace-write', 'read-only', 'everything'],
  copilotEdits: [true, false, 'everything'], geminiMode: ['auto', 'accept-edits', 'plan', 'everything'],
  ...Object.fromEntries(Object.keys(extra).map(id => [modeKey(id), ['edits', 'read-only', 'everything']])), theme: ['dark', 'light', 'system'],
  accent: ['blue', 'purple', 'green', 'orange', 'pink', 'teal'], density: ['comfortable', 'compact'],
  textSize: ['normal', 'small', 'large'], notify: [true, false], defaultAgent: Object.keys(names),
  maxRunning: [3, 1, 2, 4, 5, 6, 7, 8], onLimit: ['ask', 'wait', 'stop'], branchPerTask: [false, true],
  openAtLogin: [false, true], startHidden: [false, true], closeAction: ['ask', 'tray', 'quit'],
  historySize: [300, 100, 1000], saveUsage: [true, false], welcomed: [false, true]
}

const object = item => item && typeof item === 'object' && !Array.isArray(item)
const text = (value, size) => typeof value === 'string' && value.length <= size && !value.includes('\0')
const number = (n, min, max) => Number.isInteger(n) && n >= min && n <= max

function shortcut(value) {
  if (!text(value, 32)) return false
  const match = /^(?:(Ctrl)\+)?(?:(Alt)\+)?(?:(Shift)\+)?([A-Z0-9,.\x60/]|F(?:[1-9]|1[0-2]))$/i.exec(value)
  if (!match) return false
  const [, ctrl, alt, shift, key] = match
  const name = key.toUpperCase()
  if (!ctrl && !alt && !/^F\d+$/.test(name)) return false
  if (ctrl && alt || alt && ['F4', 'F6', 'F8'].includes(name)) return false
  if (ctrl && ['A', 'C', 'V', 'X', 'Z', 'Y', 'F4'].includes(name)) return false
  return (ctrl ? 'Ctrl+' : '') + (alt ? 'Alt+' : '') + (shift ? 'Shift+' : '') + name
}

function setShortcuts(values, input) {
  const next = { ...values.shortcuts }
  if (input === null) return { ...shortcuts }
  if (!object(input)) return
  for (const key of Object.keys(shortcuts)) {
    if (!Object.hasOwn(input, key)) continue
    next[key] = input[key] === null ? shortcuts[key] : shortcut(input[key])
    if (!next[key]) return
  }
  if (new Set(Object.values(next)).size === Object.keys(next).length) return next
}

function localFolder(value) {
  return typeof value === 'string' && path.isAbsolute(value) && !/[\x00-\x1f"]/.test(value)
    && (process.platform !== 'win32' || /^[a-z]:[\\/]/i.test(value))
}

function branchPattern(value) {
  return text(value, 100) && !!value.trim() && !/[\x00-\x1f]/.test(value)
}

function projectPath(root, name) {
  if (typeof name !== 'string' || !name.trim() || name.length > 255 || name.includes('..')
    || /[<>:"/\\|?*\x00-\x1f]|[. ]$/.test(name)
    || /^(con|prn|aux|nul|conin\$|conout\$|clock\$|(?:com|lpt)[1-9¹²³]) *(\.|$)/i.test(name)) return null
  const folder = path.resolve(root, name)
  return path.dirname(folder) === path.resolve(root) ? folder : null
}

function settings(data, home, models, { shells = [], editors = [] } = {}) {
  const file = path.join(data, 'settings.json')
  const saved = readJson(file)
  const projects = new Set()
  const values = {
    projectsFolder: path.join(home, 'dev'), projects: {}, modelByProject: {}, subagentsByProject: {}, defaultChoice: null, models: {},
    enabledAgents: Object.keys(names), instructions: '', handoffs: { enabled: true, first: 'codex' },
    warnAt: 80, branchName: '{agent}/{title}', shell: shells[0]?.id || '', editor: editors[0]?.id || '',
    terminalFontSize: 14, shortcuts: { ...shortcuts },
    notifications: { finished: true, failed: true, needsYou: true, limitWarning: true, sound: true },
    quietHours: { enabled: false, from: '22:00', to: '08:00' }
  }
  for (const [key, options] of Object.entries(choices)) values[key] = options[0]

  function choice(item, loading) {
    if (!object(item)) return
    // The live catalogs are populated after settings load. Launch always checks the live list.
    const deferred = loading && (item.agent === 'gemini' || item.agent === 'free' || isExtra(item.agent))
      && validModelId(item.model) && (item.effort == null || text(item.effort, 12) && /^[a-z]*$/.test(item.effort))
      && (!item.effort || ['gemini', 'grok'].includes(item.agent))
    if (!models.valid(item) && !deferred) return
    return { agent: item.agent, model: item.model, effort: item.effort || '' }
  }

  function mergeProject(project, input, loading) {
    if (!projects.has(project) || !object(input)) return
    const entry = values.projects[project] ||= {}
    for (const key of ['branchPerTask', 'allowFreeModels', 'allowEverything']) {
      if (typeof input[key] === 'boolean') entry[key] = input[key]
      if (input[key] === null) delete entry[key]
    }
    if (branchPattern(input.branchName)) entry.branchName = input.branchName
    if (input.branchName === null) delete entry.branchName
    if (text(input.instructions, 4000)) entry.instructions = input.instructions
    if (text(input.runCommand, 4000) && !/[\r\n]/.test(input.runCommand)) entry.runCommand = input.runCommand
    if (Array.isArray(input.folders)) {
      entry.folders = [...new Set(input.folders.filter(localFolder).map(folder => path.resolve(folder)))].slice(0, 20)
    }
    if (Array.isArray(input.allowedCommands)) {
      entry.allowedCommands = input.allowedCommands.filter(rule => object(rule) && Object.hasOwn(names, rule.agent)
        && text(rule.command, 2000) && rule.command.trim()).map(({ agent, command }) => ({ agent, command })).slice(0, 200)
    }
    const next = choice(input.defaultChoice, loading)
    if (next && (next.agent !== 'free' || entry.allowFreeModels)) entry.defaultChoice = next
    if (input.defaultChoice === null || (entry.defaultChoice?.agent === 'free' && !entry.allowFreeModels)) {
      delete entry.defaultChoice
    }
    if (!entry.allowFreeModels && values.modelByProject[project]?.agent === 'free') delete values.modelByProject[project]
  }

  function merge(input, loading = false) {
    if (!object(input)) return
    for (const [key, options] of Object.entries(choices)) {
      if (options.includes(input[key])) values[key] = input[key]
    }
    const root = input.projectsFolder
    if (localFolder(root)) values.projectsFolder = path.resolve(root)
    if (Array.isArray(input.enabledAgents)) {
      const enabled = Object.keys(names).filter(id => input.enabledAgents.includes(id))
      if (enabled.length) values.enabledAgents = enabled
    }
    if (object(input.models)) {
      const picks = Object.entries(input.models).filter(([key, on]) => typeof on === 'boolean'
        && Object.hasOwn(names, key.split('/')[0]) && validModelId(key.slice(key.indexOf('/') + 1)))
      values.models = Object.fromEntries([...Object.entries(values.models), ...picks].slice(-500))
    }
    if (text(input.instructions, 4000)) values.instructions = input.instructions
    if (branchPattern(input.branchName)) values.branchName = input.branchName
    if (number(input.warnAt, 50, 95) || input.warnAt === 'off') values.warnAt = input.warnAt
    if (number(input.terminalFontSize, 10, 24)) values.terminalFontSize = input.terminalFontSize
    if (shells.some(s => s.id === input.shell)) values.shell = input.shell
    if (editors.some(e => e.id === input.editor)) values.editor = input.editor
    if (Object.hasOwn(input, 'shortcuts')) values.shortcuts = setShortcuts(values, input.shortcuts) || values.shortcuts
    for (const key of ['notifications', 'handoffs', 'quietHours']) {
      for (const field of Object.keys(values[key])) {
        const value = input[key]?.[field]
        if (typeof values[key][field] === 'boolean' && typeof value === 'boolean') values[key][field] = value
      }
    }
    if (['codex', 'copilot'].includes(input.handoffs?.first)) values.handoffs.first = input.handoffs.first
    for (const key of ['from', 'to']) {
      if (parseClock(input.quietHours?.[key]) != null) values.quietHours[key] = input.quietHours[key].trim()
    }
    const next = choice(input.defaultChoice, loading)
    if (next || input.defaultChoice === null) values.defaultChoice = next || null
    if (object(input.projects)) {
      for (const [project, entry] of Object.entries(input.projects)) mergeProject(project, entry, loading)
    }
    if (object(input.modelByProject)) {
      for (const [project, item] of Object.entries(input.modelByProject)) {
        if (!projects.has(project)) continue
        const next = choice(item, loading)
        if (next && (next.agent !== 'free' || values.projects[project]?.allowFreeModels)) values.modelByProject[project] = next
      }
    }
    if (object(input.subagentsByProject)) {
      for (const [project, on] of Object.entries(input.subagentsByProject)) {
        if (projects.has(project) && typeof on === 'boolean') values.subagentsByProject[project] = on
      }
    }
  }
  function persist() {
    writeJson(file, { projects: [...projects], settings: values })
  }
  if (Array.isArray(saved?.projects)) {
    for (const project of saved.projects) {
      if (typeof project === 'string' && path.isAbsolute(project)) projects.add(project)
    }
  } else {
    const dev = path.join(home, 'dev')
    if (fs.existsSync(dev)) {
      for (const entry of fs.readdirSync(dev, { withFileTypes: true })) {
        const folder = path.join(dev, entry.name)
        if (entry.isDirectory() && fs.existsSync(path.join(folder, '.git'))) projects.add(folder)
      }
    }
  }
  merge(saved?.settings, true)
  // The tour is for new users, not for everyone who updates.
  if (saved && !Object.hasOwn(saved.settings || {}, 'welcomed')) values.welcomed = true
  if (!saved && fs.existsSync(file)) {
    // Damaged, for example by a power cut. Keep it, and all finished tasks, before starting over.
    fs.copyFileSync(file, file + '.damaged')
    values.historySize = Math.max(...choices.historySize)
  }
  if (!Array.isArray(saved?.projects)) persist()
  return {
    projects, values, persist,
    export(includeProjects) {
      const { projectsFolder, projects, modelByProject, subagentsByProject, ...global } = values
      return structuredClone(includeProjects ? values : global)
    },
    save(partial) {
      const before = structuredClone(values)
      try {
        merge(partial)
        persist()
      } catch (err) {
        // Agents must not run with rights that the user was told were not saved.
        Object.assign(values, before)
        throw err
      }
      return structuredClone(values)
    },
    list() {
      return [...projects].map(folder => ({
        path: folder, name: path.basename(folder) || folder, isGit: fs.existsSync(path.join(folder, '.git'))
      })).sort((a, b) => a.name.localeCompare(b.name, 'en', { numeric: true }))
    }
  }
}

module.exports = { settings, projectPath, shortcuts }
