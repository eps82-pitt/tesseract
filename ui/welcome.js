'use strict';
// The setup guide a new user sees first, and the short tour of the window after it.
const welcomeView = (() => {
  const view = $('#welcome'), body = $('#welcome-body'), title = $('#welcome-title'), intro = $('#welcome-intro');
  const back = $('#welcome-back'), next = $('#welcome-next'), skip = $('#welcome-skip');
  const {makeRow, makeSelect, makeCheckbox, makeButton, buildChoiceControl, renderAppearance, save} = settingsView.parts;
  let step = 0;
  const isOpen = () => !view.hidden;
  const ready = () => data.agents.filter(a => a.id !== 'free' && a.available && a.connected && a.models.length);
  const errorLine = () => {
    const el = create('p','error');
    el.setAttribute('role','alert');
    return el;
  };

  const extras = mode => Object.fromEntries(['grok','perplexity','kimi','opencode'].map(id => [modeKeys[id],mode]));
  const presets = [
    {name:'Ask when it matters', text:'Agents edit files in your project and ask before risky steps.',
      values:{claudeMode:'auto',codexMode:'workspace-write',geminiMode:'auto',copilotEdits:true,...extras('edits')}},
    {name:'Read only', text:'Agents look and suggest, but change nothing.',
      values:{claudeMode:'plan',codexMode:'read-only',geminiMode:'plan',copilotEdits:false,...extras('read-only')}},
    {name:'Allow everything', text:'Agents can run, change or delete anything on this computer without asking.', risk:true,
      values:Object.fromEntries(Object.values(modeKeys).map(key => [key,'everything']))}
  ];
  const matches = preset => Object.entries(preset.values).every(([key,value]) => data.settings[key] === value);

  function permissions() {
    const group = create('fieldset','choice-cards'), error = errorLine();
    group.setAttribute('aria-label','Permissions');
    const paint = () => { for (const card of group.children) card.firstChild.checked = matches(card.preset); };
    for (const preset of presets) {
      const card = create('label','choice-card'), radio = create('input'), text = create('span');
      card.preset = preset;
      radio.type = 'radio';
      radio.name = 'permissions';
      radio.onchange = async () => {
        if (!preset.risk || await decide('Allow everything?','Every agent can run any command and change or delete any file on this computer without asking, in every project.','Allow everything')) {
          await save(preset.values,error);
        }
        paint();
      };
      text.append(create('strong','',preset.name),create('small',preset.risk ? 'risk-note' : '',preset.text));
      card.append(radio,text);
      group.append(card);
    }
    paint();
    body.append(group,error);
  }

  function preferences() {
    const s = data.settings, group = create('div','settings-group');
    const row = (label,help,control) => {
      const el = makeRow(label,help,null);
      el.ctrlWrap.append(control(el.errorBox));
      group.append(el);
    };
    const check = (label,on,values) => error => makeCheckbox(on,'',async (on,box) => {
      if (!await save(values(on),error)) box.checked = !on;
    },{ariaLabel:label}).label;
    row('Default model','You can pick another one for each task.',error => buildChoiceControl(s.defaultChoice,'Ask me each time',choice => save({defaultChoice:choice},error)));
    row('Subagents','The AI you start can hand parts of the work to your other AI.',check('Subagents',s.handoffs.enabled,on => ({handoffs:{enabled:on}})));
    row('Reduce AI usage','Shorter answers, so your plans last longer.',check('Reduce AI usage',s.saveUsage,on => ({saveUsage:on})));
    row('When a limit is reached','',error => {
      const select = makeSelect([{value:'ask',label:'Ask me'},{value:'wait',label:'Wait and continue'},{value:'stop',label:'Stop'}],s.onLimit,'When a limit is reached');
      select.onchange = () => save({onLimit:select.value},error);
      return select;
    });
    row('Separate branch for each task','Your files stay as they are until you merge.',check('Separate branch for each task',s.branchPerTask,on => ({branchPerTask:on})));
    row('Notifications','When a task finishes, fails or needs you.',check('Notifications',s.notifications.finished && s.notifications.needsYou && s.notifications.failed,
      on => ({notifications:{finished:on,needsYou:on,failed:on}})));
    body.append(group);
  }

  function projectList() {
    const list = $('#welcome-projects');
    if (!list) return;
    list.hidden = !data.projects.length;
    list.replaceChildren(...data.projects.map(p => {
      const row = create('div','account-top'), info = create('div','account-id');
      info.append(create('strong','',p.name),create('span','account-meta',p.path));
      row.append(icon('folder'),info,makeButton('Remove','',async () => {
        if ((await attempt(() => bridge.removeProject(p.path)))?.ok) refresh();
      }));
      return row;
    }));
  }
  function projects() {
    const list = create('div','settings-group setup-list'), actions = create('div','welcome-actions');
    list.id = 'welcome-projects';
    actions.append(makeButton('Open folder','',async () => {
      const result = await attempt(() => bridge.addProject(),true);
      if (!result?.path) return;
      await refresh();
      projectSelect.value = result.path;
      showPicks();
    }),makeButton('New project','',() => newProject()));
    body.append(list,actions);
    projectList();
  }

  const steps = [
    {title:'Welcome to Tesseract', text:'One place to run all your AI coding agents.', next:'Set it up', draw() {
      const list = create('ul','welcome-points');
      for (const [glyph,name,text] of [
        ['handoff','Use every AI you have','Give each task to Claude, Codex, Gemini, Grok or another.'],
        ['run','Run several tasks at once','Watch each step, answer questions and see every changed file.'],
        ['bell','Stay in control','Approve what matters, and see how much of each plan is left.']
      ]) {
        const item = create('li'), info = create('div');
        info.append(create('strong','',name),create('span','muted',text));
        item.append(icon(glyph),info);
        list.append(item);
      }
      body.append(list);
    }},
    {title:'Connect your AI', get text() {
      const names = ready().map(a => a.name);
      const list = new Intl.ListFormat('en').format(names);
      return !names.length ? 'Install and sign in to each one you use. One is enough to start.' :
        list + (names.length === 1 ? ' is' : ' are') + ' ready. Connect every other one you use.';
    }, draw() {
      const list = create('div','settings-group setup-list');
      list.id = 'welcome-agents';
      body.append(list);
      accountsSection.setup(list,true);
      // New sign-ins made elsewhere show up without a click.
      attempt(() => bridge.accounts()).then(() => refresh());
    }},
    {title:'What may agents do?', text:'You can set this for each agent and project later in Settings.', draw:permissions},
    {title:'How should they work?', text:'', draw:preferences},
    {title:'Make it yours', text:'', draw:() => renderAppearance(body)},
    {title:'Add your projects', text:'An agent works inside the folder you choose.', next:'Show me around', draw:projects}
  ];

  function show(at) {
    step = at;
    const current = steps[at];
    write(title,current.title);
    write(intro,current.text);
    body.replaceChildren();
    current.draw();
    write(back,'Back');
    back.hidden = !at;
    write(next,current.next || 'Continue');
    write(skip,at === steps.length - 1 ? 'Start without the tour' : 'Skip setup');
    [...$('#welcome-steps').children].forEach((dot,i) => {
      dot.classList.toggle('done',i <= at);
      if (i === at) dot.setAttribute('aria-current','step');
      else dot.removeAttribute('aria-current');
    });
    $('#welcome-scroll').scrollTop = 0;
    title.focus({preventScroll:true});
  }
  function open(at = 0) {
    settingsView.close();
    if (selected != null) closeTask(false);
    endTour();
    document.body.classList.add('welcoming');
    view.hidden = false;
    show(at);
  }
  function close() {
    view.hidden = true;
    document.body.classList.remove('welcoming');
    if (!data.settings.welcomed) save({welcomed:true});
    promptBox.focus();
  }
  $('#welcome-steps').append(...steps.map(({title}) => {
    const dot = create('li');
    dot.setAttribute('aria-label',title);
    return dot;
  }));
  back.onclick = () => show(step - 1);
  next.onclick = () => {
    if (step < steps.length - 1) return show(step + 1);
    close();
    tour(0);
  };
  skip.onclick = close;

  // The tour points at the real controls, one at a time.
  const coach = $('#coach');
  const stops = [
    ['#prompt','Describe a task','Write what you want done. You can paste pictures and add files.'],
    ['#agent-picker','Choose the AI','Each task can use a different one. Effort shows beside it: Auto decides how much thinking the task needs, or pick a level yourself.'],
    ['#subagents-toggle','Subagents','On: the AI hands parts of the work to your other AI.'],
    ['#tabs','Tasks, Files and Changes','Follow the work, open files, and review and commit what changed.'],
    ['#toggle-shell','Terminal','Your own command line, inside the project.'],
    ['#usage','Usage','How much of each plan is used. Point at one for details.'],
    ['#settings','Settings','Change anything you just set up, or open this guide again.']
  ];
  let target, stop = 0;
  const visible = i => document.querySelector(stops[i]?.[0])?.offsetWidth > 0;
  const following = i => stops.findIndex((_,at) => at > i && visible(at));
  function place() {
    if (!target) return;
    const at = target.getBoundingClientRect(), gap = 12;
    const beside = at.right < innerWidth / 3 && at.right + coach.offsetWidth + gap < innerWidth;
    const below = at.bottom + gap + coach.offsetHeight < innerHeight;
    const left = beside ? at.right + gap : at.left, top = beside ? at.top : below ? at.bottom + gap : at.top - coach.offsetHeight - gap;
    coach.style.left = Math.max(10,Math.min(left,innerWidth - coach.offsetWidth - 10)) + 'px';
    coach.style.top = Math.max(10,Math.min(top,innerHeight - coach.offsetHeight - 10)) + 'px';
  }
  function endTour() {
    target?.classList.remove('coached');
    target = null;
    document.body.classList.remove('touring');
    if (coach.matches(':popover-open')) coach.hidePopover();
  }
  function tour(at) {
    if (at < 0 || !visible(at)) at = following(at);
    if (at < 0) return endTour();
    endTour();
    stop = at;
    document.body.classList.add('touring');
    composer.classList.add('expanded');
    target = document.querySelector(stops[at][0]);
    target.classList.add('coached');
    write($('#coach-title'),stops[at][1]);
    write($('#coach-text'),stops[at][2]);
    write($('#coach-next'),following(at) < 0 ? 'Done' : 'Next');
    coach.showPopover();
    place();
    $('#coach-next').focus({preventScroll:true});
  }
  function finish() {
    endTour();
    promptBox.focus();
  }
  $('#coach-next').onclick = () => following(stop) < 0 ? finish() : tour(following(stop));
  $('#coach-end').onclick = finish;
  coach.onkeydown = e => {
    e.stopPropagation();
    if (e.key === 'Escape') finish();
  };
  addEventListener('resize',place);

  return {
    open, isOpen, hide() { if (isOpen()) close(); endTour(); },
    refresh() {
      if (!isOpen()) return;
      write(intro,steps[step].text);
      const agents = $('#welcome-agents');
      if (agents) accountsSection.setup(agents,true);
      projectList();
    }
  };
})();
