'use strict'

// Inspect a bounded tail on each agent event. A pending call or a status
// message isn't evidence of recovery. A successful tool or user reply is.
function detectStall(steps) {
  if (!Array.isArray(steps)) return null
  let first, count = 0
  for (let i = steps.length - 1; i >= Math.max(0, steps.length - 12); i--) {
    const step = steps[i]
    if (step?.text === 'You replied') break
    if (!step || step.kind === 'say' || step.ok == null) continue
    if (step.ok !== false || step.blocked || ['error', 'handoff'].includes(step.kind)) break
    const detail = String(step.detail || step.text || '')
    const action = detail.split('\n', 1)[0].trim()
    if (!action || /approval required|permission denied|blocked|cancelled|canceled/i.test(detail)) break
    const missing = step.kind === 'read' && /enoent|no such file|not found|does not exist|is missing|cannot find|could not find/i.test(detail)
    const command = step.kind === 'run'
    if (command && (step.text === 'Ran the tests' || /\b(?:npm (?:run )?test|yarn test|pnpm test|pytest|jest|vitest|node --test|go test|cargo test)\b/i.test(action))) break
    const kind = missing ? 'missing-file' : command ? 'repeated-command' : 'repeated-tool'
    const key = missing ? kind : step.kind + ':' + action
    first ??= { key, kind }
    if (key !== first.key) break
    count++
  }
  if (count < (first?.kind === 'repeated-command' ? 3 : 5)) return null
  const { kind } = first
  const message = kind === 'missing-file' ? 'File not found on ' + count + ' consecutive reads.'
    : 'The same ' + (kind === 'repeated-command' ? 'command' : 'tool call') + ' failed ' + count + ' times.'
  return { count, kind, message }
}

module.exports = { detectStall }
