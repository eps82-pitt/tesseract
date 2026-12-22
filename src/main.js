'use strict'

const { app, BrowserWindow, Menu, Tray, Notification, dialog, ipcMain, shell, nativeImage, safeStorage, nativeTheme } = require('electron')
const { spawn, execFile } = require('node:child_process')
const path = require('node:path')
const fs = require('node:fs/promises')
const { existsSync, mkdtempSync, rmSync } = require('node:fs')
const { pathToFileURL } = require('node:url')
const { setTimeout: wait } = require('node:timers/promises')
const { setFlagsFromString } = require('node:v8')
const { createEngine } = require('./engine/jobs')

const page = path.join(__dirname, '..', 'ui', 'index.html')
const pageUrl = pathToFileURL(page).href
const shot = process.env.MC_SHOT
const mem = process.env.MC_MEM
const diagnostic = shot || mem
const icon = path.join(__dirname, 'icon.png')
let win, tray, engine, relaunch = false, exiting = false, asking = false, blocked = false, action = ''

// Memory: small V8 heaps, and plain drawing, which this quiet interface does not need the graphics card for.
const heap = '--optimize-for-size --max-semi-space-size=1'
setFlagsFromString('--optimize-for-size')
app.commandLine.appendSwitch('js-flags', heap)
app.commandLine.appendSwitch('disable-gpu')

app.setAppUserModelId('local.tesseract.app')

if (diagnostic) {
  const temp = mkdtempSync(path.join(app.getPath('temp'), 'tesseract-'))
  app.setPath('userData', temp)
  app.setPath('sessionData', temp)
  app.once('quit', () => {
    try { rmSync(temp, { recursive: true, force: true }) } catch { /* Chromium may still hold cache files. */ }
  })
}

function fatal(err) {
  console.error(err)
  app.exit(1)
}

function show() {
  if (exiting || !tray) return
  if (!win) return createWindow().catch(fatal)
  if (win.isMinimized()) win.restore()
  win.show()
  win.focus()
}

function notify(job) {
  if (win?.isFocused() || diagnostic || !Notification.isSupported()) return
  const title = { done: 'Task finished', failed: 'Task failed', 'needs-you': 'Your input is needed', warning: 'Usage limit warning' }[job.status]
  if (!title) return
  const notice = new Notification({ title: 'Tesseract · ' + title, body: job.title, icon, silent: !!job.silent })
  notice.on('click', show)
  notice.show()
}

function secure(contents) {
  const policy = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; style-src-attr 'unsafe-inline'; " +
    "img-src 'self' data:; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
  contents.session.webRequest.onHeadersReceived((details, done) => {
    done({ responseHeaders: { ...details.responseHeaders, 'Content-Security-Policy': [policy] } })
  })
  const ui = pathToFileURL(path.dirname(page) + path.sep).href
  contents.session.webRequest.onBeforeRequest(({ url }, done) => {
    done({ cancel: !url.startsWith(ui) && !url.startsWith('data:image/') })
  })
  contents.session.setPermissionCheckHandler(() => false)
  contents.session.setPermissionRequestHandler((_contents, _permission, answer) => answer(false))
  function external(url) {
    if (URL.canParse(url) && new URL(url).protocol === 'https:') shell.openExternal(url).catch(console.error)
  }
  contents.on('will-navigate', (event, url) => { event.preventDefault(); external(url) })
  contents.setWindowOpenHandler(({ url }) => { external(url); return { action: 'deny' } })
  contents.on('will-attach-webview', event => event.preventDefault())
}

async function chooseAction() {
  asking = true
  try {
    const { response } = await dialog.showMessageBox(win, {
      type: 'question', message: 'Tasks or updates are still running',
      detail: 'Keep Tesseract in the tray to let them finish, or stop them and quit.',
      buttons: ['Keep running in tray', 'Stop them and quit', 'Cancel'], defaultId: 0, cancelId: 2
    })
    if (response === 2) return
    action = response === 0 ? 'tray' : 'stop'
    win.close()
  } finally { asking = false }
}

async function closed() {
  win = null
  const choice = action
  action = ''
  blocked = false
  if (diagnostic || choice === 'tray') return
  // Only stop tasks after the page allowed closing, including any unsaved edits.
  if (choice === 'stop') {
    const stopped = await engine.stopAll()
    if (!stopped && engine.running()) {
      dialog.showErrorBox('Tasks still running', 'Could not stop all tasks. Try again before quitting.')
      return show()
    }
  }
  relaunch = choice === 'restart'
  exiting = true
  app.quit()
}

// Windows draws its own buttons over the page, which shows through behind them.
const titleBar = () => ({ color: '#00000000', height: 36,
  symbolColor: nativeTheme?.shouldUseDarkColors === false ? '#222120' : '#f3f2f0' })

async function createWindow() {
  const size = shot && /^(\d{1,5})x(\d{1,5})$/i.exec(process.env.MC_SIZE)
  win = new BrowserWindow({
    width: Number(size?.[1]) || 1360, height: Number(size?.[2]) || 860, useContentSize: true,
    minWidth: 760, minHeight: 560, backgroundColor: '#161514', show: false, title: 'Tesseract', icon,
    titleBarStyle: 'hidden', titleBarOverlay: titleBar(),
    webPreferences: { preload: path.join(__dirname, 'preload.js'), contextIsolation: true,
      nodeIntegration: false, sandbox: true, spellcheck: false, backgroundThrottling: !diagnostic }
  })
  const contents = win.webContents
  secure(contents)
  win.on('page-title-updated', event => event.preventDefault())
  win.on('closed', closed)
  win.on('focus', () => engine.recheck())
  win.on('close', event => {
    if (diagnostic || exiting || (action && !blocked)) return
    blocked = false
    action = ''
    if (engine.running()) {
      const choice = engine.settings?.closeAction
      if (choice === 'tray' || choice === 'quit') {
        action = choice === 'tray' ? 'tray' : 'stop'
        return
      }
      event.preventDefault()
      if (!asking) chooseAction().catch(console.error)
    }
  })
  contents.on('will-prevent-unload', () => {
    blocked = true
  })
  await win.loadFile(page, { hash: (process.env.MC_HASH || '').replace(/^#/, '') })
  if (!diagnostic) return show()
  const measurement = mem && wait(20000)
  if (mem) win.showInactive()
  if (shot) {
    await wait(1500)
    const image = await contents.capturePage()
    if (image.isEmpty()) throw Error('Page capture failed')
    await fs.writeFile(shot, image.toPNG())
  }
  if (mem) {
    await measurement
    const byType = {}
    let totalMB = 0
    for (const { type, memory } of app.getAppMetrics()) {
      const mb = memory.privateBytes / 1024
      byType[type] = (byType[type] || 0) + mb
      totalMB += mb
    }
    await fs.writeFile(mem, JSON.stringify({ totalMB, byType }, null, 2))
  }
  app.quit()
}

function isLocalOnly(port) {
  return new Promise(resolve => {
    const file = path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'netstat.exe')
    execFile(file, ['-ano'], { windowsHide: true, timeout: 5000 }, (err, text) => {
      if (err) return resolve(false)
      const listeners = text.split(/\r?\n/).map(line => line.trim().split(/\s+/))
        .filter(([type, local, remote]) => type === 'TCP' && local?.endsWith(':' + port) && remote?.endsWith(':0'))
      resolve(listeners.length > 0 && listeners.every(([, local]) => local === '127.0.0.1:' + port))
    })
  })
}

const json = [{ name: 'Tesseract settings', extensions: ['json'] }]
const settingsFile = file => file && /\.json$/i.test(file) && !/^(?:\.env|\.?credentials|auth\.|accounts\.|tokens?\.)/i.test(path.basename(file))

async function start() {
  Menu.setApplicationMenu(null)
  const data = app.getPath('userData')
  engine = createEngine({
    data, safeStorage, diagnostic, isLocalOnly, appVersion: app.getVersion?.(), packaged: !!app.isPackaged,
    installed: !!app.isPackaged && existsSync(path.join(path.dirname(process.execPath), 'Uninstall Tesseract.exe')),
    restart() {
      action = 'restart'
      win.close()
    },
    loginItem: openAtLogin => app.setLoginItemSettings({ openAtLogin }),
    openDashboard: () => shell.openExternal('http://127.0.0.1:20128/'),
    async saveExport(text) {
      const { filePath } = await dialog.showSaveDialog(win, { defaultPath: 'Tesseract.json', filters: json })
      if (!settingsFile(filePath)) return false
      await fs.writeFile(filePath, text, { mode: 0o600 })
      return true
    },
    async readImport() {
      const { filePaths } = await dialog.showOpenDialog(win, { properties: ['openFile'], filters: json })
      const file = filePaths[0]
      if (!settingsFile(file)) return
      const stat = await fs.lstat(file)
      if (!stat.isFile() || stat.nlink !== 1 || stat.size > 4 * 1024 * 1024) throw Error('Invalid settings file')
      return fs.readFile(file, 'utf8')
    },
    home: diagnostic ? data : app.getPath('home'), spawn, execFile,
    // The first window is created after engine startup, before that there is no tray.
    windowOpen: () => !diagnostic && (!!win || (!tray && !engine?.settings?.startHidden)),
    async pickFolder() {
      const result = await dialog.showOpenDialog(win, { properties: ['openDirectory'] })
      return result.filePaths[0]
    },
    async pickFiles() {
      const result = await dialog.showOpenDialog(win, { properties: ['openFile', 'multiSelections'] })
      return result.filePaths
    },
    closeNow() {
      if (!win || !blocked) return { ok: false, error: 'There is no pending close request.' }
      blocked = false
      // A waiting task can start while the page asks about unsaved text.
      if (engine.running() && !action) {
        const choice = engine.settings?.closeAction
        if (choice !== 'tray' && choice !== 'quit') {
          chooseAction().catch(console.error)
          return { ok: true }
        }
        action = choice === 'tray' ? 'tray' : 'stop'
      }
      win.destroy()
      return { ok: true }
    },
    openFolder: folder => shell.openPath(folder),
    update(event) {
      if (event.type === 'state' && nativeTheme && engine?.settings) nativeTheme.themeSource = engine.settings.theme
      win?.webContents.send('mc:update', event)
    }, notify
  })
  for (const [name, method] of Object.entries(engine.api)) {
    ipcMain.handle('mc:' + name, (event, ...args) => {
      const contents = win?.webContents
      if (!contents || event.sender !== contents || event.senderFrame !== contents.mainFrame ||
        event.senderFrame.url.split('#')[0] !== pageUrl || args.length !== method.length) {
        throw Error('Invalid request')
      }
      return method(...args)
    })
  }
  app.on('will-quit', () => {
    const update = engine.updateFile()
    engine.close()
    tray?.destroy()
    // Windows does not send this event while shutting down, so an install is never cut off by that.
    if (update) spawn(update, ['/S', '/currentuser', '--updated', ...(relaunch ? ['--force-run'] : [])], { detached: true, stdio: 'ignore' }).unref()
  })
  await engine.start()
  if (!diagnostic) {
    if (nativeTheme) {
      nativeTheme.themeSource = engine.settings.theme
      nativeTheme.on('updated', () => win?.setTitleBarOverlay(titleBar()))
    }
    if (app.isPackaged) app.setLoginItemSettings({ openAtLogin: engine.settings.openAtLogin })
    tray = new Tray(nativeImage.createFromPath(icon).resize({ width: 16, height: 16 }))
    tray.setToolTip('Tesseract')
    tray.on('click', show)
    tray.setContextMenu(Menu.buildFromTemplate([
      { label: 'Show Tesseract', click: show },
      { label: 'Quit', click: () => app.quit() }
    ]))
    // The engine and tray outlive a deliberately destroyed window.
    app.on('window-all-closed', () => {})
    app.on('before-quit', event => {
      if (exiting || (!win && !engine.running())) return
      event.preventDefault()
      if (!win && ['tray', 'quit'].includes(engine.settings?.closeAction)) {
        action = 'stop'
        closed().catch(fatal)
        return
      }
      if (!win) return show()?.then(() => win?.close())
      if (engine.running() && engine.settings?.closeAction === 'tray') action = 'stop'
      win?.close()
    })
  }
  if (diagnostic || !engine.settings?.startHidden) await createWindow()
}

if (!diagnostic && !app.requestSingleInstanceLock()) app.quit()
else {
  app.on('second-instance', show)
  app.on('activate', show)
  app.whenReady().then(start).catch(fatal)
}
