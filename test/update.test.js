'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { createHash } = require('node:crypto')
const { createUpdater } = require('../src/engine/update')

function setup(t, { tag = 'v0.2.0', body = 'installer', digest = body, latest } = {}) {
  const data = fs.mkdtempSync(path.join(__dirname, 'update-'))
  t.after(() => fs.rmSync(data, { recursive: true, force: true }))
  const calls = [], texts = []
  const fetch = async url => {
    calls.push(url)
    if (!url.startsWith('https://api.')) return new Response(body)
    if (latest) return latest()
    return Response.json({ tag_name: tag, assets: [{ name: 'Tesseract-Setup-' + tag.slice(1) + '.exe',
      digest: 'sha256:' + createHash('sha256').update(digest).digest('hex') }] })
  }
  const open = () => {
    const updater = createUpdater({ data, fetch, version: '0.1.0', changed: () => texts.push(updater.state().text) })
    return updater
  }
  const run = async updater => { await updater.check(); await updater.finished() }
  return { data, calls, texts, open, run }
}

test('a newer version is downloaded once, checked and offered', async t => {
  const { calls, texts, open, run } = setup(t)
  const first = open()
  assert.equal(first.installer(), null)
  await run(first)
  assert.equal(first.state().ready, true)
  assert.equal(first.state().version, '0.2.0')
  assert.match(texts[0], /Downloading version 0\.2\.0/)
  assert.equal(fs.readFileSync(first.installer(), 'utf8'), 'installer')
  await run(first)
  await run(open())
  assert.equal(calls.filter(url => url.endsWith('.exe')).length, 1)
  fs.writeFileSync(first.installer(), 'changed')
  assert.equal(first.installer(), null)
})

test('a file that does not match, an old version and no connection install nothing', async t => {
  const bad = setup(t, { digest: 'other' }), old = setup(t, { tag: 'v0.1.0' }), odd = setup(t, { tag: 'v9.9.9 & calc' })
  const down = setup(t, { latest: () => new Response('', { status: 503 }) })
  for (const [{ open, run }, text] of [[bad, /Could not download/], [old, /Up to date/], [odd, /install by themselves/], [down, /Could not check/]]) {
    const updater = open()
    await run(updater)
    assert.equal(updater.state().ready, false)
    assert.equal(updater.installer(), null)
    assert.match(updater.state().text, text)
  }
})

test('a failed newer download or lost connection never offers a missing file', async t => {
  const { data, open, run } = setup(t)
  const updater = open()
  await run(updater)
  const answers = { down: true }
  const other = createUpdater({ data, version: '0.1.0', changed() {}, fetch: async url => {
    if (answers.down) throw Error('offline')
    if (!url.startsWith('https://api.')) return new Response('', { status: 500 })
    return Response.json({ tag_name: answers.tag, assets: [{ name: 'Tesseract-Setup-' + answers.tag.slice(1) + '.exe',
      digest: 'sha256:' + createHash('sha256').update('installer').digest('hex') }] })
  } })
  answers.down = false
  answers.tag = 'v0.2.0'
  await run(other)
  assert.equal(other.state().ready, true)
  answers.down = true
  await run(other)
  assert.match(other.state().text, /is ready/)
  answers.down = false
  answers.tag = 'v0.3.0'
  await run(other)
  assert.equal(other.state().ready, false)
  assert.equal(other.installer(), null)
})
