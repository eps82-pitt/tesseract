'use strict';
const comparison = (() => {
  const picker = create('dialog'), panel = create('dialog');
  picker.id = 'compare-picker';
  panel.id = 'compare-panel';
  picker.setAttribute('aria-labelledby','compare-pick-title');
  panel.setAttribute('aria-labelledby','compare-title');
  picker.innerHTML = '<form><h2 id="compare-pick-title">Compare two agents</h2>' +
    '<p class="muted">Uses about twice as much. Each agent works in its own copy.</p>' +
    '<label>Second model<select name="model" required></select></label><label>Effort<select name="effort"></select></label>' +
    '<div class="actions"><button type="button" data-cancel>Cancel</button>' +
    '<button type="button" data-clear>Clear</button><button class="primary">Use model</button></div></form>';
  panel.innerHTML = '<header><h2 id="compare-title">Compare results</h2><div class="actions">' +
    '<button type="button" data-close>Close</button></div></header>' +
    '<p role="alert"></p><p role="status"></p><div id="compare-columns"></div>';
  document.body.append(picker,panel);
  const toggle = $('#choose-compare'), form = picker.querySelector('form');
  const models = form.elements.model, effort = form.elements.effort;
  const alert = panel.querySelector('[role=alert]'), status = panel.querySelector('[role=status]');
  let picked = null, choices = [], task, request = 0;
  const cards = new Map(), columns = () => panel.querySelector('#compare-columns');
  function choose(value) {
    picked = value;
    toggle.setAttribute('aria-pressed',!!value);
    write(toggle,value ? 'Compare \u00b7 ' + value.name : 'Compare');
  }
  toggle.onclick = () => {
    choices = [];
    models.replaceChildren();
    for (const agent of visibleAgents()) {
      const group = create('optgroup');
      group.label = agent.name;
      for (const model of agent.models) {
        group.append(new Option(model.name,choices.length));
        choices.push({agent:agent.id,model:model.id,name:model.name,efforts:model.efforts});
      }
      if (group.children.length) models.append(group);
    }
    if (!choices.length) return openModels();
    const index = choices.findIndex(c => c.agent === picked?.agent && c.model === picked?.model);
    models.selectedIndex = Math.max(0,index);
    models.onchange();
    effort.value = picked?.effort || '';
    picker.querySelector('[data-clear]').hidden = !picked;
    picker.showModal();
  };
  models.onchange = () => effort.replaceChildren(new Option('Auto',''),
    ...((choices[models.value]?.efforts || []).map(level => new Option(level,level))));
  picker.querySelector('[data-cancel]').onclick = () => picker.close();
  picker.querySelector('[data-clear]').onclick = () => { choose(null); picker.close(); };
  form.onsubmit = event => {
    event.preventDefault();
    const choice = choices[models.value];
    if (choice) choose({...choice,effort:effort.value});
    picker.close();
  };
  const closed = job => ['done','failed','stopped','needs-you'].includes(job.status) && job.check?.state !== 'running';
  function card(id) {
    const box = create('article'), title = create('h3'), facts = create('p','muted'), answer = create('p','compare-answer');
    const check = create('details'), checkName = create('summary'), output = create('pre');
    const files = create('details'), count = create('summary'), state = create('p','muted');
    const actions = create('div','actions'), view = create('button','','Open task');
    check.append(checkName,output);
    files.append(count);
    view.type = 'button';
    view.onclick = () => { panel.close(); openTask(id); };
    actions.append(view);
    const item = {box,title,facts,answer,check,checkName,output,files,count,state,job:null,read:null,busy:false};
    for (const [action,label] of [['keep','Keep this one'],['discard','Discard']]) {
      const button = item[action] = create('button',action === 'keep' ? 'primary' : '',label);
      button.onclick = () => resolve(id,action);
      actions.append(button);
    }
    box.append(title,facts,answer,check,files,state,actions);
    return item;
  }
  function show() {
    const items = [...cards.values()];
    const ready = items.length === 2 && items.every(item => item.job && closed(item.job));
    const combined = items.some(item => item.job?.copy?.state === 'combined');
    write(status,ready ? '' : 'Keep and Discard are available when both tasks and checks finish.');
    for (const item of items) {
      const job = item.job;
      item.box.hidden = !job;
      if (!job) continue;
      const open = job.copy?.state === 'open', check = job.check;
      write(item.title,modelName(job));
      write(item.facts,[job.status === 'needs-you' ? 'Needs you' : job.status[0].toUpperCase() + job.status.slice(1),
        duration(Math.max(0,date(job.ended || new Date())-date(job.started))) || 'Under a minute',
        tokenText((job.usage?.input || 0)+(job.usage?.output || 0)) || '0 tokens'].join(' \u00b7 '));
      write(item.answer,job.result || job.now || 'Waiting');
      item.check.hidden = !check;
      if (check) {
        write(item.checkName,'Check ' + check.state + (check.flaky ? ' on retry' : ''));
        write(item.output,check.output || check.command);
      }
      item.files.hidden = !open || !item.read;
      item.state.hidden = open;
      write(item.state,job.copy?.state === 'combined' ? 'Kept' : 'Discarded');
      item.keep.hidden = !open || combined;
      item.discard.hidden = !open;
      item.keep.disabled = item.discard.disabled = !ready || item.busy;
    }
  }
  // Read when an agent ends, not on every step.
  async function readFiles(item) {
    const job = item.job, version = item.read = {};
    const changes = await attempt(() => bridge.changes(job.folder),false,alert);
    if (item.read !== version || !changes) return;
    const paths = changes.files || [];
    write(item.count,paths.length + (paths.length === 1 ? ' changed file' : ' changed files'));
    item.files.replaceChildren(item.count,...paths.map(file => {
      const entry = create('details');
      entry.append(create('summary','',file.path));
      entry.ontoggle = async () => {
        if (!entry.open || entry.lastChild.tagName === 'PRE') return;
        const diff = await attempt(() => bridge.diff(job.folder,file.path),false,alert);
        if (diff && entry.lastChild.tagName !== 'PRE') entry.append(create('pre','',diff.text || file.status));
      };
      return entry;
    }));
    show();
  }
  function take(job) {
    const item = cards.get(job?.id);
    if (!item) return;
    const ended = job.copy?.state === 'open' && job.folder && closed(job) && !(item.job && closed(item.job));
    item.job = job;
    if (ended) readFiles(item);
    show();
  }
  async function load() {
    const version = ++request;
    const result = await Promise.all([...cards.keys()].map(id => bridge.job(id)))
      .catch(error => { if (version === request) write(alert,error.message); return []; });
    if (version === request && panel.open) result.forEach(take);
  }
  async function resolve(id,action) {
    if (action === 'discard' && !await decide('Discard this copy?','Its changes will be lost.','Discard')) return;
    for (const item of cards.values()) item.busy = true;
    show();
    const response = await attempt(() => bridge.compareAction({id,action,confirmed:action === 'discard'}),false,alert);
    if (response && action === 'keep') {
      const conflicts = response.conflicts || [], ignored = response.ignored || [];
      write(alert,[conflicts.length ? 'Resolve conflicts in ' + conflicts.join(', ') + '.' : '',
        ignored.length ? 'Ignored files: ' + ignored.join(', ') : ''].filter(Boolean).join(' '));
    }
    for (const item of cards.values()) item.busy = false;
    await load();
    // The pressed button is gone or was disabled.
    if (panel.open && !panel.contains(document.activeElement)) panel.querySelector('[data-close]').focus();
  }
  bridge.onUpdate(event => {
    if (!panel.open) return;
    if (event.type === 'state') load();
    else if (event.job) take(event.job);
  });
  panel.querySelector('[data-close]').onclick = () => panel.close();
  function open(id) {
    if (!jobs.get(id)?.compare) return;
    task = id;
    write(alert,'');
    cards.clear();
    for (const each of [id,jobs.get(id).comparePeer]) if (each) cards.set(each,card(each));
    columns().replaceChildren(...[...cards.values()].map(item => item.box));
    show();
    if (!panel.open) panel.showModal();
    load();
  }
  $('#compare-results').onclick = () => open(selected);
  return {choice:() => picked && {agent:picked.agent,model:picked.model,effort:picked.effort}, clear:() => choose(null), open};
})();
