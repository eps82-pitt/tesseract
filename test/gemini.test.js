'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const gemini = require('../src/engine/gemini')

const fixtures = path.join(__dirname, 'fixtures')

test('args builds safe agy arguments without print or skip-permission flags', () => {
  assert.deepEqual(
    gemini.args({ mode: 'accept-edits', model: 'gemini-4-hydrogen', effort: 'low',
      session: 'be3d12eb-fde9-4ce0-82f5-9ba9e0ac6750', attachmentsDir: 'C:\\data\\attachments' }),
    ['--output-format', 'stream-json', '--mode', 'accept-edits',
      '--model', 'gemini-4-hydrogen-low',
      '--conversation', 'be3d12eb-fde9-4ce0-82f5-9ba9e0ac6750',
      '--add-dir', 'C:\\data\\attachments']
  )
  const plain = gemini.args({ mode: 'plan', model: 'gemini-4-helium' })
  assert.deepEqual(plain, ['--output-format', 'stream-json', '--mode', 'plan', '--model', 'gemini-4-helium-high'])
  for (const forbidden of ['--print', '-p', '--dangerously-skip-permissions']) {
    assert.equal(plain.includes(forbidden), false)
  }
  assert.throws(() => gemini.args({ mode: 'danger' }), /permission mode/)
  assert.throws(() => gemini.args({ mode: 'auto', session: '../bad' }), /session ID/)
  assert.throws(() => gemini.args({ mode: 'auto', effort: 'low' }), /requires a model/)
  assert.throws(() => gemini.args({ mode: 'auto', model: 'bad;cmd' }), /model/)
  assert.throws(() => gemini.args({ mode: 'auto', attachmentsDir: 'bad\0dir' }), /attachments/)
})

test('efforts go from low to high, with unknown ones last', () => {
  const text = ['high', 'new', 'xhigh', 'medium', 'low'].map(e => 'gemini-x-' + e + '\tGemini X (' + e + ')').join('\n')
  assert.deepEqual(gemini.parseModels(text)[0].efforts, ['low', 'medium', 'high', 'xhigh', 'new'])
})

test('parseModels groups efforts under one entry per name and modelId rebuilds real ids', () => {
  const sample = [
    'gemini-4-helium-high\tGemini Helium (High)',
    'gemini-4-helium-medium\tGemini Helium (Medium)',
    'gemini-4-helium-low\tGemini Helium (Low)',
    'gemini-4-hydrogen-high\tGemini Hydrogen (High)',
    'gemini-4-hydrogen-low\tGemini Hydrogen (Low)',
    'gemini-4-hydrogen-high\tGemini Hydrogen (High)',
    'bad line without tab',
    'bad;id\tBad (High)',
    'gemini-auto\tGemini Auto'
  ].join('\n')
  assert.deepEqual(gemini.parseModels(sample), [
    { id: 'gemini-4-helium', name: 'Gemini Helium', note: '', efforts: ['low', 'medium', 'high'] },
    { id: 'gemini-4-hydrogen', name: 'Gemini Hydrogen', note: '', efforts: ['low', 'high'] },
    { id: 'gemini-auto', name: 'Gemini Auto', note: '', efforts: [] }
  ])
  assert.equal(gemini.modelId('gemini-4-hydrogen', ''), 'gemini-4-hydrogen-high')
  assert.equal(gemini.modelId('gemini-4-hydrogen'), 'gemini-4-hydrogen-high')
  assert.equal(gemini.modelId('gemini-4-hydrogen', 'low'), 'gemini-4-hydrogen-low')
  assert.equal(gemini.modelId('gemini-4-hydrogen-low'), 'gemini-4-hydrogen-low')
})

test('parseUsage reads the fixture and handles strings, partial values and errors', () => {
  const raw = fs.readFileSync(path.join(fixtures, 'gemini-usage.json'), 'utf8')
  const expected = {
    weekly: { usedPercent: 0, resetsAt: Date.parse('2026-12-28T22:15:40Z') },
    five_hour: { usedPercent: 0, resetsAt: Date.parse('2026-12-22T03:15:40Z') }
  }
  assert.deepEqual(gemini.parseUsage(JSON.parse(raw)), expected)
  assert.deepEqual(gemini.parseUsage(raw), expected)
  assert.deepEqual(gemini.parseUsage({
    command: { data: { groups: [{ buckets: [
      { window: '5h', remaining_fraction: 0.7, reset_time: '2026-12-22T03:15:40Z' },
      { window: 'weekly', remaining_fraction: 1.5, reset_time: '2026-12-28T22:15:40Z' },
      { window: 'other', remaining_fraction: 0.2, reset_time: '2026-12-28T22:15:40Z' }
    ] }] } }
  }), { five_hour: { usedPercent: 30, resetsAt: Date.parse('2026-12-22T03:15:40Z') } })
  assert.deepEqual(gemini.parseUsage('not json'), {})
  assert.deepEqual(gemini.parseUsage(null), {})
})

test('createStream replays the real gemini-run.jsonl fixture', () => {
  const sessions = [], steps = [], results = []
  const stream = gemini.createStream({
    session: id => sessions.push(id),
    step: s => steps.push(s),
    result: r => results.push(r)
  })
  const raw = fs.readFileSync(path.join(fixtures, 'gemini-run.jsonl'), 'utf8')
  for (const line of raw.split(/\r?\n/)) {
    if (line.trim()) stream.push(JSON.parse(line))
  }
  assert.deepEqual(sessions, ['be3d12eb-fde9-4ce0-82f5-9ba9e0ac6750'])
  const read = steps.filter(s => s.key === '2')
  assert.equal(read.length, 2)
  assert.equal(read[0].kind, 'read')
  assert.equal(read[0].text, 'Read calc.py')
  assert.equal(read[0].done, false)
  assert.equal(read[0].ok, null)
  assert.equal(read[1].done, true)
  assert.equal(read[1].ok, true)
  assert.match(read[1].detail, /C:\\demo\\calc\.py/)
  assert.match(read[1].detail, /1 lines, 25 bytes/)

  const edit = steps.filter(s => s.key === '4')
  assert.equal(edit.length, 2)
  assert.equal(edit[0].kind, 'edit')
  assert.equal(edit[0].text, 'Edited calc.py')
  assert.equal(edit[1].done, true)
  assert.equal(edit[1].ok, true)

  const say = steps.filter(s => s.key === '5')
  assert.equal(say.at(-1).kind, 'say')
  assert.equal(say.at(-1).done, true)
  assert.equal(say.at(-1).ok, true)
  assert.match(say.at(-1).detail, /Fixed `add` in \[calc\.py\]/)

  assert.equal(steps.some(s => s.key === '0' || s.key === '1' || s.key === '3'), false)
  assert.deepEqual(results, [{
    text: 'Fixed `add` in [calc.py](file:///C:/demo/calc.py) to return `a+b` instead of `a-b`.\n',
    ok: true,
    error: '',
    usage: { input: 17111, output: 355 + 133, costUsd: null }
  }])
})

test('createStream handles run_command, errors and ignores unknown rows', () => {
  const steps = [], results = []
  const stream = gemini.createStream({ step: s => steps.push(s), result: r => results.push(r) })
  stream.push(null)
  stream.push({ event: 'future_event', data: {} })
  stream.push({ event: 'step_update', step_update: { step_index: 9, state: 'ACTIVE', step_type: 'unknown' } })
  stream.push({ event: 'step_update', step_update: { step_index: 7, state: 'ACTIVE', step_type: 'tool',
    tool_name: 'run_command', tool_info: { parameters: { CommandLine: 'dir' } } } })
  stream.push({ event: 'step_update', step_update: { step_index: 7, state: 'DONE', step_type: 'tool',
    tool_name: 'run_command', tool_info: { parameters: { CommandLine: 'dir' }, error: 'failed' } } })
  stream.push({ event: 'result', result: { status: 'ERROR', error: 'Quota exceeded', usage: { input_tokens: 10 } } })
  assert.equal(steps[0].kind, 'run')
  assert.equal(steps[0].text, 'Ran a command')
  assert.equal(steps[0].ok, null)
  assert.equal(steps[1].ok, false)
  assert.equal(steps[1].done, true)
  assert.deepEqual(results, [{
    text: '', ok: false, error: 'Quota exceeded', usage: { input: 10, output: 0, costUsd: null }
  }])
})
