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
  sidebar:'M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM9 4v16',
  plus:'M5 12h14M12 5v14',
  dots:'M5 12h.3M12 12h.3M19 12h.3',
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
const logos = ['claude','codex','copilot','gemini'];
function mark(id) {
  const el = create('i', 'mark');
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
const needsYou = j => j.status === 'needs-you' || j.need?.kind === 'approval';
const timestamp = j => j.status === 'running' ? j.started : j.ended || j.lastActivity;
function age(j) {
  const time = duration(Date.now() - date(timestamp(j)));
  return time === 'Just now' ? time : time + (j.status === 'running' ? '' : ' ago');
}
function idle(j) {
  const ms = Date.now() - date(j.lastActivity || j.started);
  return j.status === 'running' && !j.need && ms >= 300000 ? 'No activity for ' + duration(ms) : '';
}
function preview(j) {
  if (j.status === 'queued') return j.now || 'Waiting for a free slot';
  if (j.need) return j.need.text;
  if (j.status === 'running') return idle(j) || j.now || 'Starting…';
  return (j.result || j.now || j.steps.at(-1)?.text || 'No result').trim().split('\n')[0].replace(/\*\*|\x60/g, '');
}
function stateLabel(el, j) {
  const name = j.need?.kind || j.status;
  const label = {done:'Done',running:'Running',queued:'Queued',question:'Needs a choice',approval:'Needs approval',
    limit:'Limit reached','needs-you':'Needs you',failed:'Failed',stopped:'Stopped'}[name];
  if (el.dataset.state === name) return;
  el.dataset.state = name;
  el.className = 'state ' + (j.need ? 'waiting' : j.status);
  el.replaceChildren(icon(name === 'stopped' ? 'stop' : name), label || 'Needs you');
}

let data, selected, filter = '', left = date(bridge.left || storage('left') || Date.now());
const jobs = new Map(), rows = new Map(), drafts = new Map();
const projectName = path => data.projects.find(p => p.path === path)?.name || path.split(/[\\/]/).pop();
const agentName = id => data.agents.find(a => a.id === id)?.name || id;
function modelName(job) {
  const agent = data.agents.find(a => a.id === job.agent);
  const name = agent?.models.find(m => m.id === job.model)?.name || job.model;
  return [agentName(job.agent),name].filter(Boolean).join(' ');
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
// Agents that are not installed or signed out only show in Settings. Free models only count for a project that allows them. The sidebar counts them everywhere.
function visibleAgents(project) {
  return data.agents.filter(a => a.enabled !== false && a.available && !a.signedOut &&
    (a.id !== 'free' || data.settings.projects?.[project]?.allowFreeModels));
}
function editorInfo() {
  const id = data?.settings?.editor || 'vscode';
  const entry = data?.editors?.find(e => e.id === id);
  return { id: entry ? entry.id : 'vscode', name: entry?.name || 'VS Code' };
}
let view = 'tasks';
async function switchView(next, path = filter, changeProject = false) {
  const project = path || currentProject;
  if (next !== 'tasks' && !project) {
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
    filter = next === 'tasks' ? path : project;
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
async function chooseProject(path, next = path ? view : 'tasks') {
  if (!await switchView(next,path,true)) return false;
  earlierLimit = pageSize;
  feed();
  $('#feed').scrollTop = 0;
  return true;
}
const actionsMenu = $('#actions-menu');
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
  if (row) openTask(row.key);
};
function sidebar() {
  const tasks = [...jobs.values()];
  const count = tasks.filter(needsYou).length;
  write($('#waiting'),String(count));
  $('#needs').disabled = !count;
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
  const free = data.agents.filter(a => a.id === 'free' && a.enabled !== false && a.available);
  sync($('#usage'),[...visibleAgents(),...free],a => a.id,a => {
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
    // The circle shows the 5-hour limit only; the card adds the weekly one. Copilot has just a monthly limit.
    const shown = limits.find(w => w.name === '5-hour limit') || limits.find(w => w.name === 'Monthly credits');
    const used = shown?.usedPercent;
    button.classList.toggle('warning',used >= 80);
    button.classList.toggle('critical',used >= 95);
    button.style.setProperty('--used',shown ? used + '%' : '0%');
    button.setAttribute('aria-label',a.name + ' usage · ' + (shown ? shown.name + ' ' + percent(used) + ' used' : a.note || unknown));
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
  const free = id === 'free';
  $('#open-omniroute').hidden = !free;
  if (free) {
    write($('#usage-note'),'Last 7 days · ' + amount(today.week.tokens,'token') + ' · ' + amount(today.week.jobs,'job') +
      '. Free services limit how fast you can send requests, not a total, so there is no percentage. OmniRoute shows every request.');
  } else write($('#usage-note'),[!limits.length && unknown,profileNote,note].filter(Boolean).join(' · '));
  const tokens = today?.tokens == null ? '' : amount(today.tokens,'token') + ' · ';
  write($('#totals'),'Today · ' + tokens + amount(today?.jobs ?? 0,'job'));
  positionUsage();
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
$('#open-omniroute').onclick = () => attempt(() => bridge.freeModels({action:'dashboard'}));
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
function pickers() {
  const options = data.projects.map(p => ({value:p.path,label:p.name}));
  if (!options.length) options.push({value:'',label:'No projects',disabled:true});
  options.push({value:'new',label:'New project'});
  setOptions(projectSelect,options,projectSelect.value || filter);
  if (!data.projects.length) projectSelect.value = '';
  if (models.matches(':popover-open')) buildModels();
}
function choice() {
  const path = projectSelect.value;
  const saved = data.settings.modelByProject[path] || data.settings.projects?.[path]?.defaultChoice || data.settings.defaultChoice;
  const agent = saved && visibleAgents(path).find(a => a.id === saved.agent && a.available);
  const model = agent?.models.find(m => m.id === saved.model);
  if (model) return {agent,model,effort:model.efforts.includes(saved.effort) ? saved.effort : ''};
}
function remember(agent,model,effort = '') {
  const path = projectSelect.value;
  const value = {agent,model,effort};
  data.settings.modelByProject[path] = value;
  showPicks();
  attempt(() => bridge.saveSettings({modelByProject:{[path]:value}}));
}
function subagentsEnabled(project) {
  const byProj = data?.settings?.subagentsByProject;
  if (project && byProj && typeof byProj[project] === 'boolean') return byProj[project];
  return data?.settings?.handoffs?.enabled !== false;
}
function showPicks() {
  const path = currentProject = projectSelect.value;
  const picked = choice();
  const isFree = picked?.agent.id === 'free';
  const subOn = !isFree && subagentsEnabled(path);
  $('#folder-picker span').textContent = path ? projectName(path) : 'No projects';
  $('#folder-picker').title = path || 'New project';
  modelButton.disabled = !path;
  $('#agent-picker span').textContent = picked?.model.name || 'Choose model';
  modelButton.title = picked ? picked.agent.name + ' · ' + picked.model.name : 'Choose model';
  modelButton.setAttribute('aria-label',modelButton.title);
  $('#chosen-mark').replaceChildren(...(picked ? [mark(picked.agent.id)] : []));
  const levels = picked?.model.efforts || [];
  $('#effort-picker').hidden = !levels.length;
  setOptions(effort,[{value:'',label:'Default'}, ...levels.map(value => ({value,label:value[0].toUpperCase()+value.slice(1)}))],picked?.effort);
  $('#effort-picker span').textContent = effort.selectedOptions[0].text;
  $('#effort-picker').title = 'Effort · ' + effort.selectedOptions[0].text;
  const subToggle = $('#subagents-toggle');
  subToggle.disabled = !path || !picked || isFree;
  subToggle.setAttribute('aria-pressed', String(!subToggle.disabled && subOn));
  subToggle.title = isFree ? 'Free models cannot use subagents'
    : !path || !picked ? 'Allow this agent to start subagents'
    : subOn ? 'Subagents on — click to work alone'
    : 'Subagents off — click to allow subagents';
  $('#agent-note').textContent = !path ? 'Open a folder or create a project to get started.' :
    !picked ? 'Choose a model to start this task.' :
    data.settings.projects?.[path]?.allowEverything ||
    data.settings[{claude:'claudeMode',codex:'codexMode',gemini:'geminiMode',copilot:'copilotEdits'}[picked.agent.id]] === 'everything' ? 'Allow everything is on: this agent can do anything without asking' :
    isFree ? 'Free models work alone' :
    subOn ? picked.agent.name + ' picks subagents by strength and remaining usage' :
    picked.agent.name + ' works on this task alone';
  $('#start').disabled = !path || !picked || busy;
  const runCmd = data.settings.projects?.[filter || path]?.runCommand;
  $('#run-command').hidden = !runCmd;
  if (runCmd) $('#run-command').title = 'Run: ' + runCmd;
  gitView.count(filter || path);
  attachments.composer.projectChanged();
}
$('#subagents-toggle').onclick = () => {
  const path = projectSelect.value;
  const picked = choice();
  if (!path || !picked || picked.agent.id === 'free') return;
  const next = !subagentsEnabled(path);
  data.settings.subagentsByProject ||= {};
  data.settings.subagentsByProject[path] = next;
  showPicks();
  attempt(() => bridge.saveSettings({subagentsByProject:{[path]:next}}));
};
$('#app-update').onclick = () => attempt(() => bridge.restartToUpdate());
$('#run-command').onclick = () => terminalPanel.runCommand(filter || currentProject);
projectSelect.onchange = async () => {
  const path = projectSelect.value;
  projectSelect.value = currentProject;
  if (path === 'new') return newProject();
  if (view !== 'tasks') return chooseProject(path);
  projectSelect.value = path;
  showPicks();
};
effort.onchange = () => {
  const picked = choice();
  if (picked) remember(picked.agent.id,picked.model.id,effort.value);
};

function positionMenu(menu,button) {
  const rect = button.getBoundingClientRect();
  const above = rect.top > innerHeight - rect.bottom;
  menu.style.maxHeight = Math.max(100,(above ? rect.top : innerHeight - rect.bottom) - 18) + 'px';
  menu.style.left = Math.max(10,Math.min(rect.left,innerWidth - menu.offsetWidth - 10)) + 'px';
  menu.style.top = (above ? rect.top - menu.offsetHeight - 6 : rect.bottom + 6) + 'px';
}
function highlight(option) {
  models.querySelector('.highlight')?.classList.remove('highlight');
  if (!option) return models.removeAttribute('aria-activedescendant');
  option.classList.add('highlight');
  models.setAttribute('aria-activedescendant',option.id);
  option.scrollIntoView({block:'nearest'});
}
function buildModels(last = false) {
  const picked = choice(), active = models.querySelector('.highlight')?.key;
  models.replaceChildren();
  let match, count = 0;
  const ready = visibleAgents(projectSelect.value).filter(a => a.models.length);
  if (!ready.length) models.append(create('p','','No agent is ready yet. Install one or sign in.'));
  for (const agent of ready) {
    const group = create('div');
    group.setAttribute('role','group');
    group.setAttribute('aria-label',agent.name);
    const heading = create('h2');
    heading.append(mark(agent.id),agent.name);
    group.append(heading);
    for (const model of agent.models) {
      const option = create('div','model');
      option.id = 'model-' + count++;
      option.key = agent.id + '/' + model.id;
      option.name = model.name.toLowerCase();
      option.setAttribute('role','option');
      option.setAttribute('aria-selected',picked?.model === model);
      option.append(create('span','',model.name));
      if (active === option.key) match = option;
      option.onclick = () => {
        if (picked?.model !== model) remember(agent.id,model.id);
        closeModels();
      };
      group.append(option);
    }
    models.append(group);
  }
  const manage = create('div','model manage');
  manage.id = 'model-' + count++;
  manage.key = 'manage';
  manage.name = 'manage models';
  manage.setAttribute('role','option');
  manage.setAttribute('aria-selected',false);
  manage.append(create('span','',ready.length ? 'Manage models' : 'Set up agents'));
  manage.onclick = () => {
    closeModels();
    settingsView.open(ready.length ? 'agents' : 'accounts');
  };
  models.append(manage);
  positionMenu(models,modelButton);
  highlight(match || models.querySelector('[aria-selected=true]') || models.querySelectorAll('.model')[last ? count-1 : 0]);
}
let search = '', typedAt = 0;
function openModels(last = false) {
  search = '';
  models.showPopover();
  modelButton.setAttribute('aria-expanded','true');
  models.focus();
  buildModels(last);
}
function closeModels(restore = true) {
  models.hidePopover();
  models.replaceChildren();
  modelButton.setAttribute('aria-expanded','false');
  if (restore) modelButton.focus();
}
modelButton.onclick = () => models.matches(':popover-open') ? closeModels() : openModels();
models.onfocusout = e => {
  if (e.relatedTarget !== modelButton && models.matches(':popover-open')) closeModels(false);
};
models.onmousedown = e => e.preventDefault();
modelButton.onkeydown = models.onkeydown = e => {
  if (e.ctrlKey || e.altKey || e.metaKey) return;
  const open = models.matches(':popover-open');
  const typing = e.key.length === 1 && e.key !== ' ';
  if (e.key === 'Tab' && open) return closeModels();
  if (!typing && !['ArrowUp','ArrowDown','Home','End','Enter',' ','Escape'].includes(e.key)) return;
  if (!open && e.key === 'Escape') return;
  e.preventDefault();
  e.stopPropagation();
  if (!open) {
    openModels(e.key === 'ArrowUp');
    if (!typing && e.key !== 'End' && e.key !== 'Home') return;
  }
  const list = [...models.querySelectorAll('.model')], active = models.querySelector('.highlight');
  if (e.key === 'Escape') return closeModels();
  if (e.key === 'Enter' || e.key === ' ') return active?.click();
  if (typing) {
    search = (Date.now() - typedAt < 850 ? search : '') + e.key.toLowerCase();
    typedAt = Date.now();
    const match = list.find(o => o.name.startsWith(search)) || list.find(o => o.name.includes(search));
    if (match) highlight(match);
    return;
  }
  const next = list.indexOf(active) + (e.key === 'ArrowUp' ? -1 : 1);
  highlight(e.key === 'Home' ? list[0] : e.key === 'End' ? list.at(-1) : list[(next + list.length) % list.length]);
};
const composer = $('#composer'), promptBox = $('#prompt');
function grow(box) {
  box.style.height = 'auto';
  box.style.height = box.scrollHeight + 'px';
}
promptBox.onfocus = () => {
  composer.classList.add('expanded');
  grow(promptBox);
};
promptBox.oninput = () => grow(promptBox);
function foldComposer() {
  // :focus-within misses open menus, which would move the box under the pointer. A draft also keeps it open.
  if (!promptBox.value && !composer.contains(document.activeElement) && !composer.querySelector(':popover-open,select:open') &&
      !attachments.composer.active()) composer.classList.remove('expanded');
}
// Let a pointer click land before moving the rows under it.
composer.addEventListener('focusout', () => requestAnimationFrame(() => {
  if (!document.querySelector('button:active')) foldComposer();
}));
addEventListener('click', foldComposer);
async function newTask() {
  if (!await switchView('tasks')) return;
  closeTask(false);
  if (!data.projects.length) return addProject();
  if (!promptBox.value) {
    if (filter) $('#project').value = filter;
    showPicks();
  }
  promptBox.focus();
}
$('#new').onclick = newTask;
async function addProject() {
  const result = await attempt(() => bridge.addProject(), true);
  if (!result?.path) return;
  await refresh();
  if (await chooseProject(result.path)) promptBox.focus();
}
$('#add').onclick = $('#first').onclick = addProject;
const creation = $('#create-project'), projectNameInput = $('#project-name');
function newProject(branch = '') {
  creation.project = typeof branch === 'string' ? branch : '';
  write($('#project-title'),creation.project ? 'New branch' : 'New project');
  $('#creation label').firstChild.textContent = creation.project ? 'Branch name' : 'Project name';
  write($('#creation .primary'),creation.project ? 'Create branch' : 'Create project');
  projectNameInput.value = '';
  $('#creation p').hidden = true;
  write($('#destination'),creation.project ? 'Creates and switches to a new branch in ' + projectName(branch) + '.' :
    'Creates a Git repository in ' + data.settings.projectsFolder);
  creation.showModal();
}
$('#new-project').onclick = newProject;
$('#cancel-project').onclick = () => creation.close();
$('#creation').onsubmit = async e => {
  e.preventDefault();
  const submit = $('#creation .primary');
  if (submit.disabled) return;
  submit.disabled = true;
  const project = creation.project;
  const result = await attempt(() => project ? bridge.newBranch({project,name:projectNameInput.value}) : bridge.newProject(projectNameInput.value));
  submit.disabled = false;
  if (project) {
    if (result?.ok) { creation.close(); gitView.refresh(true); }
    else projectNameInput.focus();
    return;
  }
  if (!result?.path) return projectNameInput.focus();
  creation.close();
  await refresh();
  if (await chooseProject(result.path)) promptBox.focus();
};
composer.onsubmit = async event => {
  event.preventDefault();
  const prompt = promptBox.value.trim(), project = projectSelect.value, picked = choice();
  if (busy || attachments.composer.pending() || !project || !prompt) return promptBox.focus();
  if (!picked) return modelButton.focus();
  busy = true;
  if (!await switchView('tasks')) { busy = false; return; }
  const files = attachments.composer.ids();
  const subagents = picked.agent.id !== 'free' && subagentsEnabled(project);
  showPicks();
  const payload = {project,agent:picked.agent.id,model:picked.model.id,effort:picked.effort,prompt,files,subagents};
  let result;
  try {
    result = await bridge.start(payload);
    if (result?.ok === false && result.needsConfirm) {
      const ok = await decide('Start in a clean branch copy?',
        result.error || 'Uncommitted changes in the main folder will not be carried over.', 'Start anyway');
      if (ok) result = await bridge.start({...payload, confirmed:true});
      else { busy = false; showPicks(); return; }
    }
    if (result?.ok === false) throw new Error(result.error || 'Couldn’t start that task.');
  } catch (err) {
    write(attachments.composer.error, err.message || 'Couldn’t connect. Try again.');
    result = null;
  }
  busy = false;
  showPicks();
  if (!result?.ok) return;
  attachments.composer.sent(files);
  if (promptBox.value.trim() === prompt) {
    promptBox.value = '';
    promptBox.style.height = '';
    composer.classList.remove('expanded');
  }
  if (filter && filter !== project) filter = project;
  if (!jobs.has(result.id)) await refresh();
  render();
  openTask(result.id);
  if (document.activeElement === promptBox && !promptBox.value) rows.get(result.id)?.focus();
};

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
let searchMatches = null, searchSeq = 0, searchTimer;
const jobSearch = $('#job-search'), jobSearchStatus = $('#job-search-status');
jobSearch.oninput = () => {
  clearTimeout(searchTimer);
  const text = jobSearch.value.trim();
  if (!text) {
    ++searchSeq;
    searchMatches = null;
    write(jobSearchStatus,'');
    earlierLimit = pageSize;
    feed();
    return;
  }
  searchTimer = setTimeout(async () => {
    const seq = ++searchSeq;
    const res = await attempt(() => bridge.searchJobs(text),false,jobSearchStatus);
    if (seq !== searchSeq) return;
    if (!res?.ok) return;
    searchMatches = new Set(res.ids || []);
    write(jobSearchStatus, searchMatches.size ? searchMatches.size + (searchMatches.size === 1 ? ' match' : ' matches') : 'No matches');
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
  const queued = standaloneQueued.filter(j => !filter || j.project === filter);
  const buckets = groups.map(() => []);
  for (const [, {members, order}] of trees) {
    const has = status => members.some(j => j.status === status);
    const waits = members.some(needsYou);
    if (!waits && filter && !members.some(j => j.project === filter)) continue;
    const latest = Math.max(...members.map(j => date(timestamp(j))));
    const index = waits ? 0 : (has('running') || has('queued')) ? 1 : latest >= left ? 2 : 3;
    if (index === 3 && searchMatches && !members.some(j => searchMatches.has(j.id))) continue;
    buckets[index].push({family:order, latest});
  }
  const shown = new Set();
  groups.forEach((name,i) => {
    const section = $('#' + name);
    const list = buckets[i].sort((a,b) => b.latest-a.latest);
    if (name === 'running') {
      queued.sort((a,b) => date(a.lastActivity)-date(b.lastActivity));
      for (const j of queued) list.push({family:[{job:j, depth:0, hasChildren:false, subCount:0, runningCount:0, guides:[]}]});
    }
    section.hidden = name === 'earlier' && !!searchMatches ? false : !list.length;
    const tasks = list.flatMap(f => f.family.map(e => e.job));
    const count = name === 'attention' ? tasks.filter(needsYou).length :
      name === 'running' ? tasks.filter(j => ['running','queued'].includes(j.status)).length : tasks.length;
    write(section.querySelector('h2 span'),String(count));
    if (name === 'earlier') $('#more').hidden = count <= earlierLimit;
    const host = name === 'earlier' ? $('#earlier-list') : section;
    let next = name === 'earlier' ? host.firstElementChild : section.querySelector('h2').nextElementSibling;
    let remaining = name === 'earlier' ? earlierLimit : tasks.length;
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
  for (const [id,row] of rows) {
    if (!shown.has(id)) {
      row.remove();
      rows.delete(id);
    }
  }
  if (shown.size && !$('#feed .task[tabindex="0"]')) $('#feed .task').tabIndex = 0;
  const noProjects = !data.projects.length;
  $('#empty').hidden = !noProjects && [...jobs.values()].some(j => !filter || j.project === filter);
  $('#empty h2').textContent = noProjects ? 'Add your first project' : filter ? 'No tasks in ' + projectName(filter) : 'No tasks yet';
  $('#empty p').textContent = noProjects ? 'Choose a folder to start working in.' : 'Describe a task above to get started.';
  $('#first').hidden = !noProjects;
  composer.classList.toggle('full', !jobs.size);
}

// Turn a small Markdown subset into text nodes and known elements only.
function external(url,label) {
  const link = create('a','',label);
  if (/^https:\/\//i.test(url) && URL.canParse(url)) {
    link.href = url;
    link.target = '_blank';
    link.rel = 'noopener noreferrer';
  }
  return link;
}
function inline(el,text) {
  const tokens = /(\x60[^\x60\n]+\x60|\*\*.+?\*\*|\[[^\]\n]+\]\(https:\/\/[^\s)]+\)|https:\/\/[^\s<>]+[^\s<>.,;:!?)])/gi;
  for (const part of text.split(tokens)) {
    const link = /^\[(.+)\]\((https:\/\/.+)\)$/i.exec(part);
    if (link) el.append(external(link[2],link[1]));
    else if (/^https:\/\//i.test(part)) el.append(external(part,part));
    else if (part.startsWith('\x60') && part.endsWith('\x60') && part.length > 2) el.append(create('code','',part.slice(1,-1)));
    else if (part.startsWith('**') && part.endsWith('**') && part.length > 4) el.append(create('strong','',part.slice(2,-2)));
    else el.append(part);
  }
}
function markdown(el,text) {
  if (el.source === text) return;
  el.source = text;
  el.replaceChildren();
  let block, code;
  const lines = text.split(/\r?\n/);
  const cells = line => line.trim().replace(/^\||\|$/g,'').split('|').map(s => s.trim());
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i], heading = /^(#{1,6})\s+(.+)/.exec(line);
    if (/^\s*\x60{3}/.test(line)) {
      if (code) code = null;
      else {
        code = create('pre');
        el.append(code);
      }
      block = null;
    } else if (code) code.append(line + '\n');
    else if (!line.trim()) block = null;
    else if (heading) {
      inline(el.appendChild(create('h' + heading[1].length)),heading[2]);
      block = null;
    } else if (line.includes('|') && lines[i+1]?.includes('|') && cells(lines[i+1]).every(s => /^:?-{3,}:?$/.test(s))) {
      const table = create('table');
      const row = (line,tag) => {
        const tr = table.insertRow();
        for (const value of cells(line)) inline(tr.appendChild(create(tag)),value);
      };
      row(line,'th');
      i++;
      while (lines[i+1]?.includes('|')) row(lines[++i],'td');
      el.append(table);
      block = null;
    } else {
      const match = /^\s*([-*+]|\d+\.)\s+(.*)/.exec(line);
      const type = match ? (match[1].endsWith('.') ? 'ol' : 'ul') : 'p';
      if (block?.localName !== type) {
        block = create(type);
        el.append(block);
      }
      if (match) inline(block.appendChild(create('li')),match[2]);
      else {
        if (block.childNodes.length) block.append(' ');
        inline(block,line);
      }
    }
  }
}
function detail() {
  const el = create('details');
  const summary = create('summary');
  summary.append(icon('right'),create('span','label'));
  el.append(summary,create('div','detail'));
  return el;
}
function showSteps(steps) {
  const runs = [];
  const verbs = {read:'Read', edit:'Edited', run:'Ran', search:'Searched'};
  for (const s of steps) {
    const kind = s.blocked ? 'blocked' : s.ok === false ? 'error' : s.kind;
    const last = runs.at(-1);
    if (Object.hasOwn(verbs,kind) && last?.kind === kind) last.items.push(s);
    else runs.push({id:s.id,kind,items:[s]});
  }
  write($('#step-count'),String(steps.length));
  sync($('#steps'),runs,r => r.id,() => {
    const el = detail();
    el.firstChild.prepend(create('time'),create('i','step-icon'));
    return el;
  },(el,{kind,items}) => {
    const s = items[0], count = items.length;
    const title = count === 1 ? s.text : kind === 'search' ? count + ' searches' :
      verbs[kind] + ' ' + count + (kind === 'run' ? ' commands' : ' files');
    const head = el.firstChild;
    write(head.querySelector('time'),clock.format(new Date(s.at)));
    write(head.querySelector('.label'),title);
    if (el.dataset.kind !== kind) {
      el.dataset.kind = kind;
      head.children[1].replaceChildren(icon(kind === 'error' ? 'failed' : kind));
    }
    // Keep long command output out of the document until requested.
    function fill() {
      if (!el.open) return el.lastChild.replaceChildren();
      let missing = false;
      sync(el.lastChild,items,item => item.id,() => create('pre'),(pre,item) => {
        // Live updates leave step output out, so fetch it once and keep what is shown.
        if (item.detail === undefined) {
          if (!pre.textContent) { pre.textContent = 'Loading…'; missing = true; }
          return;
        }
        write(pre, (count > 1 ? item.text + (item.detail ? '\n' : '') : '') +
          (item.detail || (count === 1 ? new Date(item.at).toLocaleString() : '')));
      });
      if (missing) loadOutput(items,fill);
    }
    el.ontoggle = fill;
    fill();
  });
}
async function loadOutput(items,done) {
  const id = selected;
  const full = await bridge.job(id).catch(() => null);
  if (selected !== id) return;
  const output = new Map(full?.steps.map(s => [s.id,s.detail]));
  for (const item of items) item.detail = output.get(item.id) ?? '';
  done();
}
async function showDiff(el,project,path) {
  const area = el.lastChild;
  if (!el.open || area.dataset.loaded) return;
  area.dataset.loaded = 'yes';
  area.textContent = 'Loading…';
  try {
    const {text,error} = await bridge.diff(project,path);
    if (!el.isConnected) return;
    if (error) throw new Error(error);
    if (!text) { area.textContent = 'No text changes to show.'; return; }
    const pre = create('pre','diff');
    for (const line of text.split(/\r?\n/)) {
      const type = /^(@@|\+\+\+ |--- |diff )/.test(line) ? 'hint' : line.startsWith('+') ? 'plus' : line.startsWith('-') ? 'minus' : '';
      pre.append(create('span',type,line + '\n'));
    }
    area.replaceChildren(pre);
  } catch (error) {
    area.textContent = error.message || 'Couldn’t read this file. Reopen it to try again.';
    delete area.dataset.loaded;
  }
}
let changesRequest = 0, jobRequest = 0, wtRequest = 0, timer;
async function showChanges({id,project,folder}) {
  const target = folder || project;
  const request = ++changesRequest;
  let result;
  try { result = await bridge.changes(target); }
  catch { /* Show the error inline only if this panel is still open. */ }
  if (request !== changesRequest || selected !== id) return;
  const list = result?.files || [];
  write($('#total'),String(list.length));
  write($('#scope'),!result ? 'Couldn’t load changes.' : !result.isGit ? 'This folder doesn’t track changes.' :
    list.length ? 'Current changes across ' + (folder ? 'branch copy' : projectName(project)) :
    folder ? 'No uncommitted changes in this branch copy.' : 'No changes in this project.');
  renderDiffs($('#files'),target,list);
}
async function updateWorktree(j) {
  const bar = $('#worktree-bar');
  if (!j?.worktree || !j.folder) {
    bar.hidden = true;
    return;
  }
  bar.hidden = false;
  write($('#wt-branch'), j.worktree.branch || 'task branch');
  write($('#wt-error'), '');
  write($('#wt-status'), 'Checking…');
  $('#wt-commit-merge').hidden = true;
  $('#wt-merge').hidden = false;
  const active = ['running','queued'].includes(j.status);
  $('#wt-merge').disabled = $('#wt-remove').disabled = active;
  const req = ++wtRequest;
  const res = await attempt(() => bridge.worktree({id:j.id, action:'status'}), false, $('#wt-error'));
  if (req !== wtRequest || selected !== j.id) return;
  if (!res?.ok) {
    write($('#wt-status'), '');
    return;
  }
  if (res.missing) {
    write($('#wt-status'), 'Copy missing');
    $('#wt-merge').disabled = true;
    return;
  }
  const parts = [];
  if (res.uncommitted > 0) parts.push(res.uncommitted + ' uncommitted');
  if (res.unmerged > 0) parts.push(res.unmerged + ' unmerged');
  write($('#wt-status'), parts.length ? parts.join(' · ') : 'Clean and merged');
  if (res.uncommitted > 0) {
    $('#wt-merge').hidden = true;
    $('#wt-commit-merge').hidden = false;
    $('#wt-commit-merge').disabled = active;
  }
}
$('#wt-open-changes').onclick = () => {
  const j = jobs.get(selected);
  if (!j?.folder) return;
  $('#changes').scrollIntoView({block:'nearest',behavior:'smooth'});
  showChanges(j);
};
async function runWorktreeMerge(action) {
  const j = jobs.get(selected);
  if (!j?.worktree) return;
  $('#wt-merge').disabled = $('#wt-commit-merge').disabled = true;
  write($('#wt-error'), '');
  let res;
  try { res = await bridge.worktree({id:j.id, action}); }
  catch (err) { res = {ok:false, error:err.message || 'Merge failed.'}; }
  if (selected !== j.id) return;
  $('#wt-merge').disabled = $('#wt-commit-merge').disabled = false;
  if (res?.needsCommit) {
    $('#wt-merge').hidden = true;
    $('#wt-commit-merge').hidden = false;
    write($('#wt-error'), res.error || 'Uncommitted changes need to be committed first.');
    return;
  }
  if (!res?.ok) {
    const extra = res?.conflict ? (res.verified ? ' Main folder verified unchanged.' : ' Check the main folder in Git before continuing.') : '';
    write($('#wt-error'), (res?.error || 'Could not merge.') + extra);
    return;
  }
  $('#wt-commit-merge').hidden = true;
  $('#wt-merge').hidden = false;
  write($('#wt-status'), res.alreadyMerged ? 'Already merged' : 'Merged into ' + (res.branch || 'main branch'));
  showChanges(j);
}
$('#wt-merge').onclick = () => runWorktreeMerge('merge');
$('#wt-commit-merge').onclick = () => runWorktreeMerge('commitAndMerge');
$('#wt-remove').onclick = async () => {
  const j = jobs.get(selected);
  if (!j?.worktree) return;
  write($('#wt-error'), '');
  let res;
  try { res = await bridge.worktree({id:j.id, action:'remove'}); }
  catch (err) { res = {ok:false, error:err.message || 'Could not remove copy.'}; }
  if (selected !== j.id) return;
  if (res?.needsConfirm) {
    const parts = [];
    if (res.uncommitted > 0) parts.push(res.uncommitted + (res.uncommitted === 1 ? ' uncommitted change' : ' uncommitted changes'));
    if (res.unmerged > 0) parts.push(res.unmerged + (res.unmerged === 1 ? ' unmerged commit' : ' unmerged commits'));
    const detail = 'This branch copy holds ' + (parts.join(' and ') || 'unsaved work') + '. Removing it deletes only the copy folder; the Git branch will be kept.';
    if (!await decide('Remove branch copy?', detail, 'Remove copy')) return;
    res = await attempt(() => bridge.worktree({id:j.id, action:'confirmRemove'}), false, $('#wt-error'));
  } else if (!res?.ok) {
    write($('#wt-error'), res?.error || 'Could not remove branch copy.');
    return;
  }
  if (res?.ok) await refresh();
};
function renderDiffs(parent,project,list,checkbox) {
  sync(parent,list,f => f.path,f => {
    const el = detail();
    el.firstChild.prepend(icon('file'));
    el.firstChild.append(create('span','plus'),create('span','minus'));
    el.ontoggle = () => showDiff(el,project,f.path);
    if (!checkbox) return el;
    const row = create('div','patch');
    row.append(checkbox(f.path),el);
    return row;
  },(row,f) => {
    const el = checkbox ? row.lastChild : row;
    const head = el.firstChild;
    head.title = f.path + ' · ' + f.status;
    write(head.querySelector('.label'),f.path);
    write(head.querySelector('.plus'),f.additions == null ? '' : '+' + f.additions);
    write(head.querySelector('.minus'),f.deletions == null ? '' : '−' + f.deletions);
    const revision = [f.status,f.additions,f.deletions].join('/');
    if (el.revision !== revision) {
      el.revision = revision;
      delete el.lastChild.dataset.loaded;
      if (el.open) showDiff(el,project,f.path);
    }
  });
}
function updateFamilyLinks(j) {
  const parentSec = $('#parent-link');
  const parentJob = j.parentId && j.parentId !== j.id ? jobs.get(j.parentId) : null;
  parentSec.hidden = !parentJob;
  if (parentJob) {
    const btn = create('button');
    btn.type = 'button';
    btn.append(mark(parentJob.agent), create('span', '', 'Parent: ' + parentJob.title));
    btn.onclick = () => openTask(parentJob.id);
    parentSec.replaceChildren(btn);
  } else {
    parentSec.replaceChildren();
  }
  const subSec = $('#subagents-section');
  const children = [...jobs.values()].filter(c => c.parentId === j.id && c.id !== j.id)
    .sort((a, b) => date(a.started) - date(b.started) || a.id.localeCompare(b.id));
  subSec.hidden = !children.length;
  if (children.length) {
    write($('#subagent-total'), String(children.length));
    sync($('#subagents-list'), children, c => c.id, c => {
      const btn = create('button', 'subagent-row');
      btn.type = 'button';
      const txt = create('span', 'subagent-row-text');
      txt.append(create('strong'), create('small'));
      btn.append(mark(c.agent), txt, create('span', 'state'));
      btn.onclick = () => openTask(c.id);
      return btn;
    }, (btn, c) => {
      write(btn.children[1].children[0], c.title);
      write(btn.children[1].children[1], modelName(c));
      stateLabel(btn.children[2], c);
    });
  } else {
    $('#subagents-list').replaceChildren();
  }
}
// The whole message, unless the task was given its own title.
function heading(j) {
  const prompt = j.prompt.trim();
  return prompt.startsWith(j.title.replace(/…$/,'')) ? prompt : j.title;
}
function showApproval(j,need) {
  const actions = $('#limit-actions');
  write($('#asked'),need.tool + '\n' + need.command);
  write($('#asked-rule'),'“Always allow” saves ' + need.rule + ' for this project.');
  $('#asked').hidden = false;
  $('#asked-rule').hidden = !need.rule;
  actions.hidden = false;
  // Updates arrive several times a second. New buttons each time would lose a click.
  if (actions.dataset.request === need.id) return;
  actions.dataset.request = need.id;
  actions.replaceChildren(...[['Allow once','once'],...(need.rule ? [['Always allow','always']] : []),['Deny','deny']].map(([label,choice]) => {
    const button = create('button',choice === 'once' ? 'primary' : '',label);
    button.type = 'button';
    button.onclick = async () => {
      for (const b of actions.children) b.disabled = true;
      if (!await attempt(() => bridge.answerPermission({id:j.id,request:need.id,choice}))) {
        for (const b of actions.children) b.disabled = false;
      }
    };
    return button;
  }));
}
function review(j, loading = false) {
  write($('#by'),modelName(j));
  write($('#where'),projectName(j.project));
  // Summaries hold only the start of the message, so keep the full one while reloading.
  if (!loading || !$('#title').textContent.startsWith(heading(j))) write($('#title'),heading(j));
  stateLabel($('#status'),j);
  write($('#elapsed'),idle(j) || age(j));
  updateFamilyLinks(j);
  const need = needsYou(j) && j.need;
  const approval = need?.kind === 'approval';
  $('#asked').hidden = $('#asked-rule').hidden = true;
  $('#question').hidden = !need;
  const limitActions = $('#limit-actions');
  limitActions.hidden = true;
  write($('#limit-error'), '');
  if (need) {
    const h = $('#question h2');
    const isLimit = need.kind === 'limit';
    if (h.dataset.kind !== need.kind) {
      h.dataset.kind = need.kind;
      h.replaceChildren(icon(isLimit ? 'limit' : need.kind),
        isLimit ? 'Usage limit reached' : approval ? 'Needs approval' : 'Needs a choice');
    }
    write($('#question p'),approval ? need.reason || 'Claude wants to use ' + need.tool + '.' : loading ? '' : need.text);
    if (approval) showApproval(j,need);
    else delete limitActions.dataset.request;
    if (isLimit && !loading) {
      limitActions.replaceChildren();
      const waitLabel = need.resetsAt && date(need.resetsAt) > Date.now()
        ? 'Wait (resets ' + localTime(need.resetsAt) + ')' : 'Wait';
      const waitBtn = create('button', 'primary', waitLabel);
      waitBtn.type = 'button';
      waitBtn.disabled = !need.resetsAt;
      waitBtn.onclick = async () => {
        const res = await attempt(() => bridge.limitChoice({id:j.id, choice:'wait'}), false, $('#limit-error'));
        if (res?.ok) refresh();
      };
      const anotherBtn = create('button', '', 'Use another model');
      anotherBtn.type = 'button';
      anotherBtn.onclick = async () => {
        if (!data.projects.some(p => p.path === j.project)) return write($('#limit-error'),'Open this project folder again to use another model.');
        if ((promptBox.value || attachments.composer.active()) &&
            !await decide('Replace your draft?', 'This task’s prompt will replace the text in the composer.', 'Replace')) return;
        const res = await attempt(() => bridge.limitChoice({id:j.id, choice:'another'}), false, $('#limit-error'));
        if (!res?.ok) return;
        if (await chooseProject(res.project || j.project, 'tasks')) {
          attachments.composer.sent(attachments.composer.ids());
          promptBox.value = res.prompt || j.prompt;
          grow(promptBox);
          openModels();
        }
      };
      const stopBtn = create('button', '', 'Stop');
      stopBtn.type = 'button';
      stopBtn.onclick = async () => {
        const res = await attempt(() => bridge.limitChoice({id:j.id, choice:'stop'}), false, $('#limit-error'));
        if (res?.ok) refresh();
      };
      limitActions.append(waitBtn, anotherBtn, stopBtn);
      limitActions.hidden = false;
    }
    $('#read-only').hidden = isLimit || approval || j.canReply;
    write($('#read-only'),j.source === 'terminal' ? 'Reply in the window where you started this task.' : 'This task can’t accept replies. Start a new task to continue.');
  }
  $('#reply').hidden = !j.canReply || need?.kind === 'limit';
  $('#message').placeholder = need ? 'Write your reply' : 'Send a message';
  $('#message').setAttribute('aria-label',$('#message').placeholder);
  const queued = j.status === 'queued';
  $('#retry').hidden = !['failed','stopped'].includes(j.status);
  $('#task-menu').hidden = !['done','failed','stopped','needs-you'].includes(j.status);
  $('#stop').hidden = j.status !== 'running' && !queued;
  write($('#stop span'),queued ? 'Cancel' : 'Stop');
  $('#stop').disabled = j.source !== 'app';
  $('#stop').title = $('#stop').disabled ? 'Only tasks started here can be stopped here.' : queued ? 'Cancel this task' : 'Stop this task';
  $('#loading').hidden = !loading;
  $('#activity').hidden = loading;
  $('#outcome').hidden = loading || (!!need && (!j.result || j.result === need.text));
  if (loading) return;
  markdown($('#result'),queued ? preview(j) : j.result || preview(j));
  showSteps(j.steps);
}
function clearDetails() {
  markdown($('#result'),'');
  $('#question p').textContent = '';
  $('#steps').replaceChildren();
  $('#step-count').textContent = '';
}
async function loadTask(id) {
  const request = ++jobRequest;
  clearDetails();
  write($('#loading'),'Loading task…');
  review(jobs.get(id),true);
  let full;
  try { full = await bridge.job(id); }
  catch { /* Missing and unreadable records have the same recovery. */ }
  if (selected !== id || request !== jobRequest) return;
  if (full?.id !== id || !Array.isArray(full.steps)) {
    write($('#loading'),'Couldn’t load this task. Reopen it to try again.');
    return;
  }
  review(full);
}
function updateTask(previous) {
  const j = jobs.get(selected);
  if (!j || j === previous) return;
  if (j.status === 'running') {
    ++jobRequest;
    review(j);
  } else if (j.status !== previous?.status || j.lastActivity !== previous.lastActivity ||
      j.result !== previous.result || j.need?.text !== previous.need?.text) {
    loadTask(selected);
  }
}
function clearPanel() {
  ++jobRequest;
  ++changesRequest;
  ++wtRequest;
  clearTimeout(timer);
  timer = null;
  clearDetails();
  $('#files').replaceChildren();
  $('#message').value = '';
  $('#worktree-bar').hidden = true;
  $('#parent-link').hidden = true;
  $('#parent-link').replaceChildren();
  $('#subagents-section').hidden = true;
  $('#subagents-list').replaceChildren();
  write($('#wt-error'),'');
  write($('#limit-error'),'');
  attachments.reply.close();
}
function openTask(id) {
  const j = jobs.get(id);
  if (!j) return;
  if (selected !== id) {
    rows.get(selected)?.setAttribute('aria-pressed',false);
    clearPanel();
    selected = id;
    rows.get(id)?.setAttribute('aria-pressed',true);
    $('aside').hidden = false;
    $('#author').replaceChildren(mark(j.agent));
    $('#message').value = drafts.get(id) || '';
    attachments.reply.render();
    $('#total').textContent = '';
    $('#scope').textContent = 'Loading…';
    const ed = editorInfo();
    write($('#open'), 'Open in ' + ed.name);
    loadTask(id);
    updateWorktree(j);
    grow($('#message'));
    $('#review').scrollTop = 0;
    showChanges(j);
    layout();
  }
  rows.get(id)?.scrollIntoView({block:'nearest'});
  if (narrow.matches || j.need) (j.need && j.canReply ? $('#message') : $('#close')).focus();
}
function closeTask(restore = true) {
  if (selected == null) return;
  const row = rows.get(selected);
  row?.setAttribute('aria-pressed',false);
  selected = null;
  clearPanel();
  $('aside').hidden = true;
  layout();
  if (restore) (view === 'tasks' ? row || promptBox : $('#tabs [aria-selected=true]')).focus({preventScroll:true});
}
$('#close').onclick = () => closeTask();
$('#open').onclick = () => {
  const j = jobs.get(selected);
  if (!j) return;
  const ed = editorInfo();
  attempt(() => bridge.openIn(j.folder || j.project, ed.id));
};
$('#stop').onclick = () => attempt(() => bridge.stop(selected));
$('#retry').onclick = async () => {
  const id = selected;
  const job = await attempt(() => bridge.job(id));
  if (selected !== id) return;
  if (!job?.prompt) return alertUser('Couldn’t find the original task. Open a new task to try again.');
  if (!data.projects.some(p => p.path === job.project)) return alertUser('Open this project folder again to retry the task.');
  if ((promptBox.value || attachments.composer.active()) &&
      !await decide('Replace your draft?', 'The original task will replace the text and attachments in the composer.', 'Replace')) return;
  if (!await chooseProject(job.project,'tasks')) return;
  attachments.composer.sent(attachments.composer.ids());
  promptBox.value = job.prompt;
  promptBox.focus();
  grow(promptBox);
};
const message = $('#message');
message.oninput = () => {
  drafts.set(selected,message.value);
  grow(message);
};
const sending = new Set();
$('#reply').onsubmit = async event => {
  event.preventDefault();
  const id = selected, text = message.value.trim();
  if (!text || sending.has(id) || attachments.reply.pending() || !jobs.get(id)?.canReply) return;
  sending.add(id);
  const files = attachments.reply.ids();
  const result = await attempt(() => bridge.reply({id,text,files}),false,attachments.reply.error);
  sending.delete(id);
  if (result?.ok) attachments.reply.sent(files,id);
  if (result?.ok && drafts.get(id)?.trim() === text) {
    drafts.delete(id);
    if (id === selected) {
      message.value = '';
      message.style.height = '';
      if ($('#reply').hidden) $('#close').focus();
    }
  }
};

$('#settings').onclick = () => {
  if (settingsView.isOpen()) settingsView.close();
  else settingsView.open();
};

let collapsed = storage('collapsed') === 'true';
let width = Number(storage('width')) || 0;
const grip = $('#resize');
function layout() {
  document.body.classList.toggle('collapsed',collapsed);
  $('#collapse').title = collapsed ? 'Expand sidebar' : 'Collapse sidebar';
  $('#collapse').setAttribute('aria-label',$('#collapse').title);
  $('#collapse').setAttribute('aria-expanded',!collapsed);
  $('main').inert = narrow.matches && selected != null;
  const max = Math.max(370, innerWidth - $('nav').offsetWidth - 396);
  const size = Math.max(370,Math.min(max,width || Math.round(innerWidth*.44)));
  document.body.style.setProperty('--panel',size + 'px');
  grip.setAttribute('aria-valuemin',370);
  grip.setAttribute('aria-valuemax',max);
  grip.setAttribute('aria-valuenow',size);
  if ($('main').inert && ($('main').contains(document.activeElement) || document.activeElement === document.body)) $('#close').focus();
  if (anchor) positionUsage();
  if (models.matches(':popover-open')) positionMenu(models,modelButton);
}
$('#collapse').onclick = () => {
  collapsed = !collapsed;
  storage('collapsed',collapsed);
  layout();
};
function resize(value) {
  width = Math.max(370,Math.min(+grip.getAttribute('aria-valuemax'),value));
  layout();
}
grip.onpointerdown = e => grip.setPointerCapture(e.pointerId);
grip.onpointermove = e => {
  if (grip.hasPointerCapture(e.pointerId)) resize(innerWidth - e.clientX);
};
grip.onlostpointercapture = () => storage('width',width);
grip.onkeydown = e => {
  if (!['ArrowLeft','ArrowRight'].includes(e.key)) return;
  resize(+grip.getAttribute('aria-valuenow') + (e.key === 'ArrowLeft' ? 20 : -20));
  storage('width',width);
};
addEventListener('resize',layout);
const fallbackShortcuts = {
  newTask:'Ctrl+N', settings:'Ctrl+,', terminal:'Ctrl+`', file:'Ctrl+P', search:'Ctrl+Shift+F', save:'Ctrl+S'
};
function matchesShortcut(e, spec) {
  if (!spec || typeof spec !== 'string') return false;
  const parts = spec.split('+');
  const keyPart = parts.pop().toUpperCase();
  const wantCtrl = parts.includes('Ctrl');
  const wantAlt = parts.includes('Alt');
  const wantShift = parts.includes('Shift');
  if (e.ctrlKey !== wantCtrl || e.altKey !== wantAlt || e.shiftKey !== wantShift || e.metaKey) return false;
  const actual = e.code === 'Backquote' ? '`' : e.key.toUpperCase();
  return actual === keyPart;
}
function updateShortcutLabels() {
  const sc = {...fallbackShortcuts, ...(data?.settings?.shortcuts || {})};
  const kbd = $('#new kbd');
  if (kbd) write(kbd, sc.newTask.replace(/\+/g,' '));
  $('#new').title = 'New task (' + sc.newTask + ')';
  $('#settings').title = 'Settings (' + sc.settings + ')';
  $('#toggle-shell').title = 'Toggle terminal (' + sc.terminal + ')';
  $('#files-tab').title = 'Go to file (' + sc.file + ')';
  $('#search-text').title = 'Search in files (' + sc.search + ')';
  $('#save').title = 'Save (' + sc.save + ')';
}
// On the forms, so nothing else that is open can block it. The file picker inside handles Enter first.
for (const box of [promptBox,message]) box.form.addEventListener('keydown',e => {
  if (e.target !== box || e.key !== 'Enter' || e.defaultPrevented || e.isComposing || e.shiftKey || e.altKey || e.metaKey) return;
  e.preventDefault();
  // insertText keeps the new line in the box's undo history.
  if (e.ctrlKey) document.execCommand('insertText',false,'\n');
  else box.form.requestSubmit();
});
addEventListener('keydown',async e => {
  if (e.defaultPrevented || e.isComposing || $('dialog[open],:popover-open') || !data) return;
  if (typeof settingsView !== 'undefined' && settingsView.isRecording()) return;
  // An open dropdown handles its own keys.
  if (e.target.matches('option,select:open')) return;
  if (e.key === 'Escape' && anchor) return hideUsage();
  if (card.contains(e.target)) return;
  const sc = {...fallbackShortcuts, ...(data.settings.shortcuts || {})};
  if (matchesShortcut(e, sc.terminal)) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    return terminalPanel.toggle();
  }
  if (e.target.closest('#terminal')) return;
  if (matchesShortcut(e, sc.settings)) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    if (settingsView.isOpen()) settingsView.close();
    else settingsView.open();
    return;
  }
  if (e.key === 'Escape' && settingsView.isOpen()) {
    e.preventDefault();
    return settingsView.close();
  }
  if (settingsView.isOpen()) return;
  if (matchesShortcut(e, sc.file)) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    if (await switchView('files')) fileView.find(false);
    return;
  }
  if (matchesShortcut(e, sc.search)) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    if (await switchView('files')) fileView.find(true);
    return;
  }
  if (matchesShortcut(e, sc.save) && view === 'files' && !$('main').inert) {
    e.preventDefault();
    return fileView.save();
  }
  if (e.target.closest('.workspace,#tabs') || e.target.matches('select')) return;
  if (matchesShortcut(e, sc.newTask)) {
    e.preventDefault();
    newTask();
  } else if (e.key === 'Escape') {
    if (!$('#notice').hidden) $('#notice').hidden = true;
    else if (selected != null) closeTask();
    else promptBox.blur();
  } else if (view === 'tasks' && ['ArrowUp','ArrowDown'].includes(e.key) && !e.target.matches('textarea,select,input') && !$('main').inert) {
    if (e.target.closest('aside') && !e.target.matches('#close')) return;
    const list = [...document.querySelectorAll('.task')];
    if (!list.length) return;
    e.preventDefault();
    const current = list.indexOf(e.target.closest('.task') || rows.get(selected));
    const next = current < 0 ? 0 : current + (e.key === 'ArrowUp' ? -1 : 1);
    list[Math.max(0,Math.min(next,list.length-1))].focus();
  }
});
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
  showPicks();
  terminalPanel.theme();
  if (typeof settingsView !== 'undefined') settingsView.refreshIfOpen();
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
  attachments.reply.prune();
  pickers();
  render();
  if (first && bridge.preview === 'usage') showUsage($('#usage .codex'));
  else if (first && bridge.preview === 'models') openModels();
  else if (first && bridge.preview) bridge.showPreview();
  else if (first && bridge.selected) openTask(bridge.selected);
  else if (selected != null) {
    updateTask(previous);
    const cur = jobs.get(selected);
    updateWorktree(cur);
    showChanges(cur);
  }
}
function refreshChanges() {
  timer = null;
  if (selected != null) showChanges(jobs.get(selected));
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
  if (j.project === (filter || currentProject)) gitView.schedule();
  if (old && old.status === j.status && old.parentId === j.parentId && old.project === j.project) {
    const row = rows.get(j.id);
    if (row) updateRow(row,j);
  } else {
    render();
    // The bridge includes today's totals with state, not individual job events.
    if (!pending && (!old || old.status !== j.status)) refresh();
  }
  if (selected === j.id) updateTask(old);
  else if (selected != null && $('#loading').hidden && (selected === j.parentId || jobs.get(selected)?.parentId === j.id)) {
    updateFamilyLinks(jobs.get(selected));
  }
  if (jobs.get(selected)?.project === j.project && !timer) {
    timer = setTimeout(refreshChanges,1000);
  }
}
let offered;
// Asks once per version, and waits while a task runs or another dialog is open.
async function offerUpdate() {
  const next = data.appUpdate?.ready && data.appUpdate.version;
  if (!next || next === offered || document.querySelector('dialog[open]') ||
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
