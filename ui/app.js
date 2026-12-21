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
  permission:'M5 10h14v11H5zM8 10V7a4 4 0 1 1 8 0v3',
  file:'M5 3h9l5 5v13H5zM14 3v6h5M9 13h6M9 17h4',
  read:'M3 5q4-2 9 1 5-3 9-1v14q-4-2-9 1-5-3-9-1zM12 6v14',
  edit:'m4 16 12-12 4 4L8 20l-5 1ZM14 6l4 4',
  run:'m5 6 6 6-6 6m8 0h6', search:'M16 10A6 6 0 1 1 4 10a6 6 0 1 1 12 0m-1 5 6 6',
  handoff:'M5 4v8q0 4 4 4h11m-5-5 5 5-5 5', say:'M4 4h16v13H9l-5 4z'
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
  }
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
const timestamp = j => j.status === 'running' ? j.started : j.ended || j.lastActivity;
function age(j) {
  const time = duration(Date.now() - date(timestamp(j)));
  return time === 'Just now' ? time : time + (j.status === 'running' ? '' : ' ago');
}
function idle(j) {
  const ms = Date.now() - date(j.lastActivity || j.started);
  return j.status === 'running' && ms >= 300000 ? 'No activity for ' + duration(ms) : '';
}
function preview(j) {
  if (j.status === 'queued') return 'Waiting for a free slot';
  if (j.need) return j.need.text;
  if (j.status === 'running') return idle(j) || j.now || 'Starting…';
  return (j.result || j.now || j.steps.at(-1)?.text || 'No result').trim().split('\n')[0].replace(/\*\*|\x60/g, '');
}
function stateLabel(el, j) {
  const name = j.need?.kind || j.status;
  const label = {done:'Done',running:'Running',queued:'Queued',question:'Needs a choice',permission:'Needs permission',
    'needs-you':'Needs you',failed:'Failed',stopped:'Stopped'}[name];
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
let view = 'tasks';
async function switchView(next, path = filter, changeProject = false) {
  const project = path || currentProject;
  if (next !== 'tasks' && !project) {
    promptBox.focus();
    return false;
  }
  const changing = next !== view || (view !== 'tasks' && project !== filter);
  if (changing && view === 'files' && !await fileView.leave()) return false;
  if (changing && view === 'changes') gitView.leave();
  view = next;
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
    const action = actionsMenu.querySelector('button');
    const error = actionsMenu.querySelector('.error');
    write(error,'');
    write(action,project ? 'Remove from Tesseract' : 'Remove from list');
    action.onclick = async () => {
      if (project && filter === project && !await switchView('tasks')) return;
      const result = await attempt(() => project ? bridge.removeProject(project) : bridge.remove(id),false,error);
      if (!result?.ok) return;
      actionsMenu.hidePopover();
      if (filter === project) filter = '';
      await refresh();
      (project ? $('#all') : $('#tasks-tab')).focus();
    };
    actionsMenu.showPopover({source:button});
    positionMenu(actionsMenu,button);
    button.setAttribute('aria-expanded','true');
    actionsMenu.ontoggle = () => button.setAttribute('aria-expanded',actionsMenu.matches(':popover-open'));
    action.focus();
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
  const count = tasks.filter(j => j.status === 'needs-you').length;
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
function usage() {
  let reset = Infinity;
  sync($('#usage'),data.agents,a => a.id,a => {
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
    const limits = windows(a.id);
    for (const w of limits) reset = Math.min(reset,date(w.resetsAt));
    // The circle shows the 5-hour limit only; the card adds the weekly one. Copilot has just a monthly limit.
    const shown = limits.find(w => w.name === '5-hour limit') || limits.find(w => w.name === 'Monthly credits');
    const used = shown?.usedPercent;
    button.classList.toggle('warning',used >= 80);
    button.classList.toggle('critical',used >= 95);
    button.style.setProperty('--used',shown ? used + '%' : '0%');
    button.setAttribute('aria-label',a.name + ' usage · ' + (shown ? shown.name + ' ' + percent(used) + ' used' : a.note || unknown));
    button.setAttribute('aria-expanded',anchor === button);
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
  const note = reading?.note || data.agents.find(a => a.id === id).note;
  write($('#usage-note'),[!limits.length && unknown,note].filter(Boolean).join(' · '));
  const tokens = today?.tokens == null ? '' : today.tokens.toLocaleString() + ' tokens · ';
  write($('#totals'),'Today · ' + tokens + (today?.jobs ?? 0) + (today?.jobs === 1 ? ' job' : ' jobs'));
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
  const saved = data.settings.modelByProject[projectSelect.value];
  const agent = saved && data.agents.find(a => a.id === saved.agent && a.available);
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
function showPicks() {
  const path = currentProject = projectSelect.value;
  const picked = choice();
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
  $('#agent-note').textContent = !path ? 'Open a folder or create a project to get started.' :
    !picked ? 'Choose a model to start this task.' : picked.agent.id === 'claude' ?
    'Claude leads and hands parts to the others' : picked.agent.name + ' works on this task alone';
  $('#start').disabled = !path || !picked || busy;
  gitView.count(filter || path);
  attachments.composer.projectChanged();
}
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
  for (const agent of data.agents) {
    const group = create('div');
    group.setAttribute('role','group');
    group.setAttribute('aria-label',agent.name);
    const heading = create('h2');
    heading.append(mark(agent.id),agent.name);
    group.append(heading);
    if (!agent.available || !agent.models.length) {
      group.setAttribute('aria-disabled','true');
      heading.append(create('small','',agent.note || 'Unavailable'));
    } else for (const model of agent.models) {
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
  showPicks();
  const result = await attempt(() => bridge.start({project,agent:picked.agent.id,model:picked.model.id,effort:picked.effort,prompt,files}),false,attachments.composer.error);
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
  row.append(mark(agent),create('strong'),create('time'),create('span','preview'),create('span','context'),create('span','state'));
  rows.set(id,row);
  return row;
}
function updateRow(row,j) {
  write(row.children[1],j.title);
  write(row.children[2],age(j));
  row.children[2].title = new Date(timestamp(j)).toLocaleString();
  write(row.children[3],preview(j));
  write(row.children[4],modelName(j) + ' · ' + projectName(j.project));
  stateLabel(row.children[5],j);
  row.setAttribute('aria-pressed', selected === j.id);
  row.classList.toggle('request',j.status === 'needs-you');
  row.title = j.title + '\n' + preview(j);
}
const groups = ['attention','running','recent','earlier'];
const pageSize = 40;
let earlierLimit = pageSize;
$('#more').onclick = () => {
  earlierLimit += pageSize;
  feed();
};
function feed() {
  const families = new Map();
  const queued = [];
  for (const j of jobs.values()) {
    if (j.status === 'queued') {
      if (!filter || j.project === filter) queued.push(j);
      continue;
    }
    const id = jobs.has(j.parentId) ? j.parentId : j.id;
    if (!families.has(id)) families.set(id,[]);
    families.get(id).push(j);
  }
  const buckets = groups.map(() => []);
  for (const [id,family] of families) {
    const has = status => family.some(j => j.status === status);
    if (!has('needs-you') && filter && !family.some(j => j.project === filter)) continue;
    const latest = Math.max(...family.map(j => date(timestamp(j))));
    const index = has('needs-you') ? 0 : has('running') ? 1 : latest >= left ? 2 : 3;
    family.sort((a,b) => a.id === id ? -1 : b.id === id ? 1 : date(a.started)-date(b.started));
    buckets[index].push({family,latest});
  }
  const shown = new Set();
  groups.forEach((name,i) => {
    const section = $('#' + name);
    const list = buckets[i].sort((a,b) => b.latest-a.latest);
    if (name === 'running') {
      queued.sort((a,b) => date(a.lastActivity)-date(b.lastActivity));
      for (const j of queued) list.push({family:[j]});
    }
    section.hidden = !list.length;
    const tasks = list.flatMap(f => f.family);
    const count = name === 'attention' ? tasks.filter(j => j.status === 'needs-you').length :
      name === 'running' ? tasks.filter(j => j.status === 'running').length + queued.length : tasks.length;
    write(section.querySelector('h2 span'),String(count));
    if (name === 'earlier') $('#more').hidden = count <= earlierLimit;
    let next = section.querySelector('h2').nextElementSibling;
    let remaining = name === 'earlier' ? earlierLimit : tasks.length;
    for (const {family} of list) {
      if (!remaining) break;
      const visible = family.length > remaining ? family.slice(0,remaining) : family;
      remaining -= visible.length;
      visible.forEach((j,k) => {
        const row = rows.get(j.id) || makeRow(j);
        shown.add(j.id);
        updateRow(row,j);
        row.classList.toggle('parent', !k && visible.length > 1);
        row.classList.toggle('child', k > 0);
        row.classList.toggle('last', k === visible.length-1);
        place(section,row,next);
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
    const kind = s.ok === false ? 'error' : s.kind;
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
let changesRequest = 0, jobRequest = 0, timer;
async function showChanges({id,project}) {
  const request = ++changesRequest;
  let result;
  try { result = await bridge.changes(project); }
  catch { /* Show the error inline only if this panel is still open. */ }
  if (request !== changesRequest || selected !== id) return;
  const list = result?.files || [];
  write($('#total'),String(list.length));
  write($('#scope'),!result ? 'Couldn’t load changes.' : !result.isGit ? 'This folder doesn’t track changes.' :
    list.length ? 'Current changes across ' + projectName(project) : 'No changes in this project.');
  renderDiffs($('#files'),project,list);
}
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
function review(j, loading = false) {
  write($('#by'),modelName(j));
  write($('#where'),projectName(j.project));
  write($('#title'),j.title);
  stateLabel($('#status'),j);
  write($('#elapsed'),idle(j) || age(j));
  const need = j.status === 'needs-you' && j.need;
  $('#question').hidden = !need;
  if (need) {
    const h = $('#question h2');
    const permission = need.kind === 'permission';
    if (h.dataset.kind !== need.kind) {
      h.dataset.kind = need.kind;
      h.replaceChildren(icon(need.kind),permission ? 'Needs permission' : 'Needs a choice');
    }
    write($('#question p'),loading ? '' : need.text);
    $('#read-only').hidden = j.canReply;
    write($('#read-only'),j.source === 'terminal' ? 'Reply in the window where you started this task.' : 'This task can’t accept replies. Start a new task to continue.');
  }
  const reply = $('#reply'), holder = need ? $('#answer') : $('#follow');
  if (reply.parentNode !== holder) place(holder,reply,null);
  reply.hidden = !j.canReply;
  $('#message').placeholder = need ? 'Write your reply' : 'Ask a follow-up';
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
  clearTimeout(timer);
  timer = null;
  clearDetails();
  $('#files').replaceChildren();
  $('#message').value = '';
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
    loadTask(id);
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
$('#open').onclick = () => attempt(() => bridge.openIn(jobs.get(selected).project,'vscode'));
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

const dialog = $('#options');
const prefs = ['claudeMode','theme','textSize','projectsFolder'];
function explainMode() {
  $('#mode-note').textContent = {
    auto:'Claude checks each action and pauses if it needs your help.',
    acceptEdits:'Claude can edit files without asking for each change. Other checks still apply.',
    plan:'Claude can look around and suggest changes. It won’t edit files.'
  }[$('#claudeMode').value];
}
$('#claudeMode').onchange = explainMode;
$('#settings').onclick = () => {
  for (const key of prefs) $('#' + key).value = data.settings[key];
  $('#maxRunning').value = data.settings.maxRunning ?? 3;
  $('#notify').checked = data.settings.notify;
  $('#preferences p').hidden = true;
  explainMode();
  dialog.showModal();
};
$('#cancel').onclick = () => dialog.close();
$('#preferences').onsubmit = async e => {
  e.preventDefault();
  const partial = {notify:$('#notify').checked,maxRunning:Number($('#maxRunning').value)};
  for (const key of prefs) if ($('#'+key).value) partial[key] = $('#'+key).value;
  if (!/^[a-z]:[\\/]/i.test(partial.projectsFolder)) return alertUser('Enter a full folder path, including the drive letter.');
  const result = await attempt(() => bridge.saveSettings(partial));
  if (!result) return;
  data.settings = result;
  dialog.close();
  render();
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
addEventListener('keydown',async e => {
  if (e.defaultPrevented || e.isComposing || $('dialog[open],:popover-open') || !data) return;
  // An open dropdown handles its own keys.
  if (e.target.matches('option,select:open')) return;
  if (e.key === 'Escape' && anchor) return hideUsage();
  if (card.contains(e.target)) return;
  const key = e.key.toLowerCase();
  if (e.ctrlKey && (key === '`' || e.code === 'Backquote')) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    return terminalPanel.toggle();
  }
  if (e.target.closest('#terminal')) return;
  if (e.ctrlKey && (key === 'p' || (e.shiftKey && key === 'f'))) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    if (await switchView('files')) fileView.find(key === 'f');
    return;
  }
  if (e.ctrlKey && key === 's' && view === 'files' && !$('main').inert) {
    e.preventDefault();
    return fileView.save();
  }
  if (e.target.closest('.workspace,#tabs') || e.target.matches('select')) return;
  if (e.ctrlKey && key === 'n') {
    e.preventDefault();
    newTask();
  } else if (e.key === 'Escape') {
    if (!$('#notice').hidden) $('#notice').hidden = true;
    else if (selected != null) closeTask();
    else promptBox.blur();
  } else if (e.ctrlKey && e.key === 'Enter' && e.target.form) {
    e.preventDefault();
    e.target.form.requestSubmit();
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
  document.documentElement.dataset.theme = data.settings.theme;
  document.documentElement.dataset.size = data.settings.textSize;
  if (filter && !data.projects.some(p => p.path === filter)) filter = '';
  if (!jobs.has(selected)) closeTask(false);
  sidebar();
  feed();
  showPicks();
  terminalPanel.theme();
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
    showChanges(jobs.get(selected));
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
  if (jobs.get(selected)?.project === j.project && !timer) {
    timer = setTimeout(refreshChanges,1000);
  }
}
const ticker = setInterval(() => {
  if (anchor) renderUsage();
  for (const [id,row] of rows) updateRow(row,jobs.get(id));
  const j = jobs.get(selected);
  if (j) write($('#elapsed'),idle(j) || age(j));
},15000);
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
