'use strict'

const path = require('node:path')
const { execFileSync } = require('node:child_process')
const { randomUUID } = require('node:crypto')
const { cleanEnv } = require('./agents')

const fail = error => ({ ok: false, error })
const dimension = n => Number.isInteger(n) && n >= 1 && n <= 1000
const maxBuffer = 200 * 1024

function tail(text) {
  const bytes = Buffer.from(text)
  if (bytes.length <= maxBuffer) return text
  let start = bytes.length - maxBuffer
  while ((bytes[start] & 0xc0) === 0x80) start++
  return bytes.toString('utf8', start)
}

function createTerminals({ env, update, pty }) {
  const sessions = new Map()
  const system = path.win32.join(env.SystemRoot || 'C:\\Windows', 'System32')

  function flush(term) {
    clearTimeout(term.timer)
    term.timer = null
    if (!term.pending) return
    const data = term.pending
    term.pending = ''
    term.bytes = 0
    term.buffer = tail(term.buffer + data)
    update({ type: 'term', id: term.id, data })
    if (term.paused && !term.closing) {
      term.paused = false
      term.shell.resume()
    }
  }

  function termOpen({ project, cols, rows }, command) {
    if (sessions.size >= 8) {
      const old = [...sessions.values()].find(term => term.ended)
      if (old) termClose(old.id)
    }
    if (sessions.size >= 8) return fail('Close a terminal before opening another.')
    if (!dimension(cols) || !dimension(rows)) return fail('Choose a valid terminal size.')
    const id = randomUUID()
    const title = command.name
    try {
      const shell = (pty || require('node-pty')).spawn(command.file, command.args, {
        name: 'xterm-256color', cwd: project, env: command.env || cleanEnv(env), cols, rows
      })
      const term = { id, project, title, shell, command: !!command.onExit, pending: '', buffer: '', bytes: 0 }
      sessions.set(id, term)
      shell.onData(data => {
        if (term.closing) return
        term.pending += data
        term.bytes += Buffer.byteLength(data)
        if (!term.timer) term.timer = setTimeout(() => flush(term), 16)
        if (!term.paused && term.bytes > 1024 * 1024) {
          term.paused = true
          shell.pause()
        }
      })
      shell.onExit(({ exitCode }) => {
        if (command.onExit && !term.closing) {
          // An update or sign-in has a result to read, so its tab stays until it is closed.
          term.pending += '\r\n\r\n' + (exitCode ? 'Ended with an error (code ' + exitCode + ').' : 'Finished.') + ' You can close this tab.\r\n'
          flush(term)
          term.ended = true
          term.code = exitCode
          command.onExit(exitCode)
          return update({ type: 'term-exit', id, code: exitCode, keep: true })
        }
        term.closing = true
        sessions.delete(id)
        flush(term)
        if (command.onExit) command.onExit(exitCode)
        update({ type: 'term-exit', id, code: exitCode })
      })
      return { ok: true, id, title }
    } catch { return fail('Could not open the terminal in this folder.') }
  }

  function termInput(input) {
    const term = sessions.get(input?.id)
    if (!term || term.closing || typeof input.data !== 'string') return fail('Invalid terminal or input.')
    if (term.ended) return { ok: true }
    try {
      term.shell.write(input.data)
      return { ok: true }
    } catch { return fail('Could not send input to the terminal.') }
  }

  function termResize(input) {
    const term = sessions.get(input?.id)
    if (!term || term.closing || !dimension(input.cols) || !dimension(input.rows)) return fail('Invalid terminal or size.')
    if (term.ended) return { ok: true }
    try {
      term.shell.resize(input.cols, input.rows)
    } catch { /* The program has just ended, so its size no longer matters. */ }
    return { ok: true }
  }

  function endTree(shell) {
    // Include children detached from the console, even when Electron is already quitting.
    if (!pty && process.platform === 'win32' && Number.isSafeInteger(shell.pid) && shell.pid > 0) {
      try {
        execFileSync(path.win32.join(system, 'taskkill.exe'), ['/PID', String(shell.pid), '/T', '/F'],
          { windowsHide: true, stdio: 'ignore', timeout: 3000, env: cleanEnv(env) })
        return
      } catch { /* The shell may already be exiting. Close its console below. */ }
    }
    shell.kill()
  }

  function termClose(id) {
    const term = sessions.get(id)
    if (!term || term.closing) return fail('That terminal is already closed.')
    if (term.ended) {
      sessions.delete(id)
      update({ type: 'term-exit', id, code: term.code })
      return { ok: true }
    }
    term.closing = true
    try {
      endTree(term.shell)
      return { ok: true }
    } catch {
      term.closing = false
      return fail('Could not end the terminal.')
    }
  }

  function terminals() {
    return [...sessions.values()].filter(term => !term.closing).map(({ id, project, title, buffer, ended, code }) =>
      ({ id, project, title, buffer, ...(ended && { ended, code }) }))
  }

  function close() {
    for (const term of sessions.values()) {
      clearTimeout(term.timer)
      termClose(term.id)
    }
  }

  // Closing the window would cut off an install or a sign-in half way.
  const working = () => [...sessions.values()].filter(term => term.command && !term.ended && !term.closing).length

  return { working, termOpen, termInput, termResize, termClose, terminals, close }
}

module.exports = { createTerminals }
