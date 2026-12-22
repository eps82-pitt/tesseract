'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const path = require('node:path')
const { pathToFileURL } = require('node:url')
const fs = require('node:fs')
const vm = require('node:vm')

function load(file, modules, env) {
  const dir = path.resolve(__dirname, '../src')
  vm.runInNewContext(fs.readFileSync(path.join(dir, file), 'utf8'), {
    __dirname: dir, process: { env, execPath: 'Tesseract.exe' }, URL, console,
    require(name) {
      if (Object.hasOwn(modules, name)) return modules[name]
      if (name === 'node:v8') return { setFlagsFromString() {} }
      throw Error('Unexpected module ' + name)
    }
  })
}

test('isolated preload forwards only bridge methods and unsubscribes its listener', async () => {
  const ipc = new EventEmitter()
  ipc.invoke = (...args) => args
  let mc
  load('preload.js', { electron: {
    ipcRenderer: ipc, contextBridge: { exposeInMainWorld(name, value) { assert.equal(name, 'mc'); mc = value } }
  } })
  assert.deepEqual(Object.keys(mc).sort(), ['addProject', 'changes', 'diff', 'job', 'newProject', 'onUpdate', 'openIn', 'remove',
    'removeProject', 'reply', 'saveSettings', 'start', 'state', 'stop', 'termOpen', 'termInput', 'termResize',
    'termClose', 'terminals', 'files', 'readFile', 'writeFile', 'search', 'attach', 'pickFiles', 'gitState',
    'commit', 'push', 'newBranch', 'closeNow', 'accounts', 'accountAction', 'freeModels', 'projectSettings',
    'limitChoice', 'worktree', 'clearHistory', 'searchJobs', 'exportSettings', 'importSettings', 'versions', 'restartToUpdate', 'answerPermission', 'pickFolder', 'refreshModels', 'rules', 'removeRule', 'removeReport'].sort())
  assert.deepEqual(mc.diff('project', 'file'), ['mc:diff', 'project', 'file'])
  assert.deepEqual(mc.job('one'), ['mc:job', 'one'])
  assert.deepEqual(mc.newProject('demo'), ['mc:newProject', 'demo'])
  const events = []
  const off = mc.onUpdate((...args) => events.push(args))
  ipc.emit('mc:update', 'private event', { type: 'state' })
  off()
  ipc.emit('mc:update', 'private event', { type: 'state' })
  assert.deepEqual(events, [[{ type: 'state' }]])
})

async function diagnostic(env) {
  const order = [], handlers = {}, app = new EventEmitter(), web = new EventEmitter()
  const frame = {}, external = []
  let options, request, headers, windowOpen, loaded
  web.mainFrame = frame
  web.session = {
    webRequest: {
      onBeforeRequest(fn) { request = fn },
      onHeadersReceived(fn) { headers = fn }
    },
    setPermissionRequestHandler() {}, setPermissionCheckHandler() {}
  }
  web.setWindowOpenHandler = fn => { windowOpen = fn }
  web.capturePage = async () => {
    order.push('capture')
    return { isEmpty: () => false, toPNG: () => Buffer.from('image') }
  }
  class BrowserWindow extends EventEmitter {
    constructor(config) { super(); options = config; this.webContents = web }
    showInactive() { order.push('show') }
    async loadFile(page, { hash }) {
      loaded = page
      frame.url = pathToFileURL(page).href + '#' + hash
      order.push('load ' + hash)
    }
  }
  const done = Promise.withResolvers()
  const paths = { temp: 'temp', userData: 'real' }
  let removed
  Object.assign(app, {
    setAppUserModelId() {}, commandLine: { appendSwitch() {} }, getPath: name => paths[name], setPath(name, value) { paths[name] = value },
    requestSingleInstanceLock: () => assert.fail('Diagnostic must not request a lock'), whenReady: async () => {},
    getAppMetrics: () => [{ type: 'Browser', memory: { privateBytes: 2048 } },
      { type: 'Tab', memory: { privateBytes: 512 } }, { type: 'Tab', memory: { privateBytes: 1024 } }],
    quit() { order.push('quit'); app.emit('quit'); done.resolve() }, exit: () => done.reject(Error('Main failed'))
  })
  load('main.js', {
    electron: {
      app, BrowserWindow, ipcMain: { handle(name, fn) { handlers[name] = fn } },
      Menu: { setApplicationMenu(menu) { assert.equal(menu, null) } },
      shell: { openExternal: async url => external.push(url) }
    },
    'node:child_process': {}, 'node:path': path, 'node:url': { pathToFileURL },
    'node:fs': { mkdtempSync: prefix => prefix + 'abc', rmSync(dir) { removed = dir } },
    'node:fs/promises': { async writeFile(name, image) { order.push(name + ' ' + image) } },
    'node:timers/promises': { async setTimeout(ms) { order.push(ms) } },
    './engine/jobs': { createEngine({ data, home }) {
      assert.equal(data, path.join('temp', 'tesseract-abc'))
      assert.equal(home, data)
      assert.equal(paths.sessionData, data)
      return { start: async () => {}, api: { state: () => 1 } }
    } }
  }, env)
  await done.promise
  assert.equal(removed, paths.userData)
  return { order, options, loaded, handlers, web, frame, request, headers, windowOpen, external }
}

test('isolated memory probe sums private MB by process type 20 seconds after load', async () => {
  const { order } = await diagnostic({ MC_MEM: 'metrics.json' })
  assert.deepEqual(order.slice(0, 3), ['load ', 20000, 'show'])
  assert.equal(order[4], 'quit')
  assert.match(order[3], /^metrics\.json /)
  assert.deepEqual(JSON.parse(order[3].slice(13)), { totalMB: 3.5, byType: { Browser: 2, Tab: 1.5 } })
})

test('screenshot waits for load, enforces local IPC and saves the captured PNG before quitting', async () => {
  const { order, options, loaded, handlers, web, frame, request, headers, windowOpen, external } =
    await diagnostic({ MC_SHOT: 'page.png', MC_SIZE: '1100x750', MC_HASH: '#sample' })
  assert.deepEqual(order, ['load sample', 1500, 'capture', 'page.png image', 'quit'])
  assert.equal(loaded, path.resolve(__dirname, '../ui/index.html'))
  assert.equal(options.width, 1100)
  assert.equal(options.height, 750)
  assert.equal(options.webPreferences.contextIsolation, true)
  assert.equal(options.webPreferences.nodeIntegration, false)
  assert.equal(options.webPreferences.sandbox, true)
  assert.equal(options.webPreferences.spellcheck, false)
  assert.equal(options.title, 'Tesseract')
  assert.equal(options.titleBarStyle, 'hidden')
  assert.equal(options.titleBarOverlay.symbolColor, '#f3f2f0')
  const state = handlers['mc:state']
  const event = { sender: web, senderFrame: frame }
  assert.equal(state(event), 1)
  assert.throws(() => state(event, 'extra'))
  assert.throws(() => state({ ...event, senderFrame: { url: frame.url } }))
  request({ url: frame.url }, result => assert.equal(result.cancel, false))
  request({ url: 'https://example.org/script.js' }, result => assert.equal(result.cancel, true))
  headers({}, result => assert.match(result.responseHeaders['Content-Security-Policy'][0], /default-src 'none'/))
  headers({}, result => assert.match(result.responseHeaders['Content-Security-Policy'][0],
    /script-src 'self'; style-src 'self' 'unsafe-inline';/))
  assert.equal(windowOpen({ url: 'https://example.org' }).action, 'deny')
  assert.equal(windowOpen({ url: 'file:///other' }).action, 'deny')
  assert.deepEqual(external, ['https://example.org'])
})

test('tray destroys and reopens one window with the same engine and fresh IPC sender', async () => {
  const app = new EventEmitter(), tray = new EventEmitter(), windows = [], messages = []
  let handlers = 0, state, update, notify, notice, starts = 0, closeNow
  let running = 1, quits = 0
  const ready = Promise.withResolvers()
  Object.assign(app, { setAppUserModelId() {}, commandLine: { appendSwitch() {} }, getPath: name => name, requestSingleInstanceLock: () => true, whenReady: async () => {},
    quit: () => { quits++ }, exit: () => ready.reject(Error('Main failed')) })
  class BrowserWindow extends EventEmitter {
    constructor() {
      super()
      windows.push(this)
      this.webContents = Object.assign(new EventEmitter(), {
        session: { webRequest: { onBeforeRequest() {}, onHeadersReceived() {} },
          setPermissionCheckHandler() {}, setPermissionRequestHandler() {} },
        setWindowOpenHandler() {}, send: (...args) => messages.push([this, ...args])
      })
    }
    async loadFile(file) { this.webContents.mainFrame = { url: pathToFileURL(file).href } }
    isMinimized() { return false }
    show() { ready.resolve() }
    focus() {}
    close() {
      let prevented = false
      this.emit('close', { preventDefault() { prevented = true } })
      if (!prevented) this.webContents.emit('will-prevent-unload')
    }
    destroy() { this.emit('closed'); app.emit('window-all-closed') }
  }
  Object.assign(tray, { setToolTip(text) { assert.equal(text, 'Tesseract') }, setContextMenu() {} })
  load('main.js', {
    electron: {
      app, BrowserWindow, Tray: class { constructor() { return tray } },
      Notification: class extends EventEmitter {
        static isSupported() { return true }
        constructor(options) { super(); assert.match(options.title, /Tesseract/); notice = this }
        show() {}
      },
      nativeImage: { createFromPath: () => ({ resize() {} }) },
      ipcMain: { handle(name, fn) { handlers++; state = fn } },
      Menu: { setApplicationMenu() {}, buildFromTemplate() {} },
      dialog: { showMessageBox: async () => ({ response: 0 }) }
    },
    'node:child_process': {}, 'node:path': path, 'node:url': { pathToFileURL },
    'node:fs': {}, 'node:fs/promises': {}, 'node:timers/promises': {},
    './engine/jobs': { createEngine(options) {
      update = options.update
      notify = options.notify
      closeNow = options.closeNow
      return { start: async () => { starts++ }, updateFile() {}, running: () => running, api: { state: () => 42 } }
    } }
  }, {})
  await ready.promise
  const event = ({ webContents: sender }) => ({ sender, senderFrame: sender.mainFrame })
  const first = event(windows[0])
  assert.equal(state(first), 42)
  assert.equal(closeNow().ok, false)
  windows[0].close()
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(state(first), 42)
  assert.equal(closeNow().ok, true)
  assert.throws(() => state(first))
  update({ type: 'state' })
  assert.equal(messages.length, 0)
  notify({ title: 'Work', status: 'done' })
  notice.emit('click')
  tray.emit('click')
  assert.equal(windows.length, 2)
  assert.equal(starts, 1)
  assert.equal(handlers, 1)
  assert.throws(() => state(first))
  assert.equal(state(event(windows[1])), 42)
  update({ type: 'state' })
  assert.equal(messages[0][0], windows[1])
  assert.equal(quits, 0)
  running = 0
  let prevented = false
  app.emit('before-quit', { preventDefault() { prevented = true } })
  assert.equal(prevented, true)
  assert.equal(quits, 0)
  assert.equal(state(event(windows[1])), 42)
  windows[1].close()
  assert.equal(quits, 0)
  assert.equal(closeNow().ok, true)
  assert.equal(quits, 1)
})

test('hidden startup, packaged login, native theme, quiet sound and both automatic closing preferences', async () => {
  const tray = new EventEmitter(), app = new EventEmitter(), nativeTheme = new EventEmitter()
  const windows = [], login = [], notices = []
  const settings = { startHidden: true, openAtLogin: true, theme: 'system', closeAction: 'tray' }
  let options, stops = 0, quits = 0
  Object.assign(app, { isPackaged: true, setLoginItemSettings: item => login.push(item.openAtLogin),
    getPath: name => name, requestSingleInstanceLock: () => true, whenReady: async () => {},
    setAppUserModelId() {}, commandLine: { appendSwitch() {} }, quit() { quits++ }, exit() { assert.fail('Main failed') } })
  Object.assign(tray, { setToolTip() {}, setContextMenu() {} })
  class BrowserWindow extends EventEmitter {
    constructor() {
      super()
      windows.push(this)
      this.webContents = Object.assign(new EventEmitter(), { setWindowOpenHandler() {}, send() {},
        session: { webRequest: { onBeforeRequest() {}, onHeadersReceived() {} },
          setPermissionCheckHandler() {}, setPermissionRequestHandler() {} } })
    }
    async loadFile() {}
    setTitleBarOverlay(value) { this.titleBar = value }
    isMinimized() { return false }
    show() {}
    focus() {}
    close() {
      this.emit('close', { preventDefault() { assert.fail('Unexpected prompt') } })
      this.emit('closed')
    }
  }
  load('main.js', {
    electron: { app, BrowserWindow, nativeTheme, Tray: class { constructor() { return tray } },
      nativeImage: { createFromPath: () => ({ resize() {} }) }, Menu: { setApplicationMenu() {}, buildFromTemplate() {} },
      Notification: class extends EventEmitter {
        static isSupported() { return true }
        constructor(value) { super(); notices.push(value) }
        show() {}
      } },
    'node:child_process': {}, 'node:path': path, 'node:url': { pathToFileURL },
    'node:fs': { existsSync: () => false }, 'node:fs/promises': {}, 'node:timers/promises': {},
    './engine/jobs': { createEngine(value) {
      options = value
      return { api: {}, settings, start: async () => {}, updateFile() {}, running: () => 1, stopAll: async () => { stops++; return true } }
    } }
  }, {})
  const tick = () => new Promise(resolve => setImmediate(resolve))
  await tick()
  assert.deepEqual(login, [true])
  assert.equal(nativeTheme.themeSource, 'system')
  assert.equal(windows.length, 0)
  assert.equal(options.windowOpen(), false)
  options.notify({ status: 'warning', title: 'Usage', silent: true })
  assert.equal(notices[0].silent, true)
  tray.emit('click')
  await tick()
  windows[0].close()
  assert.equal(stops, 0)
  assert.equal(quits, 0)
  settings.closeAction = 'quit'
  settings.theme = 'light'
  options.update({ type: 'state' })
  assert.equal(nativeTheme.themeSource, 'light')
  nativeTheme.shouldUseDarkColors = false
  nativeTheme.emit('updated')
  tray.emit('click')
  await tick()
  nativeTheme.emit('updated')
  assert.equal(windows[1].titleBar.symbolColor, '#222120')
  windows[1].close()
  await tick()
  assert.equal(stops, 1)
  assert.equal(quits, 1)
})

