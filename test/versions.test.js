'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const { checkVersions, compareVersions, parseVersion, parseWingetVersion, appUpdateNote } = require('../src/engine/versions')

test('version parsers and comparator handle CLI formats and prereleases', () => {
  assert.equal(parseVersion('2.1.4 (Claude Code)\n'), '2.1.4')
  assert.equal(parseVersion('codex-cli v0.42.0-beta.1'), '0.42.0-beta.1')
  assert.equal(parseVersion('no version here'), null)
  assert.equal(parseWingetVersion('Name: Antigravity CLI\nVersion: 1.6.2\nPublisher: Google'), '1.6.2')
  assert.equal(parseWingetVersion('No package found'), null)
  assert.equal(compareVersions('1.2.3', '1.2.3'), 0)
  assert.equal(compareVersions('1.10.0', '1.2.9'), 1)
  assert.equal(compareVersions('1.2.3', '1.2.3-beta.1'), 1)
  assert.equal(compareVersions('1.2.3-beta.1', '1.2.3'), -1)
  assert.equal(appUpdateNote, 'Updates are installed by hand for now')
})

test('checkVersions runs all checks in parallel with 15s limit and returns update commands', async () => {
  let active = 0, maxActive = 0
  const calls = []
  const rows = await checkVersions({
    env: { CLAUDECODE: '1' },
    files: { claude: 'C:\\bin\\claude.exe', gemini: 'C:\\bin\\agy.exe' },
    execFile(file, args, opts, done) {
      assert.equal(opts.timeout, 15000)
      assert.equal(opts.env.CLAUDECODE, undefined)
      calls.push({ file, args })
      active++
      maxActive = Math.max(maxActive, active)
      setImmediate(() => {
        active--
        if (file === 'C:\\bin\\claude.exe') return done(null, '1.0.0 (Claude Code)')
        if (file === 'codex') return done(null, 'codex-cli 0.40.0')
        if (file === 'C:\\bin\\agy.exe') return done(null, '1.6.0')
        if (file === 'copilot') return done(null, '0.0.400')
        if (file === 'npm' && args[1] === '@openai/codex') return done(null, '0.41.0\n')
        if (file === 'npm' && args[1] === '@github/copilot') return done(null, '0.0.400\n')
        if (file === 'winget') return done(null, 'Found Antigravity CLI\nVersion: 1.6.1\n')
        done(Error('unexpected'))
      })
    },
    claudeLatest: async () => '1.1.0'
  })
  assert.ok(maxActive >= 4)
  assert.deepEqual(rows.map(r => r.id), ['claude', 'codex', 'gemini', 'copilot'])
  assert.deepEqual(rows, [
    { id: 'claude', name: 'Claude', installed: '1.0.0', latest: '1.1.0', updateAvailable: true,
      updateCommand: 'claude update' },
    { id: 'codex', name: 'Codex', installed: '0.40.0', latest: '0.41.0', updateAvailable: true,
      updateCommand: 'npm install -g @openai/codex@latest' },
    { id: 'gemini', name: 'Gemini', installed: '1.6.0', latest: '1.6.1', updateAvailable: true,
      updateCommand: 'winget upgrade --id Google.AntigravityCLI --exact' },
    { id: 'copilot', name: 'Copilot', installed: '0.0.400', latest: '0.0.400', updateAvailable: false,
      updateCommand: 'npm install -g @github/copilot@latest' }
  ])
  assert.equal(calls.some(c => c.file === 'winget' && c.args.includes('Google.AntigravityCLI')), true)
})

test('checkVersions turns failures, missing tools and timeouts into Unknown', async () => {
  const rows = await checkVersions({
    timeoutMs: 30,
    execFile(file, args, opts, done) {
      if (file === 'claude') return done(Object.assign(Error('missing'), { code: 'ENOENT' }))
      if (file === 'codex') throw Error('boom')
      if (file === 'npm' && args[1] === '@anthropic-ai/claude-code') return done(null, '2.0.0\n')
      // Leave remaining calls pending to verify the per-check timeout.
    }
  })
  assert.deepEqual(rows.map(r => [r.id, r.installed, r.latest, r.updateAvailable]), [
    ['claude', 'Unknown', '2.0.0', false],
    ['codex', 'Unknown', 'Unknown', false],
    ['gemini', 'Unknown', 'Unknown', false],
    ['copilot', 'Unknown', 'Unknown', false]
  ])
})
