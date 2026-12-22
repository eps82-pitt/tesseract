'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { limit } = require('./parse')
const { readJson, replaceFile } = require('./store')

const fail = error => ({ ok: false, error })
const shells = ['Bash', 'PowerShell']
// Rules ending in * for these would allow any code, not one command.
const runners = /^(?:python[\d.]*|pyw?|node|deno|bunx?|npx|pnpx|uvx?|ruby|perl|php|bash|sh|zsh|pwsh|powershell|cmd|wsl|ssh|sudo|env|xargs|eval|exec|iex|start|start-process|invoke-expression|time|timeout|nohup|watch|bypass|run|run-script|x|dlx)(?:\.exe|\.cmd)?$/i

function narrow({ toolName, ruleContent }) {
  if (shells.includes(toolName)) {
    if (!ruleContent?.trim()) return false
    if (!ruleContent.includes('*')) return true
    const words = /^([^*]+?)(?::| )\*$/.exec(ruleContent)?.[1].split(/\s+/) || []
    if (words[0] === 'rtk') words.shift()
    return words.length > 1 && /^[a-z][\w:-]*$/i.test(words[1]) && !words.some(word => runners.test(word))
  }
  // At least one folder below a home folder: //c/Users/name/folder/**
  if (toolName === 'Read') return (ruleContent || '').split('/').filter(part => part && !part.includes('*')).length > 3
  if (toolName === 'WebFetch') return /^domain:[\w.-]+$/.test(ruleContent || '')
  return /^mcp__.+__[^*]+$/.test(toolName) && !ruleContent
}

function rulesFor({ tool_name: tool, input, permission_suggestions: suggested, suppress_always_allow_rule: never }) {
  if (never) return []
  const rules = (Array.isArray(suggested) ? suggested : [])
    .filter(s => s?.type === 'addRules' && s.behavior === 'allow' && Array.isArray(s.rules)).flatMap(s => s.rules)
  if (rules.length && rules.every(narrow)) return rules
  const cmd = typeof input?.command === 'string' ? input.command.trim() : ''
  return shells.includes(tool) && cmd && !/[*\r\n;&|<>`$(){}]/.test(cmd) ? [{ toolName: tool, ruleContent: cmd }] : []
}

const ruleText = rule => rule.toolName + (rule.ruleContent ? '(' + rule.ruleContent + ')' : '')

const localSettings = folder => path.join(folder, '.claude', 'settings.local.json')

function saveRules(folder, rules) {
  const file = localSettings(folder)
  const saved = fs.existsSync(file) ? readJson(file) : {}
  if (!saved || typeof saved !== 'object' || Array.isArray(saved)) throw Error('Invalid Claude settings file')
  const allow = Array.isArray(saved.permissions?.allow) ? saved.permissions.allow : []
  saved.permissions = { ...saved.permissions, allow: [...new Set([...allow, ...rules.map(ruleText)])] }
  fs.mkdirSync(path.dirname(file), { recursive: true })
  fs.writeFileSync(file + '.tmp', JSON.stringify(saved, null, 2) + '\n')
  replaceFile(file + '.tmp', file)
}

// Speaks for the person in one Claude run: passes on its permission requests and returns the answers.
// copyOf is the project folder when the task works in a branch copy, whose own rules would be lost with it.
function createApprovals({ stdin, readOnly, copyOf, show, blocked, wait = 15 * 60000, grace = 30000 }) {
  const pending = new Map()
  let background = 0, answered = false, closing

  const send = row => { if (stdin.writable) stdin.write(JSON.stringify(row) + '\n') }
  const respond = (id, response) => send({ type: 'control_response', response: { subtype: 'success', request_id: id, response } })
  const next = () => show(pending.values().next().value?.need || null)

  function settle(id, response) {
    const item = pending.get(id)
    if (!item) return
    clearTimeout(item.timer)
    pending.delete(id)
    if (response) respond(id, response)
    if (response?.behavior === 'deny') blocked(item.request.tool_use_id)
    next()
  }

  function ask(id, request) {
    if (request?.subtype !== 'can_use_tool') {
      return send({ type: 'control_response', response: { subtype: 'error', request_id: id, error: 'Not supported' } })
    }
    const { tool_name: tool, input = {} } = request
    if (readOnly && tool === 'ExitPlanMode') {
      return respond(id, { behavior: 'deny', message: 'This task only plans. Give the full plan as your final answer and stop.' })
    }
    if (readOnly && ['Edit', 'MultiEdit', 'Write', 'NotebookEdit'].includes(tool)) {
      blocked(request.tool_use_id)
      return respond(id, { behavior: 'deny', message: 'This task is read-only. Describe the change instead of making it.' })
    }
    const rules = rulesFor(request)
    const command = typeof input.command === 'string' ? input.command
      : typeof input.plan === 'string' ? input.plan : JSON.stringify(input, null, 2)
    const whole = Buffer.byteLength(command) <= 100 * 1024
    const timer = setTimeout(() => settle(id, { behavior: 'deny',
      message: 'Nobody answered the permission request, so this did not run. Continue without it and say in your final answer what was left out.' }), wait)
    timer.unref?.()
    pending.set(id, { request, rules, timer, need: { kind: 'approval', id, tool,
      text: 'Allow ' + tool + '? ' + (typeof input.file_path === 'string' ? input.file_path : command).trim().split(/\r?\n/, 1)[0].slice(0, 200),
      command: whole ? command : limit(command, 100 * 1024) + '\n… cut off, too long to show',
      reason: typeof request.decision_reason === 'string' ? request.decision_reason : '',
      rule: whole ? rules.map(ruleText).join(', ') : '' } })
    if (pending.size === 1) next()
  }

  return {
    row(row) {
      if (row.type === 'control_request') { clearTimeout(closing); return ask(row.request_id, row.request) }
      if (row.type === 'control_cancel_request') return settle(row.request_id)
      if (row.type === 'assistant' || row.subtype === 'init') clearTimeout(closing)
      if (row.subtype === 'background_tasks_changed' && Array.isArray(row.tasks)) {
        background = row.tasks.filter(task => !task?.ambient).length
        clearTimeout(closing)
        // Claude normally takes another turn now. Without one, nothing else would end the run.
        if (answered && !background) (closing = setTimeout(() => stdin.end(), grace)).unref?.()
      }
      if (row.type !== 'result') return
      answered = true
      if (!background) stdin.end()
    },
    answer(id, choice) {
      const item = pending.get(id)
      if (!item) return fail('This request was already answered.')
      if (!['once', 'always', 'deny'].includes(choice)) return fail('Choose Allow once, Always allow or Deny.')
      if (choice === 'deny') {
        settle(id, { behavior: 'deny', message: 'The user denied this. Do not try it another way. Continue without it.' })
        return { ok: true }
      }
      const allow = { behavior: 'allow', updatedInput: item.request.input }
      if (choice === 'once') { settle(id, allow); return { ok: true } }
      if (!item.need.rule) return fail('This can only be allowed once.')
      let result = { ok: true }
      if (copyOf) {
        try { saveRules(copyOf, item.rules) }
        catch { result = fail('Allowed for this task, but the rule could not be saved. Check .claude/settings.local.json in the project.') }
      }
      settle(id, { ...allow, updatedPermissions: [{ type: 'addRules', rules: item.rules, behavior: 'allow',
        destination: copyOf ? 'session' : 'localSettings' }] })
      return result
    },
    close() {
      clearTimeout(closing)
      for (const item of pending.values()) clearTimeout(item.timer)
      pending.clear()
    }
  }
}

module.exports = { createApprovals, rulesFor, localSettings }
