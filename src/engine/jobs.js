'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { randomUUID } = require('node:crypto')
const { StringDecoder } = require('node:string_decoder')
const { discover, command, launch, cleanEnv } = require('./agents')
const { parser, createJob, now, limit, finish, addStep } = require('./parse')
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
const { createServices } = require('./services')
const { createCopies } = require('./copies')
const { continueAfterReset, isContinuationDue } = require('./rules')

const fail = error => ({ ok: false, error })
const message = text => typeof text === 'string' && !!text.trim() && !text.includes('\0')

function createEngine({ data, home, spawn, execFile, env = process.env, windows = process.platform === 'win32',
  agents = discover(env, windows), update = () => {}, notify = () => {}, pickFolder, openFolder,
  windowOpen = () => true, pickFiles, closeNow, pty, safeStorage, fetch = globalThis.fetch, isLocalOnly,
  openDashboard, appVersion = '', packaged = false, loginItem, saveExport, readImport, diagnostic = false }) {
  const privateEnv = /TOKEN|PASSWORD|SECRET|API_?KEY|^(?:CODEX_HOME|CLAUDE_CONFIG_DIR|COPILOT_HOME)$/i
  const gitOverrides = /^GIT_(?:DIR|WORK_TREE|COMMON_DIR|INDEX_FILE|OBJECT_DIRECTORY|CONFIG_COUNT|CONFIG_PARAMETERS)$/i
  const allow = key => !privateEnv.test(key) && !gitOverrides.test(key)
  // The user's own terminal and editor keep their variables. Agents get the filtered set.
  const userEnv = env
  env = cleanEnv(Object.fromEntries(Object.keys(env).filter(allow).map(key => [key, env[key]])))
  const store = createStore(data)
  const { jobs, sessions } = store
  const refresh = () => update({ type: 'state' })
  const models = createModels(home, jobs, refresh)
  const detected = detect(env, windows)
  const desktop = createDesktop({ data, env, userEnv, windows, update, spawn, pty, openFolder, detected })
  const config = settings(data, home, models, detected)
  const { values } = config
  const notices = createNotifications(data, values, jobs, notify)
  const enabled = id => values.enabledAgents.includes(id)
  const services = createServices({ data, home, agents, env, windows, spawn, execFile, desktop, safeStorage,
    fetch, isLocalOnly, openDashboard, appVersion, jobs, models, refresh, switched: agent => limits.switched(agent),
    credits: id => limits.state(() => id).copilot.windows.length > 0 })
  const { profile, profileEnv, omni, askGemini } = services
  const limits = createLimits({ data, home, env, execFile: services.run, windowOpen, askClaude, askGemini,
    profile, profileEnv, github: services.files.github, enabled,
    refresh() { notices.check(limits.state()); refresh() } })
  const git = createGit(execFile, env)
  const copies = createCopies({ data, execFile, env, store, config, git, refresh })
  const workspace = createFiles(env)
  const attachments = createAttachments(data, pickFiles)
  const active = new Map(), queued = new Map(), pending = new Map()
  const known = project => config.projects.has(project) || copies.known(project)
  function available(project) {
    try { return known(project) && fs.lstatSync(project).isDirectory() }
    catch { return false }
  }
  const chooseProject = () => fail('Choose a known project.')
  let ready = false, open = null, wake, closed = false
  const continuation = 'Continue the previous task from where you stopped.'
  for (const job of jobs.values()) {
    if (job.source === 'app' && job.status === 'queued' && job.notBefore) {
      queued.set(job.id, { reply: job.agent === 'copilot' ? null : continuation, files: [] })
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
      const timer = setTimeout(() => child.kill(), 30000)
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
  const outline = job => job.status !== 'running' ? job : {
    ...job, steps: job.id === open ? job.steps.map(({ detail, ...step }) => step) : []
  }

  function changed({ id }) {
    if (pending.has(id)) return
    pending.set(id, setTimeout(() => {
      pending.delete(id)
      if (jobs.has(id)) update({ type: 'job', job: outline(jobs.get(id)) })
    }, 200))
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
    if (closed) return
    for (const [id, { reply, files }] of queued) {
      if (active.size >= values.maxRunning) break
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
    if (job.agent !== 'copilot' && !sessions.has(job.id)) return fail('There is no session to resume.')
    let target = job
    if (job.agent === 'copilot') {
      target = createJob(randomUUID(), 'app', job.agent, job.project, job.prompt)
      Object.assign(target, { profile: job.profile, model: job.model, effort: job.effort, parentId: job.id, retry: true })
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
  }

  function run(job, reply, ids) {
    const denied = permission(job)
    if (denied) return denied
    job.profile ||= 'default'
    try {
      profileEnv(job.agent, job.profile)
      if (reply && !sessions.has(job.id)) return fail('There is no session to resume.')
      const legacy = reply && job.model === undefined && job.effort === undefined
      if (!legacy && !models.valid(job) && !(job.agent === 'free' && reply)) return fail('Invalid model or effort')
      const files = attachments.resolve(ids)
      if (active.size >= values.maxRunning) return enqueue(job, reply, files.map(file => file.id))
      if (job.agent === 'free') return runFree(job, reply, ids)
      return startChild(job, reply, files, legacy)
    } catch (err) { return fail(err.code ? 'Could not launch this task.' : err.message) }
  }

  async function runFree(job, reply, ids) {
    const proc = { stopping: false }
    active.set(job.id, proc)
    let acquired = false
    try {
      const result = await omni.acquire()
      if (!result.ok) return fail(result.error)
      acquired = true
      if (!models.valid(job)) {
        const list = await omni.models()
        if (!list.ok) return fail('Could not check the free model.')
        models.setFree(list.models)
      }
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

  function startChild(job, reply, selected, legacy) {
    const agent = agents.find(a => a.id === job.agent)
    const project = values.projects[job.project]
    const instructions = [values.instructions, project?.instructions].filter(t => t?.trim()).join('\n\n')
    let prompt = reply || job.prompt
    if (!reply && instructions) prompt = 'Standing instructions from the user:\n' + instructions + '\n\n' + prompt
    if (!reply && job.retry) prompt += '\n\nSome of this may already be done; check the folder first'
    let environment = { ...env, ...profileEnv(job.agent, job.profile), MISSION_CONTROL_JOB: job.id }
    if (job.agent === 'claude') {
      const { enabled: handoffs, first } = values.handoffs
      environment.MISSION_CONTROL_HANDOFF = handoffs && enabled(first) ? first : 'off'
    }
    if (job.agent === 'free') environment = omni.childEnv(environment)
    if (job.worktree) Object.assign(environment, { GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'core.longpaths', GIT_CONFIG_VALUE_0: 'true' })
    const files = attachments.move(selected, reply ? randomUUID() : job.id)
    const args = command(job.agent, values, sessions.get(job.id), legacy ? null : job, models, files)
    if (files.length) prompt += '\n\nAttached files:\n' + files.map(file => file.name + ': ' + file.path).join('\n')
    const child = launch(spawn, agent.file, args, job.worktree ? job.folder : job.project, environment, windows)
    delete job.notBefore
    const proc = { child, stopping: false }
    active.set(job.id, proc)
    if (reply) {
      addStep(job, { at: now(), kind: 'say', text: 'You replied', detail: limit(reply), ok: true })
    }
    Object.assign(job, { status: 'running', lastActivity: now(), now: 'Starting', need: null,
      result: '', ended: null, canReply: false })
    persist(job)
    changed(job)
    const sanitize = job.agent === 'free' ? (_key, value) => typeof value === 'string'
      ? value.replaceAll(environment.OMNIROUTE_API_KEY, '[redacted]') : value : undefined
    const stream = parser(job, () => changed(job), id => {
      if (sessions.get(job.id) === id) return
      sessions.set(job.id, id)
      const duplicate = 'terminal-' + id
      if (jobs.get(duplicate)?.source === 'terminal') {
        store.remove(duplicate)
        refresh()
      }
      persist(job)
    }, { sanitize, limits: info => limits.claude(info, job.profile), model: id => models.reported(job, id) })
    const decoder = new StringDecoder('utf8')
    let stderr = ''
    function finish(code, error) {
      if (active.get(job.id) !== proc) return
      active.delete(job.id)
      if (job.agent === 'free') omni.release()
      const reason = error || stderr + decoder.end()
      stream.end(code, sanitize ? sanitize('', reason) : reason, proc.stopping)
      job.canReply = sessions.has(job.id)
      if (job.status === 'failed' && stream.usageError) {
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
      persist(job)
      changed(job)
      completed(job)
      drain()
    }
    child.stdout.on('data', chunk => stream.write(chunk))
    child.stderr.on('data', chunk => { stderr = limit(stderr + decoder.write(chunk)) })
    child.once('error', err => finish(1, err.message))
    child.once('close', code => finish(code))
    child.stdin.on('error', err => { stderr = err.message })
    child.stdin.end(prompt, 'utf8')
    return { ok: true, id: job.id }
  }

  async function stop(id) {
    if (queued.has(id)) {
      endWaiting(id)
      return { ok: true }
    }
    const proc = active.get(id)
    if (proc && !proc.child) {
      proc.stopping = true
      return { ok: true }
    }
    const pid = proc?.child.pid
    if (!Number.isSafeInteger(pid) || pid <= 0 || proc.child.exitCode != null) return { ok: false }
    if (proc.kill) return proc.kill
    proc.stopping = true
    try {
      if (!windows) return { ok: proc.child.kill() }
      proc.kill = new Promise(resolve => {
        const killer = spawn(path.join(env.SystemRoot || 'C:\\Windows', 'System32', 'taskkill.exe'),
          ['/PID', String(pid), '/T', '/F'], { windowsHide: true, env: cleanEnv(env), stdio: 'ignore' })
        killer.once('error', () => resolve({ ok: false }))
        killer.once('close', code => resolve({ ok: code === 0 }))
      })
      const result = await proc.kill
      if (result.ok) return result
    } catch { /* Allow a retry if Windows refused to end the tree. */ }
    proc.stopping = false
    proc.kill = null
    return { ok: false }
  }

  function start(input) {
    if (!config.projects.has(input?.project)) return chooseProject()
    if (!message(input.prompt)) return fail('Enter a task')
    const project = values.projects[input.project]
    const choice = input.agent === undefined && input.model === undefined
      ? project?.defaultChoice || values.modelByProject[input.project] || values.defaultChoice : input
    if (!choice?.model || !models.valid(choice)) return fail('Choose a valid model and effort.')
    const job = createJob(randomUUID(), 'app', choice.agent, input.project, input.prompt)
    Object.assign(job, { model: choice.model, effort: choice.effort ?? '', profile: profile(choice.agent) })
    const denied = permission(job)
    if (denied) return denied
    try { attachments.resolve(input.files) } catch { return fail('Check the attachments and try again.') }
    function remember(result) {
      if (result.ok) {
        try { config.save({ modelByProject: { [job.project]: job } }) }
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
    searchJobs: store.searchJobs,
    state() {
      return {
        projects: config.list(), jobs: [...jobs.values()].sort((a, b) => b.lastActivity.localeCompare(a.lastActivity)).map(outline),
        settings: structuredClone(values), usage: { ...usage(jobs.values()), limits: limits.state() },
        shells: detected.shells.map(describe), editors: detected.editors.map(describe), packaged,
        agents: agents.map(({ id, name, available, note }) => ({
          id, name, available, note, enabled: enabled(id), models: structuredClone(models.list(id))
        }))
      }
    },
    job(id) {
      open = id
      return store.full(id)
    },
    reply(input) {
      const job = jobs.get(input?.id)
      if (!job?.canReply || job.source !== 'app' || !sessions.has(job.id) || active.has(job.id)
        || !known(job.project)) return fail('This job cannot accept replies')
      if (!message(input.text)) return fail('Enter a reply')
      const full = store.full(job.id)
      return full ? run(full, input.text, input.files) : fail('Could not load job')
    },
    stop,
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
    removeProject(project) {
      if (!config.projects.delete(project)) return { ok: false }
      delete values.projects[project]
      delete values.modelByProject[project]
      config.persist()
      refresh()
      return { ok: true }
    },
    openIn(project, target) {
      return available(project) ? desktop.openIn(project, target) : chooseProject()
    }
  }

  return {
    api, watcher, settings: values,
    async start() {
      attachments.clean()
      models.start()
      const gemini = diagnostic ? null : models.loadGemini(services.files.gemini, services.run, env)
      notices.check(limits.state())
      await Promise.all([watcher.start(), limits.start(), gemini])
      store.prune(values.historySize)
      ready = true
      drain()
    },
    running: () => active.size,
    async stopAll() {
      for (const id of queued.keys()) if (!jobs.get(id).notBefore) endWaiting(id)
      return (await Promise.all([...active.keys()].map(stop))).every(r => r.ok)
    },
    close() {
      closed = true
      clearTimeout(wake)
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
