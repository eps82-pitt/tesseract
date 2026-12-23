'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { extra, isExtra, modeKey, args: extraArgs, talkOptions } = require('./extra')

// This order is used everywhere agents are listed.
const names = { claude: 'Claude', codex: 'Codex', gemini: 'Gemini', copilot: 'Copilot',
  ...Object.fromEntries(Object.entries(extra).map(([id, { name }]) => [id, name])), free: 'Free models' }
const modes = ['auto', 'acceptEdits', 'plan']
const validId = id => typeof id === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}$/.test(id)

const wingetIds = { claude: 'Anthropic.ClaudeCode', codex: 'OpenAI.Codex', agy: 'Google.AntigravityCLI', copilot: 'GitHub.Copilot',
  ...Object.fromEntries(Object.values(extra).map(({ cli, winget }) => [cli, winget])) }
const cliName = id => id === 'gemini' ? 'agy' : id === 'free' ? 'codex' : extra[id]?.cli || id

function findCli(name, env, windows) {
  const dirs = (env.PATH || env.Path || '').split(windows ? ';' : ':')
  const files = windows ? [name + '.exe', name + '.cmd'] : [name]
  const candidates = []
  if (windows && env.APPDATA && name !== 'agy') candidates.push(path.join(env.APPDATA, 'npm', name + '.cmd'))
  for (const dir of dirs) {
    const folder = dir.replace(/^"|"$/g, '')
    if (path.isAbsolute(folder)) for (const file of files) candidates.push(path.join(folder, file))
  }
  // A tool installed while Tesseract runs is not on its PATH yet.
  if (windows && name === 'claude' && env.USERPROFILE) candidates.push(path.join(env.USERPROFILE, '.local', 'bin', 'claude.exe'))
  if (windows && Object.hasOwn(wingetIds, name) && env.LOCALAPPDATA) {
    const root = path.join(env.LOCALAPPDATA, 'Microsoft', 'WinGet')
    candidates.push(path.join(root, 'Links', name + '.exe'))
    const packages = path.join(root, 'Packages')
    const main = new RegExp('^' + name + '(-(x86_64|aarch64)-pc-windows-msvc)?\\.exe$', 'i')
    try {
      for (const dir of fs.readdirSync(packages)) {
        if (!dir.toLowerCase().startsWith(wingetIds[name].toLowerCase() + '_')) continue
        candidates.push(...fs.readdirSync(path.join(packages, dir)).filter(file => main.test(file)).map(file => path.join(packages, dir, file)))
      }
    } catch { /* WinGet may not be installed. */ }
  }
  return candidates.find(file => {
    try {
      fs.accessSync(file, fs.constants.X_OK)
      return fs.statSync(file).isFile()
    } catch { return false }
  })
}

function discover(env, windows) {
  return Object.keys(names).map(id => {
    const file = findCli(cliName(id), env, windows)
    const note = id === 'gemini' && !file ? 'Not set up yet' : file ? '' : 'Not installed'
    return { id, name: names[id], available: !!file, note, file }
  })
}

function cleanEnv(env) {
  return Object.fromEntries(Object.entries(env).filter(([key]) => !/^(CLAUDECODE|CLAUDE_CODE_)/i.test(key)))
}

function tomlPath(value) {
  const normalized = String(value).replace(/\\/g, '/')
  if (/["\r\n\0]|'''/.test(normalized)) throw Error('Invalid path for subagent tool configuration')
  return "'''" + normalized + "'''"
}

const claudeSubagentTools = 'mcp__tesseract__list_subagents,mcp__tesseract__start_subagent,mcp__tesseract__wait_for_subagents'
// Tests run often and only use the project's own code, so they do not ask each time.
// Some setups rewrite commands to start with rtk, which condenses their output.
const claudeTestTools = ['node --test', 'npm test', 'npm run test', 'pnpm test', 'yarn test', 'pytest', 'python -m pytest',
  'cargo test', 'go test', 'dotnet test']
  .flatMap(test => [test, 'rtk ' + test]).flatMap(test => ['Bash(' + test + ':*)', 'PowerShell(' + test + ':*)']).join(',')

function command(agent, mode, session, choice, models, files = [], subagent = null) {
  if (session != null && !validId(session)) throw Error('Invalid session ID')
  if (choice && (choice.agent !== agent || !models.valid(choice, !!session))) throw Error('Invalid model or effort')
  if (subagent?.enabled && agent === 'free') throw Error('Free models cannot use subagents')
  // Except for Claude, the session, model and message follow over stdin, see talk.js.
  const options = typeof mode === 'object' && mode ? mode : { claudeMode: mode }
  const { everything = false, folders = [] } = options
  const { model, effort } = choice || {}
  const attached = files.length ? [path.dirname(files[0].path)] : []
  const directory = [...attached, ...folders].flatMap(folder => ['--add-dir', folder])
  switch (agent) {
    case 'claude': {
      if (!modes.includes(options.claudeMode)) throw Error('Invalid Claude permission mode')
      const allowed = [subagent?.enabled && claudeSubagentTools, options.claudeMode !== 'plan' && !everything && claudeTestTools].filter(Boolean)
      const extra = [...(subagent?.enabled ? ['--mcp-config', subagent.mcpConfig] : []),
        ...(allowed.length ? ['--allowedTools', allowed.join(',')] : []),
        ...(subagent?.enabled || subagent?.disableBuiltin ? ['--disallowedTools', 'Agent,Task,AskUserQuestion'] : [])]
      // Permission requests arrive as rows on stdout and are answered on stdin, see approvals.js.
      return ['-p', '--output-format', 'stream-json', '--input-format', 'stream-json', '--permission-prompt-tool', 'stdio',
        '--verbose', '--permission-mode', everything ? 'bypassPermissions' : options.claudeMode,
        ...(options.claudeSettings ? ['--settings', options.claudeSettings] : []),
        ...(model ? ['--model', model] : []), ...(effort ? ['--effort', effort] : []),
        ...(session ? ['--resume', session] : []), ...directory, ...extra]
    }
    case 'free': case 'codex': {
      const extra = subagent?.enabled
        ? ['-c', "mcp_servers.tesseract.command=" + tomlPath(subagent.execPath),
          '-c', "mcp_servers.tesseract.args=[" + tomlPath(subagent.toolPath) + "]",
          '-c', "mcp_servers.tesseract.env_vars=['MC_SUBAGENT_PIPE','MC_SUBAGENT_TOKEN']",
          '-c', "mcp_servers.tesseract.env.ELECTRON_RUN_AS_NODE='1'",
          // Otherwise Codex would ask for each use of these three tools.
          '-c', "mcp_servers.tesseract.default_tools_approval_mode='approve'",
          '-c', 'agents.enabled=false']
        : subagent?.disableBuiltin ? ['-c', 'agents.enabled=false'] : []
      // TOML literal strings keep their quotes through cmd.exe and npm's %* shim.
      return ['app-server',
        ...(folders.length && codexSandbox(options) === 'workspace-write'
          ? ['-c', 'sandbox_workspace_write.writable_roots=[' + folders.map(tomlPath).join(',') + ']'] : []), ...extra,
        // Every separate Codex folder would ask for administrator rights and reset the others' sandbox password.
        ...(options.ownCodexHome ? ['-c', "windows.sandbox='unelevated'"] : [])]
    }
    case 'copilot': {
      const extra = subagent?.enabled
        ? ['--allow-tool=tesseract(list_subagents)',
          '--allow-tool=tesseract(start_subagent)',
          '--allow-tool=tesseract(wait_for_subagents)']
        : []
      return ['--acp', '--stdio', '--no-ask-user', '--no-auto-update', '--disable-builtin-mcps',
        everything ? '--allow-all' : options.copilotEdits === false ? '--deny-tool=write' : '--allow-tool=write',
        ...(subagent ? ['task', 'search_code_subagent', 'run_dynamic_workflow'].map(name => '--excluded-tools=' + name) : []),
        '--model', model || 'auto', ...directory, ...extra]
    }
    case 'gemini':
      return ['acp', ...(everything ? ['--dangerously-skip-permissions'] : []), ...directory]
    default:
      if (isExtra(agent)) return extraArgs(agent, { mode: options[modeKey(agent)], everything })
      throw Error('Unknown agent')
  }
}

const codexSandbox = options => options.everything ? 'danger-full-access' : options.codexMode === 'read-only' ? 'read-only' : 'workspace-write'

// What talk.js tells the agent after it has started.
function talkSettings(agent, options, choice) {
  const { model = '', effort = '' } = choice || {}
  if (agent === 'gemini') return { mode: options.geminiMode, model, effort }
  if (agent === 'copilot') return {}
  if (isExtra(agent)) return talkOptions(agent, options[modeKey(agent)], { model, effort })
  const sandbox = codexSandbox(options)
  return { sandbox, ask: sandbox === 'workspace-write', model: agent === 'codex' && model === 'default' ? '' : model, effort }
}

function launch(spawn, file, args, cwd, env, windows) {
  const options = { cwd, env: cleanEnv(env), windowsHide: true }
  if (windows && /\.cmd$/i.test(file)) {
    // Expand quoted paths once, with delayed expansion disabled even for names containing !.
    const parts = args.map((arg, i) => {
      const dynamic = ['--model', '-m', '--effort', '--resume', '--user'].includes(args[i - 1])
      if (!dynamic && /^[\w.='-]+$/.test(arg)) return arg
      if (/["\r\n\0]/.test(arg)) throw Error('Invalid command argument')
      const key = 'MC_ARG_' + i
      options.env[key] = arg
      return '"%' + key + '%"'
    })
    options.env.MC_LAUNCHER = file
    options.windowsVerbatimArguments = true
    return spawn(path.join(env.SystemRoot || 'C:\\Windows', 'System32', 'cmd.exe'),
      ['/d', '/v:off', '/s', '/c', '""%MC_LAUNCHER%" ' + parts.join(' ') + '"'], options)
  }
  return spawn(file, args, options)
}

// A .cmd tool runs under cmd.exe, so ending only the child would leave the tool itself running.
function killTree(spawn, child, env, windows) {
  if (!windows || !Number.isSafeInteger(child.pid)) return child.kill()
  spawn(path.join(env.SystemRoot || 'C:\\Windows', 'System32', 'taskkill.exe'), ['/PID', String(child.pid), '/T', '/F'],
    { windowsHide: true, stdio: 'ignore' }).on('error', () => child.kill())
}

function toolRunner({ spawn, execFile, data, windows }) {
  return (file, args, options, done) => {
    if (!windows) return execFile(file, args, options, done)
    if (!path.isAbsolute(file)) return done(Object.assign(Error('Tool not installed'), { code: 'ENOENT' }))
    const child = launch(spawn, file, args, data, options.env, windows)
    let out = '', err = '', settled = false
    const timer = setTimeout(() => fail('ETIMEDOUT'), options.timeout)
    function finish(error) {
      if (settled) return
      settled = true
      clearTimeout(timer)
      done(error, out, err)
    }
    function fail(code) {
      out = err = ''
      finish({ code })
      killTree(spawn, child, options.env || process.env, windows)
    }
    for (const stream of [child.stdout, child.stderr]) {
      stream.setEncoding('utf8').on('data', chunk => {
        if (settled) return
        if (stream === child.stdout) out += chunk
        else err += chunk
        if (out.length + err.length > options.maxBuffer) fail('EOVERFLOW')
      })
    }
    child.once('error', finish)
    child.once('close', code => finish(code === 0 ? null : { code }))
    child.stdin.on('error', () => {}).end()
    return child
  }
}

module.exports = { toolRunner, killTree, names, modes, validId, wingetIds, cliName, findCli, discover, cleanEnv, command, talkSettings, launch }
