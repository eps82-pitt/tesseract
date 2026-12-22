'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const { detectStall } = require('../src/engine/stuck')

test('detects repeated missing-file reads without exposing paths', () => {
  const steps = [
    { kind: 'read', ok: false, text: 'Read a file', detail: 'ENOENT: no such file /one/a.js' },
    { kind: 'read', ok: false, text: 'Read a file', detail: 'ENOENT: no such file /two/b.js' },
    { kind: 'read', ok: false, text: 'Read a file', detail: 'ENOENT: no such file /three/c.js' },
    { kind: 'read', ok: false, text: 'Read a file', detail: 'ENOENT: no such file /four/d.js' },
    { kind: 'read', ok: false, text: 'Read a file', detail: 'ENOENT: no such file /five/e.js' }
  ]
  const result = detectStall(steps)
  assert.equal(result.count, 5)
  assert.equal(result.kind, 'missing-file')
  assert.doesNotMatch(result.message, /(?:[a-z]:\\|\/)/i)
})

test('detects the same failed command and clears after recovery', () => {
  const failed = { kind: 'run', ok: false, text: 'Ran a command', detail: 'npm run build --watch' }
  assert.equal(detectStall([failed, failed, failed]).kind, 'repeated-command')
  assert.equal(detectStall([failed, failed, failed, { kind: 'run', ok: true, detail: 'npm run build --watch' }]), null)
})

test('ignores blocked, unanswered, speech, approval and test failures', () => {
  const blocked = { kind: 'run', ok: false, blocked: true, detail: 'rm -rf output' }
  const unanswered = { kind: 'run', ok: null, detail: 'still running' }
  const say = { kind: 'say', ok: true, text: 'Trying another approach' }
  const approval = { kind: 'run', ok: false, detail: 'approval required' }
  const testFailure = { kind: 'run', ok: false, text: 'Ran the tests', detail: 'node --test test/example.test.js' }
  assert.equal(detectStall([blocked, blocked, blocked]), null)
  assert.equal(detectStall([unanswered, unanswered, unanswered]), null)
  assert.equal(detectStall([say, say, say]), null)
  assert.equal(detectStall([approval, approval, approval]), null)
  assert.equal(detectStall([testFailure, testFailure, testFailure]), null)
})

test('ignores failures outside a recent limited window', () => {
  const old = { kind: 'run', ok: false, detail: 'npm run build' }
  const steps = Array.from({ length: 12 }, () => ({ kind: 'say', ok: true, text: 'ok' }))
  steps.unshift(old)
  assert.equal(detectStall(steps), null)
})
