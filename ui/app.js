'use strict';
const bridge = window.sampleMC || window.mc;
const $ = selector => document.querySelector(selector);
const create = (tag, className, text) => {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text != null) el.textContent = text;
  return el;
};
function write(el, value) {
  if (el.textContent !== value) el.textContent = value;
}
function storage(key, value) {
  try {
    if (value === undefined) return localStorage.getItem('mc.' + key);
    localStorage.setItem('mc.' + key, value);
  } catch { /* Layout preferences are optional. */ }
}

// Only fixed, local shapes enter the icons.
const paths = {
  clock:'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18ZM12 7v5l3 2',
  sidebar:'M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM9 4v16',
  plus:'M5 12h14M12 5v14',
  dots:'M5 12h.3M12 12h.3M19 12h.3',
  mic:'M9 6a3 3 0 0 1 6 0v5a3 3 0 0 1-6 0ZM5 11a7 7 0 0 0 14 0M12 18v3',
  clip:'m20 11-8 8a6 6 0 0 1-8-8l9-9a4 4 0 0 1 6 6l-9 9a2 2 0 0 1-3-3l8-8',
  branch:'M6 4v12m0 0a3 3 0 1 0 0 6 3 3 0 0 0 0-6Zm0 0c0-6 12-1 12-9m0 0a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z',
  refresh:'M20 4v6h-6M4 20v-6h6M5 9a8 8 0 0 1 15 1M4 14a8 8 0 0 0 15 1',
  bell:'M5 10a7 7 0 1 1 14 0q0 4 2 6v1H3v-1q2-2 2-6ZM10 20q2 2 4 0',
  grid:'M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z',
  folder:'M3 7V6q0-2 2-2h5l2 3h7q2 0 2 2v9q0 2-2 2H5q-2 0-2-2ZM3 9h18',
  settings:'M10 3h4l.8 2.4 2 .9 2.4-.9 2 3.4-1.8 2v2.4l1.8 2-2 3.4-2.4-.9-2 .9L14 21h-4l-.8-2.4-2-.9-2.4.9-2-3.4 1.8-2v-2.4l-1.8-2 2-3.4 2.4.9 2-.9ZM15.4 12a3.4 3.4 0 1 1-6.8 0 3.4 3.4 0 1 1 6.8 0',
  down:'m6 9 6 6 6-6', right:'m9 6 6 6-6 6', up:'M12 20V4m-7 7 7-7 7 7',
  close:'M6 6l12 12M6 18 18 6', stop:'M5 5h14v14H5z',
  external:'M13 4h7v7M20 4 10 14M9 5H6q-2 0-2 2v11q0 2 2 2h11q2 0 2-2v-3',
  done:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M8 12l3 3 5-6',
  running:'M12 3a9 9 0 1 1-8.5 6',
  queued:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 7v5l3 2',
  failed:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 7v6m0 3v.3',
  question:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M9 9a3 3 0 1 1 4 3q-1 .4-1 1.5m0 3v.1',
  approval:'M5 10h14v11H5zM8 10V7a4 4 0 1 1 8 0v3',
  blocked:'M5 10h14v11H5zM8 10V7a4 4 0 1 1 8 0v3',
  file:'M5 3h9l5 5v13H5zM14 3v6h5M9 13h6M9 17h4',
  read:'M3 5q4-2 9 1 5-3 9-1v14q-4-2-9 1-5-3-9-1zM12 6v14',
  edit:'m4 16 12-12 4 4L8 20l-5 1ZM14 6l4 4',
  run:'m5 6 6 6-6 6m8 0h6', search:'M16 10A6 6 0 1 1 4 10a6 6 0 1 1 12 0m-1 5 6 6',
  handoff:'M5 4v8q0 4 4 4h11m-5-5 5 5-5 5', say:'M4 4h16v13H9l-5 4z',
  shield:'M12 3 5 6v6c0 4.5 3 8 7 9 4-1 7-4.5 7-9V6l-7-3Z',
  sliders:'M4 6h10m4 0h2M4 12h4m4 0h8M4 18h12m4 0h0M14 4v4M8 10v4M16 16v4',
  palette:'M12 3a9 9 0 1 0 0 18h1.5a2 2 0 0 0 0-4H12a2 2 0 0 1 0-4h4a5 5 0 0 0-4-10ZM7.5 10h.1M10.5 7h.1M14.5 7h.1',
  terminal:'M4 5h16v14H4zM8 10l3 2-3 2M13 14h3',
  key:'M14 10a4 4 0 1 1-8 0 4 4 0 0 1 8 0Zm0 0h7v3m-3-3v2',
  history:'M3 12a9 9 0 1 0 3-6.7L3 8m0-5v5h5M12 7v5l3 2',
  trash:'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6',
  play:'m7 5 12 7-12 7V5Z',
  limit:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 7v5l3 2'
};
function icon(name) {
  const node = create('i', 'glyph');
  if (!Object.hasOwn(paths,name)) return node;
  const svg = document.createElementNS('http://www.w3.org/2000/svg','svg');
  const path = document.createElementNS(svg.namespaceURI,'path');
  svg.setAttribute('viewBox','0 0 24 24');
  svg.setAttribute('aria-hidden','true');
  path.setAttribute('d',paths[name]);
  svg.append(path);
  node.append(svg);
  return node;
}
document.querySelectorAll('[data-icon]').forEach(el => el.prepend(icon(el.dataset.icon)));
const logos = ['claude','codex','copilot','gemini','grok','perplexity','kimi','opencode'];
const modeKeys = {claude:'claudeMode',codex:'codexMode',gemini:'geminiMode',copilot:'copilotEdits',
  grok:'grokMode',perplexity:'perplexityMode',kimi:'kimiMode',opencode:'opencodeMode'};
// A chat can go on with another agent.
function remark(el,id) {
  if (el.dataset.agent !== id) el.replaceWith(mark(id));
}
function mark(id) {
  const el = create('i', 'mark');
  el.dataset.agent = id;
  if (logos.includes(id)) {
    el.classList.add(id);
    const logo = create('img');
    logo.src = 'logos/' + id + '.svg';
    logo.alt = '';
    el.append(logo);
  } else if (id === 'free') el.append(icon('key'));
  return el;
}

// Keep the original controls, selections and expanded details during updates.
function place(parent, el, before) {
  if (before === el) return;
  if (parent.moveBefore && el.isConnected && parent.isConnected) parent.moveBefore(el, before);
  else parent.insertBefore(el, before);
}
function sync(parent, items, key, build, update) {
  const old = new Map(Array.from(parent.children, el => [el.key, el]));
  let next = parent.firstElementChild;
  for (const item of items) {
    const id = key(item);
    const el = old.get(id) || build(item);
    el.key = id;
    old.delete(id);
    update(el, item);
    place(parent, el, next);
    next = el.nextElementSibling;
  }
  old.forEach(el => el.remove());
}

const clock = new Intl.DateTimeFormat('en', {hour:'numeric',minute:'2-digit'});
const date = value => new Date(value).getTime();
function duration(ms) {
  const mins = Math.floor(ms/60000);
  if (mins < 1) return 'Just now';
  if (mins < 60) return mins + ' min';
  if (mins < 1440) return Math.floor(mins/60) + ' hr';
  return Math.floor(mins/1440) + ' d';
}
// A task waiting for permission is still running.
const needsYou = j => j.status === 'needs-you' || j.need?.kind === 'approval' || (j.status === 'running' && !!j.stuck);
const timestamp = j => j.status === 'running' ? j.started : j.ended || j.lastActivity;
function age(j) {
  const time = duration(Date.now() - date(timestamp(j)));
  return time === 'Just now' ? time : time + (j.status === 'running' ? '' : ' ago');
}
function idle(j) {
  const ms = Date.now() - date(j.lastActivity || j.started);
  return j.status === 'running' && !j.need && ms >= 300000 ? 'No activity for ' + duration(ms) : '';
}
// One line without Markdown. A shortened line can end inside a link.
const plain = text => text.replace(/^#{1,6}\s+/gm,'').replace(/\[([^\]]+)\]\([^)]*\)?/g,'$1').replace(/\*\*|\x60/g,'');
function preview(j) {
  if (j.status === 'queued') return j.now || 'Waiting for a free slot';
  if (j.need) return j.need.text;
  if (j.stuck) return j.stuck.message;
  if (j.status === 'running') return idle(j) || j.now || 'Starting…';
  return plain((j.result || j.now || j.steps.at(-1)?.text || 'No result').trim().split('\n')[0]);
}
function stateLabel(el, j) {
  const check = j.status === 'done' && {running:'checking',failed:'check-failed',timeout:'check-timeout'}[j.check?.state];
  const name = check || j.need?.kind || (j.stuck && j.status === 'running' ? 'stuck' :
    j.interrupted && j.status === 'stopped' ? 'interrupted' : j.status);
  const label = {done:'Done',running:'Running',queued:'Queued',question:'Needs a choice',approval:'Needs approval',
    limit:'Limit reached',stuck:'May be stuck','needs-you':'Needs you',failed:'Failed',stopped:'Stopped',interrupted:'Interrupted',
    checking:'Checking…','check-failed':'Checks failed','check-timeout':'Checks took too long'}[name];
  if (el.dataset.state === name) return;
  el.dataset.state = name;
  const tone = check && (check === 'checking' ? 'running' : 'failed');
  el.className = 'state ' + (tone || (needsYou(j) ? 'waiting' : j.status));
  el.replaceChildren(icon(tone || (name === 'stuck' ? 'bell' : ['stopped','interrupted'].includes(name) ? 'stop' : name)), label || 'Needs you');
}

let data, selected, filter = '', left = date(bridge.left || storage('left') || Date.now());
// Typed text is saved as it is typed: closing for an update need not warn the page.
function savedMap(key) {
  try { return new Map(JSON.parse(storage(key) || '[]')); }
  catch { return new Map(); }
}
function saveMap(key,map) {
  storage(key,JSON.stringify([...map].slice(-30).map(([id,text]) => [id,text.slice(0,20000)])));
}
const jobs = new Map(), rows = new Map(), drafts = savedMap('replies');
const projectName = path => data.projects.find(p => p.path === path)?.name || path.split(/[\\/]/).pop();
const agentName = id => data.agents.find(a => a.id === id)?.name || id;
function modelName(job) {
  const agent = data.agents.find(a => a.id === job.agent);
  const name = agent?.models.find(m => m.id === job.model)?.name || job.model;
  return name?.startsWith(agentName(job.agent)) ? name : [agentName(job.agent),name].filter(Boolean).join(' ');
}
const narrow = matchMedia('(max-width: 1049px)');
function alertUser(message) {
  const alert = $('dialog[open] [role=alert]');
  if (alert) {
    alert.hidden = false;
    write(alert,message);
  } else {
    write($('#notice span'), message);
    $('#notice').hidden = false;
  }
}
$('#notice button').onclick = () => $('#notice').hidden = true;
async function attempt(action, canCancel = false, errorBox, allowConflict = false) {
  if (errorBox) write(errorBox,'');
  try {
    const response = await action();
    if (allowConflict && response?.conflict) return response;
    if (response?.ok === false && !(canCancel && !response.error)) throw new Error(response.error || 'Couldn’t complete that action. Try again.');
    return response;
  } catch (error) {
    const text = error.message || 'Couldn’t connect. Try again.';
    if (errorBox) write(errorBox,text);
    else alertUser(text);
    return null;
  }
}
function promptText({ title, label, initial = '', okLabel = 'Save' }) {
  const dialog = $('#prompt-dialog');
  if (dialog.open) return Promise.resolve(null);
  write($('#prompt-dialog-title'), title);
  write($('#prompt-dialog-label'), label);
  write($('#prompt-dialog-ok'), okLabel);
  const input = $('#prompt-dialog-input');
  const error = $('#prompt-dialog-error');
  input.value = initial;
  error.hidden = true;
  write(error, '');
  dialog.returnValue = '';
  dialog.showModal();
  input.focus();
  input.select();
  return new Promise(resolve => {
    const form = $('#prompt-dialog-form');
    const cancel = $('#prompt-dialog-cancel');
    const cleanup = () => {
      form.onsubmit = null;
      cancel.onclick = null;
      dialog.onclose = null;
    };
    cancel.onclick = () => { dialog.close(''); };
    form.onsubmit = e => {
      e.preventDefault();
      const value = input.value.trim();
      if (!value) {
        error.hidden = false;
        write(error, 'Enter a name.');
        input.focus();
        return;
      }
      dialog.close(value);
    };
    dialog.onclose = () => {
      const result = dialog.returnValue || null;
      cleanup();
      resolve(result);
    };
  });
}
function decide(title,text,...choices) {
  const box = $('#decision');
  if (box.open) return Promise.resolve('');
  write($('#decision-title'),title);
  write($('#decision-text'),text);
  const actions = $('#decision .actions');
  actions.replaceChildren();
  for (const name of ['Cancel',...choices]) {
    const button = create('button',name === choices.at(-1) ? 'primary' : '',name);
    button.onclick = () => box.close(name === 'Cancel' ? '' : name);
    actions.append(button);
  }
  box.returnValue = '';
  box.showModal();
  return new Promise(resolve => box.onclose = () => resolve(box.returnValue));
}
function iconButton(name,label) {
  const b = create('button','icon');
  b.type = 'button';
  b.append(icon(name));
  b.setAttribute('aria-label',b.title = label);
  return b;
}
const osLight = matchMedia('(prefers-color-scheme: light)');
function resolvedTheme() {
  const t = data?.settings?.theme || 'dark';
  return t === 'system' ? (osLight.matches ? 'light' : 'dark') : t;
}
osLight.onchange = () => {
  if (data?.settings?.theme === 'system') render();
};
// Agents that are not installed or signed out only show in Settings.
function visibleAgents() {
  return data.agents.filter(a => a.enabled !== false && a.available && !a.signedOut);
}
function editorInfo() {
  const id = data?.settings?.editor || 'vscode';
  const entry = data?.editors?.find(e => e.id === id);
  return { id: entry ? entry.id : 'vscode', name: entry?.name || 'VS Code' };
}
let view = 'tasks';
// Under All projects, an open task says which project is meant.
function openProject() {
  const path = jobs.get(selected)?.project;
  return data?.projects.some(p => p.path === path) ? path : currentProject;
}
async function switchView(next, path = filter, changeProject = false) {
  const project = path || openProject();
  const anyProject = next === 'tasks' || next === 'team';
  if (!anyProject && !project) {
    if (typeof settingsView !== 'undefined' && settingsView.isOpen()) settingsView.close();
    promptBox.focus();
    return false;
  }
  const wasSettings = typeof settingsView !== 'undefined' && settingsView.isOpen();
  const changing = next !== view || (view !== 'tasks' && project !== filter);
  if (changing && view === 'files' && !await fileView.leave()) return false;
  if (changing && view === 'changes') gitView.leave();
  view = next;
  if (wasSettings) settingsView.close();
  if (changeProject || next !== 'tasks') {
    filter = anyProject ? path : project;
    if (filter) projectSelect.value = filter;
    if (changeProject) closeTask(false);
    render();
  }
  for (const tab of $('#tabs').children) {
    const active = tab.id === next + '-tab';
    tab.setAttribute('aria-selected',active);
    tab.tabIndex = active ? 0 : -1;
    document.getElementById(tab.getAttribute('aria-controls')).hidden = !active;
  }
  if (changing && next === 'team') teamView.open();
  if (changing && next === 'files') await fileView.open(project);
  if (changing && next === 'changes') await gitView.open(project);
  return true;
}
for (const tab of $('#tabs').children) {
  tab.onclick = () => switchView(tab.id.split('-')[0]);
  tab.onkeydown = e => {
    if (!['ArrowLeft','ArrowRight','Home','End'].includes(e.key)) return;
    e.preventDefault();
    const tabs = [...$('#tabs').children];
    const index = tabs.indexOf(tab) + (e.key === 'ArrowLeft' ? -1 : 1);
    const next = e.key === 'Home' ? tabs[0] : e.key === 'End' ? tabs.at(-1) : tabs[(index+tabs.length)%tabs.length];
    next.focus();
    next.click();
  };
}
async function chooseProject(path, next = path || view === 'team' ? view : 'tasks') {
  if (!await switchView(next,path,true)) return false;
  earlierLimit = pageSize;
  feed();
  $('#feed').scrollTop = 0;
  return true;
}
const actionsMenu = $('#actions-menu');
// Only the name shown in Tesseract. The folder keeps its own.
async function renameProject(project) {
  const name = await promptText({title:'Rename project',label:'Name',initial:projectName(project),okLabel:'Rename'});
  if (!name) return;
  const result = await attempt(() => bridge.projectSettings({project,values:{name}}));
  if (!result) return;
  data.settings = result.settings;
  await refresh();
}
function removalMenu(button,project) {
  button.setAttribute('aria-controls',actionsMenu.id);
  button.setAttribute('aria-expanded','false');
  button.onclick = () => {
    const id = selected;
    const list = actionsMenu.querySelector('.menu-items');
    const note = actionsMenu.querySelector('.menu-note');
    const error = actionsMenu.querySelector('.error');
    write(error,'');
    list.replaceChildren();
    if (project) {
      const cfg = create('button','','Project settings');
      cfg.prepend(icon('settings'));
      cfg.onclick = () => { actionsMenu.hidePopover(); settingsView.open('projects', project); };
      list.append(cfg);
      const open = create('button','','Open file location');
      open.prepend(icon('folder'));
      open.onclick = async () => { if (await attempt(() => bridge.openIn(project,'explorer'),false,error)) actionsMenu.hidePopover(); };
      const rename = create('button','','Rename');
      rename.prepend(icon('edit'));
      rename.onclick = () => { actionsMenu.hidePopover(); renameProject(project); };
      list.append(open,rename);
      if (data.settings.projects?.[project]?.runCommand) {
        const runBtn = create('button','','Run command');
        runBtn.prepend(icon('play'));
        runBtn.onclick = () => { actionsMenu.hidePopover(); terminalPanel.runCommand(project); };
        list.append(runBtn);
      }
      list.append(create('div','menu-sep'));
      write(note,'Project files won’t be touched.');
    } else {
      write(note,'Project files won’t be touched.');
    }
    if (!project && [...jobs.values()].some(j => j.id !== id && findRoot(j,jobs) === findRoot(jobs.get(id),jobs))) {
      const team = create('button','','Open team');
      team.onclick = () => { actionsMenu.hidePopover(); teamView.show(id); };
      list.append(team);
    }
    const action = create('button','',project ? 'Remove from Tesseract' : 'Remove from list');
    action.onclick = async () => {
      if (project && filter === project && !await switchView('tasks')) return;
      const result = await attempt(() => project ? bridge.removeProject(project) : bridge.remove(id),false,error);
      if (!result?.ok) return;
      actionsMenu.hidePopover();
      if (filter === project) filter = '';
      await refresh();
      (project ? $('#all') : $('#tasks-tab')).focus();
    };
    list.append(action);
    actionsMenu.showPopover({source:button});
    positionMenu(actionsMenu,button);
    button.setAttribute('aria-expanded','true');
    actionsMenu.ontoggle = () => button.setAttribute('aria-expanded',actionsMenu.matches(':popover-open'));
    list.querySelector('button')?.focus();
  };
}
removalMenu($('#task-menu'));
$('#all').onclick = () => chooseProject('');
$('#needs').onclick = () => {
  const row = Array.from($('#attention').querySelectorAll('button')).find(b => b.querySelector('.waiting'));
  // A search can hide them from the list.
  const id = row?.key || [...jobs.values()].find(needsYou)?.id;
  if (id) openTask(id);
};
// Finished tasks stay listed until opened, also when they ended while the window was closed.
const seen = savedMap('seen');
let seenFrom = storage('seen-from');
if (!seenFrom) storage('seen-from',seenFrom = new Date().toISOString());
const unseen = j => !(j.parentId && jobs.has(j.parentId)) && ['done','failed'].includes(j.status) && !needsYou(j) &&
  date(j.ended) > date(seen.get(j.id) || seenFrom);
const newlyFinished = () => [...jobs.values()].filter(unseen).sort((a,b) => date(b.ended) - date(a.ended));
function finishedButton() {
  const open = jobs.get(selected);
  if (open && unseen(open)) {
    seen.set(open.id,open.ended);
    for (const id of seen.keys()) if (!jobs.has(id)) seen.delete(id);
    storage('seen',JSON.stringify([...seen]));
  }
  const list = newlyFinished(), button = $('#finished');
  button.hidden = !list.length;
  write($('#finished-count'),String(list.length));
  button.title = 'Finished (' + list.length + ')';
  button.setAttribute('aria-label',button.title);
}
$('#finished').onclick = () => {
  const next = newlyFinished()[0];
  if (!next) return;
  openTask(next.id);
  if ($('#finished').hidden) $('#close').focus();
};
function sidebar() {
  finishedButton();
  const tasks = [...jobs.values()];
  const count = tasks.filter(needsYou).length;
  write($('#waiting'),String(count));
  $('#needs').hidden = !count;
  $('#needs').title = 'Needs you (' + count + ')';
  $('#needs').setAttribute('aria-label',$('#needs').title);
  $('#all').setAttribute('aria-pressed', !filter);
  const live = new Set(tasks.filter(j => j.status === 'running').map(j => j.project));
  sync($('#projects'),data.projects,p => p.path,p => {
    const row = create('div','project-row'), b = create('button');
    b.append(icon('folder'),create('span'),create('i','live'));
    b.onclick = () => chooseProject(p.path);
    const menu = iconButton('dots',p.name + ' options');
    removalMenu(menu,p.path);
    b.oncontextmenu = e => { e.preventDefault(); menu.click(); };
    row.append(b,menu);
    return row;
  }, (row,p) => {
    const b = row.firstChild;
    b.title = p.name + (live.has(p.path) ? ' · Running' : '');
    b.setAttribute('aria-label',b.title);
    b.setAttribute('aria-pressed',filter === p.path);
    write(b.querySelector('span'),p.name);
    b.lastChild.hidden = !live.has(p.path);
    row.lastChild.title = p.name + ' options';
    row.lastChild.setAttribute('aria-label',row.lastChild.title);
  });
  usage();
}

const card = $('#usage-card');
const unknown = 'Shows after the next job';
const percent = n => Number(n.toFixed(1)) + '%';
let anchor, hideTimer, resetTimer;
function windows(id) {
  return (data.usage.limits[id]?.windows || []).filter(w => Number.isFinite(w.usedPercent) && date(w.resetsAt) > Date.now());
}
const amount = (n,word) => n.toLocaleString() + ' ' + word + (n === 1 ? '' : 's');
function usage() {
  let reset = Infinity;
  // OpenCode may have only free models, which are under Free models.
  sync($('#usage'),visibleAgents().filter(a => a.models.length || !['opencode','free'].includes(a.id)),a => a.id,a => {
    const button = create('button',a.id);
    button.setAttribute('aria-haspopup','dialog');
    button.setAttribute('aria-controls','usage-card');
    button.append(mark(a.id),create('span','',a.name),create('i','usage-ring'),create('span','percent'));
    button.onpointerenter = () => {
      if (!card.contains(document.activeElement)) showUsage(button);
    };
    button.onfocus = () => showUsage(button);
    button.onclick = () => {
      showUsage(button);
      card.focus({preventScroll:true});
    };
    button.onpointerleave = delayHide;
    button.onkeydown = e => {
      const up = e.key === 'ArrowUp';
      if (!up && e.key !== 'ArrowDown') return;
      e.stopPropagation();
      e.preventDefault();
      (up ? button.previousElementSibling || $('#usage').lastChild : button.nextElementSibling || $('#usage').firstChild).focus();
    };
    return button;
  }, (button,a) => {
    button.setAttribute('aria-expanded',anchor === button);
    if (a.id === 'free') {
      // Each free service limits something else, so a percentage would be made up.
      const text = amount(data.usage.today.free?.jobs ?? 0,'job');
      button.setAttribute('aria-label',a.name + ' usage · ' + text + ' today');
      return write(button.lastChild,text);
    }
    const limits = windows(a.id);
    for (const w of limits) reset = Math.min(reset,date(w.resetsAt));
    // The circle shows the 5-hour limit only; the card adds the weekly one. Copilot and Grok have just one limit.
    const shown = limits.find(w => w.name === '5-hour limit') || (['copilot','grok'].includes(a.id) ? limits[0] : null);
    const used = shown?.usedPercent;
    button.classList.toggle('warning',used >= 80);
    button.classList.toggle('critical',used >= 95);
    button.style.setProperty('--used',shown ? used + '%' : '0%');
    button.setAttribute('aria-label',a.name + ' usage · ' + (shown ? shown.name + ' ' + percent(used) + ' used' : a.note || unknown));
    button.children[2].title = !shown ? '' : shown.name + ' ' + percent(used) + ' used · Resets ' + localTime(shown.resetsAt);
    write(button.lastChild,shown ? percent(used) : '—');
  });
  clearTimeout(resetTimer);
  if (reset < Infinity) resetTimer = setTimeout(usage,Math.min(2147483647,reset-Date.now()+1));
  if (anchor) anchor.isConnected ? renderUsage() : hideUsage();
}
function localTime(value) {
  const when = new Date(value);
  const day = when.toDateString() === new Date().toDateString() ? '' :
    when.toLocaleDateString('en',{month:'short',day:'numeric'}) + ', ';
  return day + clock.format(when);
}
function renderUsage() {
  const id = anchor.key, reading = data.usage.limits[id], today = data.usage.today[id];
  const limits = windows(id);
  $('#usage-title').replaceChildren(mark(id),agentName(id));
  const age = reading?.readAt && duration(Date.now() - date(reading.readAt));
  write($('#read-at'),!age ? '' : age === 'Just now' ? 'Updated just now' : 'Updated ' + age + ' ago');
  sync($('#limits'),limits,w => w.id,() => {
    const el = create('div','window ' + id);
    const meter = create('meter');
    meter.max = 100;
    el.append(create('strong'),create('span'),meter,create('small'),create('p'));
    return el;
  },(el,w) => {
    const [label,value,meter,time,estimate] = el.children;
    write(label,w.name);
    write(value,percent(w.usedPercent) + ' used · ' + percent(100-w.usedPercent) + ' left');
    meter.setAttribute('aria-label',w.name + ' used');
    meter.value = w.usedPercent;
    el.classList.toggle('warning',w.usedPercent >= 80);
    el.classList.toggle('critical',w.usedPercent >= 95);
    write(time,'Resets ' + localTime(w.resetsAt));
    write(estimate,w.forecast?.lasts ? 'At this pace you will not run out before it resets.' :
      w.forecast?.runsOutAt ? 'At this pace you run out around ' + localTime(w.forecast.runsOutAt) + '.' :
      'Not enough activity to predict yet.');
  });
  const note = reading?.note || data.agents.find(a => a.id === id)?.note;
  const profileNote = reading?.profile && reading.profile !== 'default' ? 'Profile: ' + reading.profile : '';
  if (id === 'free') {
    renderFreeUsage(today);
    write($('#usage-note'),'Last 7 days · ' + amount(today.week.tokens,'token') + ' · ' + amount(today.week.jobs,'job'));
  } else write($('#usage-note'),[!limits.length && !note && unknown,profileNote,note].filter(Boolean).join(' · '));
  const tokens = today?.tokens == null ? '' : amount(today.tokens,'token') + ' · ';
  write($('#totals'),'Today · ' + tokens + amount(today?.jobs ?? 0,'job'));
  positionUsage();
}
// Only OpenRouter tells what is left. For the others the card shows what Tesseract used, not a guess.
let freeServices = [], freeLeft = {}, freeAsked = 0;
async function askFreeLeft() {
  if (Date.now() - freeAsked < 60000) return;
  freeAsked = Date.now();
  const res = await bridge.freeModels({action:'left'}).catch(() => null);
  if (!res?.ok) return void (freeAsked = 0);
  freeServices = res.providers.filter(p => p.keySaved);
  freeLeft = res.left;
  if (anchor?.key === 'free') renderUsage();
}
function renderFreeUsage(today) {
  askFreeLeft();
  sync($('#limits'),freeServices,s => s.id,() => {
    const el = create('div','window free');
    const meter = create('meter');
    el.append(create('strong'),create('span'),meter,create('small'));
    return el;
  },(el,s) => {
    const [label,value,meter,note] = el.children, left = freeLeft[s.id], used = today.services?.[s.id];
    write(label,s.name);
    meter.hidden = !left;
    if (left) {
      meter.max = left.limit;
      meter.value = left.limit - left.left;
      meter.setAttribute('aria-label',s.name + ' requests used today');
    }
    el.classList.toggle('critical',left?.left === 0);
    write(value,left ? left.left + ' of ' + left.limit + ' requests left' : amount(used?.jobs ?? 0,'job') + ' today');
    // The daily count starts again at midnight UTC.
    write(note,left ? 'Resets ' + localTime(new Date().setUTCHours(24,0,0,0)) : s.limits);
  });
}
function positionUsage() {
  const rect = anchor.getBoundingClientRect();
  card.style.left = Math.max(10,Math.min(rect.right,innerWidth - card.offsetWidth - 10)) + 'px';
  card.style.top = Math.max(10,Math.min(rect.top + rect.height/2 - card.offsetHeight/2,innerHeight - card.offsetHeight - 10)) + 'px';
}
function showUsage(button) {
  clearTimeout(hideTimer);
  if (models.matches(':popover-open') || $('dialog[open]')) return;
  anchor?.setAttribute('aria-expanded','false');
  anchor = button;
  anchor.setAttribute('aria-expanded','true');
  card.hidden = false;
  renderUsage();
}
function hideUsage() {
  clearTimeout(hideTimer);
  if (card.contains(document.activeElement)) anchor?.focus({preventScroll:true});
  anchor?.setAttribute('aria-expanded','false');
  card.hidden = true;
  anchor = null;
}
function delayHide() {
  clearTimeout(hideTimer);
  hideTimer = setTimeout(() => {
    if (!card.matches(':hover,:focus-within') && !anchor?.matches(':focus-visible,:hover')) hideUsage();
  },180);
}
card.onpointerenter = () => clearTimeout(hideTimer);
card.onpointerleave = delayHide;
card.querySelector('button').onclick = hideUsage;
function dismissOutside(e) {
  if (anchor && !card.contains(e.target) && !anchor.contains(e.target)) hideUsage();
  if (models.matches(':popover-open') && !models.contains(e.target) && !modelButton.contains(e.target)) closeModels(false);
}
addEventListener('pointerdown',dismissOutside);
addEventListener('focusin',dismissOutside);
$('nav').onscroll = () => { if (anchor) positionUsage(); };

function setOptions(select, options, value) {
  sync(select,options,o => o.value,() => create('option'),(el,o) => {
    el.value = o.value;
    el.disabled = !!o.disabled;
    write(el,o.label);
  });
  if (options.some(o => o.value === value && !o.disabled)) select.value = value;
  else select.selectedIndex = options.findIndex(o => !o.disabled);
}
const projectSelect = $('#project'), modelButton = $('#agent-picker'), models = $('#models');
const effort = $('#effort');
let busy = false, currentProject = '';

function makeRow({id,agent}) {
  const row = create('button','task');
  row.key = id;
  row.tabIndex = -1;
  row.onfocus = () => {
    const previous = $('#feed .task[tabindex="0"]');
    if (previous) previous.tabIndex = -1;
    row.tabIndex = 0;
  };
  row.onclick = () => openTask(id);
  const guides = create('span','branch-guides');
  guides.setAttribute('aria-hidden','true');
  const stem = create('span','branch-parent-stem');
  stem.setAttribute('aria-hidden','true');
  row.append(mark(agent),create('strong'),create('time'),create('span','preview'),create('span','context'),create('span','state'),guides,stem);
  rows.set(id,row);
  return row;
}
function subagentSummary(subCount, runningCount) {
  if (!subCount) return '';
  return (subCount === 1 ? '1 subagent' : subCount + ' subagents') + (runningCount ? ' · ' + runningCount + ' running' : '');
}
function updateRow(row,j,meta) {
  if (meta) row.meta = meta;
  remark(row.children[0],j.agent);
  const info = row.meta || {depth:0, hasChildren:false, subCount:0, runningCount:0, guides:[]};
  write(row.children[1],j.title);
  write(row.children[2],age(j));
  row.children[2].title = new Date(timestamp(j)).toLocaleString();
  write(row.children[3],preview(j));
  const summary = subagentSummary(info.subCount, info.runningCount);
  write(row.children[4], [modelName(j), projectName(j.project), summary].filter(Boolean).join(' · '));
  stateLabel(row.children[5],j);
  row.setAttribute('aria-pressed', selected === j.id);
  row.classList.toggle('request',needsYou(j));
  row.dataset.depth = String(info.depth);
  row.style.setProperty('--depth', String(info.depth));
  row.classList.toggle('parent', info.hasChildren);
  row.classList.toggle('child', info.depth > 0);
  const guides = row.children[6];
  const guideKey = info.guides.map(g => g.kind + (g.active ? '1' : '0') + (g.cont ? '1' : '0') + g.agent).join(',');
  if (guides.dataset.key !== guideKey) {
    guides.dataset.key = guideKey;
    guides.replaceChildren();
    info.guides.forEach((g, idx) => {
      if (g.kind === 'stem' && !g.active) return;
      const el = create('span', 'branch-guide ' + g.kind + (g.cont ? ' cont' : '') + ' ' + g.agent);
      el.style.left = 'calc(' + idx + ' * var(--indent))';
      el.style.setProperty('--guide-color', 'var(--' + (logos.includes(g.agent) ? g.agent : 'line') + ')');
      guides.append(el);
    });
  }
  const stem = row.children[7];
  stem.hidden = !info.hasChildren;
  stem.className = 'branch-parent-stem ' + j.agent;
  row.title = j.title + '\n' + preview(j);
}
const groups = ['attention','running','recent','earlier'];
const pageSize = 40;
let earlierLimit = pageSize;
let earlierClosed = storage('earlier-closed') === 'true';
$('#earlier-toggle').onclick = () => {
  earlierClosed = !earlierClosed;
  storage('earlier-closed',earlierClosed);
  feed();
};
let searchMatches = null, searchSeq = 0, searchTimer;
const jobSearch = $('#job-search'), jobSearchStatus = $('#job-search-status');
jobSearch.oninput = () => {
  clearTimeout(searchTimer);
  const seq = ++searchSeq;
  const text = jobSearch.value.trim();
  if (!text) {
    searchMatches = null;
    conversationView?.search('');
    write(jobSearchStatus,'');
    earlierLimit = pageSize;
    feed();
    return;
  }
  searchTimer = setTimeout(async () => {
    const res = await attempt(() => bridge.searchJobs(text),false,jobSearchStatus);
    if (seq !== searchSeq) return;
    if (!res?.ok) return;
    searchMatches = new Set(res.ids || []);
    conversationView?.search(text);
    earlierLimit = pageSize;
    feed();
  }, 200);
};
$('#more').onclick = () => {
  earlierLimit += pageSize;
  feed();
};
function findRoot(j, jobsMap) {
  const seen = new Set([j.id]);
  let cur = j;
  while (cur.parentId && jobsMap.has(cur.parentId) && cur.parentId !== cur.id) {
    if (seen.has(cur.parentId)) {
      let min = cur.id;
      let p = cur.parentId;
      while (p !== cur.id) {
        if (p < min) min = p;
        p = jobsMap.get(p).parentId;
      }
      return min;
    }
    seen.add(cur.parentId);
    cur = jobsMap.get(cur.parentId);
  }
  return cur.id;
}
function buildFamilies(jobsMap) {
  const families = new Map();
  const queued = [];
  for (const j of jobsMap.values()) {
    const hasParent = j.parentId && jobsMap.has(j.parentId) && j.parentId !== j.id;
    if (j.status === 'queued' && !hasParent) {
      queued.push(j);
      continue;
    }
    const rootId = findRoot(j, jobsMap);
    if (!families.has(rootId)) families.set(rootId, []);
    families.get(rootId).push(j);
  }
  const trees = new Map();
  for (const [rootId, members] of families) {
    const memberSet = new Set(members.map(j => j.id));
    const childrenOf = new Map();
    for (const j of members) {
      if (j.parentId && memberSet.has(j.parentId) && j.parentId !== j.id) {
        if (!childrenOf.has(j.parentId)) childrenOf.set(j.parentId, []);
        childrenOf.get(j.parentId).push(j);
      }
    }
    for (const list of childrenOf.values()) {
      list.sort((a, b) => date(a.started) - date(b.started) || a.id.localeCompare(b.id));
    }
    const visited = new Set();
    const order = [];
    const byId = new Map();
    function visit(job, depth, activeAncestors) {
      if (visited.has(job.id)) return;
      visited.add(job.id);
      const kids = (childrenOf.get(job.id) || []).filter(c => !visited.has(c.id));
      const guides = activeAncestors.map(a => ({...a}));
      const entry = {job, depth, hasChildren: kids.length > 0, subCount: 0, runningCount: 0, guides};
      order.push(entry);
      byId.set(job.id, entry);
      kids.forEach((child, idx) => {
        const isLast = idx === kids.length - 1;
        const visualDepth = Math.min(depth, 3);
        const nextAncestors = activeAncestors.map(a => ({kind:'stem', active:a.kind === 'stem' ? a.active : a.cont, agent:a.agent}));
        if (nextAncestors.length <= visualDepth) {
          nextAncestors.push({kind:'elbow', cont:!isLast, agent:job.agent});
        } else {
          nextAncestors[visualDepth] = {kind:'elbow', cont:!isLast, agent:job.agent};
        }
        visit(child, depth + 1, nextAncestors);
        const childEntry = byId.get(child.id);
        if (childEntry) {
          entry.subCount += 1 + childEntry.subCount;
          entry.runningCount += (['running','queued'].includes(child.status) ? 1 : 0) + childEntry.runningCount;
        }
      });
    }
    const rootJob = jobsMap.get(rootId) || members[0];
    visit(rootJob, 0, []);
    // Safety net: ensure no member inside a disconnected cycle is ever omitted.
    const extras = members.filter(j => !visited.has(j.id));
    extras.forEach((extra, idx) => {
      const isLast = idx === extras.length - 1;
      const rootEntry = byId.get(rootJob.id);
      if (rootEntry) {
        rootEntry.hasChildren = true;
        rootEntry.subCount += 1;
        if (['running','queued'].includes(extra.status)) rootEntry.runningCount += 1;
      }
      visit(extra, 1, [{kind:'elbow', cont:!isLast, agent:rootJob.agent}]);
    });
    trees.set(rootId, {members, order});
  }
  return {trees, queued};
}
function feed() {
  const {trees, queued: standaloneQueued} = buildFamilies(jobs);
  $('#earlier-tools').hidden = !jobs.size;
  const queued = standaloneQueued.filter(j => (!filter || j.project === filter) && (!searchMatches || searchMatches.has(j.id)));
  const buckets = groups.map(() => []);
  for (const [, {members, order}] of trees) {
    const has = status => members.some(j => j.status === status);
    const waits = members.some(needsYou);
    if (!waits && filter && !members.some(j => j.project === filter)) continue;
    const latest = Math.max(...members.map(j => date(timestamp(j))));
    // A search lists every finished match in one place, next to the search box.
    const index = waits ? 0 : (has('running') || has('queued')) ? 1 : latest >= left && !searchMatches ? 2 : 3;
    if (searchMatches && !members.some(j => searchMatches.has(j.id))) continue;
    buckets[index].push({family:order, latest});
  }
  const shown = new Set();
  // Search results are listed under Earlier, so a search always shows them.
  const earlierRows = earlierClosed && !searchMatches ? 0 : earlierLimit;
  $('#earlier-toggle').setAttribute('aria-expanded',!!earlierRows);
  $('#earlier-toggle').disabled = !!searchMatches;
  groups.forEach((name,i) => {
    const section = $('#' + name);
    const list = buckets[i].sort((a,b) => b.latest-a.latest);
    if (name === 'running') {
      queued.sort((a,b) => date(a.lastActivity)-date(b.lastActivity));
      for (const j of queued) list.push({family:[{job:j, depth:0, hasChildren:false, subCount:0, runningCount:0, guides:[]}]});
    }
    section.hidden = !list.length;
    const tasks = list.flatMap(f => f.family.map(e => e.job));
    const count = name === 'attention' ? tasks.filter(needsYou).length :
      name === 'running' ? tasks.filter(j => ['running','queued'].includes(j.status)).length : tasks.length;
    write(section.querySelector('h2 span'),String(count));
    if (name === 'earlier') $('#more').hidden = !earlierRows || count <= earlierRows;
    const host = name === 'earlier' ? $('#earlier-list') : section;
    let next = name === 'earlier' ? host.firstElementChild : section.querySelector('h2').nextElementSibling;
    let remaining = name === 'earlier' ? earlierRows : tasks.length;
    for (const {family} of list) {
      if (!remaining) break;
      const visible = family.length > remaining ? family.slice(0,remaining) : family;
      remaining -= visible.length;
      visible.forEach(entry => {
        const j = entry.job;
        const row = rows.get(j.id) || makeRow(j);
        shown.add(j.id);
        updateRow(row, j, entry);
        place(host,row,next);
        next = row.nextElementSibling;
      });
    }
  });
  if (searchMatches) {
    const found = [...searchMatches].filter(id => jobs.has(id) && (!filter || jobs.get(id).project === filter)).length;
    write(jobSearchStatus,found ? found + (found === 1 ? ' match' : ' matches') : 'No matches');
  }
  for (const [id,row] of rows) {
    if (!shown.has(id)) {
      row.remove();
      rows.delete(id);
    }
  }
  if (shown.size && !$('#feed .task[tabindex="0"]')) $('#feed .task').tabIndex = 0;
  const noProjects = !data.projects.length;
  const noAgents = !visibleAgents().length;
  $('#empty').hidden = !noProjects && !noAgents && [...jobs.values()].some(j => !filter || j.project === filter);
  $('#empty>i,#empty>.glyph').hidden = noAgents;
  $('#empty h2').textContent = noAgents ? 'Set up an agent' : noProjects ? 'Add your first project' : filter ? 'No tasks in ' + projectName(filter) : 'No tasks yet';
  $('#empty p').textContent = noAgents ? 'Install one and sign in. One is enough to start.' : noProjects ? 'Choose a folder to start working in.' : 'Describe a task above to get started.';
  $('#first').hidden = !noProjects || noAgents;
  $('#setup').hidden = !noAgents && !(noProjects && !jobs.size);
  if (!$('#setup').hidden) accountsSection.setup($('#setup'));
  composer.classList.toggle('full', !jobs.size);
}

addEventListener('blur',() => {
  left = Date.now();
  if (!bridge.left) storage('left',new Date(left).toISOString());
  if (data) feed();
});
function render() {
  document.documentElement.dataset.theme = resolvedTheme();
  document.documentElement.dataset.accent = data.settings.accent || 'blue';
  document.documentElement.dataset.density = data.settings.density || 'comfortable';
  document.documentElement.dataset.size = data.settings.textSize;
  $('#app-update').hidden = !data.appUpdate?.ready;
  updateShortcutLabels();
  if (filter && !data.projects.some(p => p.path === filter)) filter = '';
  if (!jobs.has(selected)) closeTask(false);
  else write($('#open'), 'Open in ' + editorInfo().name);
  sidebar();
  feed();
  teamView.refresh();
  showPicks();
  terminalPanel.theme();
  if (typeof settingsView !== 'undefined') settingsView.refreshIfOpen();
  if (typeof welcomeView !== 'undefined') welcomeView.refresh();
}
let version = 0;
let pending;
async function refresh() {
  const current = ++version;
  pending = new Map();
  const state = await attempt(() => bridge.state());
  if (current !== version) return;
  const updates = pending;
  pending = null;
  if (!state) return;
  const first = !data;
  const previous = jobs.get(selected);
  const {jobs: list, ...rest} = state;
  data = rest;
  jobs.clear();
  for (const j of list) jobs.set(j.id,j);
  for (const j of updates.values()) jobs.set(j.id,j);
  for (const id of drafts.keys()) if (!jobs.has(id)) drafts.delete(id);
  saveMap('replies',drafts);
  attachments.reply.prune();
  lineNotes.prune();
  pickers();
  render();
  planned.update();
  if (first && promptBox.value) grow(promptBox);
  if (first && bridge.sampleView === 'usage') showUsage($('#usage .codex'));
  else if (first && bridge.sampleView === 'models') openModels();
  else if (first && bridge.sampleView) bridge.showPreview();
  else if (first && data.settings.welcomed === false) welcomeView.open();
  else if (first && bridge.selected) openTask(bridge.selected);
  else if (selected != null) {
    updateTask(previous);
    const cur = jobs.get(selected);
    updateWorktree(cur);
    showChanges(cur);
  }
}
function refreshChanges() {
  if (selected != null) return showChanges(jobs.get(selected));
}
let gitTimer, gitBusy = false, gitAgain = false, gitEnded = false, gitRead = 0;
// One refresh for the badge, the Changes tab, the task panel and the open file, however fast a task streams.
function scheduleGit(ended = false) {
  if (gitBusy) {
    gitAgain = true;
    gitEnded ||= ended;
    return;
  }
  if (ended) {
    clearTimeout(gitTimer);
    gitTimer = null;
  }
  gitTimer ||= setTimeout(refreshGit,ended ? 0 : Math.max(1000,gitRead + 5000 - Date.now()));
}
async function refreshGit() {
  gitTimer = null;
  gitBusy = true;
  try { await Promise.all([gitView.refresh(),refreshChanges(),fileView.reload()]); }
  finally {
    gitBusy = false;
    gitRead = Date.now();
    if (gitAgain) {
      const ended = gitEnded;
      gitAgain = gitEnded = false;
      scheduleGit(ended);
    }
  }
}
function onUpdate(event) {
  if (event.type === 'term' || event.type === 'term-exit') return terminalPanel.update(event);
  if (event.type === 'state') return refresh();
  const j = event.job;
  if (!j) return;
  pending?.set(j.id,j);
  if (!data) return;
  const old = jobs.get(j.id);
  jobs.set(j.id,j);
  if (j.project === (filter || currentProject) || j.project === jobs.get(selected)?.project) {
    scheduleGit(old?.status === 'running' && j.status !== 'running');
  }
  if (old && old.status === j.status && old.parentId === j.parentId && old.project === j.project &&
      needsYou(old) === needsYou(j)) {
    const row = rows.get(j.id);
    if (row) updateRow(row,j);
  } else {
    render();
    // The bridge includes today's totals with state, not individual job events.
    if (!pending && (!old || old.status !== j.status)) refresh();
  }
  teamView.refresh();
  if (selected === j.id) updateTask(old);
  else if (selected != null && $('#loading').hidden && (selected === j.parentId || jobs.get(selected)?.parentId === j.id)) {
    updateFamilyLinks(jobs.get(selected));
  }
}
let offered;
// Asks once per version, and waits while a task runs or another dialog is open.
async function offerUpdate() {
  const next = data.appUpdate?.ready && data.appUpdate.version;
  if (!next || next === offered || welcomeView.isOpen() || document.querySelector('dialog[open]') ||
    [...jobs.values()].some(j => j.source === 'app' && j.status === 'running')) return;
  offered = next;
  if (await decide('Update Tesseract?', 'Version ' + next + ' is ready. Tesseract will close, update and open again. If you cancel, it updates when you quit.',
    'Update now')) attempt(() => bridge.restartToUpdate());
}
function tick() {
  if (document.hidden || !data) return;
  offerUpdate();
  if (anchor) renderUsage();
  for (const [id,row] of rows) updateRow(row,jobs.get(id));
  teamView.refresh();
  const j = jobs.get(selected);
  if (j) write($('#elapsed'),idle(j) || age(j));
}
const ticker = setInterval(tick,15000);
document.addEventListener('visibilitychange', () => {
  if (!document.hidden) tick();
});
addEventListener('pagehide',() => {
  clearInterval(ticker);
  clearTimeout(resetTimer);
  clearTimeout(hideTimer);
  clearPanel();
},{once:true});
addEventListener('DOMContentLoaded',() => {
  const unsubscribe = bridge.onUpdate(onUpdate);
  addEventListener('pagehide',unsubscribe,{once:true});
  layout();
  refresh();
});
addEventListener('pointerdown',() => { document.documentElement.dataset.mouse = ''; },true);
addEventListener('keydown',() => { delete document.documentElement.dataset.mouse; },true);
