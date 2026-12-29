'use strict';
const planned = (() => {
  const list = create('dialog'), editor = create('dialog');
  list.id = 'planned-panel';
  editor.id = 'plan-editor';
  list.setAttribute('aria-labelledby','planned-title');
  editor.setAttribute('aria-labelledby','plan-title');
  list.innerHTML = '<header><h2 id="planned-title">Planned</h2><button type="button" data-close>Close</button></header>' +
    '<p class="muted">Plans run while Tesseract is open. Missed runs within 12 hours start when it opens.</p>' +
    '<p role="alert"></p><div data-plans></div>';
  editor.innerHTML = '<form><h2 id="plan-title">Plan task</h2><p data-model class="muted"></p>' +
    '<label>Task<textarea name="prompt" required></textarea></label>' +
    '<div class="plan-model"><button type="button" class="picker" data-pick aria-haspopup="listbox" aria-expanded="false"></button>' +
    '<label>Effort<select name="effort"></select></label></div>' +
    '<label>Repeat<select name="kind"><option value="once">Once</option><option value="daily">Daily</option>' +
    '<option value="weekdays">Weekdays</option><option value="weekly">Weekly</option></select></label>' +
    '<div data-date><label>Date<input name="date" type="date"></label></div>' +
    '<div data-day><label>Day<select name="day"></select></label></div>' +
    '<label>Local time<input name="time" type="time" required></label>' +
    '<label><input name="readOnly" type="checkbox"> Read-only</label><p role="alert"></p>' +
    '<div class="actions"><button type="button" data-close>Cancel</button><button class="primary">Save plan</button></div></form>';
  document.body.append(list,editor);
  for (const dialog of [list,editor]) dialog.querySelector('[data-close]').onclick = () => dialog.close();
  const form = editor.querySelector('form'), fields = form.elements;
  const days = ['Monday','Tuesday','Wednesday','Thursday','Friday','Saturday','Sunday'];
  days.forEach((day,i) => fields.day.add(new Option(day,i)));
  fields.kind.onchange = () => {
    editor.querySelector('[data-date]').hidden = fields.kind.value !== 'once';
    editor.querySelector('[data-day]').hidden = fields.kind.value !== 'weekly';
    fields.date.required = fields.kind.value === 'once';
  };
  let draft;
  const pick = editor.querySelector('[data-pick]');
  function chosen() {
    const agent = visibleAgents().find(a => a.id === draft.agent && a.available);
    const model = agent?.models.find(m => m.id === draft.model);
    if (model) return {agent,model};
  }
  function showModel() {
    const picked = chosen(), levels = picked?.model.efforts || [];
    pick.replaceChildren(...(picked ? [mark(picked.agent.id)] : []),create('span','',picked?.model.name || 'Choose model'),icon('down'));
    fields.effort.replaceChildren(new Option('Auto',''),...levels.map(level => new Option(level[0].toUpperCase()+level.slice(1),level)));
    draft.effort = fields.effort.value = levels.includes(draft.effort) ? draft.effort : '';
  }
  const target = {button:pick,picked:chosen,pick:(agent,model) => { Object.assign(draft,{agent,model}); showModel(); }};
  pick.onclick = () => models.matches(':popover-open') ? closeModels() : openModels(false,target);
  pick.onkeydown = e => modelKeys(e,target);
  fields.effort.onchange = () => { draft.effort = fields.effort.value; };
  function openEditor(plan) {
    draft = {...plan};
    const now = new Date(), pad = n => String(n).padStart(2,'0');
    write(editor.querySelector('[data-model]'), projectName(plan.project));
    showModel();
    fields.prompt.value = plan.prompt;
    fields.kind.value = plan.when?.kind || 'once';
    fields.date.value = plan.when?.date || [now.getFullYear(),pad(now.getMonth()+1),pad(now.getDate())].join('-');
    fields.day.value = plan.when?.day ?? (now.getDay()+6)%7;
    fields.time.value = plan.when?.time || '09:00';
    fields.readOnly.checked = !!plan.readOnly;
    fields.kind.onchange();
    write(editor.querySelector('[role=alert]'),'');
    editor.showModal();
  }
  function action(name,plan,run) {
    const button = create('button','',name);
    button.onclick = async () => {
      // A disabled button would lose the focus.
      if (button.ariaBusy === 'true') return;
      button.ariaBusy = 'true';
      try { await run(plan); } finally { button.ariaBusy = null; }
    };
    return button;
  }
  let returnTo = -1;
  const when = at => new Date(at).toLocaleString([],{dateStyle:'short',timeStyle:'short'});
  // A warning about the plans file is only shown in the list, so it keeps the button too.
  const showButton = result => { $('#planned').hidden = !result.schedules.length && !result.warning; };
  async function update() {
    const result = await bridge.schedules().catch(() => null);
    if (result?.ok) showButton(result);
  }
  list.onclose = () => {
    if ($('#planned').hidden && document.activeElement === document.body) $('#new').focus();
  };
  async function show() {
    const alert = list.querySelector('[role=alert]');
    const result = await attempt(() => bridge.schedules(),false,alert);
    if (!result) return;
    showButton(result);
    if (!list.open) return;
    write(alert,result.warning || '');
    // The rows are made again, so the keyboard's place is noted first.
    const box = list.querySelector('[data-plans]'), focused = document.activeElement;
    const at = [...box.querySelectorAll('button')].indexOf(focused);
    const entries = result.schedules.map(plan => {
      const entry = create('article');
      const {kind,day,date,time} = plan.when;
      const cadence = {once:date,daily:'Daily',weekdays:'Weekdays',weekly:days[day]}[kind];
      const details = [projectName(plan.project),modelName(plan),cadence + ' at ' + time];
      if (plan.next != null) details.push('Next ' + when(plan.next));
      if (plan.last != null) details.push('Last ' + when(plan.last));
      if (!plan.on) details.push('Off');
      const buttons = create('div','actions');
      const send = async (action,id) => {
        if (await attempt(() => bridge.scheduleAction({action,id}),false,alert)) await show();
      };
      buttons.append(action('Edit',plan,p => {
        returnTo = [...list.querySelectorAll('[data-plans] button')].indexOf(document.activeElement);
        openEditor(p);
      }),action('Run now',plan,p => send('runNow',p.id)),
        action(plan.on ? 'Turn off' : 'Turn on',plan,p => send('switch',p.id)),
        action('Remove',plan,async p => {
          if (await decide('Remove this plan?',p.prompt,'Remove')) await send('remove',p.id);
        }));
      entry.append(create('strong','',plan.prompt),create('p','muted',details.join(' \u00b7 ')),
        ...(plan.reason ? [create('p','',plan.reason)] : []),buttons);
      return entry;
    });
    box.replaceChildren(...(entries.length ? entries : [create('p','muted','No planned tasks.')]));
    if (at >= 0 || returnTo >= 0) {
      const buttons = box.querySelectorAll('button');
      (buttons[Math.min(at >= 0 ? at : returnTo,buttons.length-1)] || list.querySelector('[data-close]')).focus();
      returnTo = -1;
    }
  }
  form.onsubmit = async event => {
    event.preventDefault();
    const button = form.querySelector('.primary');
    if (button.disabled) return;
    if (!chosen()) return write(editor.querySelector('[role=alert]'),'Choose a model.');
    button.disabled = true;
    const result = await attempt(() => bridge.scheduleAction({...draft,action:'save',prompt:fields.prompt.value.trim(),
      readOnly:fields.readOnly.checked,when:{kind:fields.kind.value,date:fields.date.value,day:Number(fields.day.value),time:fields.time.value}}),
      false,editor.querySelector('[role=alert]'));
    button.disabled = false;
    if (result) {
      editor.close();
      if (!list.open) list.showModal();
      await show();
    }
  };
  $('#planned').onclick = () => { list.showModal(); show(); };
  $('#plan-task').onclick = () => {
    const project = projectSelect.value, picked = choice(), prompt = promptBox.value.trim();
    if (!project || !prompt) return promptBox.focus();
    if (!picked) return openModels();
    if (attachments.composer.ids().length || attachments.composer.pending()) {
      return alertUser('Plan a written task without attachments.');
    }
    openEditor({project,prompt,agent:picked.agent.id,model:picked.model.id,effort:picked.effort,subagents:subagentsEnabled(project)});
  };
  return {show,update};
})();
