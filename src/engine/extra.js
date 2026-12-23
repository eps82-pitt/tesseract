'use strict'

// Agents that all work the same way: the Agent Client Protocol, their own sign-in and one permission setting.
// Perplexity has no agent for Windows, so its models run in OpenCode with the user's API key, as Perplexity describes.
const extra = {
  grok: { name: 'Grok', cli: 'grok', winget: 'xAI.GrokBuild', pkg: '@xai-official/grok', update: 'grok update',
    signin: ['login'], signout: ['logout'] },
  perplexity: { name: 'Perplexity', cli: 'opencode', winget: 'Anomaly.OpenCode' },
  kimi: { name: 'Kimi', cli: 'kimi', winget: 'MoonshotAI.KimiCodeCLI', pkg: '@moonshot-ai/kimi-code', update: 'kimi upgrade',
    signin: ['login'] },
  opencode: { name: 'OpenCode', cli: 'opencode', winget: 'Anomaly.OpenCode', pkg: '@opencode/cli', update: 'opencode upgrade',
    signin: ['auth', 'login'], signout: ['auth', 'logout'] }
}
const isExtra = id => Object.hasOwn(extra, id)
const modeKey = id => id + 'Mode'

function args(agent, { mode, everything }) {
  if (agent !== 'grok') return ['acp']
  // The mode is always passed, because Grok's own settings could say to approve everything.
  const readOnly = mode === 'read-only' && !everything
  return ['--no-auto-update', '--no-subagents', '--permission-mode', mode === 'edits' && !everything ? 'acceptEdits' : 'default',
    ...(readOnly ? ['--deny', 'Edit', '--deny', 'Write', '--deny', 'Bash'] : []), 'agent', '--no-leader', 'stdio']
}

// Added to the environment. OpenCode allows everything unless told otherwise.
function environment(agent, mode, key) {
  if (extra[agent]?.cli !== 'opencode') return {}
  const change = mode === 'read-only' ? 'deny' : mode === 'edits' ? 'allow' : 'ask'
  const permission = { '*': 'ask', read: 'allow', glob: 'allow', grep: 'allow', list: 'allow', todowrite: 'allow', todoread: 'allow',
    edit: change, bash: mode === 'read-only' ? 'deny' : 'ask', task: 'deny', external_directory: 'ask', 'tesseract_*': 'allow' }
  return {
    OPENCODE_CONFIG_CONTENT: JSON.stringify({ autoupdate: false, share: 'disabled', permission,
      // A project's own settings for these two would otherwise win over the lines above.
      agent: { build: { permission }, plan: { permission } },
      ...(agent === 'perplexity' ? { enabled_providers: ['perplexity-agent'] } : {}) }),
    ...(agent === 'perplexity' && key ? { PERPLEXITY_API_KEY: key } : {})
  }
}

// What talk.js sets after the session has started.
function talkOptions(agent, mode, { model, effort }) {
  const modeId = agent === 'kimi' ? mode === 'read-only' ? 'plan' : 'default' : agent === 'grok' ? '' : mode === 'read-only' ? 'plan' : 'build'
  return { mode: modeId, autoEdits: agent === 'kimi' && mode === 'edits', signIn: agent === 'grok',
    config: [model && ['model', model], effort && agent === 'grok' && ['reasoning_effort', effort]].filter(Boolean) }
}

// Free models in OpenCode can keep what they are sent, so they start off.
const freeInOpenCode = id => /^opencode\/(?:.*-free|big-pickle)$/.test(id)

module.exports = { extra, isExtra, modeKey, args, environment, talkOptions, freeInOpenCode }
