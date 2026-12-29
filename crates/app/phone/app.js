'use strict';
const $ = (selector,root = document) => root.querySelector(selector);
function create(tag,cls,text) {
  const el = document.createElement(tag);
  if (cls) el.className = cls;
  if (text != null) el.textContent = text;
  return el;
}
function write(el,text) {
  if (el.textContent !== text) el.textContent = text;
}
function store(key,value) {
  try {
    if (value === undefined) return localStorage.getItem(key);
    if (value) localStorage.setItem(key,value);
    else localStorage.removeItem(key);
  } catch {}
  return null;
}
const standalone = navigator.standalone === true || matchMedia('(display-mode: standalone)').matches;
const apple = /iPhone|iPad|iPod/.test(navigator.userAgent) || (/Mac/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);

// The computer

class Refused extends Error {}
/** Proves that this page is asking: other pages on the computer's name can send the cookie, but not this. */
let secret = store('key') || '';
async function post(path,body,seconds = 20) {
  const answer = await fetch(path,{method:'POST',headers:{'Content-Type':'application/json','X-Tess-Key':secret},body:JSON.stringify(body),signal:AbortSignal.timeout(seconds * 1000)});
  if (answer.status === 401) throw new Refused();
  return answer.json();
}
const AWAY = 'Can’t reach your computer. It may be asleep, or Tesseract is closed.';
function offline(on) {
  $('#offline').hidden = !on;
  write($('#offline span'),on ? AWAY : '');
}
function showError(el,text) {
  el.hidden = !text;
  write(el,text || '');
}
/** Sends one press. A lost connection sends it again with the same key, so it happens once. */
async function press(body,errorBox,buttons = []) {
  body = {...body,key:crypto.randomUUID(),run:data.run};
  showError(errorBox,'');
  for (const button of buttons) button.disabled = true;
  try {
    for (let again = false;; again = true) {
      try {
        const answer = await post('/call',body,60);
        offline(false);
        if (!answer.ok && !answer.needsConfirm) showError(errorBox,answer.error || 'That did not work.');
        return answer;
      } catch (err) {
        if (err instanceof Refused) {
          connect();
          return {ok:false};
        }
        if (again) {
          offline(true);
          showError(errorBox,'It is not certain that this arrived. Check the task before you send it again.');
          return {ok:false};
        }
        await new Promise(done => setTimeout(done,1500));
      }
    }
  } finally {
    for (const button of buttons) button.disabled = false;
  }
}

let data, stream, loading, retry;
const jobs = new Map();
function load() {
  return loading ||= (async () => {
    clearTimeout(retry);
    try {
      const answer = await post('/call',{method:'overview'});
      if (!answer.ok) throw new Error(answer.error);
      data = answer;
      jobs.clear();
      for (const job of answer.jobs) jobs.set(job.id,job);
      offline(false);
      if (!stream) listen();
      return true;
    } catch (err) {
      if (err instanceof Refused) {
        connect();
        return false;
      }
      offline(true);
      retry = setTimeout(refresh,5000);
      return null;
    } finally {
      loading = null;
    }
  })();
}
function listen() {
  stream?.close();
  stream = new EventSource('/events?key=' + secret);
  stream.onmessage = e => {
    if (e.data === 'refresh' || e.data === 'bye') {
      if (e.data === 'bye') hangUp();
      soon();
      return;
    }
    const {job} = JSON.parse(e.data);
    jobs.set(job.id,job);
    draw();
    if (opened === job.id) fetchTask();
  };
  stream.onerror = () => {
    // The browser tries again by itself unless the answer was a refusal.
    if (stream?.readyState === EventSource.CLOSED) hangUp();
    clearTimeout(retry);
    retry = setTimeout(refresh,1500);
  };
}
function hangUp() {
  stream?.close();
  stream = null;
}
/** Runs at once, then at most once a second unless it is urgent, and always once more after the last call. */
function calm(run) {
  let timer, last = 0, busy = false, more = '';
  const call = urgent => {
    if (busy) {
      more = urgent === true || more === 'now' ? 'now' : 'later';
      return;
    }
    clearTimeout(timer);
    timer = setTimeout(async () => {
      busy = true;
      try { await run(); } finally {
        busy = false;
        last = Date.now();
        const again = more;
        more = '';
        if (again) call(again === 'now');
      }
    },urgent === true ? 0 : Math.max(0,last + 1000 - Date.now()));
  };
  return call;
}
async function refresh() {
  if (!$('#connect').hidden) return;
  if (await load()) {
    route();
    fetchTask();
    keepPush();
  }
}
const soon = calm(refresh);
document.addEventListener('visibilitychange',() => {
  // An iPhone cuts the connection in the background without saying so.
  if (document.hidden || !$('#connect').hidden) return;
  hangUp();
  refresh();
});
$('#offline button').onclick = refresh;

// Pages

let page = '', opened = '';
function show(id) {
  for (const main of document.querySelectorAll('main')) main.hidden = main.id !== id;
  page = id;
}
function route() {
  if (!data) return;
  const [,name,id] = /^#(\w+)(?:=(.+))?$/.exec(location.hash) || [];
  const before = page, was = opened;
  opened = name === 'job' && id ? decodeURIComponent(id) : '';
  show(opened ? 'task' : name === 'new' ? 'create' : name === 'settings' ? 'options' : 'list');
  if (opened && (opened !== was || before !== 'task')) openTask();
  if (page === 'create' && before !== 'create') openCreate();
  if (page === 'options') drawPush();
  draw();
}
function closeDialogs() {
  for (const dialog of document.querySelectorAll('dialog[open]')) dialog.close();
}
window.addEventListener('hashchange',() => {
  if (data) closeDialogs();
  route();
});
const go = hash => { location.hash = hash; };
for (const button of document.querySelectorAll('.back')) button.onclick = () => go(page === 'task' && jobs.get(opened)?.parentId ? 'job=' + encodeURIComponent(jobs.get(opened).parentId) : '');
$('#new').onclick = () => go('new');
$('#settings').onclick = () => go('settings');

// iOS lays the keyboard over the page instead of making it smaller.
function fit() {
  const view = window.visualViewport;
  if (!view || view.scale > 1.01) return;
  document.documentElement.style.setProperty('--h',view.height + 'px');
  document.body.classList.toggle('typing',window.innerHeight - view.height > 120);
  window.scrollTo(0,0);
}
window.visualViewport?.addEventListener('resize',fit);
window.visualViewport?.addEventListener('scroll',fit);

function sure(text,button) {
  const dialog = $('#sure'), [yes,no] = dialog.querySelectorAll('button');
  write($('p',dialog),text);
  write(yes,button);
  return new Promise(done => {
    let answer = false;
    yes.onclick = () => { answer = true; dialog.close(); };
    no.onclick = () => dialog.close();
    dialog.onclose = () => done(answer);
    dialog.showModal();
  });
}

// Connecting

let linked = /^[A-Z0-9]{8}$/.exec(new URLSearchParams(location.search).get('pair') || '')?.[0] || '';
function connect() {
  hangUp();
  clearTimeout(retry);
  const first = page !== 'connect', steps = !!linked && apple && !standalone;
  offline(false);
  closeDialogs();
  // Nothing from before may come back with the Back button or a notification.
  data = null;
  opened = '';
  jobs.clear();
  show('connect');
  if (!first) return;
  $('#install').hidden = !steps;
  $('#pair').hidden = steps;
  write($('#install output'),linked);
  if (linked && !steps) pair(linked);
}
async function pair(code) {
  const error = $('#connect .error'), button = $('#pair button');
  showError(error,'');
  button.disabled = true;
  const kind = /iPhone|iPad|Android/.exec(navigator.userAgent)?.[0] || (apple ? 'iPad' : 'Browser');
  try {
    const answer = await post('/pair',{code,name:kind});
    if (!answer.ok) throw new Error(answer.error);
    secret = answer.key;
    store('key',secret);
    linked = '';
    history.replaceState(null,'','/');
    page = '';
    show('');
    await refresh();
  } catch (err) {
    $('#install').hidden = true;
    $('#pair').hidden = false;
    showError(error,err instanceof SyntaxError || err.name === 'TimeoutError' || err instanceof TypeError ? AWAY : err.message);
  } finally {
    button.disabled = false;
  }
}
$('#pair').onsubmit = e => {
  e.preventDefault();
  pair($('#code').value.replace(/[\s-]/g,'').toUpperCase());
};
$('#here').onclick = () => pair(linked);
$('#copy').onclick = async () => {
  await navigator.clipboard.writeText(linked);
  write($('#copy'),'Copied');
};

// Tasks

const date = value => new Date(value).getTime();
function duration(ms) {
  const mins = Math.floor(ms / 60000);
  if (mins < 1) return 'Just now';
  if (mins < 60) return mins + ' min';
  if (mins < 1440) return Math.floor(mins / 60) + ' hr';
  return Math.floor(mins / 1440) + ' d';
}
const needsYou = j => j.status === 'needs-you' || j.need?.kind === 'approval' || (j.status === 'running' && !!j.stuck);
const active = j => j.status === 'running' || j.status === 'queued';
const when = j => date(j.status === 'running' ? j.started : j.ended || j.lastActivity || j.started) || 0;
function age(j) {
  const time = duration(Date.now() - when(j));
  return time === 'Just now' || j.status === 'running' ? time : time + ' ago';
}
const plain = text => text.replace(/^#{1,6}\s+/gm,'').replace(/\[([^\]]+)\]\([^)]*\)?/g,'$1').replace(/\*\*|\x60/g,'');
function doing(j) {
  if (j.status === 'queued') return j.now || 'Waiting for a free slot';
  if (j.need) return j.need.text || j.need.reason || j.need.command || '';
  if (j.stuck) return j.stuck.message || '';
  if (j.status !== 'running') return '';
  const quiet = Date.now() - date(j.lastActivity || j.started);
  return quiet >= 300000 ? 'No activity for ' + duration(quiet) : j.now || 'Starting…';
}
function state(j) {
  const check = j.status === 'done' && {running:['Checking…','running'],failed:['Checks failed','failed'],timeout:['Checks took too long','failed']}[j.check?.state];
  if (check) return check;
  const need = {question:'Needs a choice',approval:'Needs approval',limit:'Limit reached'}[j.need?.kind];
  if (need) return [need,'waiting'];
  if (j.status === 'running' && j.stuck) return ['May be stuck','waiting'];
  if (j.status === 'stopped' && j.interrupted) return ['Interrupted',''];
  return {done:['Done','done'],running:['Running','running'],queued:['Queued',''],'needs-you':['Needs you','waiting'],failed:['Failed','failed'],stopped:['Stopped','']}[j.status] || [j.status,''];
}
const agentName = id => data.agents.find(a => a.id === id)?.name || (id ? id[0].toUpperCase() + id.slice(1) : 'Agent');
const projectName = path => path ? data.projects.find(p => p.path === path)?.name || path.split(/[\\/]/).pop() : '';
function modelName(j) {
  const name = data.agents.find(a => a.id === j.agent)?.models.find(m => m.id === j.model)?.name || j.model || '';
  return name.startsWith(agentName(j.agent)) ? name : [agentName(j.agent),name].filter(Boolean).join(' ');
}
const children = id => [...jobs.values()].filter(j => j.parentId === id);

/** Keeps the elements that stay, so a tap is never lost to a redraw. */
function rows(parent,items,key,build,update) {
  const old = new Map([...parent.children].map(el => [el.key,el]));
  let next = parent.firstElementChild;
  for (const item of items) {
    const id = key(item), el = old.get(id) || build(item);
    el.key = id;
    old.delete(id);
    update(el,item);
    if (el === next) next = next.nextElementSibling;
    else parent.insertBefore(el,next);
  }
  for (const el of old.values()) el.remove();
}
function jobRow() {
  const el = create('button','row');
  el.type = 'button';
  el.append(create('span','state'),create('b'),create('span','text'),create('span','meta'));
  el.lastChild.append(create('span'),'');
  return el;
}
function fillDot(el,agent) {
  el.className = 'dot ' + (agent || '');
  el.role = 'img';
  el.ariaLabel = agentName(agent);
}
function fillRow(el,j) {
  const [label,tone] = state(j), below = children(j.id).filter(active).length;
  $('.state',el).className = 'state ' + tone;
  write($('.state',el),label);
  write($('b',el),j.title || 'Task');
  write($('.text',el),plain((doing(j) || j.result || '').trim().split('\n')[0]));
  fillDot($('.meta span',el),j.agent);
  $('.meta',el).lastChild.data = [projectName(j.project),age(j),below && (below === 1 ? '1 subagent' : below + ' subagents')].filter(Boolean).join(' · ');
  el.onclick = () => go('job=' + encodeURIComponent(j.id));
}
const days = ['Mondays','Tuesdays','Wednesdays','Thursdays','Fridays','Saturdays','Sundays'];
const planTime = ({when:w}) => ({once:w.date,daily:'Daily',weekdays:'Weekdays',weekly:days[w.day]}[w.kind] || '') + ' at ' + w.time;
function fillPlan(el,p) {
  $('.state',el).className = 'state';
  write($('.state',el),p.on ? '' : 'Off');
  write($('b',el),p.prompt);
  write($('.text',el),p.reason || planTime(p));
  fillDot($('.meta span',el),p.agent);
  $('.meta',el).lastChild.data = [projectName(p.project),modelName(p)].filter(Boolean).join(' · ');
  el.onclick = () => openPlan(p);
}
function openPlan(p) {
  const dialog = $('#plan'), error = $('.error',dialog), buttons = [...dialog.querySelectorAll('button')], [run,turn,remove,close] = buttons;
  write($('h2',dialog),planTime(p));
  write($('.text',dialog),p.prompt);
  write($('.muted',dialog),[projectName(p.project),modelName(p),p.on ? '' : 'Off',p.reason].filter(Boolean).join(' · '));
  write(turn,p.on ? 'Turn off' : 'Turn on');
  showError(error,'');
  const send = async action => {
    if (!(await press({method:'plan',id:p.id,token:p.token,action},error,buttons)).ok) return;
    dialog.close();
    soon(true);
  };
  run.onclick = () => send('runNow');
  turn.onclick = () => send('switch');
  remove.onclick = async () => { if (await sure('Remove this plan?','Remove')) send('remove'); };
  close.onclick = () => dialog.close();
  dialog.showModal();
}
function drawList() {
  const all = [...jobs.values()].sort((a,b) => when(b) - when(a));
  // A subagent is under its task, unless it waits for an answer.
  const top = all.filter(j => !j.parentId || !jobs.has(j.parentId));
  const groups = [
    ['Needs you',all.filter(needsYou)],
    ['Running',top.filter(j => !needsYou(j) && active(j))],
    ['Planned',data.plans || []],
    ['Finished',top.filter(j => !needsYou(j) && !active(j))]
  ].filter(([,list]) => list.length);
  rows($('#groups'),groups,g => g[0],([name]) => {
    const section = create('section');
    section.append(create('h2','',name),create('div'));
    return section;
  },(el,[name,list]) => rows(el.lastChild,list,j => j.id,jobRow,name === 'Planned' ? fillPlan : fillRow));
  $('#empty').hidden = !!groups.length;
}
function draw() {
  if (page === 'list') drawList();
  if (page === 'task') drawTask();
}
setInterval(() => { if (!document.hidden && data) draw(); },30000);

// One task

let task, missing = false;
function openTask() {
  task = null;
  missing = false;
  for (const id of ['#parts','#talk']) $(id).replaceChildren();
  delete $('#need').shown;
  showError($('#task>.error'),'');
  const box = $('#reply textarea');
  box.value = store('draft:' + opened) || '';
  grow(box);
  fetchTask(true);
}
const fetchTask = calm(async () => {
  const id = opened;
  if (!id || document.hidden) return;
  try {
    const answer = await post('/call',{method:'job',id});
    if (opened !== id) return;
    const first = !task;
    missing = !answer.ok;
    if (answer.ok) task = answer.job;
    const scroll = $('#task .scroll'), end = first || scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 80;
    drawTask();
    if (end) scroll.scrollTop = scroll.scrollHeight;
  } catch (err) {
    if (err instanceof Refused) connect();
    else offline(true);
  }
});
function conversation(j) {
  const messages = [], result = j.result?.trim();
  const add = (role,text,at,from) => { if (typeof text === 'string' && text.trim()) messages.push({role,text,at,from}); };
  if (Array.isArray(j.messages)) {
    for (const {role,text,at,from} of j.messages) if (['user','assistant','system','agent'].includes(role)) add(role,text,at,from);
  } else {
    for (const step of j.steps || []) {
      if (step.kind === 'session' && step.text !== 'Context shortened') add('system',step.text,step.at);
      if (step.kind !== 'say') continue;
      const user = step.text === 'You replied';
      add(user ? 'user' : 'assistant',step.detail || (!user && step.text),step.at);
    }
  }
  messages.sort((a,b) => date(a.at) - date(b.at));
  if (j.more) messages.unshift({role:'system',text:'Earlier messages are on your computer.'});
  if (j.prompt?.trim()) messages.unshift({role:'user',text:j.prompt,at:j.started});
  if (result && !messages.some(m => m.role === 'assistant' && m.text.trim() === result)) add('assistant',j.result,j.ended);
  return messages;
}
function part(el,name,fill) {
  if (!el.firstChild) el.append(create('summary'),create('div'));
  write(el.firstChild,name);
  fill(el.lastChild);
}
function drawTask() {
  // The list has the newest state, and the fetched task has the conversation.
  const j = task && jobs.has(opened) ? {...task,...jobs.get(opened),result:task.result} : task || jobs.get(opened);
  const reply = $('#reply'), stop = $('#stop');
  if (!j) {
    write($('#task h1'),missing ? 'This task no longer exists' : 'Task');
    write($('#task header p'),'');
    reply.hidden = stop.hidden = true;
    $('#need').hidden = true;
    write($('#now'),'');
    return;
  }
  const [label] = state(j);
  write($('#task h1'),j.title || 'Task');
  write($('#task header p'),[label,projectName(j.project),modelName(j),age(j)].filter(Boolean).join(' · '));
  stop.hidden = !active(j);
  const hidden = reply.hidden;
  reply.hidden = !(j.source === 'app' && j.status === 'running' ? !j.need : j.canReply);
  // A hidden box has no height to measure.
  if (hidden && !reply.hidden) grow($('textarea',reply));
  const below = children(j.id), files = task?.files || [];
  rows($('#parts'),[
    below.length && {name:'Subagents (' + below.length + ')',fill:el => rows(el,below,b => b.id,jobRow,fillRow)},
    task?.plan && {name:'Plan',fill:el => { el.classList.add('message'); markdown(el,task.plan); }},
    files.length && {name:'Changed files (' + files.length + ')',fill:el => rows(el,files.map(f => typeof f === 'string' ? f : f.path || ''),f => f,() => create('div','file'),write)}
  ].filter(Boolean),p => p.name.split(' (')[0],() => create('details'),(el,p) => part(el,p.name,p.fill));
  if (task) rows($('#talk'),conversation(task).map((m,i) => ({...m,i})),m => m.i + m.role,m => {
    const el = create('article','message ' + m.role);
    if (m.role === 'agent') el.append(create('p','muted'));
    el.append(create('div'));
    return el;
  },(el,m) => {
    if (m.role === 'agent') write(el.firstChild,[m.from?.agent && agentName(m.from.agent),m.from?.title].filter(Boolean).join(' · ') || 'Agent');
    markdown(el.lastChild,m.text);
  });
  write($('#now'),j.need || !task ? '' : doing(j));
  drawNeed(j);
}
function drawNeed(j) {
  const box = $('#need'), need = j.need, id = need ? j.id + need.token : '';
  box.hidden = !need;
  if (box.shown === id) return;
  box.shown = id;
  box.replaceChildren();
  if (!need) return;
  const error = create('p','error');
  error.setAttribute('role','alert');
  error.hidden = true;
  const buttons = create('div','buttons');
  const button = (label,cls,body) => {
    const el = create('button',cls,label);
    el.type = 'button';
    el.onclick = async () => { if ((await press({id:j.id,...body},error,[...buttons.children])).ok) soon(); };
    buttons.append(el);
  };
  if (need.kind === 'approval') {
    box.append(create('h2','',need.reason || agentName(j.agent) + ' wants to use ' + (need.tool || 'a tool') + '.'));
    box.append(create('pre','',[need.tool,need.command].filter(Boolean).join('\n')));
    if (need.tooLong) box.append(create('p','muted','This is too long to show here. Allow it on your computer.'));
    else button('Allow once','primary',{method:'answer',request:need.token,choice:'once'});
    button('Deny','',{method:'answer',request:need.token,choice:'deny'});
  } else if (need.kind === 'limit') {
    box.append(create('h2','','Usage limit reached'),create('p','',need.text || ''));
    const at = need.resetsAt && new Date(need.resetsAt);
    button(at > Date.now() ? 'Wait (resets ' + at.toLocaleString([],{weekday:'short',hour:'numeric',minute:'2-digit'}) + ')' : 'Wait','primary',{method:'limit',choice:'wait'});
    button('Stop','',{method:'limit',choice:'stop'});
  } else {
    box.append(create('h2','','Needs a choice'),create('div','message'));
    markdown(box.lastChild,need.text || need.reason || '');
  }
  box.append(buttons,error);
}
function grow(box) {
  box.style.height = 'auto';
  box.style.height = box.scrollHeight + 2 + 'px';
}
$('#reply textarea').oninput = e => {
  store('draft:' + opened,e.target.value);
  grow(e.target);
};
$('#reply').onsubmit = async e => {
  e.preventDefault();
  const box = $('#reply textarea'), text = box.value.trim(), id = opened;
  if (!text) return;
  const answer = await press({method:'reply',id,text},$('#task>.error'),[$('#reply button')]);
  if (!answer.ok) return;
  if (store('draft:' + id)?.trim() === text) store('draft:' + id,'');
  if (opened === id && box.value.trim() === text) {
    box.value = '';
    grow(box);
    $('#task .scroll').scrollTop = $('#task .scroll').scrollHeight;
  }
  fetchTask();
};
$('#stop').onclick = async () => {
  const id = opened;
  if (await sure('Stop this task?','Stop')) await press({method:'stop',id},$('#task>.error'),[$('#stop')]);
};

// A new task

function options(select,list,value) {
  select.replaceChildren(...list.map(([id,label]) => new Option(label,id)));
  if (list.some(([id]) => id === value)) select.value = value;
}
function left(agent) {
  const used = agent.limits.filter(w => Number.isFinite(w.usedPercent) && date(w.resetsAt) > Date.now()).map(w => w.usedPercent);
  return used.length ? ' · ' + Math.max(0,Math.round(100 - Math.max(...used))) + '% left' : '';
}
const project = () => data.projects.find(p => p.path === $('#project').value);
const agent = () => data.agents.find(a => a.id === $('#agent').value);
function openCreate() {
  options($('#project'),data.projects.map(p => [p.path,p.name || projectName(p.path)]),store('project') || jobs.values().next().value?.project);
  $('#prompt').value = store('draft') || '';
  showError($('#create .error'),data.projects.length ? data.agents.length ? '' : 'Set up an agent on your computer first.' : 'Add a project on your computer first.');
  $('#create .primary').disabled = !data.projects.length || !data.agents.length;
  pickProject();
}
function pickProject() {
  const choice = project()?.choice || {};
  options($('#agent'),data.agents.map(a => [a.id,a.name + left(a)]),choice.agent);
  $('#subagents').checked = !!project()?.subagents;
  pickAgent(choice);
}
function pickAgent(choice = {}) {
  options($('#model'),(agent()?.models || []).map(m => [m.id,m.name]),choice.model);
  pickModel(choice);
}
function pickModel(choice = {}) {
  const levels = agent()?.models.find(m => m.id === $('#model').value)?.efforts || [];
  options($('#effort'),[['','Auto'],...levels.map(l => [l,l[0].toUpperCase() + l.slice(1)])],choice.effort);
  $('#effort-row').hidden = !levels.length;
}
$('#project').onchange = () => { store('project',$('#project').value); pickProject(); };
$('#agent').onchange = () => pickAgent();
$('#model').onchange = () => pickModel();
$('#prompt').oninput = e => store('draft',e.target.value);
$('#create form').onsubmit = async e => {
  e.preventDefault();
  const prompt = $('#prompt').value.trim(), error = $('#create .error'), button = $('#create .primary');
  if (!prompt) return;
  const body = {method:'start',project:$('#project').value,agent:$('#agent').value,model:$('#model').value,effort:$('#effort').value,prompt,subagents:$('#subagents').checked};
  let answer = await press(body,error,[button]);
  if (answer.needsConfirm && await sure(answer.error + ' Start in a clean branch copy?','Start')) answer = await press({...body,confirmed:true},error,[button]);
  if (!answer.ok) return;
  store('draft','');
  $('#prompt').value = '';
  location.replace(answer.id ? '#job=' + encodeURIComponent(answer.id) : '#');
  soon(true);
};

// Notifications

const canPush = 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window;
const worker = 'serviceWorker' in navigator && navigator.serviceWorker.register('/sw.js').then(() => navigator.serviceWorker.ready);
if (worker) worker.catch(() => {});
const bytes = text => Uint8Array.from(atob(text.replace(/-/g,'+').replace(/_/g,'/')),c => c.charCodeAt(0));
async function subscribe() {
  if (!data.pushKey) throw new Error('Your computer cannot send notifications now. Turn them off and on again.');
  const registration = await worker, key = bytes(data.pushKey);
  let have = await registration.pushManager.getSubscription();
  const used = have?.options.applicationServerKey;
  if (used && String(new Uint8Array(used)) !== String(key)) {
    await have.unsubscribe();
    have = null;
  }
  have ||= await registration.pushManager.subscribe({userVisibleOnly:true,applicationServerKey:key});
  const {endpoint,keys} = have.toJSON();
  const answer = await post('/call',{method:'subscribe',endpoint,p256dh:keys.p256dh,auth:keys.auth});
  if (!answer.ok) throw new Error(answer.error);
  store('push',endpoint);
  data.push = true;
}
async function setPush(on,errorBox) {
  const buttons = [$('#push'),$('#ask-push .primary')];
  showError(errorBox,'');
  for (const button of buttons) button.disabled = true;
  try {
    if (on) {
      if (await Notification.requestPermission() !== 'granted') throw new Error('Allow notifications for Tesseract in this phone’s settings.');
      await subscribe();
    } else {
      const answer = await post('/call',{method:'unsubscribe'});
      if (!answer.ok) throw new Error(answer.error);
      store('push','');
      store('no-push','1');
      data.push = false;
      await (await (await worker).pushManager.getSubscription())?.unsubscribe();
    }
  } catch (err) {
    if (err instanceof Refused) return connect();
    showError(errorBox,err.message);
  } finally {
    for (const button of buttons) button.disabled = false;
  }
  drawPush();
}
function drawPush() {
  if (!data) return;
  $('#push').checked = !!data.push;
  $('#push').disabled = !canPush;
  $('#push-help').hidden = canPush;
  $('#ask-push').hidden = !canPush || !!data.push || !!store('no-push') || Notification.permission === 'denied';
}
/** The phone can replace its address, and the computer can lose it. */
async function keepPush() {
  drawPush();
  if (!canPush || !store('push') || Notification.permission !== 'granted') return;
  try {
    const have = await (await worker).pushManager.getSubscription();
    if (!data.push || have?.endpoint !== store('push')) await subscribe();
  } catch {}
  drawPush();
}
$('#push').onchange = e => setPush(e.target.checked,$('#options .error'));
$('#ask-push .primary').onclick = () => setPush(true,$('#ask-push .error'));
$('#ask-push button:not(.primary)').onclick = () => { store('no-push','1'); drawPush(); };
$('#forget').onclick = async () => {
  if (!await sure('Disconnect this phone?','Disconnect')) return;
  try {
    const answer = await post('/call',{method:'forget'});
    if (!answer.ok) return showError($('#options .error'),answer.error);
  } catch (err) {
    if (!(err instanceof Refused)) return showError($('#options .error'),AWAY);
  }
  store('push','');
  store('key','');
  secret = linked = '';
  history.replaceState(null,'','/');
  connect();
};

// Markdown, as in the window. Only text goes in, never HTML.

function external(url,label) {
  const link = create('a','',label);
  if (/^https:\/\//i.test(url)) {
    link.href = url;
    link.target = '_blank';
    link.rel = 'noopener noreferrer';
  }
  return link;
}
function inline(el,text) {
  const tokens = /(\x60[^\x60\n]+\x60|\*\*.+?\*\*|\[[^\]\n]+\]\(https:\/\/[^\s)]+\)|\[[^\]\n]+\]\([^)\n]+\)|https:\/\/[^\s<>]+[^\s<>.,;:!?)])/gi;
  for (const part of text.split(tokens)) {
    const link = /^\[(.+)\]\((https:\/\/.+)\)$/i.exec(part);
    const file = !link && /^\[(.+)\]\((.+)\)$/.exec(part);
    if (link) el.append(external(link[2],link[1]));
    else if (file) {
      // Agents link to files by their full path, which a page cannot open.
      el.append(create('code','',file[1].replaceAll('\x60','')));
      el.lastChild.title = file[2];
    }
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

if ('serviceWorker' in navigator) {
  navigator.serviceWorker.addEventListener('message',e => { if (typeof e.data?.open === 'string') location.hash = e.data.open; });
}
refresh().then(() => { if (!data && $('#connect').hidden) show('list'); });
