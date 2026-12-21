'use strict'

const fs = require('node:fs')
const path = require('node:path')

// This order is used everywhere agents are listed.
const names = { claude: 'Claude', codex: 'Codex', gemini: 'Gemini', copilot: 'Copilot', free: 'Free models' }
const modes = ['auto', 'acceptEdits', 'plan']
const validId = id => typeof id === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}$/.test(id)

function findCli(name, env, windows) {
  const dirs = (env.PATH || env.Path || '').split(windows ? ';' : ':')
  const files = windows ? [name + '.exe', name + '.cmd'] : [name]
  const candidates = []
  if (windows && env.APPDATA && name !== 'agy') candidates.push(path.join(env.APPDATA, 'npm', name + '.cmd'))
  for (const dir of dirs) {
    const folder = dir.replace(/^"|"$/g, '')
    if (path.isAbsolute(folder)) for (const file of files) candidates.push(path.join(folder, file))
  }
  if (windows && name === 'agy' && env.LOCALAPPDATA) {
    const root = path.join(env.LOCALAPPDATA, 'Microsoft', 'WinGet')
    candidates.push(path.join(root, 'Links', 'agy.exe'))
    const packages = path.join(root, 'Packages')
    try {
      for (const dir of fs.readdirSync(packages)) {
        if (/^Google\.AntigravityCLI_/i.test(dir)) candidates.push(path.join(packages, dir, 'agy.exe'))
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
    const file = findCli(id === 'gemini' ? 'agy' : id === 'free' ? 'codex' : id, env, windows)
    const note = id === 'gemini' && !file ? 'Not set up yet' : file ? '' : 'Not installed'
    return { id, name: names[id], available: !!file, note, file }
  })
}

function cleanEnv(env) {
  return Object.fromEntries(Object.entries(env).filter(([key]) => !/^(CLAUDECODE|CLAUDE_CODE_)/i.test(key)))
}

function command(agent, mode, session, choice, models, files = []) {
  if (session != null && !validId(session)) throw Error('Invalid session ID')
  if (choice && (choice.agent !== agent || !models.valid(choice))) throw Error('Invalid model or effort')
  const options = typeof mode === 'object' && mode ? mode : { claudeMode: mode }
  const sandbox = options.codexMode === 'read-only' ? 'read-only' : 'workspace-write'
  const { model, effort } = choice || {}
  const directory = files.length ? ['--add-dir', path.dirname(files[0].path)] : []
  const images = files.filter(file => file.image)
  switch (agent) {
    case 'claude':
      if (!modes.includes(options.claudeMode)) throw Error('Invalid Claude permission mode')
      return ['-p', '--output-format', 'stream-json', '--verbose', '--permission-mode', options.claudeMode,
        ...(model ? ['--model', model] : []), ...(effort ? ['--effort', effort] : []),
        ...(session ? ['--resume', session] : []), ...directory]
    case 'free': case 'codex':
      // TOML literal strings keep their quotes through cmd.exe and npm's %* shim.
      return ['exec', ...(session ? ['resume', session] : []),
        ...images.flatMap(file => ['-i', file.path]),
        ...(session ? ['--json', '-c', "sandbox_mode='" + sandbox + "'"]
          : ['--json', '-s', sandbox]),
        ...(model && (agent === 'free' || model !== 'default') ? ['-m', model] : []),
        ...(effort ? ['-c', 'model_reasoning_effort=' + effort] : []), '--skip-git-repo-check', '-']
    case 'copilot':
      if (session) throw Error('Copilot does not support replies')
      return ['-s', '--no-ask-user', '--no-color', '--no-auto-update', '--disable-builtin-mcps',
        options.copilotEdits === false ? '--deny-tool=write' : '--allow-tool=write',
        '--model', 'auto', ...directory, ...images.flatMap(file => ['--attachment', file.path])]
    case 'gemini':
      return require('./gemini').args({ mode: options.geminiMode, model, effort, session, attachmentsDir: directory[1] })
    default: throw Error('Unknown agent')
  }
}

function launch(spawn, file, args, cwd, env, windows) {
  const options = { cwd, env: cleanEnv(env), windowsHide: true }
  if (windows && /\.cmd$/i.test(file)) {
    // Expand quoted paths once, with delayed expansion disabled even for names containing !.
    const parts = args.map((arg, i) => {
      const dynamic = ['--model', '-m', '--effort', '--resume', 'resume', '--conversation', '--user'].includes(args[i - 1])
        || arg.startsWith('model_reasoning_effort=')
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
      child.kill()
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

module.exports = { toolRunner, names, modes, validId, findCli, discover, cleanEnv, command, launch }
