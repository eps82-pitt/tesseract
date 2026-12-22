'use strict';
const terminalPanel = (() => {
  const panel = $('#terminal'), grip = $('#term-grip'), tabs = $('#shells'), screens = $('#screens');
  const error = $('#term-error'), add = $('#add-shell'), toggleButton = $('#toggle-shell');
  const sessions = new Map();
  const exitHooks = new Map();
  let loading, restored = false, opening = false, current, previous, early, appearance;
  let height = Number(storage('terminalHeight')) || 280;

  function load(name) {
    return new Promise((resolve,reject) => {
      const css = name.endsWith('.css');
      const el = create(css ? 'link' : 'script');
      if (css) { el.rel = 'stylesheet'; el.href = 'vendor/' + name; }
      else el.src = 'vendor/' + name;
      el.onload = resolve;
      el.onerror = () => {
        el.remove();
        loading = null;
        reject(new Error('Couldn’t load the terminal. Try again.'));
      };
      document.head.append(el);
    });
  }
  function colors() {
    const style = getComputedStyle(document.documentElement);
    const color = key => style.getPropertyValue('--' + key).trim();
    const size = Number(data?.settings?.terminalFontSize);
    return {
      fontSize:Number.isInteger(size) && size >= 10 && size <= 24 ? size : Math.round(parseFloat(style.fontSize)*.93),
      theme:{background:color('pane'),foreground:color('text'),cursor:color('text'),cursorAccent:color('pane'),
        selectionBackground:color('edge'),red:color('red'),green:color('green'),yellow:color('attention')}
    };
  }
  function theme() {
    const key = [resolvedTheme(), data.settings.accent || 'blue', data.settings.textSize, data.settings.terminalFontSize || 14].join(':');
    if (appearance === key) return;
    appearance = key;
    for (const {term} of sessions.values()) term.options = colors();
    fit();
  }
  function fit() {
    if (!current || panel.hidden || !screens.clientHeight) return;
    current.fit.fit();
  }
  new ResizeObserver(fit).observe(screens);
  function resize(value) {
    const max = Math.max(120,Math.floor(innerHeight*.65));
    height = Math.max(120,Math.min(max,value));
    panel.style.height = height + 'px';
    grip.setAttribute('aria-valuemin',120);
    grip.setAttribute('aria-valuemax',max);
    grip.setAttribute('aria-valuenow',panel.offsetHeight);
  }
  grip.onpointerdown = e => grip.setPointerCapture(e.pointerId);
  grip.onpointermove = e => {
    if (grip.hasPointerCapture(e.pointerId)) resize(innerHeight-e.clientY);
  };
  grip.onlostpointercapture = () => storage('terminalHeight',height);
  grip.onkeydown = e => {
    if (!['ArrowUp','ArrowDown'].includes(e.key)) return;
    e.preventDefault();
    resize(panel.offsetHeight + (e.key === 'ArrowUp' ? 24 : -24));
    storage('terminalHeight',height);
  };
  addEventListener('resize',() => { if (!panel.hidden) resize(height); });

  function select(session,focus = true) {
    if (current) {
      current.screen.hidden = true;
      current.button.setAttribute('aria-pressed','false');
    }
    current = session;
    session.button.setAttribute('aria-pressed','true');
    session.screen.hidden = false;
    session.button.scrollIntoView({block:'nearest',inline:'nearest'});
    fit();
    if (focus && !panel.hidden) session.term.focus();
  }
  function remove(session) {
    const focus = session.screen.contains(document.activeElement) || session.tab.contains(document.activeElement);
    sessions.delete(session.id);
    session.term.dispose();
    session.screen.remove();
    session.tab.remove();
    if (session === current) {
      current = null;
      if (sessions.size) select([...sessions.values()].at(-1),focus);
      else if (focus) add.focus();
    }
    add.disabled = opening || sessions.size >= 8;
  }
  function openLink(e,url) {
    e.preventDefault();
    if (e.ctrlKey) external(url,url).click();
  }
  function attachLinks(term) {
    term.registerLinkProvider({
      provideLinks(line,callback) {
        const text = term.buffer.active.getLine(line-1)?.translateToString(true) || '';
        const links = [];
        for (const match of text.matchAll(/https:\/\/[^\s<>"']+/gi)) {
          const url = match[0].replace(/[.,;)]+$/,'');
          links.push({text:url,activate:openLink,range:{
            start:{x:match.index+1,y:line},end:{x:match.index+url.length,y:line}
          }});
        }
        callback(links);
      }
    });
  }
  function make(project) {
    const screen = create('div','screen'), tab = create('div','shell-tab');
    const button = create('button'), close = iconButton('close','Close terminal');
    const label = create('span','',projectName(project));
    button.append(icon('run'),label);
    tab.append(button,close);
    screens.append(screen);
    const term = new window.Terminal({
      ...colors(),fontFamily:'"Cascadia Mono", Consolas, monospace',minimumContrastRatio:4.5,
      linkHandler:{activate:openLink,allowNonHttpProtocols:false},scrollback:3000
    });
    const fit = new window.FitAddon.FitAddon();
    term.loadAddon(fit);
    term.open(screen);
    fit.fit();
    const session = {project,screen,tab,button,term,fit};
    function title(value) {
      // Windows names a new shell after its program's path, which says nothing useful.
      write(label,!value || /^[a-z]:\\.*\.exe$/i.test(value) || value === 'PowerShell' ? session.name || projectName(project) : value);
      button.title = label.textContent + ' · ' + project;
      close.setAttribute('aria-label','Close terminal · ' + label.textContent);
    }
    session.title = title;
    term.onTitleChange(title);
    attachLinks(term);
    button.onclick = () => select(session);
    close.onclick = async () => {
      const response = await attempt(() => bridge.termClose(session.id),false,error);
      if (response !== null && sessions.has(session.id)) remove(session);
    };
    function paste() {
      attempt(async () => {
        const text = await navigator.clipboard.readText();
        if (sessions.has(session.id)) term.paste(text);
      },false,error);
    }
    screen.oncontextmenu = e => { e.preventDefault(); term.focus(); paste(); };
    term.attachCustomKeyEventHandler(e => {
      // The page handles this one, also when the user has chosen another key.
      if (matchesShortcut(e, data?.settings?.shortcuts?.terminal || fallbackShortcuts.terminal)) return false;
      if (!e.ctrlKey) return true;
      const key = e.key.toLowerCase();
      const copy = key === 'c' && term.hasSelection();
      if (!copy && key !== 'v') return true;
      if (e.type === 'keydown') {
        e.preventDefault();
        if (copy) attempt(() => navigator.clipboard.writeText(term.getSelection()),false,error);
        else paste();
      }
      return false;
    });
    return session;
  }
  function connect(session,{id,title,buffer,ended,code}) {
    const {term,tab} = session;
    Object.assign(session,{ended,code});
    session.id = id;
    session.title(title);
    sessions.set(id,session);
    tabs.append(tab);
    if (buffer) term.write(buffer);
    term.onData(data => attempt(() => bridge.termInput({id,data}),false,error));
    term.onResize(({cols,rows}) => attempt(() => bridge.termResize({id,cols,rows}),false,error));
    select(session,false);
    if (buffer != null) attempt(() => bridge.termResize({id,cols:term.cols,rows:term.rows}),false,error);
  }
  function update(event) {
    const session = sessions.get(event.id);
    if (!session) { early?.push(event); return; }
    if (event.type === 'term') session.term.write(event.data);
    else {
      if (event.keep) session.ended = true;
      const hook = exitHooks.get(event.id);
      exitHooks.delete(event.id);
      if (!event.keep) remove(session);
      if (hook) hook(event.code);
      if (!sessions.size && !hook && !session.ended) write(error,'Terminal closed' + (event.code ? ' (exit code ' + event.code + ')' : '') + '. Use + to start another.');
    }
  }
  async function ensureReady() {
    loading ||= Promise.all([load('xterm.css'),load('xterm.js'),load('addon-fit.js')]);
    await loading;
    if (!restored) {
      const list = await bridge.terminals();
      if (!Array.isArray(list)) throw new Error(list?.error || 'Couldn’t restore the terminals.');
      for (const item of list) connect(make(item.project),item);
      restored = true;
    }
  }
  async function start(runSaved = false, targetProject) {
    if (opening) return;
    const project = targetProject || filter || currentProject;
    opening = add.disabled = true;
    await attempt(async () => {
      const had = sessions.size;
      await ensureReady();
      if (!runSaved && !had && sessions.size) return;
      if (!project) throw new Error('Open a project to start a terminal.');
      const session = make(project);
      early = [];
      const {cols,rows} = session.term;
      const payload = {project,cols,rows,shell:data.settings.shell || undefined};
      if (runSaved) payload.run = true;
      const result = await attempt(() => bridge.termOpen(payload),false,error);
      if (!result?.ok) {
        session.term.dispose();
        session.screen.remove();
        return;
      }
      connect(session,result);
      early.forEach(update);
    },false,error);
    early = null;
    opening = false;
    add.disabled = sessions.size >= 8;
    if (!panel.hidden && panel.contains(document.activeElement)) current?.term.focus();
  }
  async function attach({id,title}, onExit) {
    if (!id) return;
    if (typeof onExit === 'function') exitHooks.set(id, onExit);
    if (panel.hidden) {
      previous = document.activeElement;
      panel.hidden = false;
      toggleButton.setAttribute('aria-expanded','true');
      resize(height);
    }
    await attempt(async () => {
      await ensureReady();
      const existing = sessions.get(id);
      if (existing) {
        select(existing, true);
        if (existing.ended && exitHooks.has(id)) update({type:'term-exit',id,code:existing.code,keep:true});
        return;
      }
      // A quick command can finish while its tab is still being prepared.
      early ||= [];
      const seen = early;
      const list = await bridge.terminals();
      const item = Array.isArray(list) ? list.find(s => s.id === id) : null;
      const project = item?.project || filter || currentProject || data.settings.projectsFolder;
      const session = make(project);
      session.name = title;
      connect(session, item || {id, title:title || 'Command', buffer:''});
      select(session, true);
      if (!opening) early = null;
      const ended = item?.ended ? {type:'term-exit',id,code:item.code,keep:true} : seen.find(e => e.id === id && e.type === 'term-exit');
      if (ended && exitHooks.has(id)) update(ended);
    },false,error);
  }
  async function runCommand(project) {
    if (panel.hidden) {
      previous = document.activeElement;
      panel.hidden = false;
      toggleButton.setAttribute('aria-expanded','true');
      resize(height);
    }
    return start(true, project);
  }
  function toggle() {
    panel.hidden = !panel.hidden;
    toggleButton.setAttribute('aria-expanded',!panel.hidden);
    if (panel.hidden) {
      (previous?.isConnected && previous.offsetWidth ? previous : toggleButton).focus({preventScroll:true});
      return;
    }
    previous = document.activeElement;
    resize(height);
    if (current) select(current);
    else { grip.focus(); return start(); }
  }
  toggleButton.onclick = $('#hide-shell').onclick = toggle;
  add.onclick = () => { grip.focus(); start(); };
  return {toggle,theme,update,attach,runCommand};
})();
