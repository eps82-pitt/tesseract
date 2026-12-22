'use strict'

// The activity log drops middle steps after 500 entries. Keep the conversation
// independent of that window, and never index shell output as a chat message.
function messagesOf(job) {
  if (Array.isArray(job.messages)) return job.messages
  return job.steps.filter(step => step?.kind === 'say' && typeof step.detail === 'string' && step.detail)
    .map(step => ({ role: step.text === 'You replied' ? 'user' : 'assistant', text: step.detail, at: step.at }))
}

function appendMessage(job, role, text, at) {
  if (!text || job.source !== 'app') return
  job.messages ??= []
  job.messages.push({ role, text, at })
}

function keepAnswer(job) {
  if (!job.result || job.source !== 'app') return
  const last = job.messages?.at(-1)
  if (last?.role === 'assistant' && last.text === job.result) return
  appendMessage(job, 'assistant', job.result, job.ended || job.lastActivity)
}

module.exports = { messagesOf, appendMessage, keepAnswer }
