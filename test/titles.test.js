'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { terminal } = require('../src/engine/watch')

test('terminal sessions use their real title and never a background notice', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tesseract-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const file = path.join(dir, 's.jsonl')
  const at = new Date().toISOString()
  const user = (content, origin) => ({ type: 'user', cwd: dir, timestamp: at, origin, message: { content } })
  async function title(...rows) {
    const text = rows.map(r => JSON.stringify(r)).join('\n') + '\n'
    fs.writeFileSync(file, text)
    return (await terminal('s', file, text.length, Date.now(), Date.now())).title
  }
  const notice = user('<task-notification>\n<task-id>b3cuuir1o</task-id>', { kind: 'task-notification' })
  const suggested = { type: 'ai-title', aiTitle: 'Clean up branches' }
  assert.equal(await title(notice, user('fix the login')), 'fix the login')
  assert.equal(await title(notice, suggested), 'Clean up branches')
  assert.equal(await title({ type: 'custom-title', customTitle: 'My name' }, suggested, notice), 'My name')
})
