'use strict'

// Only use effort levels the selected model advertises. The user's explicit
// choice for the lead always wins. A helper's effort was chosen by an agent.
function savedEffort(levels, requested, helper = false, readOnly = false) {
  if (requested && (!helper || ['none', 'minimal', 'low', 'medium'].includes(requested))) return requested
  const preferred = helper && readOnly && !requested ? ['low', 'medium'] : ['medium', 'low']
  return preferred.find(level => levels.includes(level)) || requested || ''
}

const saveContext = '\n\nConserve usage. Search first, read only relevant ranges, and filter verbose logs. Reuse findings. After repeated errors, change approach. Keep updates and answers concise unless asked for detail.'
const helperContext = '\n\nReport only actionable findings, changes, evidence and blockers. Avoid copying logs or repeating the assignment.'

module.exports = { savedEffort, saveContext, helperContext }
