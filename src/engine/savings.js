'use strict'

const effortOrder = ['none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'ultra', 'persistent']
// Low to high. Unknown levels go last.
function sortEfforts(levels) {
  const rank = level => effortOrder.indexOf(level) + 1 || effortOrder.length + 1
  return [...levels].sort((a, b) => rank(a) - rank(b))
}

// Only use effort levels the selected model advertises. The user's explicit
// choice for the lead always wins. A helper's effort was chosen by an agent.
function savedEffort(levels, requested, helper = false, readOnly = false) {
  if (requested && (!helper || ['none', 'minimal', 'low', 'medium'].includes(requested))) return requested
  const preferred = helper && readOnly && !requested ? ['low', 'medium'] : ['medium', 'low']
  return preferred.find(level => levels.includes(level)) || requested || ''
}

// Auto: picks low, medium or high from the request itself, right away and without asking a model.
// Higher levels cost far more, so only the user chooses them. A reply can raise the effort of a task, never lower it.
const hard = [/\b(debug|investigat|diagnos|root cause|why (is|does|do|are|did)|figure out|intermittent|flaky|race condition|deadlock|memory leak)/i,
  /\b(architect|redesign|refactor|rewrite|migrat|restructur|overhaul|from scratch|integrat|algorithm|optimi[sz]|performance|concurren)/i,
  /\b(security|vulnerab|encrypt|authenticat|audit|payment|data loss|prove|derive)/i,
  /\b((entire|whole|every|all( of)? the) (app|project|codebase|repo|repository|site|code|files|pages)|end.to.end|significantly|thorough|in depth|production)/i]
const easy = /^\W*(please |can you |could you |just )*(fix (a |the |this )?typo|rename|reword|bump|commit|push|pull|run|open|list|show|print|translate|format|delete|remove|add a comment|what('s| is| are)|which|where|who|when|how many|change the (colou?r|text|title|label|name|word|icon|font))\b/i
function autoEffort(levels, text, current = '') {
  const words = text.trim().split(/\s+/).length
  const parts = (text.match(/^\s*([-*•]|\d+[.)])\s/gm) || []).length + (text.match(/\b(also|and then|as well as|additionally|after that|once you)\b/gi) || []).length
  const signs = hard.filter(sign => sign.test(text)).length
  const score = signs + (words > 60) + (words > 200) + (parts > 1) + (parts > 4)
  const wanted = score > 1 ? 'high' : !score && words <= 25 && easy.test(text) ? 'low' : 'medium'
  const order = ['low', 'medium', 'high']
  const least = order[Math.max(order.indexOf(wanted), order.indexOf(current))]
  const near = { low: ['low', 'medium', 'high'], medium: ['medium', 'low', 'high'], high: ['high', 'medium', 'low'] }[least]
  return near.find(level => levels.includes(level)) || ''
}

const saveContext = '\n\nConserve usage. Search first, read only relevant ranges, and filter verbose logs. Reuse findings. After repeated errors, change approach. Keep updates and answers concise unless asked for detail.'
const helperContext = '\n\nReport only actionable findings, changes, evidence and blockers. Avoid copying logs or repeating the assignment.'

module.exports = { sortEfforts, savedEffort, autoEffort, saveContext, helperContext }
