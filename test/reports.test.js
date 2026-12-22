'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { findReport, createReports } = require('../src/engine/reports')

test('a report is found in the answer, and ordinary answers are not reports', () => {
  assert.equal(findReport('Done.\n\nTesseract problem: no search tool.\nExpected one.'), 'no search tool.\nExpected one.')
  assert.equal(findReport('Done.\r\n\r\n**Tesseract problem:** `ls` was refused'), '`ls` was refused')
  for (const text of ['', 'Done.', 'Tesseract problem:', 'Tesseract problem: none.', 'Tesseract problem: No problems.',
    'I looked for a Tesseract problem: there is none']) assert.equal(findReport(text), '', text)
  assert.equal(findReport('Tesseract problem: No search tool.'), 'No search tool.')
  assert.equal(findReport('Tesseract problem: No way to list files, so I had to guess the names'), 'No way to list files, so I had to guess the names')
})

test('reports are kept once each, survive a restart and can be removed', t => {
  const data = fs.mkdtempSync(path.join(__dirname, 'reports-'))
  t.after(() => fs.rmSync(data, { recursive: true, force: true, maxRetries: 3 }))
  const job = { id: 'job', agent: 'gemini', model: 'm', project: 'C:\\demo', title: 'Review', result: 'Tesseract problem: broken' }
  const reports = createReports(data)
  assert.equal(reports.read({ ...job, result: 'Done' }), false)
  assert.equal(reports.read(job, { version: '1.0.0', readOnly: true }), true)
  assert.equal(reports.read(job), false)
  const [saved] = createReports(data).list()
  assert.deepEqual([saved.text, saved.task, saved.agent, saved.version, saved.readOnly], ['broken', 'job', 'gemini', '1.0.0', true])
  assert.equal(reports.remove('other').ok, false)
  assert.equal(reports.remove(saved.id).ok, true)
  assert.deepEqual(createReports(data).list(), [])
  for (let i = 0; i < 60; i++) reports.read({ ...job, result: 'Tesseract problem: number ' + i })
  assert.deepEqual([reports.list().length, reports.list()[0].text], [50, 'number 59'])
})

test('a report goes away once an agent says it is fixed', t => {
  const data = fs.mkdtempSync(path.join(__dirname, 'reports-'))
  t.after(() => fs.rmSync(data, { recursive: true, force: true, maxRetries: 3 }))
  const reports = createReports(data), texts = () => createReports(data).list().map(r => r.text)
  const read = result => reports.read({ id: 'job', result })
  for (const name of ['one', 'two', 'three']) read('Tesseract problem: ' + name)
  const [three, two, one] = reports.list().map(r => r.id)
  assert.equal(read('I am working on ' + one + '.\nTesseract fixed: unknown'), false)
  assert.equal(read('Done.\n\n**Tesseract fixed:** `' + one + '`, ' + two), true)
  assert.deepEqual(texts(), ['three'])
  // One answer can fix a problem and report another.
  assert.equal(read('Tesseract problem: four\nTesseract fixed: ' + three), true)
  assert.deepEqual(texts(), ['four'])
})
