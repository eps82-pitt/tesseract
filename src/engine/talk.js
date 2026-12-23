'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { createRequests, denials, tooLate } = require('./approvals')
const { describe } = require('./parse')
const { imageType } = require('./files')
const { modelId, describeTool, onlyLooks } = require('./gemini')
const { isExtra } = require('./extra')

const fail = error => ({ ok: false, error })
const string = value => typeof value === 'string' ? value : ''
const list = value => Array.isArray(value) ? value.filter(item => item && typeof item === 'object') : []
const ownPrefix = /^(?:mcp__)?tesseract[-_.:]+/
const ownTools = ['list_subagents', 'start_subagent', 'wait_for_subagents']
const unreadable = 'Could not read an attached image. Attach it again.'
const notReady = 'The agent is still starting. Send this again in a moment.'

// Codex app server. Its rows are passed on in the shape of codex exec, which parse.js also reads from handoff logs.
function codex({ settings, call, send, emit, finish, request, thread: resume, cwd }) {
  const changes = new Map()
  const used = { input_tokens: 0, cached_input_tokens: 0, output_tokens: 0 }
  let thread = '', turn = ''

  const input = (text, files) => [{ type: 'text', text, text_elements: [] },
    ...files.filter(file => file.image).map(file => ({ type: 'localImage', path: file.path }))]
  // The shell around a command says nothing. Codex gives the whole inner command when it cannot split it up.
  const command = ({ command, commandActions: actions }) =>
    actions?.length === 1 && actions[0].type === 'unknown' && string(actions[0].command) || string(command)
  const stop = message => {
    emit({ type: 'turn.failed', error: { message } })
    finish()
  }

  function item(i) {
    const base = { id: i.id, status: i.status }
    switch (i.type) {
      case 'agentMessage': return { ...base, type: 'agent_message', text: i.text }
      case 'commandExecution': return { ...base, type: 'command_execution', command: command(i),
        aggregated_output: i.aggregatedOutput, exit_code: i.exitCode }
      case 'fileChange': return { ...base, type: 'file_change',
        changes: list(i.changes).map(change => ({ ...change, kind: change.kind?.type || change.kind })) }
      case 'mcpToolCall': return { ...base, type: 'mcp_tool_call', tool: i.tool, arguments: i.arguments, result: i.result, error: i.error }
      case 'webSearch': return { ...base, type: 'web_search', query: i.query }
    }
  }

  return {
    start(text, files) {
      call('initialize', { clientInfo: { name: 'tesseract', title: 'Tesseract', version: '1' }, capabilities: null }, error => {
        if (error) return stop(error.message)
        send({ method: 'initialized' })
        const options = { cwd, sandbox: settings.sandbox, approvalPolicy: settings.ask ? 'on-request' : 'never',
          ...(settings.model ? { model: settings.model } : {}) }
        call(resume ? 'thread/resume' : 'thread/start', resume ? { threadId: resume, excludeTurns: true, ...options } : options, (error, result) => {
          if (error) return stop(error.message)
          thread = result.thread.id
          emit({ type: 'thread.started', thread_id: thread })
          call('turn/start', { threadId: thread, input: input(text, files), ...(settings.effort ? { effort: settings.effort } : {}) }, (error, result) => {
            if (error) return stop(error.message)
            turn ||= result.turn.id
          })
        })
      })
    },
    notice(method, params) {
      if (params?.threadId !== thread) return
      if (method === 'thread/name/updated') emit({ type: 'title', title: params.threadName })
      if (method === 'turn/started') turn = params.turn.id
      // A continued session first repeats the count of its last turn.
      if (method === 'thread/tokenUsage/updated' && params.turnId === turn) {
        const { inputTokens = 0, cachedInputTokens = 0, outputTokens = 0 } = params.tokenUsage?.last || {}
        used.input_tokens += inputTokens
        used.cached_input_tokens += cachedInputTokens
        used.output_tokens += outputTokens
      }
      if (method === 'item/started' || method === 'item/completed') {
        const next = params.item && item(params.item)
        if (next?.type === 'file_change') changes.set(next.id, next.changes)
        if (next) emit({ type: method.replace('/', '.'), item: next })
      }
      if (method === 'turn/completed') {
        emit({ type: 'turn.completed', usage: used })
        if (params.turn.status !== 'completed') return stop(params.turn.error?.message || 'Codex stopped before finishing.')
        finish()
      }
    },
    ask(id, method, params) {
      const decide = yes => send({ id, result: { decision: yes ? 'accept' : 'decline' } })
      if (method === 'item/commandExecution/requestApproval') {
        const host = params.networkApprovalContext?.host
        const text = command(params) || (host ? 'Connect to ' + host : '')
        const same = !params.cwd || path.relative(params.cwd, cwd) === ''
        return request(id, { tool: 'Command', command: text, reason: params.reason,
          rule: !host && same && (params.kind || 'command') === 'command' ? text : '' }, decide)
      }
      if (method === 'item/fileChange/requestApproval') {
        const files = changes.get(params.itemId) || []
        return request(id, { tool: 'Edit', file: files[0]?.path, reason: params.reason,
          command: files.map(file => file.path + '\n' + string(file.diff)).join('\n\n') || string(params.grantRoot) || 'Change files' }, decide)
      }
      if (method === 'mcpServer/elicitation/request') {
        const answer = action => send({ id, result: { action, content: action === 'accept' ? {} : null, _meta: null } })
        // Without fields to fill in, this is a plain yes or no to using a tool.
        if (params.mode === 'url' || Object.keys(params.requestedSchema?.properties || {}).length) return answer('decline')
        return request(id, { tool: string(params.serverName) || 'Tool', command: string(params.message) }, yes => answer(yes ? 'accept' : 'decline'))
      }
      if (method === 'item/permissions/requestApproval') return send({ id, result: { permissions: {}, scope: 'turn' } })
      send({ id, error: { code: -32601, message: 'Not supported' } })
    },
    withdrawn: (method, params) => method === 'serverRequest/resolved' ? params?.requestId : undefined,
    say(text, files, done) {
      if (!turn) return done(fail(notReady))
      call('turn/steer', { threadId: thread, expectedTurnId: turn, input: input(text, files) },
        error => done(error ? fail(tooLate) : { ok: true }))
    }
  }
}

// Agent Client Protocol, spoken by every agent except Claude and Codex.
function acp({ agent, name, settings, call, send, emit, finish, request, thread: resume, cwd, server, readOnly, canReadInstruction }) {
  const tools = new Map(), refused = new Set()
  const badKey = 'Perplexity did not accept the API key. Check it under Settings > Accounts.'
  let session = '', live = false, prompts = 0, message = '', text = '', part = 0, unanswered = '', result = '', failed = ''

  const kinds = { read: 'read', edit: 'edit', delete: 'edit', move: 'edit', search: 'search', fetch: 'read' }
  const labels = { execute: 'Command', edit: 'Edit', delete: 'Delete', move: 'Move', read: 'Read', fetch: 'Web page', search: 'Search' }
  const commandOf = input => string(input?.command) || string(input?.CommandLine)
  // Gemini writes some paths as /C:/folder.
  const clean = file => string(file).replace(/^\/(?=[a-z]:)/i, '')

  function describeCall(tool) {
    const input = tool.rawInput || {}
    const own = input.ServerName === 'tesseract' ? input.ToolName : string(tool.title).replace(ownPrefix, '')
    if (ownTools.includes(own)) {
      const [kind, text, detail] = describe(own, input.Arguments || input)
      return { kind, text, detail }
    }
    if (agent === 'gemini') return describeTool(tool.name, { parameters: input })
    if (tool.kind === 'execute') {
      const [kind, text, detail] = describe('Bash', input)
      return { kind, text, detail }
    }
    const diff = list(tool.content).find(block => block.type === 'diff')
    return { kind: kinds[tool.kind] || 'run', text: string(tool.title) || 'Used a tool',
      detail: diff ? clean(diff.path) + '\n' + string(diff.newText) : JSON.stringify(input) }
  }

  // Text arrives in pieces. A tool call, a new message or the end of the turn closes it.
  function endText() {
    if (text.trim()) {
      result = text
      emit({ type: 'step', key: 'text' + part, kind: 'say', text, detail: text, ok: true, done: true })
    }
    text = ''
    part++
  }

  function update(u) {
    if (u.sessionUpdate === 'session_info_update') return emit({ type: 'title', title: u.title })
    if (u.sessionUpdate === 'agent_message_chunk') {
      // Copilot's own notices, such as a cancelled turn, carry no message ID.
      if (agent === 'copilot' && !u.messageId) return
      if (u.messageId !== message) endText()
      message = u.messageId
      text += string(u.content?.text)
      if (!text.trim()) return
      unanswered = ''
      emit({ type: 'step', key: 'text' + part, kind: 'say', text, detail: text, ok: null })
      return
    }
    if (u.sessionUpdate !== 'tool_call' && u.sessionUpdate !== 'tool_call_update') return
    const old = tools.get(u.toolCallId)
    if (!old && u.sessionUpdate === 'tool_call_update' && !u.title) return
    if (!old) endText()
    const tool = { ...old, ...u, rawInput: { ...old?.rawInput, ...u.rawInput } }
    tools.set(u.toolCallId, tool)
    const done = tool.status === 'completed' || tool.status === 'failed'
    const ok = done ? tool.status === 'completed' && !tool.rawOutput?.exit_code : null
    const step = describeCall(tool)
    const output = done ? list(tool.content).map(block => string(block.content?.text)).filter(Boolean).join('\n') : ''
    const file = clean(tool.rawInput.Path || tool.rawInput.path || tool.locations?.[0]?.path)
    emit({ type: 'step', key: u.toolCallId, ...step, detail: output ? step.detail + '\n' + output : step.detail, ok, done,
      blocked: done && refused.has(u.toolCallId), file: ok && step.kind === 'edit' ? file : '' })
    if (done) tools.delete(u.toolCallId)
  }

  const content = (text, files) => [{ type: 'text', text },
    ...files.filter(file => file.image).map(file => ({ type: 'image', mimeType: 'image/' + imageType(file.path), data: fs.readFileSync(file.path, 'base64') }))]

  function prompt(body) {
    prompts++
    call('session/prompt', { sessionId: session, prompt: body }, (error, answer) => {
      prompts--
      if (error) failed = agent === 'perplexity' && error.code === -32000 ? badKey : error.message || 'The agent reported an error'
      const u = answer?.usage
      // Copilot counts cached input as input, Gemini does not.
      if (u) emit({ type: 'usage', usage: { input: Math.max(0, (u.inputTokens || 0) - (agent === 'copilot' ? u.cachedReadTokens || 0 : 0)),
        output: (u.outputTokens || 0) + (agent === 'gemini' ? u.thoughtTokens || 0 : 0) } })
      // Gemini answers the first message as soon as a second one joins it.
      if (prompts) return
      endText()
      // Both agents end their turn on a refusal, so ask them to go on without it.
      if (!failed && unanswered) {
        const next = unanswered
        unanswered = ''
        return prompt(content(next, []))
      }
      if (!failed && answer?.stopReason === 'refusal') failed = result || name + ' declined to continue.'
      if (!failed && ['max_tokens', 'max_turn_requests'].includes(answer?.stopReason)) failed = name + ' ran out of room for one answer before finishing. Reply to let it go on.'
      if (!failed && answer?.stopReason === 'cancelled' && !refused.size) failed = name + ' stopped before finishing.'
      emit({ type: 'result', ok: !failed, text: result, error: failed })
      finish()
    })
  }

  return {
    start(text, files) {
      const stop = error => {
        // -32000 means "sign in first" in this protocol.
        emit({ type: 'result', ok: false, error: error.code === -32000
          ? agent === 'perplexity' ? badKey : name + ' is signed out. Sign in under Settings > Accounts.' : error.message })
        finish()
      }
      const setup = [
        settings.mode && ['session/set_mode', { modeId: settings.mode }],
        settings.model && agent === 'gemini' && ['session/set_model', { modelId: modelId(settings.model, settings.effort) }],
        ...(settings.config || []).map(([configId, value]) => ['session/set_config_option', { configId, value }])
      ].filter(Boolean)
      const next = () => {
        const step = setup.shift()
        if (step) return call(step[0], { sessionId: session, ...step[1] }, error => error ? stop(error) : next())
        let body
        try { body = content(text, files) } catch { return stop({ message: unreadable }) }
        live = true
        prompt(body)
      }
      call('initialize', { protocolVersion: 1, clientInfo: { name: 'tesseract', version: '1' },
        clientCapabilities: { _meta: { 'github.com/copilot': { approveReadOnlyShellCommands: true } } } }, (error, info) => {
        if (error) return stop(error)
        const place = { cwd, mcpServers: server ? [server] : [] }
        const resuming = info.agentCapabilities?.sessionCapabilities?.resume ? 'session/resume' : 'session/load'
        const open = () => call(resume ? resuming : 'session/new', resume ? { sessionId: resume, ...place } : place, (error, result) => {
          if (error) return stop(error)
          session = resume || result.sessionId
          emit({ type: 'session', id: session })
          next()
        })
        if (!settings.signIn) return open()
        if (!list(info.authMethods).some(method => method.id === 'cached_token')) return stop({ code: -32000 })
        call('authenticate', { methodId: 'cached_token', _meta: { headless: true } }, error => error ? stop({ code: -32000 }) : open())
      })
    },
    // Loading a session repeats its old messages first.
    notice(method, params) { if (live && method === 'session/update' && params?.sessionId === session && params.update) update(params.update) },
    ask(id, method, params) {
      if (method !== 'session/request_permission') return send({ id, error: { code: -32601, message: 'Not supported' } })
      const { toolCall: tool = {}, options } = params
      const input = { ...tools.get(tool.toolCallId)?.rawInput, ...tool.rawInput }
      const place = string(input.Cwd) || string(input.cwd)
      const answer = (yes, why) => {
        const option = list(options).find(o => o.kind === (yes ? 'allow_once' : 'reject_once'))
        if (!yes) {
          refused.add(tool.toolCallId)
          unanswered = why
        }
        send({ id, result: { outcome: option ? { outcome: 'selected', optionId: option.optionId } : { outcome: 'cancelled' } } })
      }
      if (server && tool.name === 'call_mcp_tool' && input.ServerName === server.name && ownTools.includes(input.ToolName)) return answer(true)
      const command = commandOf(input)
      if (server && isExtra(agent) && !command && tool.kind !== 'execute' && ownPrefix.test(tool.title)
        && ownTools.includes(tool.title.replace(ownPrefix, ''))) return answer(true)
      const places = list(tool.locations).map(place => path.relative(cwd, path.resolve(cwd, clean(place.path))))
      if (settings.autoEdits && !readOnly && !command && tool.kind === 'edit' && places.length
        && places.every(place => place && !path.isAbsolute(place) && place.split(path.sep)[0] !== '..')) return answer(true)
      if (agent === 'gemini' && tool.name === 'read_file' && tool.kind === 'read' && !command
        && Object.keys(input).every(key => ['Path', 'StartLine', 'EndLine'].includes(key))
        && canReadInstruction?.(clean(input.Path))) return answer(true)
      const from = path.relative(cwd, path.resolve(cwd, place))
      const inside = !path.isAbsolute(from) && from.split(path.sep)[0] !== '..'
      if (readOnly && agent === 'gemini' && tool.name === 'run_command' && inside && onlyLooks(command)) return answer(true)
      const file = clean(input.Path || input.path || input.AbsolutePath || tool.locations?.[0]?.path)
      const label = labels[command ? 'execute' : tool.kind] || 'Tool'
      request(id, { tool: label, file: command ? '' : file, reading: ['read', 'search', 'fetch'].includes(tool.kind),
        command: command || [string(tool.title), JSON.stringify(input, null, 2)].filter(Boolean).join('\n'),
        rule: !place || path.relative(place, cwd) === '' ? command : '' }, answer)
    },
    say(text, files, done) {
      if (!live) return done(fail(notReady))
      if (isExtra(agent)) return done(fail(name + ' cannot read messages while it works. Send this when it has finished.'))
      let body
      try { body = content(text, files) } catch { return done(fail(unreadable)) }
      if (agent === 'gemini') {
        prompt(body)
        return done({ ok: true })
      }
      call('_session/steering', { sessionId: session, prompt: body },
        (error, answer) => done(error || answer?.outcome !== 'injected' ? fail(tooLate) : { ok: true }))
    }
  }
}

// Holds the conversation with one agent over JSON-RPC: starts the turn, passes on its permission requests and adds messages while it works.
function createTalk({ agent, name, stdin, cwd, session, settings, server, readOnly, canReadInstruction, everything, rules, saveRule, show, stop, wait }) {
  const requests = createRequests({ show, wait })
  const calls = new Map()
  // Commands the user always allowed that could not be saved.
  const unsaved = new Set(), waiting = new Set()
  let last = 0, rows = [], over = false, timer

  const send = row => { if (stdin.writable) stdin.write(JSON.stringify({ jsonrpc: '2.0', ...row }) + '\n') }
  const call = (method, params, done) => {
    calls.set(++last, done)
    send({ id: last, method, params })
  }
  function finish() {
    over = true
    stdin.end()
    // These servers would wait for more work.
    timer = setTimeout(stop, 3000)
    timer.unref?.()
  }
  function request(id, { tool, command, file = '', reason, rule = '', reading = false }, reply) {
    if (everything) return reply(true)
    if (readOnly && !reading) return reply(false, 'This task is read-only. Do not change anything or run ' + (agent === 'gemini' ? 'other ' : '') + 'commands. Describe the change instead and give your full answer.')
    // Only this exact command, in this project.
    const exact = rule && rule.length <= 2000 ? rule : ''
    if (exact && (unsaved.has(exact) || rules().includes(exact))) return reply(true)
    requests.add({ id, tool, command, file, reason, rule: exact }, choice => {
      if (denials[choice]) return void reply(false, denials[choice])
      let result
      if (choice === 'always') {
        result = saveRule(exact)
        if (!result.ok) unsaved.add(exact)
      }
      reply(true)
      return result
    })
  }
  const talk = (agent === 'codex' || agent === 'free' ? codex : acp)(
    { agent, name, settings, call, send, emit: row => rows.push(row), finish, request, thread: session, cwd, server, readOnly, canReadInstruction })

  return {
    // An agent that stops by itself has not finished its work, whatever its exit code says.
    get over() { return over },
    start: (text, files) => talk.start(text, files),
    row(row) {
      if (over) return []
      if (typeof row.method === 'string') {
        if (row.id !== undefined) talk.ask(row.id, row.method, row.params || {})
        else {
          const gone = talk.withdrawn?.(row.method, row.params)
          if (gone !== undefined) requests.settle(gone)
          talk.notice(row.method, row.params)
        }
      } else if (calls.has(row.id)) {
        const done = calls.get(row.id)
        calls.delete(row.id)
        done(row.error, row.result)
      }
      const out = rows
      rows = []
      return out
    },
    say(text, files, done) {
      if (over || !stdin.writable) return done(fail(tooLate))
      // The run can end before the agent confirms the message.
      const once = result => { if (waiting.delete(once)) done(result) }
      waiting.add(once)
      talk.say(text, files, once)
    },
    answer: requests.answer,
    close() {
      clearTimeout(timer)
      requests.close()
      calls.clear()
      for (const once of [...waiting]) once(fail(tooLate))
    }
  }
}

module.exports = { createTalk }
