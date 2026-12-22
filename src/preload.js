'use strict'

const { contextBridge, ipcRenderer } = require('electron')

const mc = {}
for (const method of ['state', 'job', 'start', 'reply', 'stop', 'remove', 'changes', 'diff', 'addProject',
  'newProject', 'removeProject', 'openIn', 'saveSettings', 'termOpen', 'termInput', 'termResize', 'termClose',
  'terminals', 'files', 'readFile', 'writeFile', 'search', 'attach', 'pickFiles', 'gitState', 'commit',
  'push', 'newBranch', 'closeNow', 'accounts', 'accountAction', 'freeModels', 'projectSettings', 'limitChoice',
  'worktree', 'clearHistory', 'searchJobs', 'exportSettings', 'importSettings', 'versions', 'restartToUpdate', 'answerPermission', 'pickFolder', 'refreshModels', 'rules', 'removeRule', 'removeReport']) {
  mc[method] = (...args) => ipcRenderer.invoke('mc:' + method, ...args)
}
mc.onUpdate = callback => {
  if (typeof callback !== 'function') throw TypeError('Expected an update callback')
  const listener = (_event, update) => callback(update)
  ipcRenderer.on('mc:update', listener)
  return () => ipcRenderer.removeListener('mc:update', listener)
}
contextBridge.exposeInMainWorld('mc', mc)
