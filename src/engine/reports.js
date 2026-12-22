'use strict'

const path = require('node:path')
const { randomUUID } = require('node:crypto')
const { readJson, writeJson } = require('./store')

// Added to every new task. One line in the answer works for every agent, also without tools or write access.
const askForReports = '\n\nOnly if Tesseract itself malfunctions (missing promised tools, wrong refusals or instructions), continue as best you can and end with "Tesseract problem:" plus action, outcome and expectation on one line. Exclude project issues and normal limits.'

// The agent that fixes a problem ends its answer with this line and the report's ID. The Copy button asks for it.
const fixedLine = /^[ \t>*_#-]*Tesseract fixed:.*$/gim

function findReport(text) {
  const found = text.match(/^[ \t>*_#-]*Tesseract problem:[*_\s]*(\S[^]*)$/im)?.[1].trim() || ''
  return /^(?:none|no problems?|nothing|n\/a)(?: (?:found|noticed|seen|to report))?[.!]?$/i.test(found) ? '' : found.slice(0, 2000)
}

// Problems with Tesseract itself that agents noticed. They stay on this computer.
function createReports(data) {
  const file = path.join(data, 'reports.json')
  let list = [readJson(file)].flat().filter(r => typeof r?.id === 'string' && typeof r.text === 'string')
  function save(next) {
    writeJson(file, next)
    list = next
  }
  return {
    list: () => list,
    // Takes new and fixed problems from a finished answer. Says whether the list changed.
    read(job, details) {
      const fixed = (job.result.match(fixedLine) || []).join('\n')
      const next = list.filter(r => !fixed.includes(r.id))
      const text = findReport(job.result.replace(fixedLine, ''))
      const { id: task, agent, model, project, title } = job
      if (text && !next.some(r => r.text === text)) {
        next.unshift({ id: randomUUID(), at: new Date().toISOString(), text, task, agent, model, project, title, ...details })
      } else if (next.length === list.length) return false
      try { save(next.slice(0, 50)) }
      catch (err) { console.error('Could not save the reported problems', err.code); return false }
      return true
    },
    remove(id) {
      if (!list.some(r => r.id === id)) return { ok: false, error: 'This report was already removed.' }
      try { save(list.filter(r => r.id !== id)) } catch { return { ok: false, error: 'Could not remove the report.' } }
      return { ok: true }
    }
  }
}

module.exports = { askForReports, findReport, createReports }
