'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { randomUUID } = require('node:crypto')
const { StringDecoder } = require('node:string_decoder')
const { names, discover, command, talkSettings, launch, cleanEnv, killTree } = require('./agents')
const { parser, createJob, now, short, limit, finish, addStep } = require('./parse')
const { createStore, usage } = require('./store')
const { createGit } = require('./git')
const { createFiles } = require('./files')
const { createAttachments } = require('./attachments')
const { settings, projectPath } = require('./settings')
const { createModels } = require('./models')
const { createLimits } = require('./limits')
const { createWatcher } = require('./watch')

const { createNotifications } = require('./notifications')
const { detect, createDesktop } = require('./desktop')
const { createUpdater } = require('./update')
const { createServices } = require('./services')
const { createCopies } = require('./copies')
const { createApprovals, localSettings, listRules, removeRule } = require('./approvals')
const { createTalk } = require('./talk')
const { importedInstruction } = require('./gemini')
const { createBroker, subagentPrompt } = require('./broker')
const { askForReports, createReports } = require('./reports')
const { askForTitle } = require('./titles')
const { appendMessage } = require('./conversation')
const { detectStall } = require('./stuck')
const { extra, isExtra, modeKey, environment: extraEnvironment } = require('./extra')
const { autoEffort, saveContext, helperContext } = require('./savings')
const { continueAfterReset, isContinuationDue } = require('./rules')

const fail = error => ({ ok: false, error })
const message = text => typeof text === 'string' && !!text.trim() && !text.includes('\0')
function createEngine({ data, home, spawn, execFile, env = process.env, windows = process.platform === 'win32',
  agents = discover(env, windows), update = () => {}, notify = () => {}, pickFolder, openFolder,
  windowOpen = () => true, pickFiles, closeNow, pty, safeStorage, fetch = globalThis.fetch, isLocalOnly,
  openDashboard, appVersion = '', packaged = false, installed = false, restart, loginItem, saveExport, readImport, diagnostic = false,
  execPath = process.execPath, accountState: accountStateOverride }) {
  const privateEnv = /TOKEN|PASSWORD|SECRET|API_?KEY|^(?:CODEX_HOME|CLAUDE_CONFIG_DIR|COPILOT_HOME)$/i
  const gitOverrides = /^GIT_(?:DIR|WORK_TREE|COMMON_DIR|INDEX_FILE|OBJECT_DIRECTORY|CONFIG_COUNT|CONFIG_PARAMETERS)$/i
  const allow = key => !privateEnv.test(key) && !gitOverrides.test(key)
  // The user's own terminal and editor keep their variables. Agents get the filtered set.
  const userEnv = env
  env = cleanEnv(Object.fromEntries(Object.keys(env).filter(allow).map(key => [key, env[key]])))
  const store = createStore(data)
  const { jobs, sessions } = store
  const reports = createReports(data)
  const refresh = () => update({ type: 'state' })
  const models = createModels(home, jobs, refresh, data)
  const detected = detect(env, windows)
  const desktop = createDesktop({ data, env, userEnv, windows, update, spawn, pty, openFolder, detected })
  const config = settings(data, home, models, detected)
  const { values } = config
  const notices = createNotifications(data, values, jobs, notify)
  const enabled = id => values.enabledAgents.includes(id)
  const services = createServices({ data, home, agents, env, windows, spawn, execFile, desktop, safeStorage,
    fetch, isLocalOnly, openDashboard, appVersion, jobs, models, refresh, loadModels, switched, recheck: () => recheck(true),
    // Whoever installs or signs in to an agent wants to use it.
    enable: id => { if (Object.hasOwn(names, id) && !enabled(id)) config.save({ enabledAgents: [...values.enabledAgents, id] }) },
    credits: id => limits.state(() => id).copilot.windows.length > 0 })
  const { profile, profileEnv, omni, askGemini } = services
  models.connect({ chosen: () => values.models, profile, codexHome: () => profileEnv('codex').CODEX_HOME })
  function switched(agent) {
    limits.switched(agent)
    loadModels(agent, true)
  }
  // Notices tools installed and accounts signed in outside Tesseract. Runs when the window gets the focus.
  let checked = 0
  async function recheck(force) {
    if (diagnostic || closed || !force && Date.now() - checked < 30000) return
    checked = Date.now()
    const found = services.findMissing()
    if (found.length) refresh()
    await Promise.all(agents.filter(a => a.file && a.id !== 'free').map(async ({ id }) => {
      const before = accountState(id)
      if (before === 'connected') return
      if (id === 'copilot' || isExtra(id)) return before === 'signed-out' || found.includes(id) ? loadModels(id, true) : isExtra(id) ? loadModels(id) : undefined
      const row = await services.checkAccount(id)
      services.rememberState(row)
      if (closed || row.state !== 'connected' && !found.includes(id)) return
      switched(id)
      refresh()
    }))
  }
  const extraEnv = (agent, mode) => extraEnvironment(agent, mode, agent === 'perplexity' && services.perplexityKey())
  async function loadModels(agent, force) {
    if (diagnostic || agent === 'perplexity' && services.accountState(agent) !== 'connected') return
    try {
      const id = profile(agent)
      const result = await models.load(agent, { file: services.files[agent], run: services.run, spawn, windows,
        env: { ...env, ...profileEnv(agent), ...extraEnv(agent, 'read-only'), MISSION_CONTROL_JOB: 'usage', MISSION_CONTROL_HANDOFF: 'off' } }, force)
      if (agent !== 'copilot' && !isExtra(agent) || !result) return
      // Copilot has no command that says whether it is signed in.
      if (result.signedOut) services.rememberState({ agent, active: id, state: 'signed-out' })
      else if (result.models.length) services.rememberState({ agent, active: id, state: 'connected' })
      refresh()
    } catch { /* The last known models stay. */ }
  }
  // Only the installed app can replace itself.
  const updater = installed ? createUpdater({ data, fetch, version: appVersion, changed: refresh }) : null
  const limits = createLimits({ data, home, env, execFile: services.run, windowOpen, askClaude, askGemini,
    profile, profileEnv, github: services.files.github, enabled,
    refresh() { notices.check(limits.state()); refresh() } })
  const git = createGit(execFile, env)
  const copies = createCopies({ data, execFile, env, store, config, git, refresh })
  const workspace = createFiles(env)
  const attachments = createAttachments(data, pickFiles)
  const active = new Map(), queued = new Map(), pending = new Map()
  const slotCount = () => {
    let count = 0
    for (const proc of active.values()) if (!proc.subagent) count++
    return count
  }
  const accountState = id => (accountStateOverride ? accountStateOverride(id) : services.accountState(id))
  const modeKeys = { claude: 'claudeMode', codex: 'codexMode', gemini: 'geminiMode', copilot: 'copilotEdits',
    ...Object.fromEntries(Object.keys(extra).map(id => [id, modeKey(id)])) }
  const allowsEverything = job => !job.readOnly
    && (values.projects[job.project]?.allowEverything === true || values[modeKeys[job.agent]] === 'everything')
  const isReadOnlyJob = job => {
    // Settings may change while a task runs, but its own rights don't.
    const started = active.get(job.id)?.readOnly
    if (started !== undefined) return started
    if (job.readOnly) return true
    if (allowsEverything(job)) return false
    if (job.agent === 'claude') return values.claudeMode === 'plan'
    if (job.agent === 'codex') return values.codexMode === 'read-only'
    if (job.agent === 'gemini') return values.geminiMode === 'plan'
    if (job.agent === 'copilot') return values.copilotEdits === false
    if (isExtra(job.agent)) return values[modeKey(job.agent)] === 'read-only'
    return false
  }
  const extraModes = mode => Object.fromEntries(Object.keys(extra).map(id => [modeKey(id), mode]))
  const effectiveOptions = job => {
    const { folders = [] } = values.projects[job.project] || {}
    const shared = { ...values, folders: folders.filter(folder => fs.statSync(folder, { throwIfNoEntry: false })?.isDirectory()) }
    if (job.readOnly) return { ...shared, claudeMode: 'plan', codexMode: 'read-only', geminiMode: 'plan', copilotEdits: false, ...extraModes('read-only') }
    // Copies the modes too, so nothing below treats the task as read-only.
    return allowsEverything(job) ? { ...shared, everything: true, claudeMode: 'auto', codexMode: 'workspace-write', geminiMode: 'auto', copilotEdits: true, ...extraModes('edits') } : shared
  }
  const broker = createBroker({ data, windows, agents, store, active, models, limits, enabled, accountState, profile, isReadOnlyJob,
    saveUsage: () => values.saveUsage,
    run: (job, reply, ids) => run(job, reply, ids) })
  const { resolveToolPath, mcpConfigFile, mintSubagentToken, revokeSubagentToken, notifyWaiters } = broker
  const known = project => config.projects.has(project) || copies.known(project)
  function available(project) {
    try { return known(project) && fs.lstatSync(project).isDirectory() }
    catch { return false }
  }
  const chooseProject = () => fail('Choose a known project.')
  let ready = false, open = null, wake, closed = false, stopping = false
  const continuation = 'Continue the previous task from where you stopped.'
  for (const job of jobs.values()) {
    if (job.source === 'app' && job.status === 'queued' && job.notBefore) {
      queued.set(job.id, { reply: sessions.has(job.id) ? continuation : null, files: [] })
    }
  }
  store.prune(values.historySize)

  // Claude Code answers /usage itself, without calling a model, so this costs no tokens.
  function askClaude(done, account) {
    const claude = agents.find(a => a.id === 'claude')
    if (!claude?.available || !claude.file) return
    try {
      const child = launch(spawn, claude.file, ['-p', '--output-format', 'json', '--no-session-persistence'], data,
        { ...env, ...profileEnv('claude', account), MISSION_CONTROL_JOB: 'usage' }, windows)
      const timer = setTimeout(() => killTree(spawn, child, env, windows), 30000)
      let out = ''
      child.stdout.on('data', chunk => { out = limit(out + chunk) })
      child.stderr.resume()
      child.stdin.on('error', () => {})
      child.once('error', () => clearTimeout(timer))
      child.once('close', () => {
        clearTimeout(timer)
        try { done(String(JSON.parse(out).result)) } catch { /* Signed out or an older version: usage stays unknown. */ }
      })
      child.stdin.end('/usage')
    } catch { /* Same as above. */ }
  }

  // Updates go out several times a second, so step output stays here until a step is opened.
  function outline(job) {
    const capacity = job.subagents ? broker.capacity(job.id) : undefined
    if (job.status !== 'running') return capacity ? { ...job, capacity } : job
    return { ...job, capacity, messages: job.id === open ? job.messages : undefined,
      steps: job.id === open ? job.steps.map(({ detail, ...step }) => step) : [] }
  }

  function changed({ id }) {
    if (pending.has(id)) return
    pending.set(id, setTimeout(() => {
      pending.delete(id)
      if (jobs.has(id)) update({ type: 'job', job: outline(jobs.get(id)) })
    }, 200))
  }
  function taskChanged(job) {
    changed(job)
    if (job.subagent && job.parentId) changed({ id: job.parentId })
  }

  function persist(job) {
    store.remember(job)
    try { store.save(job) }
    catch (err) { console.error('Could not save job', err.code) }
  }

  function completed(job) {
    notices.deliver(job)
    if (store.prune(values.historySize)) refresh()
  }

  const watcher = createWatcher(home, store, (job, old) => {
    if (!job) return refresh()
    if (job.source === 'handoff' && !enabled(job.agent) && !old) return
    if (job.status === 'running') store.remember(job)
    else persist(job)
    if (ready) {
      changed(job)
      if (job.status !== 'running' && (!old || old.status === 'running')) completed(job)
    }
  })

  function enqueue(job, reply, files) {
    const at = job.notBefore && new Date(job.notBefore).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })
    Object.assign(job, { status: 'queued', now: at ? 'Continues at ' + at : 'Waiting for a free slot', lastActivity: now(),
      ended: null, need: null, canReply: false })
    try { store.save(job) } catch { return fail('Could not save queued job') }
    store.remember(job)
    queued.set(job.id, { reply, files })
    changed(job)
    if (job.notBefore) schedule()
    return { ok: true, id: job.id }
  }

  function schedule() {
    clearTimeout(wake)
    let next = Infinity
    for (const id of queued.keys()) {
      const time = Date.parse(jobs.get(id)?.notBefore)
      if (time > Date.now()) next = Math.min(next, time)
    }
    if (Number.isFinite(next) && !closed) wake = setTimeout(drain, Math.min(2147483647, next - Date.now()))
  }

  function endWaiting(id, error) {
    queued.delete(id)
    const job = store.full(id) || jobs.get(id)
    delete job.notBefore
    if (error) job.result = error
    finish(job, error ? 'failed' : 'stopped', now())
    job.canReply = sessions.has(id)
    persist(job)
    changed(job)
    completed(job)
  }

  function drain() {
    if (closed || stopping) return
    for (const [id, { reply, files }] of queued) {
      if (slotCount() >= values.maxRunning) break
      const at = jobs.get(id)?.notBefore
      if (at && !isContinuationDue(at)) continue
      queued.delete(id)
      const job = store.full(id)
      const result = job ? run(job, reply, files) : fail('Task unavailable')
      if (result.then) result.then(r => { if (!r.ok) endWaiting(id, r.error) })
      else if (!result.ok) endWaiting(id, result.error)
    }
    schedule()
  }

  function resetTime(job) {
    const info = limits.state(() => job.profile)[job.agent]
    const resets = info.windows.filter(w => w.usedPercent >= 100).map(w => w.resetsAt).sort()
    if (resets.length) return resets.at(-1)
    const match = job.result.match(/resets at (\d+):(\d+) (AM|PM)/)
    if (!match) return null
    const date = new Date()
    date.setHours(Number(match[1]) % 12 + (match[3] === 'PM' ? 12 : 0), Number(match[2]), 0, 0)
    if (date <= Date.now()) date.setDate(date.getDate() + 1)
    return date.toISOString()
  }

  function waitForReset(job, automatic) {
    const next = continueAfterReset({ resetsAt: job.need.resetsAt, continuations: automatic ? job.continuations : 0 })
    if (!next.ok) return fail('There is no automatic continuation available.')
    let target = job
    // Copilot tasks from before replies existed have no session, so they start over.
    if (!sessions.has(job.id)) {
      if (job.agent !== 'copilot') return fail('There is no session to resume.')
      target = createJob(randomUUID(), 'app', job.agent, job.project, job.prompt)
      Object.assign(target, { profile: job.profile, model: job.model, effort: job.effort, autoEffort: job.autoEffort, parentId: job.id, retry: true, subagents: !!job.subagents })
      if (job.worktree) {
        target.folder = job.folder
        target.worktree = { ...job.worktree, owner: job.worktree.owner || job.id }
      }
    }
    target.notBefore = next.notBefore
    target.continuations = automatic ? next.continuations : job.continuations || 0
    const result = enqueue(target, target.retry ? null : continuation, [])
    if (result.ok && target !== job) {
      finish(job, 'stopped', now())
      persist(job)
      changed(job)
    }
    if (result.ok && isContinuationDue(next.notBefore)) drain()
    return result
  }

  function limitChoice(input) {
    const job = store.full(input?.id)
    if (job?.source !== 'app' || job.need?.kind !== 'limit') return fail('Choose a task waiting at a limit.')
    if (input.choice === 'wait') return waitForReset(job, false)
    if (!['stop', 'another'].includes(input.choice)) return fail('Choose what to do about this limit.')
    finish(job, 'stopped', now())
    persist(job)
    changed(job)
    if (input.choice === 'another') {
      return { ok: true, project: job.project, prompt: job.prompt + '\n\nSome changes may already be in the folder. Check the folder first.' }
    }
    return { ok: true }
  }

  function permission(job) {
    if (closed) return fail('Tesseract is closing.')
    if (!enabled(job.agent)) return fail('That agent is disabled.')
    if (!config.projects.has(job.project) || !available(job.project)) return chooseProject()
    if (job.worktree && (!copies.valid(job) || !fs.existsSync(job.folder))) return fail('The branch copy is unavailable.')
    if (copies.busy.has(job.project)) return fail('Wait for the branch operation to finish.')
    if (job.agent === 'free') {
      if (!values.projects[job.project]?.allowFreeModels) return fail('Allow free models for this project first.')
      if (!omni.hasKey()) return fail('Save an OmniRoute key first.')
    }
    const agent = agents.find(a => a.id === job.agent)
    if (!agent?.available || !agent.file) return fail('This agent is not installed')
    if (job.agent === 'perplexity' && accountState('perplexity') !== 'connected') return fail('Save a Perplexity API key under Settings > Accounts first.')
  }

  function run(job, reply, ids) {
    const denied = permission(job)
    if (denied) return denied
    job.profile ||= 'default'
    try {
      profileEnv(job.agent, job.profile)
      if (reply && !sessions.has(job.id)) return fail('There is no session to resume.')
      const legacy = reply && job.model === undefined && job.effort === undefined
      if (!legacy && !models.valid(job, !!reply)) return fail('Invalid model or effort')
      const files = attachments.resolve(ids)
      if (job.subagent && reply && broker.full(job.parentId)) return fail('Three subagents of this task are already running. Wait for one to finish.')
      if (!job.subagent && slotCount() >= values.maxRunning) return enqueue(job, reply, files.map(file => file.id))
      if (job.agent === 'free') return runFree(job, reply, ids)
      return startChild(job, reply, files, legacy)
    } catch (err) {
      if (!active.has(job.id)) revokeSubagentToken(job.id)
      return fail(err.code ? 'Could not launch this task.' : err.message)
    }
  }

  async function runFree(job, reply, ids) {
    const proc = { stopping: false }
    active.set(job.id, proc)
    let acquired = false
    try {
      const result = await omni.acquire()
      if (!result.ok) return fail(result.error)
      acquired = true
      if (closed || proc.stopping) return fail('Task cancelled.')
      const denied = permission(job)
      if (denied) return denied
      omni.writeConfig()
      return startChild(job, reply, attachments.resolve(ids), false)
    } catch { return fail('Could not start Free models. Check the server, model and saved key.') }
    finally {
      if (active.get(job.id) === proc) {
        active.delete(job.id)
        if (acquired) omni.release()
        drain()
      }
    }
  }

  const effortsOf = ({ agent, model }) => models.options(agent).find(m => m.id === model)?.efforts || []
  function startChild(job, reply, selected, legacy) {
    const agent = agents.find(a => a.id === job.agent)
    const project = values.projects[job.project]
    const instructions = [values.instructions, project?.instructions].filter(t => t?.trim()).join('\n\n')
    const options = effectiveOptions(job)
    const allowSubagents = !!(job.subagents && !job.subagent && (!job.parentId || job.retry) && job.agent !== 'free')
    let prompt = reply || job.prompt
    if (reply && job.autoEffort) job.effort = autoEffort(effortsOf(job), reply, job.effort)
    let environment = { ...env, ...profileEnv(job.agent, job.profile), ...extraEnv(job.agent, options[modeKey(job.agent)]), MISSION_CONTROL_JOB: job.id, MISSION_CONTROL_HANDOFF: 'off' }
    // Built-in subagents would work out of sight, so they are off with the switch on or off.
    let subagentOpts = { disableBuiltin: true }, server
    if (allowSubagents) {
      const toolPath = resolveToolPath()
      const { token, pipe } = mintSubagentToken(job.id)
      environment.MC_SUBAGENT_PIPE = pipe
      environment.MC_SUBAGENT_TOKEN = token
      subagentOpts = {
        enabled: true, execPath, toolPath,
        mcpConfig: job.agent === 'claude' ? mcpConfigFile(execPath, toolPath) : ''
      }
      server = { name: 'tesseract', command: execPath, args: [toolPath], env: Object.entries({
        ELECTRON_RUN_AS_NODE: '1', MC_SUBAGENT_PIPE: pipe, MC_SUBAGENT_TOKEN: token }).map(([name, value]) => ({ name, value })) }
      if (!reply) {
        prompt = subagentPrompt() + '\n\n' + prompt
      } else {
        const { remaining } = broker.capacity(job.id)
        prompt = (remaining ? 'Subagents are still on: ' + remaining + ' starts left. Check limits before delegating independent work.'
          : 'All subagent starts for this task are used. Continue without starting more.') + '\n\n' + prompt
      }
    }
    // Gemini has no setting for one run that turns these off.
    if (!reply && job.agent === 'gemini') {
      prompt = (allowSubagents ? 'Start other agents only with the three tools named below, never with your built-in tools or in any other way.'
        : 'Work alone: do not start other agents or conversations in any way. If the task asks for that, say it is turned off.')
        + '\n\n' + prompt
    }
    // Each refused command would end Gemini's turn. onlyLooks in gemini.js allows exactly these forms.
    if (job.agent === 'gemini' && options.geminiMode === 'plan') {
      prompt = 'This task is read-only. Read files with your file tool. To list and search files, run only these commands, one at a time, exactly in this form, without pipes or other options:\n'
        + 'ls folder\ngit ls-files -co --exclude-standard folder\ngit grep --untracked -n \'text\' -- folder\n'
        + 'The folder is relative to the project, without spaces or "..", and can be left out. Both git commands accept multiple folders. git grep also takes -i, -l, -w, -F and -E; the text cannot contain quotes, backslashes, | or $. Every other command is refused.\n\n' + prompt
    }
    if (!reply && instructions) prompt = 'Standing instructions from the user:\n' + instructions + '\n\n' + prompt
    if (!reply && job.retry) prompt += '\n\nSome of this may already be done; check the folder first'
    // Text after a slash command would become part of it.
    if (!reply && !job.prompt.startsWith('/')) {
      if (values.saveUsage) prompt += saveContext + (job.subagent ? helperContext : '')
      if (!job.subagent && job.agent !== 'gemini') prompt += askForTitle
      prompt += askForReports
    }
    if (job.agent === 'free') environment = omni.childEnv(environment)
    if (job.worktree) Object.assign(environment, { GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'core.longpaths', GIT_CONFIG_VALUE_0: 'true' })
    const files = attachments.move(selected, reply ? randomUUID() : job.id)
    // A branch copy does not contain the project's own Claude rules, because git leaves that file out.
    const claudeSettings = job.agent === 'claude' && job.worktree && fs.existsSync(localSettings(job.project)) && localSettings(job.project)
    const args = command(job.agent, { ...options, ownCodexHome: !!environment.CODEX_HOME, claudeSettings }, sessions.get(job.id), legacy ? null : job, models, files, subagentOpts)
    prompt += attachedFiles(files)
    const cwd = job.worktree ? job.folder : job.project
    const child = launch(spawn, agent.file, args, cwd, environment, windows)
    attachments.sent(files)
    delete job.notBefore
    const readOnly = isReadOnlyJob(job)
    const proc = { child, readOnly, stopping: false, subagent: !!job.subagent, parentId: job.parentId || null }
    active.set(job.id, proc)
    if (reply) {
      youReplied(job, reply)
    }
    Object.assign(job, { status: 'running', lastActivity: now(), now: 'Starting', need: null,
      result: '', ended: null, canReply: false })
    delete job.stuck
    persist(job)
    taskChanged(job)
    const tokenValue = environment.MC_SUBAGENT_TOKEN
    const secret = job.agent === 'free' ? environment.OMNIROUTE_API_KEY : environment.PERPLEXITY_API_KEY
    const sanitize = (secret || tokenValue) ? (_key, value) => {
      if (typeof value !== 'string') return value
      let next = secret ? value.replaceAll(secret, '[redacted]') : value
      if (tokenValue) next = next.replaceAll(tokenValue, '[redacted]')
      return next
    } : undefined
    function show(need) {
      if (need && sanitize) need = JSON.parse(JSON.stringify(need, sanitize))
      const asked = need && job.need?.id !== need.id
      job.need = need
      job.lastActivity = now()
      changed(job)
      if (asked) notices.deliver(job)
    }
    proc.job = job
    proc.host = job.agent === 'claude' ? createApprovals({
      stdin: child.stdin, readOnly, copyOf: job.worktree ? job.project : '', blocked: id => stream.blocked(id), show
    }) : createTalk({
      agent: job.agent, name: names[job.agent], stdin: child.stdin, cwd, session: sessions.get(job.id), server, readOnly, show,
      canReadInstruction: file => job.subagent && job.prompt.includes(file) && importedInstruction(home, file),
      settings: talkSettings(job.agent, options, legacy ? null : job), everything: !!options.everything,
      rules: () => savedCommands(job.project).filter(rule => rule.agent === job.agent).map(rule => rule.command),
      saveRule: command => saveCommand(job.project, job.agent, command),
      stop: () => killTree(spawn, child, env, windows)
    })
    let warned = false
    const stream = parser(job, () => {
      const stuck = detectStall(job.steps)
      if (stuck) {
        job.stuck = stuck
        if (!warned && !job.need) {
          warned = true
          notices.deliver(job)
        }
      } else if (job.stuck) delete job.stuck
      changed(job)
    }, id => {
      if (sessions.get(job.id) === id) return
      sessions.set(job.id, id)
      const duplicate = 'terminal-' + id
      if (jobs.get(duplicate)?.source === 'terminal') {
        store.remove(duplicate)
        refresh()
      }
      persist(job)
    }, { sanitize, host: proc.host, limits: info => limits.claude(info, job.profile), model: id => models.reported(job, id) })
    const decoder = new StringDecoder('utf8')
    let stderr = ''
    function finish(code, error) {
      if (active.get(job.id) !== proc) return
      active.delete(job.id)
      proc.host.close()
      revokeSubagentToken(job.id)
      if (job.agent === 'free') omni.release()
      const reason = error || stderr + decoder.end()
      stream.end(job.agent === 'claude' ? code : proc.host.over ? 0 : code || 1, sanitize ? sanitize('', reason) : reason, proc.stopping)
      delete job.stuck
      if (tokenValue) {
        job.result = job.result.replaceAll(tokenValue, '[redacted]')
        job.now = job.now.replaceAll(tokenValue, '[redacted]')
        for (const message of job.messages || []) message.text = message.text.replaceAll(tokenValue, '[redacted]')
        for (const step of job.steps) {
          step.text = step.text.replaceAll(tokenValue, '[redacted]')
          if (step.detail) step.detail = step.detail.replaceAll(tokenValue, '[redacted]')
        }
      }
      job.canReply = sessions.has(job.id)
      if (!job.subagent && ['stopped', 'failed'].includes(job.status)) stopChildren(job.id)
      if (job.status === 'failed' && stream.usageError) {
        if (!job.subagent) {
          job.status = 'needs-you'
          job.need = { kind: 'limit', text: job.result, resetsAt: resetTime(job) }
          if (values.onLimit === 'stop') {
            job.status = 'stopped'
            job.need = null
          } else if (values.onLimit === 'wait' && waitForReset(job, true).ok) {
            drain()
            return
          }
        }
      }
      persist(job)
      taskChanged(job)
      if (reports.read(job, { version: appVersion, readOnly })) refresh()
      notifyWaiters(job.id)
      completed(job)
      drain()
    }
    child.stdout.on('data', chunk => stream.write(chunk))
    child.stderr.on('data', chunk => { stderr = limit(stderr + decoder.write(chunk)) })
    child.once('error', err => finish(1, err.message))
    child.once('close', code => finish(code))
    child.stdin.on('error', err => { stderr = err.message })
    proc.host.start(prompt, files)
    return { ok: true, id: job.id }
  }

  const attachedFiles = files => files.length ? '\n\nAttached files:\n' + files.map(file => file.name + ': ' + file.path).join('\n') : ''
  function youReplied(job, text) {
    const at = now()
    appendMessage(job, 'user', text, at)
    addStep(job, { at, kind: 'say', text: 'You replied', detail: limit(text), ok: true })
  }

  // Adds a message to a task that is still working.
  function sayTo(proc, text, ids) {
    let files
    try { files = attachments.move(attachments.resolve(ids), randomUUID()) }
    catch (err) { return fail(err.code ? 'Could not send the attachments.' : err.message) }
    return new Promise(resolve => proc.host.say(text + attachedFiles(files), files, result => {
      if (result.ok) {
        attachments.sent(files)
        youReplied(proc.job, text)
        changed(proc.job)
      }
      resolve(result)
    }))
  }

  // Commands the user always allows for the agents that cannot remember this for one project themselves.
  const savedCommands = project => values.projects[project]?.allowedCommands || []
  function saveCommand(project, agent, command) {
    const others = savedCommands(project).filter(rule => rule.agent !== agent || rule.command !== command)
    if (others.length >= 200) return fail('Allowed for this task only. This project already has 200 saved commands.')
    try {
      config.save({ projects: { [project]: { allowedCommands: [...others, { agent, command }] } } })
      refresh()
      return { ok: true }
    } catch { return fail('Allowed for this task, but the rule could not be saved.') }
  }

  function childIdsOf(parentId) {
    const ids = new Set()
    for (const [id, proc] of active) if (proc.parentId === parentId && proc.subagent && id !== parentId) ids.add(id)
    for (const id of queued.keys()) {
      const job = jobs.get(id)
      if (job?.parentId === parentId && job.subagent && id !== parentId) ids.add(id)
    }
    return [...ids]
  }

  function stopChildren(parentId, seen = new Set()) {
    seen.add(parentId)
    const ids = childIdsOf(parentId).filter(cid => !seen.has(cid))
    return Promise.all(ids.map(cid => stopTree(cid, seen)))
  }

  function stop(id) {
    return stopTree(id, new Set())
  }

  async function stopTree(id, seen) {
    if (seen.has(id)) return { ok: true }
    seen.add(id)
    revokeSubagentToken(id)
    const childrenStop = stopChildren(id, seen)
    if (queued.has(id)) {
      endWaiting(id)
      notifyWaiters(id)
      await childrenStop
      return { ok: true }
    }
    const proc = active.get(id)
    if (proc && !proc.child) {
      proc.stopping = true
      await childrenStop
      return { ok: true }
    }
    const pid = proc?.child.pid
    if (!Number.isSafeInteger(pid) || pid <= 0 || proc.child.exitCode != null) {
      await childrenStop
      return { ok: false }
    }
    if (proc.kill) return proc.kill
    proc.stopping = true
    try {
      if (!windows) {
        const ok = proc.child.kill()
        await childrenStop
        return { ok }
      }
      proc.kill = new Promise(resolve => {
        const killer = spawn(path.join(env.SystemRoot || 'C:\\Windows', 'System32', 'taskkill.exe'),
          ['/PID', String(pid), '/T', '/F'], { windowsHide: true, env: cleanEnv(env), stdio: 'ignore' })
        killer.once('error', () => resolve({ ok: false }))
        killer.once('close', code => resolve({ ok: code === 0 }))
      })
      const [result] = await Promise.all([proc.kill, childrenStop])
      if (result.ok) return result
    } catch { /* Allow a retry if Windows refused to end the tree. */ }
    proc.stopping = false
    proc.kill = null
    return { ok: false }
  }

  function start(input) {
    if (!config.projects.has(input?.project)) return chooseProject()
    if (!message(input.prompt)) return fail('Enter a task')
    if (input.subagents !== undefined && typeof input.subagents !== 'boolean') return fail('Invalid subagents setting.')
    const project = values.projects[input.project]
    const choice = input.agent === undefined && input.model === undefined
      ? project?.defaultChoice || values.modelByProject[input.project] || values.defaultChoice : input
    if (!choice?.model || !models.valid(choice)) return fail('Choose a valid model and effort.')
    if (!models.shown(choice)) return fail('Turn this model on in Settings > Agents first.')
    if (input.subagents === true && choice.agent === 'free') return fail('Free models cannot use subagents.')
    const job = createJob(randomUUID(), 'app', choice.agent, input.project, input.prompt)
    const effort = choice.effort || autoEffort(effortsOf(choice), input.prompt)
    Object.assign(job, { model: choice.model, effort, autoEffort: !choice.effort, profile: profile(choice.agent),
      subagents: input.subagents === true })
    const denied = permission(job)
    if (denied) return denied
    try { attachments.resolve(input.files) } catch { return fail('Check the attachments and try again.') }
    function remember(result) {
      if (result.ok) {
        try {
          const patch = { modelByProject: { [job.project]: choice } }
          if (typeof input.subagents === 'boolean' && job.agent !== 'free') {
            patch.subagentsByProject = { [job.project]: input.subagents }
          }
          config.save(patch)
        }
        catch (err) { console.error('Could not save model choice', err.code) }
      } else if (job.worktree) {
        job.result = result.error
        finish(job, 'failed', now())
        persist(job)
        changed(job)
      }
      return result
    }
    function begin() {
      const result = run(job, null, input.files)
      return result.then ? result.then(remember) : remember(result)
    }
    if (!(project?.branchPerTask ?? values.branchPerTask) || !fs.existsSync(path.join(job.project, '.git'))) return begin()
    return copies.create(job, input.confirmed === true).then(copy => {
      if (!copy.ok) return copy
      job.worktree = copy
      job.folder = copy.folder
      return begin()
    })
  }

  function saveSettings(partial) {
    const previous = values.openAtLogin
    const result = config.save(partial)
    if (previous !== values.openAtLogin && packaged) loginItem?.(values.openAtLogin)
    store.prune(values.historySize)
    notices.flush()
    notices.check(limits.state())
    drain()
    refresh()
    return result
  }

  async function exportSettings(options) {
    if (!options || typeof options !== 'object' || Array.isArray(options)
      || (options.includeProjects !== undefined && typeof options.includeProjects !== 'boolean')) {
      return fail('Choose whether to include projects.')
    }
    try {
      const json = JSON.stringify(config.export(options.includeProjects === true), null, 2)
      return await saveExport(json) ? { ok: true } : fail('Export cancelled.')
    } catch { return fail('Could not export settings.') }
  }

  async function importSettings() {
    try {
      const json = await readImport()
      if (!json) return fail('Import cancelled.')
      const input = JSON.parse(json.replace(/^\uFEFF/, ''))
      if (!input || typeof input !== 'object' || Array.isArray(input)) return fail('Choose a settings JSON file.')
      // Which models exist depends on the accounts on this computer.
      delete input.models
      // Keeping fewer tasks deletes the others at once, which an import must not do.
      if (input.historySize < values.historySize) delete input.historySize
      // A file from someone else must not widen what agents may do.
      for (const key of Object.values(modeKeys)) if (input[key] === 'everything') delete input[key]
      for (const entry of Object.values(input.projects || {})) {
        delete entry?.allowEverything
        delete entry?.folders
        delete entry?.allowedCommands
      }
      return { ok: true, settings: saveSettings(input) }
    } catch { return fail('Could not import settings. Choose a valid settings JSON file.') }
  }

  const describe = ({ id, name }) => ({ id, name })
  const api = {
    ...services.api, start, saveSettings, limitChoice, exportSettings, importSettings, worktree: copies.worktree,
    projectSettings(input) {
      if (!config.projects.has(input?.project)) return chooseProject()
      if (!input.values || typeof input.values !== 'object' || Array.isArray(input.values)) return fail('Choose project settings.')
      return { ok: true, settings: saveSettings({ projects: { [input.project]: input.values } }) }
    },
    clearHistory() {
      try { return store.clearHistory() }
      catch { return fail('Could not clear all finished tasks. Check the history folder.') }
      finally { refresh() }
    },
    removeReport: reports.remove,
    searchJobs: store.searchJobs,
    state() {
      return {
        projects: config.list(), jobs: [...jobs.values()].sort((a, b) => b.lastActivity.localeCompare(a.lastActivity)).map(outline),
        settings: structuredClone(values), usage: { ...usage(jobs.values()), limits: limits.state() },
        appUpdate: updater?.state() || { ready: false, text: 'Updates work in the installed app.' },
        reports: reports.list(), shells: detected.shells.map(describe), editors: detected.editors.map(describe), packaged,
        agents: agents.map(({ id, name, available, note }) => ({
          id, name, ...(id === 'free' && available && !omni.hasKey()
            ? { available: false, note: 'Not set up yet' } : { available, note }), enabled: enabled(id), models: models.list(id),
          signedOut: accountState(id) === 'signed-out', connected: accountState(id) === 'connected',
          options: models.options(id).map(({ id, name, on, older, paid, free }) => ({ id, name, on, older, paid, ...(free && { free }) }))
        }))
      }
    },
    job(id) {
      open = id
      const job = store.full(id)
      return job?.subagents ? { ...job, capacity: broker.capacity(id) } : job
    },
    reply(input) {
      const job = jobs.get(input?.id)
      const proc = active.get(input?.id)
      if (proc?.host && !proc.stopping) {
        if (!message(input.text)) return fail('Enter a reply')
        if (proc.job.need) return fail('Answer the permission request first.')
        // The user may have changed what is allowed since the task started.
        return permission(proc.job) || sayTo(proc, input.text, input.files)
      }
      if (!job?.canReply || job.source !== 'app' || !sessions.has(job.id) || active.has(job.id)
        || !known(job.project)) return fail('This job cannot accept replies')
      if (!message(input.text)) return fail('Enter a reply')
      const full = store.full(job.id)
      return full ? run(full, input.text, input.files) : fail('Could not load job')
    },
    stop,
    answerPermission(input) {
      return active.get(input?.id)?.host?.answer(input.request, input.choice) || fail('This request was already answered.')
    },
    // Everything that no longer asks in one project, Claude's own rules included.
    rules(project) {
      if (!config.projects.has(project)) return chooseProject()
      return { ok: true, rules: [...listRules(project).map(rule => ({ agent: 'claude', rule })),
        ...savedCommands(project).map(({ agent, command }) => ({ agent, rule: command }))] }
    },
    removeRule(input) {
      const { project, agent, rule } = input || {}
      if (!config.projects.has(project)) return chooseProject()
      if (typeof rule !== 'string') return fail('Choose a rule.')
      try {
        if (agent === 'claude') return removeRule(project, rule) ? { ok: true } : fail('This rule was already removed.')
        saveSettings({ projects: { [project]: { allowedCommands: savedCommands(project).filter(r => r.agent !== agent || r.command !== rule) } } })
        return { ok: true }
      } catch { return fail('Could not remove the rule.') }
    },
    remove(id) {
      if (!jobs.has(id) || jobs.get(id).status === 'running' || queued.has(id) || active.has(id)) return { ok: false }
      store.remove(id, true)
      refresh()
      return { ok: true }
    },
    changes(project) {
      return known(project) ? git.changes(project) : { isGit: false, branch: '', files: [] }
    },
    diff(project, file) { return known(project) ? git.diff(project, file) : { text: '' } },
    termOpen(input) {
      if (!available(input?.project)) return chooseProject()
      return desktop.termOpen(input, values)
    },
    termInput(input) { return desktop.terminals().termInput(input) },
    termResize(input) { return desktop.terminals().termResize(input) },
    termClose(id) { return desktop.terminals().termClose(id) },
    terminals() { return desktop.terminals().terminals() },
    files(project) { return available(project) ? workspace.files(project) : chooseProject() },
    readFile(project, file) { return available(project) ? workspace.readFile(project, file) : chooseProject() },
    writeFile(input) { return available(input?.project) ? workspace.writeFile(input) : chooseProject() },
    search(input) { return available(input?.project) ? workspace.search(input) : chooseProject() },
    attach: attachments.attach,
    pickFiles: attachments.pick,
    gitState(project) { return available(project) ? git.gitState(project) : chooseProject() },
    commit(input) { return available(input?.project) ? git.commit(input) : chooseProject() },
    push(project) { return available(project) ? git.push(project) : chooseProject() },
    newBranch(input) { return available(input?.project) ? git.newBranch(input) : chooseProject() },
    closeNow() { return closeNow?.() || fail('The window cannot be closed.') },
    async newProject(name) {
      const root = config.values.projectsFolder
      const project = projectPath(root, name)
      if (!project) return fail('Choose a valid Windows folder name')
      try {
        fs.mkdirSync(root, { recursive: true })
        fs.mkdirSync(project)
      } catch (err) {
        return fail(err.code === 'EEXIST' ? 'That name already exists' : 'Could not create the project folder')
      }
      try { await git.init(project) }
      catch { return fail('Created the folder but could not initialize Git') }
      config.projects.add(project)
      try { config.persist() }
      catch { return fail('Created the project but could not save it to the project list') }
      refresh()
      return { ok: true, path: project }
    },
    async refreshModels() {
      services.findMissing()
      await services.api.accounts()
      await Promise.all(['claude', 'gemini', 'copilot', ...Object.keys(extra)].map(agent => loadModels(agent, true)))
      return { ok: true }
    },
    async pickFolder() {
      const folder = await pickFolder()
      return folder ? { ok: true, path: folder } : { ok: false }
    },
    async addProject() {
      const folder = await pickFolder()
      if (!folder || !path.isAbsolute(folder) || !fs.statSync(folder, { throwIfNoEntry: false })?.isDirectory()) {
        return { ok: false }
      }
      const project = path.resolve(folder)
      config.projects.add(project)
      config.persist()
      refresh()
      return { ok: true, path: project }
    },
    // Checking tools and Tesseract itself is one button.
    async versions() {
      const [tools] = await Promise.all([services.api.versions(), updater?.check()])
      return tools
    },
    restartToUpdate() {
      if (active.size + desktop.working()) return fail('Tasks are still running. The update installs when you quit.')
      if (!updater?.installer()) return fail('The update is not ready. Check for updates in Settings.')
      restart()
      return { ok: true }
    },
    removeProject(project) {
      if (!config.projects.delete(project)) return { ok: false }
      delete values.projects[project]
      delete values.modelByProject[project]
      delete values.subagentsByProject[project]
      config.persist()
      refresh()
      return { ok: true }
    },
    openIn(project, target) {
      return available(project) ? desktop.openIn(project, target) : chooseProject()
    }
  }

  return {
    api, watcher, settings: values, recheck: () => recheck().catch(() => {}),
    async start() {
      attachments.clean()
      models.start()
      updater?.start()
      const gemini = loadModels('gemini')
      if (!diagnostic) {
        loadModels('claude')
        loadModels('copilot')
        for (const id of Object.keys(extra)) loadModels(id)
        services.api.accounts().then(refresh, () => {})
      }
      notices.check(limits.state())
      await Promise.all([watcher.start(), limits.start(), gemini])
      store.prune(values.historySize)
      ready = true
      drain()
    },
    running: () => active.size + desktop.working(),
    async stopAll() {
      // A freed slot must not start the next task.
      stopping = true
      for (const id of queued.keys()) if (!jobs.get(id).notBefore) endWaiting(id)
      const ok = (await Promise.all([...active.keys()].map(stop))).every(r => r.ok)
      stopping = false
      if (!ok) drain()
      return ok
    },
    updateFile: () => updater?.installer(),
    close() {
      closed = true
      updater?.close()
      clearTimeout(wake)
      broker.close()
      notices.close()
      desktop.close()
      omni.close()
      models.close()
      limits.close()
      watcher.close()
      for (const timer of pending.values()) clearTimeout(timer)
    }
  }
}

module.exports = { createEngine }
