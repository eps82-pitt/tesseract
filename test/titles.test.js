'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { terminal } = require('../src/engine/watch')
const { short, createJob, parser } = require('../src/engine/parse')
const { createStore } = require('../src/engine/store')
const { answerText } = require('../src/engine/titles')

test('long titles end at a whole word', () => {
  assert.equal(short('make it so if i hit enter when in a box to send a message, the message sends, to make it faster'),
    'make it so if i hit enter when in a box to send a message, the message sends,…')
  assert.equal(short('a'.repeat(80)), 'a'.repeat(80))
  assert.equal(short('a'.repeat(100)), 'a'.repeat(79) + '…')
  assert.equal(short('a'.repeat(78) + '🚀🚀'), 'a'.repeat(78) + '…')
})

test('Claude can name a chat before starting work and update it when the goal changes', () => {
  const job = createJob('chat', 'app', 'claude', 'here', 'Please look into the message box')
  const stream = parser(job)
  const say = text => stream.record({ type: 'assistant', message: { content: [{ type: 'text', text }] } })
  say('Tesseract title: Move approval controls')
  assert.equal(job.title, 'Move approval controls')
  assert.equal(job.steps.length, 0)
  const reply = 'Tesseract title: Improve chat names\r\n\r\nWhich chats?'
  say(reply)
  stream.record({ type: 'result', result: reply })
  stream.end()
  assert.equal(job.title, 'Improve chat names')
  assert.equal(job.result, 'Which chats?')
  assert.equal(job.need.kind, 'question')
  assert.deepEqual(job.steps.map(s => s.detail), ['Which chats?'])
  assert.equal(job.prompt, 'Please look into the message box')
})

test('partial metadata stays hidden, invalid titles cannot replace the title, and quoted examples stay readable', () => {
  const job = createJob('chat', 'app', 'copilot', 'here', 'Check permissions')
  assert.equal(answerText(job, 'Tesseract tit', true), '')
  assert.equal(answerText(job, 'Tesseract title: Draft', true), '')
  assert.equal(answerText(job, 'Tesseract title: ' + 'x'.repeat(90) + '\nDone'), 'Done')
  assert.equal(job.title, 'Check permissions')
  const example = 'Example\nTesseract title: Something'
  assert.equal(answerText(job, example), example)
})

test('older clipped chats can use the completed change while keeping the full prompt and explicit names', t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tesseract-titles-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const prompt = 'fix it so if something needs approval it shows up where the send a message box is instead of at the top'
  const job = createJob('chat', 'app', 'codex', dir, prompt)
  const store = createStore(dir)
  job.status = 'done'
  job.steps.push({ kind: 'say', detail: 'Fixed. Approval requests now replace the **Send a message** box at the bottom of the task panel, keeping buttons visible.' })
  store.save(job)
  store.save({ ...job, id: 'named', title: 'Keep this name' })
  store.save({ ...job, id: 'helper', subagent: true })
  const reopened = createStore(dir)
  assert.equal(reopened.jobs.get('chat').title, 'Approval requests replace the Send a message box')
  assert.equal(reopened.full('chat').prompt, prompt)
  assert.equal(reopened.full('named').title, 'Keep this name')
  assert.equal(reopened.full('helper').title, short(prompt))
})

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
