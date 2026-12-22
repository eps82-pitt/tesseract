'use strict'

// Use the agent already doing the work. Gemini supplies its own session title.
const askForTitle = '\n\nFirst line: "Tesseract title: " + 3–8 words naming the task in the user’s language (<80 characters, no private details). Repeat only for changed goals. Skip for exact formats.'

function setTitle(job, value) {
  if (job.source !== 'app' || job.subagent || typeof value !== 'string') return
  const title = value.trim().replace(/\s+/g, ' ')
  if (title && title.length <= 80 && !/[\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]/.test(title)) job.title = title
}

// A title may arrive on its own before a tool call, or above the answer.
const prefix = 'Tesseract title:'
function answerText(job, text, partial = false) {
  if (!text || job.source !== 'app' || job.subagent || job.agent === 'gemini') return text
  if (partial && prefix.startsWith(text)) return ''
  if (!text.startsWith(prefix)) return text
  const end = text.indexOf('\n')
  if (partial && end === -1) return ''
  setTitle(job, text.slice(prefix.length, end === -1 ? undefined : end))
  return end === -1 ? '' : text.slice(end + 1).replace(/^(?:[ \t]*\r?\n)+/, '')
}

// Older chats have no title metadata. Prefer a short description of the
// completed change to an opening request that was cut off mid-sentence.
function previousTitle(job) {
  for (let i = job.steps.length - 1; i >= 0; --i) {
    const step = job.steps[i]
    if (i + 1 < job.steps.length && job.steps[i + 1]?.text !== 'You replied') continue
    if (step?.kind !== 'say' || step.text === 'You replied' || typeof step.detail !== 'string') continue
    const line = step.detail.replace(/^(?:fixed|done|implemented)[.!]\s+/i, '').split(/\r?\n/, 1)[0]
    const heading = line.match(/^#{1,3} (.{8,72})$/)
    if (heading) return heading[1]
    const sentence = line.replace(/\*\*|`/g, '').split(/[,!]|\.(?:\s|$)/, 1)[0]
    if (/^(I|we|you|it|this|that)\b/i.test(sentence)) continue
    if (/ now /i.test(sentence)) {
      const title = sentence.replace(/ now /i, ' ').replace(/ (?:at the (?:top|bottom)|instead of|rather than) .+$/i, '')
      if (title.length <= 80) return title
    }
  }
}

module.exports = { askForTitle, setTitle, answerText, previousTitle }
