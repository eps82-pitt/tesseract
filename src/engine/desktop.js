'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { findCli, launch } = require('./agents')

function detect(env, windows) {
  const system = path.join(env.SystemRoot || 'C:\\Windows', 'System32')
  const programs = [env.ProgramFiles, env['ProgramFiles(x86)']].filter(Boolean)
  const apps = env.LOCALAPPDATA && path.join(env.LOCALAPPDATA, 'Programs')
  const existing = (...files) => files.find(file => {
    try { return file && fs.statSync(file).isFile() } catch { return false }
  })
  const installed = name => findCli(name, env, windows)
  const shells = [], editors = []
  function shell(id, name, file, ...args) {
    if (file && !/\.cmd$/i.test(file)) shells.push({ id, name, file, args })
  }
  function editor(id, name, file) {
    if (file || id === 'explorer') editors.push({ id, name, file })
  }
  shell('powershell', 'Windows PowerShell', existing(path.join(system, 'WindowsPowerShell', 'v1.0', 'powershell.exe'))
    || installed('powershell'), '-NoLogo')
  shell('pwsh', 'PowerShell 7', installed('pwsh') || existing(...programs.map(p => path.join(p, 'PowerShell', '7', 'pwsh.exe'))), '-NoLogo')
  shell('cmd', 'Command Prompt', existing(path.join(system, 'cmd.exe')) || installed('cmd'), '/d')
  const gitRoots = [...programs, apps].filter(Boolean).map(p => path.join(p, 'Git'))
  const git = installed('git')
  if (git) gitRoots.push(path.dirname(path.dirname(git)))
  shell('bash', 'Git Bash', existing(...gitRoots.map(p => path.join(p, 'bin', 'bash.exe'))), '-i')
  editor('vscode', 'VS Code', installed('code') || existing(...[apps, ...programs].filter(Boolean)
    .map(p => path.join(p, 'Microsoft VS Code', 'Code.exe'))))
  editor('cursor', 'Cursor', installed('cursor') || existing(apps && path.join(apps, 'cursor', 'Cursor.exe')))
  const studio = []
  for (const base of programs) {
    const root = path.join(base, 'Microsoft Visual Studio')
    try {
      for (const version of fs.readdirSync(root).reverse()) {
        for (const edition of ['Community', 'Professional', 'Enterprise', 'Preview']) {
          studio.push(path.join(root, version, edition, 'Common7', 'IDE', 'devenv.exe'))
        }
      }
    } catch { /* Visual Studio is optional. */ }
  }
  editor('visualstudio', 'Visual Studio', installed('devenv') || existing(...studio))
  editor('explorer', 'File Explorer')
  return { shells, editors }
}

function createDesktop({ env, userEnv = env, windows, update, pty, spawn, openFolder, data, detected }) {
  let terminal
  function terminals() {
    terminal ||= require('./terminals').createTerminals({ env: userEnv, update, pty })
    return terminal
  }

  function interactive({ file, args, env: extra }, title, onExit) {
    if (!file || !path.isAbsolute(file)) return { ok: false, error: 'That tool is not installed.' }
    return launch((executable, argv, options) => {
      // node-pty accepts a verbatim Windows command line for a batch launcher.
      const command = { file: executable, args: options.windowsVerbatimArguments ? argv.join(' ') : argv,
        name: title, env: options.env, onExit }
      return terminals().termOpen({ project: data, cols: 100, rows: 28 }, command)
    }, file, args, data, { ...env, ...extra }, windows)
  }

  async function openIn(project, target) {
    const editor = detected.editors.find(e => e.id === target)
    if (!editor) return { ok: false, error: 'Choose an installed application.' }
    if (target === 'explorer') {
      const error = await openFolder(project)
      return error ? { ok: false, error } : { ok: true }
    }
    return new Promise(resolve => {
      const child = launch(spawn, editor.file, ['.'], project, userEnv, windows)
      child.once('error', () => resolve({ ok: false, error: 'Could not open this application.' }))
      child.once('spawn', () => resolve({ ok: true }))
      child.stdout.resume()
      child.stderr.resume()
      child.stdin.end()
    })
  }

  function termOpen(input, settings) {
    const requested = input.shell ?? settings.shell
    if (input.run === true && !settings.projects[input.project]?.runCommand) {
      return { ok: false, error: 'Set a run command for this project first.' }
    }
    const shell = detected.shells.find(s => s.id === requested)
    if (!shell) return { ok: false, error: 'Choose an installed shell.' }
    const powershell = detected.shells.find(s => s.id === 'powershell' || s.id === 'pwsh')
    if (input.run === true && shell.id === 'cmd' && !powershell) {
      return { ok: false, error: 'A PowerShell installation is needed to run saved commands from Command Prompt.' }
    }
    const result = terminals().termOpen(input, shell)
    if (result.ok && input.run === true) {
      let command = settings.projects[input.project].runCommand
      if (shell.id === 'cmd') {
        const encoded = Buffer.from(command, 'utf16le').toString('base64')
        command = '"' + powershell.file + '" -NoProfile -EncodedCommand ' + encoded
      }
      terminal.termInput({ id: result.id, data: command + '\r' })
    }
    return result
  }

  return { working: () => terminal?.working() || 0, interactive, openIn, termOpen, terminals, close() { terminal?.close() } }
}

module.exports = { detect, createDesktop }
