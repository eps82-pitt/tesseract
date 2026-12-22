'use strict'

const { saveContext } = require('../src/engine/savings')
const { askForTitle } = require('../src/engine/titles')
const { askForReports } = require('../src/engine/reports')
const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const net = require('node:net')
const vm = require('node:vm')
const { EventEmitter } = require('node:events')
const { PassThrough } = require('node:stream')
const { spawn: realSpawn } = require('node:child_process')
const { createEngine } = require('../src/engine/jobs')
const { command } = require('../src/engine/agents')
const { createModels } = require('../src/engine/models')
const play = require('./fixtures/agent')
const { now } = require('../src/engine/parse')
const { subagentPrompt } = require('../src/engine/broker')

// The user wants the best fit for each part, not a fixed preference.
assert.match(subagentPrompt(), /whichever that is, your own agent and model included/)

const toolFile = path.resolve(__dirname, '../src/engine/subagents.js')

function expanded(child) {
  return child.args.at(-1).replace(/"%(MC_ARG_\d+)%"/g, (part, key) => {
    const value = child.options.env[key]
    return path.isAbsolute(value) ? part : value
  })
}

function fixture(t, extra = {}) {
  const home = fs.mkdtempSync(path.join(__dirname, 'subagents-'))
  const data = path.join(home, 'data')
  const project = path.join(home, 'dev', 'demo')
  const jobsDir = path.join(home, '.claude', 'mission-control', 'jobs')
  const filesDir = path.join(home, '.claude', 'projects', 'demo')
  for (const dir of [path.join(project, '.git'), jobsDir, filesDir, path.join(home, 'npm')]) {
    fs.mkdirSync(dir, { recursive: true })
  }
  for (const name of ['claude', 'codex', 'copilot']) {
    fs.writeFileSync(path.join(home, 'npm', name + '.cmd'), '')
  }
  fs.writeFileSync(path.join(home, 'agy.exe'), '')
  const children = []
  const engines = []
  const accountStates = new Map()
  function fakeSpawn(file, args, options) {
    const child = Object.assign(new EventEmitter(), {
      file, args, options, pid: 4000 + children.length, exitCode: null,
      stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(),
      kill() { this.exitCode = 1; return true }
    })
    child.send = row => child.stdout.write(JSON.stringify(row) + '\n')
    child.finish = (code = 0) => { child.exitCode = code; child.emit('close', code) }
    children.push(play(child))
    queueMicrotask(() => child.emit('spawn'))
    return child
  }
  const env = { APPDATA: home, Path: home, LOCALAPPDATA: home, CLAUDECODE: '1', OTHER: 'ok' }
  const open = () => {
    const engine = createEngine({
      data, home, env, windows: true, spawn: fakeSpawn,
      execPath: process.execPath,
      accountState: id => accountStates.get(id) || 'connected',
      agents: [
        { id: 'claude', name: 'Claude', available: true, note: '', file: path.join(home, 'npm', 'claude.cmd') },
        { id: 'codex', name: 'Codex', available: true, note: '', file: path.join(home, 'npm', 'codex.cmd') },
        { id: 'gemini', name: 'Gemini', available: true, note: '', file: path.join(home, 'agy.exe') },
        { id: 'copilot', name: 'Copilot', available: true, note: '', file: path.join(home, 'npm', 'copilot.cmd') },
        { id: 'free', name: 'Free models', available: true, note: '', file: path.join(home, 'npm', 'codex.cmd') }
      ],
      ...extra
    })
    engines.push(engine)
    return engine
  }
  t.after(() => {
    for (const e of engines) e.close()
    if (path.dirname(home) === __dirname) fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 })
  })
  const engine = open()
  return { ...engine, home, data, project, jobsDir, filesDir, children, accountStates, open }
}

function sendPipe(pipePath, payload) {
  return new Promise((resolve, reject) => {
    const sock = net.createConnection(pipePath)
    let buf = ''
    sock.on('error', reject)
    sock.on('connect', () => sock.write(JSON.stringify(payload) + '\n'))
    sock.on('data', chunk => {
      buf += chunk.toString('utf8')
      const nl = buf.indexOf('\n')
      if (nl === -1) return
      sock.destroy()
      try { resolve(JSON.parse(buf.slice(0, nl))) } catch (e) { reject(e) }
    })
  })
}

function loadFamilyHelpers() {
  const src = fs.readFileSync(path.resolve(__dirname, '../ui/app.js'), 'utf8')
  const start = src.indexOf('function findRoot(')
  const end = src.indexOf('function feed()')
  assert.ok(start > 0 && end > start, 'Could not locate family helpers in ui/app.js')
  const snippet = src.slice(start, end)
  const ctx = { date: v => new Date(v).getTime() }
  vm.runInNewContext(snippet + '\n;this.findRoot = findRoot; this.buildFamilies = buildFamilies;', ctx)
  return ctx
}

test('command lines for all four agents with switch on vs off, and no token in args or config files', async t => {
  const { api, data, project, children } = fixture(t)
  // Switch off: none of the four agents receive any subagent tool or MCP config.
  const specs = [
    { agent: 'claude', model: 'opus' },
    { agent: 'codex', model: 'default' },
    { agent: 'copilot', model: 'auto' }
  ]
  for (const spec of specs) {
    const res = api.start({ project, ...spec, prompt: 'solo', subagents: false })
    assert.equal(res.ok, true)
    const child = children.at(-1)
    assert.equal(child.options.env.MISSION_CONTROL_HANDOFF, 'off')
    assert.equal(child.options.env.MC_SUBAGENT_TOKEN, undefined)
    assert.equal(child.options.env.MC_SUBAGENT_PIPE, undefined)
    const line = expanded(child)
    assert.doesNotMatch(line, /--mcp-config|--additional-mcp-config|mcp_servers|tesseract/)
    if (spec.agent === 'claude') assert.match(line, /--disallowedTools Agent,Task/)
    if (spec.agent === 'codex') assert.match(line, /agents\.enabled=false/)
    if (spec.agent === 'copilot') assert.match(line, /--excluded-tools=task --excluded-tools=search_code_subagent --excluded-tools=run_dynamic_workflow/)
    child.finish(0)
  }
  const claude = api.start({ project, agent: 'claude', model: 'sonnet', prompt: 'lead', subagents: true })
  assert.equal(claude.ok, true)
  const cChild = children.at(-1)
  const cToken = cChild.options.env.MC_SUBAGENT_TOKEN
  assert.ok(cToken && cToken.length === 64)
  assert.match(expanded(cChild), /--mcp-config "%MC_ARG_\d+%"/)
  assert.ok(Object.values(cChild.options.env).some(v => v.startsWith('mcp__tesseract__list_subagents,mcp__tesseract__start_subagent,mcp__tesseract__wait_for_subagents,Bash(')))
  assert.ok(Object.values(cChild.options.env).includes('Agent,Task,AskUserQuestion'))
  assert.ok(!expanded(cChild).includes(cToken))
  const claudeCfg = fs.readFileSync(path.join(data, 'subagents-claude.json'), 'utf8')
  assert.ok(!claudeCfg.includes(cToken))
  assert.equal(JSON.parse(claudeCfg).mcpServers.tesseract.env.ELECTRON_RUN_AS_NODE, '1')
  const cPrompt = JSON.parse(cChild.stdin.read()).message.content
  assert.ok(!cPrompt.includes(cToken))
  assert.ok(cPrompt.replace(saveContext + askForTitle + askForReports, '').split(/\s+/).length < 220)
  assert.match(cPrompt, /hand out work without being asked/)
  cChild.send({ type: 'system', subtype: 'init', session_id: 'abc' })
  await new Promise(done => setTimeout(done, 20))
  cChild.finish(0)
  assert.equal(api.reply({ id: claude.id, text: 'and more' }).ok, true)
  assert.match(JSON.parse(children.at(-1).stdin.read()).message.content, /^Subagents are still on: .*\n\nand more$/)
  children.at(-1).finish(0)

  const codex = api.start({ project, agent: 'codex', model: 'default', prompt: 'lead', subagents: true })
  assert.equal(codex.ok, true)
  const xChild = children.at(-1)
  const xVals = Object.values(xChild.options.env)
  assert.ok(xVals.some(v => v.startsWith("mcp_servers.tesseract.command='")))
  assert.ok(xVals.some(v => v.startsWith("mcp_servers.tesseract.args=['")))
  assert.ok(xVals.includes("mcp_servers.tesseract.env_vars=['MC_SUBAGENT_PIPE','MC_SUBAGENT_TOKEN']"))
  const xAll = xVals.join('\n') + expanded(xChild)
  assert.ok(xAll.includes("mcp_servers.tesseract.env.ELECTRON_RUN_AS_NODE='1'"))
  assert.ok(xAll.includes("mcp_servers.tesseract.default_tools_approval_mode='approve'"))
  assert.ok(xVals.includes('agents.enabled=false') || expanded(xChild).includes('agents.enabled=false'))
  assert.ok(!expanded(xChild).includes(xChild.options.env.MC_SUBAGENT_TOKEN))
  xChild.finish(0)

  const copilot = api.start({ project, agent: 'copilot', model: 'auto', prompt: 'lead', subagents: true })
  assert.equal(copilot.ok, true)
  const pChild = children.at(-1)
  const pVals = Object.values(pChild.options.env)
  assert.ok(pVals.includes('--allow-tool=tesseract(list_subagents)'))
  assert.ok(pVals.includes('--allow-tool=tesseract(start_subagent)'))
  assert.ok(pVals.includes('--allow-tool=tesseract(wait_for_subagents)'))
  const token = pChild.options.env.MC_SUBAGENT_TOKEN
  const [server] = pChild.params('session/new').mcpServers
  assert.equal(server.name, 'tesseract')
  assert.ok(server.env.some(item => item.name === 'MC_SUBAGENT_TOKEN' && item.value === token))
  assert.ok(!expanded(pChild).includes(token) && !pChild.prompts[0].includes(token))
  pChild.say('token ' + token)
  assert.ok(!JSON.stringify(api.job(copilot.id)).includes(token))
  pChild.finish(0)

  // Free models cannot be a main agent with subagents.
  api.projectSettings({ project, values: { allowFreeModels: true } })
  assert.equal(api.start({ project, agent: 'free', model: 'auto', prompt: 'no', subagents: true }).ok, false)
})

test('token refused when wrong or after parent ends; one level only; no token in saved job files', async t => {
  const { api, data, project, children } = fixture(t)
  const parent = api.start({ project, agent: 'claude', model: 'opus', prompt: 'main', subagents: true })
  assert.equal(parent.ok, true)
  const pChild = children[0]
  const pipe = pChild.options.env.MC_SUBAGENT_PIPE
  const token = pChild.options.env.MC_SUBAGENT_TOKEN

  const bad = await sendPipe(pipe, { token: '0'.repeat(64), call: 'list_subagents', args: {} })
  assert.equal(bad.ok, false)
  assert.ok(!JSON.stringify(bad).includes(token))

  const shortTok = await sendPipe(pipe, { token: 'bad', call: 'list_subagents', args: {} })
  assert.equal(shortTok.ok, false)

  // Start a valid child and confirm it has NO subagent tool and NO token (one level only).
  const started = await sendPipe(pipe, {
    token, call: 'start_subagent',
    args: { agent: 'codex', title: 'Helper', task: 'Do focused work' }
  })
  assert.equal(started.ok, true)
  const cChild = children[1]
  assert.equal(cChild.options.env.MC_SUBAGENT_TOKEN, undefined)
  assert.equal(cChild.options.env.MC_SUBAGENT_PIPE, undefined)
  assert.equal(cChild.options.env.MISSION_CONTROL_HANDOFF, 'off')
  assert.equal(api.job(started.result.id).parentId, parent.id)

  // Free models refused as a subagent.
  const freeRefused = await sendPipe(pipe, {
    token, call: 'start_subagent',
    args: { agent: 'free', title: 'Nope', task: 'Nope' }
  })
  assert.equal(freeRefused.ok, false)
  assert.match(freeRefused.error, /free/i)

  // Parent finishes: token must die immediately.
  cChild.finish(0)
  pChild.finish(0)
  const expired = await sendPipe(pipe, { token, call: 'list_subagents', args: {} })
  assert.equal(expired.ok, false)
  const jobJson = fs.readFileSync(path.join(data, 'jobs', parent.id + '.json'), 'utf8')
  assert.ok(!jobJson.includes(token))
})

test('3 at once, 10 in total, and no deadlock when maxRunning is 1', async t => {
  const { api, project, children } = fixture(t)
  api.saveSettings({ maxRunning: 1 })
  const parent = api.start({ project, agent: 'claude', model: 'opus', prompt: 'main', subagents: true })
  const pChild = children[0]
  const pipe = pChild.options.env.MC_SUBAGENT_PIPE
  const token = pChild.options.env.MC_SUBAGENT_TOKEN

  const startOne = i => sendPipe(pipe, {
    token, call: 'start_subagent',
    args: { agent: 'codex', title: 'Sub ' + i, task: 'Task ' + i }
  })

  // Start 3 concurrently while maxRunning is 1 — none may block or queue.
  const batch = []
  for (let i = 1; i <= 3; i++) {
    const res = await startOne(i)
    assert.equal(res.ok, true)
    assert.equal(res.result.status, 'running')
    batch.push({ id: res.result.id, child: children[children.length - 1] })
  }
  const fourth = await startOne(4)
  assert.equal(fourth.ok, false)
  assert.match(fourth.error, /3 subagents/)

  // Finish one, start another, up to 10 total.
  let total = 3
  while (total < 10) {
    const done = batch.shift()
    done.child.finish(0)
    total++
    const next = await startOne(total)
    assert.equal(next.ok, true, 'subagent ' + total + ' should start')
    batch.push({ id: next.result.id, child: children[children.length - 1] })
  }
  batch.shift().child.finish(0)
  const eleventh = await startOne(11)
  assert.equal(eleventh.ok, false)
  assert.match(eleventh.error, /10 subagents/)
  for (const b of batch) b.child.finish(0)
  pChild.finish(0)
})

test('read-only parent, disabled agent, signed-out agent, and agent at 100% limit', async t => {
  const { api, project, children, accountStates } = fixture(t)
  api.saveSettings({ claudeMode: 'plan', enabledAgents: ['claude', 'codex', 'copilot'] })
  const parent = api.start({ project, agent: 'claude', model: 'opus', prompt: 'plan', subagents: true })
  const pChild = children[0]
  const pipe = pChild.options.env.MC_SUBAGENT_PIPE
  const token = pChild.options.env.MC_SUBAGENT_TOKEN

  // Disabled agent (gemini).
  const dis = await sendPipe(pipe, { token, call: 'start_subagent', args: { agent: 'gemini', title: 'G', task: 'G' } })
  assert.equal(dis.ok, false)
  assert.match(dis.error, /disabled/i)

  // Signed-out agent.
  accountStates.set('copilot', 'signed-out')
  const signedOut = await sendPipe(pipe, { token, call: 'start_subagent', args: { agent: 'copilot', title: 'C', task: 'C' } })
  assert.equal(signedOut.ok, false)
  assert.match(signedOut.error, /signed out/i)
  accountStates.set('copilot', 'connected')

  // Agent at 100% limit.
  pChild.send({
    type: 'rate_limit_event',
    rate_limit_info: { unifiedWindows: { five_hour: { utilization: 1, resetsAt: Math.floor(Date.now() / 1000) + 3600 } } }
  })
  const atLimit = await sendPipe(pipe, { token, call: 'start_subagent', args: { agent: 'claude', title: 'C2', task: 'C2' } })
  assert.equal(atLimit.ok, false)
  assert.match(atLimit.error, /100%/)

  // Read-only parent refuses explicit readOnly:false and forces read-only when omitted.
  const rw = await sendPipe(pipe, {
    token, call: 'start_subagent',
    args: { agent: 'codex', title: 'Write', task: 'Edit', readOnly: false }
  })
  assert.equal(rw.ok, false)
  assert.match(rw.error, /read-only/i)

  const ro = await sendPipe(pipe, {
    token, call: 'start_subagent',
    args: { agent: 'codex', title: 'Read', task: 'Inspect' }
  })
  assert.equal(ro.ok, true)
  assert.equal(ro.result.readOnly, true)
  assert.equal(children[1].params('thread/start').sandbox, 'read-only')

  // Subagent hitting a limit ends as failed, never needs-you.
  children[1].complete({ error: 'You hit your usage limit. Try again at 9:00 PM.' })
  children[1].finish(1)
  assert.equal(api.job(ro.result.id).status, 'failed')
  assert.equal(api.job(ro.result.id).need, null)
  pChild.finish(0)
})

test('stopping parent stops its running subagents', async t => {
  const { api, project, children } = fixture(t)
  const parent = api.start({ project, agent: 'claude', model: 'opus', prompt: 'main', subagents: true })
  const pChild = children[0]
  const pipe = pChild.options.env.MC_SUBAGENT_PIPE
  const token = pChild.options.env.MC_SUBAGENT_TOKEN

  const s1 = await sendPipe(pipe, { token, call: 'start_subagent', args: { agent: 'codex', title: 'One', task: 'T1' } })
  const s2 = await sendPipe(pipe, { token, call: 'start_subagent', args: { agent: 'copilot', title: 'Two', task: 'T2' } })
  const c1 = children[1], c2 = children[2]
  assert.equal(s1.ok, true)
  assert.equal(s2.ok, true)

  const stopPromise = api.stop(parent.id)
  // taskkill fake children are spawned after index 2.
  await new Promise(r => setImmediate(r))
  const killers = children.slice(3).filter(c => /taskkill\.exe$/i.test(c.file))
  const killedPids = killers.map(k => k.args[1]).sort()
  assert.deepEqual(killedPids, [String(pChild.pid), String(c1.pid), String(c2.pid)].sort())
  for (const k of killers) k.finish(0)
  c1.finish(1)
  c2.finish(1)
  pChild.finish(1)
  await stopPromise
  assert.equal(api.job(parent.id).status, 'stopped')
  assert.equal(api.job(s1.result.id).status, 'stopped')
  assert.equal(api.job(s2.result.id).status, 'stopped')
})

test('real round trip through the pipe with subagents.js run as a child process in both faces', async t => {
  const { api, project, children } = fixture(t)
  api.start({ project, agent: 'claude', model: 'opus', prompt: 'main', subagents: true })
  const pChild = children[0]
  const pipe = pChild.options.env.MC_SUBAGENT_PIPE
  const token = pChild.options.env.MC_SUBAGENT_TOKEN
  const childEnv = { ...process.env, ELECTRON_RUN_AS_NODE: '1', MC_SUBAGENT_PIPE: pipe, MC_SUBAGENT_TOKEN: token }

  // 1) Plain command face (Gemini style): list_subagents, start_subagent (stdin JSON), wait_for_subagents.
  const runCli = (args, input = '') => new Promise(resolve => {
    const proc = realSpawn(process.execPath, [toolFile, ...args], { env: childEnv, windowsHide: true })
    let out = '', err = ''
    proc.stdout.on('data', d => { out += d })
    proc.stderr.on('data', d => { err += d })
    proc.on('close', code => resolve({ code, out, err }))
    proc.stdin.end(input)
  })
  const listed = await runCli(['list_subagents'])
  assert.equal(listed.code, 0, listed.err)
  const listedJson = JSON.parse(listed.out)
  assert.ok(listedJson.agents.some(a => a.id === 'claude'))
  assert.ok(listedJson.agents.some(a => a.id === 'codex'))

  const startedCli = await runCli(['start_subagent'], JSON.stringify({ agent: 'codex', title: 'CLI child', task: 'Run checks' }))
  assert.equal(startedCli.code, 0, startedCli.err)
  const cliChildId = JSON.parse(startedCli.out).id
  const cliChildProc = children[1]
  cliChildProc.say('CLI done')
  cliChildProc.complete()
  cliChildProc.finish(0)

  const waitedCli = await runCli(['wait_for_subagents'], JSON.stringify({ ids: [cliChildId] }))
  assert.equal(waitedCli.code, 0, waitedCli.err)
  const waitedJson = JSON.parse(waitedCli.out)
  assert.equal(waitedJson.allDone, true)
  assert.equal(waitedJson.results[0].result, 'CLI done')

  // 2) MCP stdio face (Claude / Codex / Copilot style): initialize, tools/list, tools/call.
  const mcp = realSpawn(process.execPath, [toolFile, '--mcp'], { env: childEnv, windowsHide: true })
  const responses = []
  let mcpBuf = ''
  const waitForId = id => new Promise(resolve => {
    const check = () => {
      const hit = responses.find(r => r.id === id)
      if (hit) resolve(hit)
      else setTimeout(check, 10)
    }
    check()
  })
  mcp.stdout.on('data', chunk => {
    mcpBuf += chunk.toString('utf8')
    const parts = mcpBuf.split('\n')
    mcpBuf = parts.pop()
    for (const line of parts) if (line.trim()) responses.push(JSON.parse(line))
  })
  const send = obj => mcp.stdin.write(JSON.stringify(obj) + '\n')
  send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2024-11-05' } })
  const initRes = await waitForId(1)
  assert.equal(initRes.result.serverInfo.name, 'tesseract-subagents')
  send({ jsonrpc: '2.0', method: 'notifications/initialized' })
  send({ jsonrpc: '2.0', id: 2, method: 'tools/list' })
  const toolsRes = await waitForId(2)
  assert.deepEqual(toolsRes.result.tools.map(x => x.name), ['list_subagents', 'start_subagent', 'wait_for_subagents'])
  send({ jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'list_subagents', arguments: {} } })
  const callList = await waitForId(3)
  assert.equal(callList.result.isError, false)
  assert.ok(JSON.parse(callList.result.content[0].text).agents.length >= 2)
  send({
    jsonrpc: '2.0', id: 4, method: 'tools/call',
    params: { name: 'start_subagent', arguments: { agent: 'copilot', title: 'MCP child', task: 'Check UI' } }
  })
  const callStart = await waitForId(4)
  assert.equal(callStart.result.isError, false)
  const mcpChildId = JSON.parse(callStart.result.content[0].text).id
  const mcpChildProc = children[2]
  setTimeout(() => {
    mcpChildProc.say('MCP done')
    mcpChildProc.complete()
    mcpChildProc.finish(0)
  }, 50)
  send({ jsonrpc: '2.0', id: 5, method: 'tools/call', params: { name: 'wait_for_subagents', arguments: { ids: [mcpChildId] } } })
  const callWait = await waitForId(5)
  assert.equal(callWait.result.isError, false)
  const waitPayload = JSON.parse(callWait.result.content[0].text)
  assert.equal(waitPayload.allDone, true)
  assert.equal(waitPayload.results[0].result, 'MCP done')
  mcp.stdin.end()
  await new Promise(resolve => mcp.once('close', resolve))
  pChild.finish(0)
})

test('grandchild family, loop protection in parent IDs, and terminal parent', async t => {
  const { buildFamilies } = loadFamilyHelpers()
  const base = Date.now()
  const mk = (id, parentId, status, offset = 0, agent = 'claude') => ({
    id, parentId, status, agent, started: new Date(base + offset * 1000).toISOString(),
    lastActivity: new Date(base + offset * 1000).toISOString(), title: id
  })

  // Grandchild family: parent done, child running, grandchild needs-you -> grouped under root with depth 0, 1, 2.
  const grandMap = new Map([
    ['p', mk('p', null, 'done', 0, 'claude')],
    ['c', mk('c', 'p', 'running', 1, 'codex')],
    ['g', mk('g', 'c', 'needs-you', 2, 'copilot')]
  ])
  const grand = buildFamilies(grandMap)
  assert.equal(grand.trees.size, 1)
  const order = grand.trees.get('p').order
  assert.deepEqual(JSON.parse(JSON.stringify(order.map(e => [e.job.id, e.depth]))), [['p', 0], ['c', 1], ['g', 2]])
  assert.equal(order[0].subCount, 2)
  assert.equal(order[0].runningCount, 1)
  assert.equal(order[1].subCount, 1)
  assert.equal(order[1].runningCount, 0)
  assert.ok(order.some(e => e.job.status === 'needs-you'))

  // Loop in parent IDs: a -> b -> c -> a must terminate and keep all three in one family.
  const loopMap = new Map([
    ['a', mk('a', 'c', 'done', 0)],
    ['b', mk('b', 'a', 'running', 1)],
    ['c', mk('c', 'b', 'done', 2)]
  ])
  const loop = buildFamilies(loopMap)
  assert.equal(loop.trees.size, 1)
  const loopOrder = [...loop.trees.values()][0].order
  assert.equal(loopOrder.length, 3)
  assert.deepEqual(JSON.parse(JSON.stringify(loopOrder.map(e => e.job.id).sort())), ['a', 'b', 'c'])

  // Terminal parent via watcher: helper with parent "terminal-<session id>" stays grouped under the terminal chat.
  const { api, watcher, project, jobsDir, filesDir } = fixture(t)
  const sessionId = 'session-xyz'
  fs.writeFileSync(path.join(filesDir, sessionId + '.jsonl'), JSON.stringify({
    type: 'user', cwd: project, timestamp: now(), message: { content: 'Terminal chat' }
  }) + '\n')
  fs.writeFileSync(path.join(jobsDir, 'helper-term.json'), JSON.stringify({
    id: 'helper-term', helper: 'codex', folder: project, title: 'Terminal helper',
    started: now(), status: 'running', parent: 'terminal-' + sessionId
  }))
  await watcher.scan()
  const list = api.state().jobs
  const termMap = new Map(list.map(j => [j.id, j]))
  assert.ok(termMap.has('terminal-' + sessionId))
  assert.equal(termMap.get('helper-term').parentId, 'terminal-' + sessionId)
  const termFamilies = buildFamilies(termMap)
  assert.equal(termFamilies.trees.size, 1)
  const termOrder = termFamilies.trees.get('terminal-' + sessionId).order
  assert.deepEqual(JSON.parse(JSON.stringify(termOrder.map(e => [e.job.id, e.depth]))), [['terminal-' + sessionId, 0], ['helper-term', 1]])
})

test('subagentsByProject persists, old handoffs.first loads, and wait_for_subagents rejects foreign IDs', async t => {
  const { api, project, data, children, open } = fixture(t)
  api.saveSettings({ handoffs: { enabled: false, first: 'copilot' } })
  assert.equal(api.state().settings.handoffs.enabled, false)
  assert.equal(api.state().settings.handoffs.first, 'copilot')
  const p1 = api.start({ project, agent: 'claude', model: 'opus', prompt: 'one', subagents: true })
  assert.equal(api.state().settings.subagentsByProject[project], true)
  const p2 = api.start({ project, agent: 'codex', model: 'default', prompt: 'two', subagents: true })
  const childRes = await sendPipe(children[1].options.env.MC_SUBAGENT_PIPE, {
    token: children[1].options.env.MC_SUBAGENT_TOKEN,
    call: 'start_subagent', args: { agent: 'copilot', title: 'P2 child', task: 'Do P2' }
  })
  assert.equal(childRes.ok, true)
  const foreignWait = await sendPipe(children[0].options.env.MC_SUBAGENT_PIPE, {
    token: children[0].options.env.MC_SUBAGENT_TOKEN,
    call: 'wait_for_subagents', args: { ids: [childRes.result.id] }
  })
  assert.equal(foreignWait.ok, false)
  assert.match(foreignWait.error, /belong/)
  children[2].finish(0)
  children[1].finish(0)
  children[0].finish(0)
  const restarted = open()
  assert.equal(restarted.api.state().settings.subagentsByProject[project], true)
  assert.equal(restarted.api.state().settings.handoffs.enabled, false)
  assert.equal(restarted.api.state().settings.handoffs.first, 'copilot')
  assert.equal(restarted.api.job(p1.id).subagents, true)
  assert.equal(restarted.api.job(p2.id).subagents, true)
  assert.ok(fs.existsSync(path.join(data, 'settings.json')))
})

test('a parent that asks a question keeps its subagents; one stopped by its limit ends them', async t => {
  const { api, project, children, home, jobsDir } = fixture(t)
  const run = async () => {
    const at = children.length
    const parent = api.start({ project, agent: 'claude', model: 'opus', prompt: 'main', subagents: true })
    const env = children[at].options.env
    const sub = await sendPipe(env.MC_SUBAGENT_PIPE, { token: env.MC_SUBAGENT_TOKEN, call: 'start_subagent',
      args: { agent: 'codex', title: 'One', task: 'T1' } })
    assert.equal(sub.ok, true)
    return { parent, child: children[at], sub: sub.result.id }
  }
  const killed = () => children.filter(c => /taskkill\.exe$/i.test(c.file)).length

  const asking = await run()
  asking.child.send({ type: 'result', subtype: 'success', result: 'Which one should I use?', session_id: 'abc' })
  asking.child.finish(0)
  assert.equal(api.job(asking.parent.id).status, 'needs-you')
  assert.equal(api.job(asking.sub).status, 'running')
  assert.equal(killed(), 0)

  api.saveSettings({ onLimit: 'wait' })
  const limited = await run()
  limited.child.send({ type: 'rate_limit_event', rate_limit_info: { status: 'rejected',
    unifiedWindows: { five_hour: { utilization: 1, resetsAt: Math.floor(Date.now() / 1000) + 3600 } } } })
  limited.child.send({ type: 'result', is_error: true, result: "You've hit your limit · resets 11pm" })
  limited.child.finish(1)
  assert.notEqual(api.job(limited.parent.id).status, 'running')
  assert.equal(killed(), 1)
})

test('a running task keeps the rights it started with when settings change', async t => {
  const { api, project, children } = fixture(t)
  api.saveSettings({ claudeMode: 'plan' })
  api.start({ project, agent: 'claude', model: 'opus', prompt: 'plan', subagents: true })
  const env = children[0].options.env
  api.saveSettings({ claudeMode: 'auto' })
  const sub = await sendPipe(env.MC_SUBAGENT_PIPE, { token: env.MC_SUBAGENT_TOKEN, call: 'start_subagent',
    args: { agent: 'codex', title: 'One', task: '中'.repeat(100 * 1024), readOnly: false } })
  assert.equal(sub.ok, false)
  assert.match(sub.error, /read-only/i)
})

test('Allow everything for one agent reaches only that agent, and never a read-only task', async t => {
  const { api, start, project, children } = fixture(t)
  start()
  const list = children.find(c => c.args.includes('models'))
  list.stdout.end('gemini-test\tGemini Test\n')
  await new Promise(done => setTimeout(done, 20))
  list.finish(0)
  await new Promise(done => setTimeout(done, 20))
  const childOf = id => children.findLast(c => c.options.env.MISSION_CONTROL_JOB === id)
  const line = id => (/agy/.test(childOf(id).file) ? childOf(id).args.join(' ') : expanded(childOf(id)))
    + ' ' + (childOf(id).params?.('thread/start')?.sandbox || '')
  const flag = { claude: /bypassPermissions/, codex: /danger-full-access/, gemini: /--dangerously-skip-permissions/, copilot: /--allow-all(?![-\w])/ }
  const model = { claude: 'opus', codex: 'default', gemini: 'gemini-test', copilot: 'auto' }
  const key = { claude: 'claudeMode', codex: 'codexMode', gemini: 'geminiMode', copilot: 'copilotEdits' }
  const off = { claudeMode: 'acceptEdits', codexMode: 'read-only', geminiMode: 'plan', copilotEdits: false }
  const run = async agent => {
    const { id, error } = api.start({ project, agent, model: model[agent], prompt: 'work' })
    assert.ok(id, error)
    const args = line(id)
    childOf(id).finish(0)
    await new Promise(done => setTimeout(done, 5))
    return args
  }
  for (const on of Object.keys(key)) {
    api.saveSettings({ ...off, [key[on]]: 'everything' })
    for (const agent of Object.keys(key)) {
      const args = await run(agent)
      assert.equal(flag[agent].test(args), agent === on, on + ' on, started ' + agent)
      assert.doesNotMatch(args, /everything/)
    }
  }
  api.saveSettings(off)
  for (const agent of Object.keys(key)) assert.doesNotMatch(await run(agent), flag[agent])
  api.projectSettings({ project, values: { allowEverything: true } })
  for (const agent of Object.keys(key)) assert.match(await run(agent), flag[agent])
  api.projectSettings({ project, values: { allowEverything: false } })

  // Subagents follow their own agent's setting, and a read-only one stays read-only.
  const parent = async settings => {
    api.saveSettings({ ...off, codexMode: 'workspace-write', ...settings })
    const { id } = api.start({ project, agent: 'claude', model: 'opus', prompt: 'lead', subagents: true })
    const { MC_SUBAGENT_PIPE: pipe, MC_SUBAGENT_TOKEN: token } = childOf(id).options.env
    const sub = async readOnly => {
      const res = await sendPipe(pipe, { token, call: 'start_subagent', args: { agent: 'codex', title: 'One', task: 'Work', readOnly } })
      assert.equal(res.ok, true, res.error)
      return line(res.result.id)
    }
    const result = [await sub(false).catch(err => err.message), await sub(true)]
    childOf(id).finish(0)
    return result
  }
  let [normal, readOnly] = await parent({ claudeMode: 'everything' })
  assert.match(normal, / workspace-write$/)
  assert.match(readOnly, / read-only$/)
  ;[normal, readOnly] = await parent({ codexMode: 'everything' })
  assert.match(normal, / danger-full-access$/)
  assert.match(readOnly, / read-only$/)
  ;[normal, readOnly] = await parent({ claudeMode: 'plan', codexMode: 'everything' })
  assert.match(normal, /read-only/)
  assert.match(readOnly, / read-only$/)
})

test('subagents never use a model that is off, such as one that charges credits', async t => {
  const { api, project, children } = fixture(t)
  api.start({ project, agent: 'claude', model: 'opus', prompt: 'lead', subagents: true })
  const { MC_SUBAGENT_PIPE: pipe, MC_SUBAGENT_TOKEN: token } = children[0].options.env
  const call = (call, args) => sendPipe(pipe, { token, call, args })
  const listed = async () => (await call('list_subagents', {})).result.agents.find(a => a.id === 'claude').models.map(m => m.id)
  const start = model => call('start_subagent', { agent: 'claude', title: 'One', task: 'Work', ...(model && { model }) })
  assert.deepEqual(await listed(), ['opus', 'sonnet', 'haiku'])
  assert.equal((await start('fable')).ok, false)
  assert.equal((await start()).result.model, 'opus')
  api.saveSettings({ models: { 'claude/fable': true } })
  assert.equal((await listed())[0], 'fable')
  assert.equal((await start()).result.model, 'opus')
  assert.equal((await start('fable')).ok, true)
})

test('an apostrophe in the app folder does not stop Codex, and extra accounts avoid administrator prompts', t => {
  const { home } = fixture(t)
  const models = createModels(home, new Map(), () => {})
  const paths = { enabled: true, execPath: "C:\\Users\\O'Brien\\Tesseract.exe", toolPath: "C:\\O'Brien\\tool.js", mcpConfig: '' }
  const args = own => command('codex', { codexMode: 'workspace-write', ownCodexHome: own }, null, null, models, [], paths)
  assert.ok(args(true).includes("mcp_servers.tesseract.command='''C:/Users/O'Brien/Tesseract.exe'''"))
  assert.ok(args(true).includes("windows.sandbox='unelevated'"))
  assert.ok(!args(false).some(a => a.startsWith('windows.sandbox')))
})

test('a tool that takes too long is ended with everything it started', async () => {
  const spawned = []
  const { toolRunner } = require('../src/engine/agents')
  const spawn = (file, args) => {
    const child = Object.assign(new EventEmitter(), { file, args, pid: 77, stdin: new PassThrough(),
      stdout: new PassThrough(), stderr: new PassThrough(), kill() { assert.fail('Only the wrapper was ended') } })
    spawned.push(child)
    return child
  }
  const run = toolRunner({ spawn, data: __dirname, windows: true })
  const error = await new Promise(done => run('C:\\npm\\codex.cmd', ['--version'], { env: {}, timeout: 5, maxBuffer: 100 }, done))
  assert.equal(error.code, 'ETIMEDOUT')
  assert.match(spawned[1].file, /taskkill\.exe$/)
  assert.deepEqual(spawned[1].args, ['/PID', '77', '/T', '/F'])
})

test('Gemini helpers can read only explicitly imported user instructions without approval', async t => {
  const { home, data, project, children, open } = fixture(t)
  const config = path.join(home, '.codex'), file = path.join(config, 'RTK.md')
  fs.mkdirSync(config)
  fs.writeFileSync(file, 'Instructions')
  fs.writeFileSync(path.join(config, 'AGENTS.md'), '@' + file + '\n')
  fs.writeFileSync(path.join(data, 'models.json'), JSON.stringify({ 'gemini/default': [{ id: 'gemini-test', name: 'Gemini Test', efforts: [] }] }))
  const { api } = open()
  api.start({ project, agent: 'codex', model: 'default', prompt: 'lead', subagents: true })
  const { MC_SUBAGENT_PIPE: pipe, MC_SUBAGENT_TOKEN: token } = children.at(-1).options.env
  const res = await sendPipe(pipe, { token, call: 'start_subagent',
    args: { agent: 'gemini', title: 'Inspect titles', task: 'Read ' + file, readOnly: true } })
  assert.ok(res.ok, res.error)
  const child = children.at(-1), job = () => api.job(res.result.id)
  const ask = Path => child.ask('session/request_permission', { sessionId: 'session',
    options: [{ kind: 'allow_once', optionId: 'allow' }, { kind: 'reject_once', optionId: 'deny' }],
    toolCall: { toolCallId: 'read', name: 'read_file', kind: 'read', rawInput: { Path } } })
  assert.equal(child.answers.get(ask(file)).outcome.optionId, 'allow')
  assert.equal(job().need, null)
  child.update({ sessionUpdate: 'session_info_update', title: 'Different title' })
  assert.equal(job().title, 'Inspect titles')
  for (const other of [path.join(config, 'other.md'), path.join(home, 'RTK.md'), path.join(config, 'auth.json')]) {
    fs.writeFileSync(other, 'Private')
    fs.writeFileSync(path.join(project, 'AGENTS.md'), '@' + other)
    const request = ask(other)
    assert.equal(child.answers.has(request), false)
    assert.equal(job().need.kind, 'approval')
    api.answerPermission({ id: res.result.id, request, choice: 'deny' })
  }
})

test('read-only Gemini is told which commands it may run, and can still use subagents', async t => {
  const { api, start, project, children } = fixture(t)
  start()
  const list = children.find(c => c.args.includes('models'))
  list.stdout.end('gemini-test\tGemini Test\n')
  await new Promise(done => setTimeout(done, 20))
  list.finish(0)
  await new Promise(done => setTimeout(done, 20))
  const run = mode => {
    api.saveSettings({ geminiMode: mode })
    assert.ok(api.start({ project, agent: 'gemini', model: 'gemini-test', prompt: 'look', subagents: true }).id)
    const child = children.findLast(c => c.args[0] === 'acp')
    return { text: child.prompts[0], mode: child.params('session/set_mode').modeId, token: child.options.env.MC_SUBAGENT_TOKEN }
  }
  const plan = run('plan'), auto = run('auto')
  assert.match(plan.text, /This task is read-only[^]*git ls-files/)
  assert.ok(plan.token)
  assert.deepEqual([plan.mode, auto.mode], ['plan', 'auto'])
  assert.doesNotMatch(auto.text, /This task is read-only/)
  assert.ok(auto.token)
})

test('broker capacity on list/start/wait, partial wait wakeup without repeated full results, and stuck field', async t => {
  const { api, project, children } = fixture(t)
  const parent = api.start({ project, agent: 'claude', model: 'opus', prompt: 'lead', subagents: true })
  const pChild = children[0]
  const pipe = pChild.options.env.MC_SUBAGENT_PIPE
  const token = pChild.options.env.MC_SUBAGENT_TOKEN
  const call = (name, args = {}) => sendPipe(pipe, { token, call: name, args })

  // Prompt mentions concise output, no duplicate work, and avoiding repeated polling.
  const prompt = subagentPrompt()
  assert.match(prompt, /hand out work without being asked/)
  assert.match(prompt, /Do not duplicate/i)
  assert.match(prompt, /concise/i)
  assert.match(prompt, /polling repeatedly/i)
  assert.ok(prompt.split(/\s+/).length < 150)

  // Initial list_subagents reports empty capacity.
  const listed0 = await call('list_subagents')
  assert.equal(listed0.ok, true)
  assert.deepEqual(listed0.result.capacity, { active: 0, maxActive: 3, started: 0, maxTotal: 10, remaining: 10 })

  // Start two children and verify capacity updates.
  const s1 = await call('start_subagent', { agent: 'codex', title: 'First', task: 'Do 1' })
  assert.equal(s1.ok, true)
  assert.deepEqual(s1.result.capacity, { active: 1, maxActive: 3, started: 1, maxTotal: 10, remaining: 9 })
  const c1 = children[1]

  const s2 = await call('start_subagent', { agent: 'copilot', title: 'Second', task: 'Do 2' })
  assert.equal(s2.ok, true)
  assert.deepEqual(s2.result.capacity, { active: 2, maxActive: 3, started: 2, maxTotal: 10, remaining: 8 })
  assert.deepEqual(api.job(parent.id).capacity, s2.result.capacity)
  const c2 = children[2]

  // Wait for both; finish only c1 -> should return promptly with allDone: false and full result for c1 only.
  const wait1Promise = call('wait_for_subagents', { ids: [s1.result.id, s2.result.id] })
  setTimeout(() => {
    c1.say('First result body')
    c1.complete()
    c1.finish(0)
  }, 30)
  const wait1 = await wait1Promise
  assert.equal(wait1.ok, true)
  assert.equal(wait1.result.allDone, false)
  assert.deepEqual(wait1.result.capacity, { active: 1, maxActive: 3, started: 2, maxTotal: 10, remaining: 8 })
  const r1 = wait1.result.results.find(r => r.id === s1.result.id)
  const r2 = wait1.result.results.find(r => r.id === s2.result.id)
  assert.equal(r1.done, true)
  assert.equal(r1.result, 'First result body')
  assert.equal(r2.done, false)
  assert.equal(r2.result, undefined)

  // Single-finished-child retrieval still returns the full result with allDone: true.
  const single = await call('wait_for_subagents', { ids: [s1.result.id] })
  assert.equal(single.ok, true)
  assert.equal(single.result.allDone, true)
  assert.equal(single.result.results[0].result, 'First result body')

  // Waiting again on [s1, s2] blocks until c2 completes (no busy loop on already-done s1), then returns both full results.
  let wait2Resolved = false
  const wait2Promise = call('wait_for_subagents', { ids: [s1.result.id, s2.result.id] }).then(res => {
    wait2Resolved = true
    return res
  })
  await new Promise(done => setTimeout(done, 40))
  assert.equal(wait2Resolved, false)
  c2.say('Second result body')
  c2.complete()
  c2.finish(0)
  const wait2 = await wait2Promise
  assert.equal(wait2.ok, true)
  assert.equal(wait2.result.allDone, true)
  assert.deepEqual(wait2.result.capacity, { active: 0, maxActive: 3, started: 2, maxTotal: 10, remaining: 8 })
  assert.deepEqual(api.state().jobs.find(j => j.id === parent.id).capacity, wait2.result.capacity)
  assert.equal(wait2.result.results.find(r => r.id === s1.result.id).result, 'First result body')
  assert.equal(wait2.result.results.find(r => r.id === s2.result.id).result, 'Second result body')

  // Broker direct capacity() API + stuck propagation in subagentResult.
  const { createBroker } = require('../src/engine/broker')
  const fakeJobs = new Map([
    ['parent', { id: 'parent', agent: 'claude', status: 'running' }],
    ['child-done', { id: 'child-done', parentId: 'parent', subagent: true, agent: 'codex', model: 'default', title: 'Old', status: 'failed', result: 'full old text', stuck: { count: 3, reason: 'loop' } }],
    ['child-run', { id: 'child-run', parentId: 'parent', subagent: true, agent: 'codex', model: 'default', title: 'Run', status: 'running', now: 'working' }]
  ])
  let fullReads = 0
  const broker = createBroker({
    data: path.join(project, '.tmp-broker'), windows: true, agents: [],
    store: { jobs: fakeJobs, full: id => { fullReads++; return fakeJobs.get(id) } },
    active: new Map([['parent', { parentId: null, subagent: false }], ['child-run', { parentId: 'parent', subagent: true }]]),
    models: { list: () => [], options: () => [], shown: () => true, valid: () => true },
    limits: { state: () => ({}) }, enabled: () => true, accountState: () => 'connected',
    profile: () => null, isReadOnlyJob: () => false, run: () => ({ ok: true })
  })
  assert.deepEqual(broker.capacity('parent'), { active: 1, maxActive: 3, started: 2, maxTotal: 10, remaining: 8 })
  const { token: tok, pipe: testPipe } = broker.mintSubagentToken('parent')
  const stuckRes = await sendPipe(testPipe, { token: tok, call: 'wait_for_subagents', args: { ids: ['child-done'] } })
  assert.equal(stuckRes.ok, true)
  assert.equal(stuckRes.result.allDone, true)
  assert.deepEqual(stuckRes.result.results[0].stuck, { count: 3, reason: 'loop' })
  assert.deepEqual(stuckRes.result.capacity, { active: 1, maxActive: 3, started: 2, maxTotal: 10, remaining: 8 })

  // Partial poll on already-done child omits repeated full result and skips disk read.
  fullReads = 0
  const partialWait = sendPipe(testPipe, { token: tok, call: 'wait_for_subagents', args: { ids: ['child-done', 'child-run'] } })
  await new Promise(done => setTimeout(done, 20))
  broker.revokeSubagentToken('parent')
  const partialRes = await partialWait
  assert.equal(partialRes.ok, true)
  assert.equal(partialRes.result.allDone, false)
  assert.equal(fullReads, 0)
  const doneEntry = partialRes.result.results.find(r => r.id === 'child-done')
  assert.equal(doneEntry.result, undefined)
  assert.equal(doneEntry.resultOmitted, true)
  assert.deepEqual(doneEntry.stuck, { count: 3, reason: 'loop' })
  broker.close()

  pChild.finish(0)
})
