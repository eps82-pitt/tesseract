'use strict';

const settingsView = (() => {
  const viewEl = $('#settings-view');
  const navEl = $('#settings-nav');
  const panelEl = $('#settings-panel');
  const searchEl = $('#settings-search');
  const savedBadge = $('#settings-saved');
  const closeBtn = $('#settings-close');

  const SECTIONS = [
    { id: 'accounts', label: 'Accounts', icon: 'shield', keywords: 'account login sign in out profile claude codex gemini copilot grok perplexity kimi opencode github oauth key setup guide free models openrouter google ai studio nvidia z.ai kilo sambanova cohere cerebras' },
    { id: 'library', label: 'Skills and plugins', icon: 'folder', keywords: 'skills plugins connections mcp servers marketplace github share keys tools' },
    { id: 'agents', label: 'Agents', icon: 'sliders', keywords: 'enable disable default model effort permissions read only plan automatic file edits allow everything claude codex copilot gemini grok perplexity kimi opencode subagents instructions usage limit warn warning threshold percent on limit wait ask stop reset save tokens' },
    { id: 'projects', label: 'Projects', icon: 'branch', keywords: 'folder project git branch worktree pattern run command check checks tests default instructions permissions other folders always allowed commands' },
    { id: 'notifications', label: 'Notifications', icon: 'bell', keywords: 'notify alert finished failed needs you limit warning sound quiet hours' },
    { id: 'appearance', label: 'Appearance', icon: 'palette', keywords: 'theme dark light system windows accent color colour density compact comfortable text size terminal shell powershell cmd bash font editor vscode cursor visual studio explorer open files in' },
    { id: 'general', label: 'General', icon: 'settings', keywords: 'phone iphone mobile tailscale qr code pair startup start tray login close keyboard shortcuts hotkey binding keybind reset new task go to file search history tasks retention clear export import backup json about version updates reset all start hidden in tray open with windows save open file toggle terminal' }
  ];

  const DEFAULT_SHORTCUTS = {
    newTask: 'Ctrl+N', settings: 'Ctrl+,', terminal: 'Ctrl+`',
    file: 'Ctrl+P', search: 'Ctrl+Shift+F', save: 'Ctrl+S'
  };
  const SHORTCUT_LABELS = {
    newTask: 'New task',
    settings: 'Open settings',
    terminal: 'Toggle terminal',
    file: 'Go to file',
    search: 'Search in files',
    save: 'Save open file'
  };

  // Old section ids that are now groups inside another section.
  const ALIASES = { usage: 'agents', terminal: 'appearance', shortcuts: 'general', history: 'general' };

  const READ_ONLY = 'Can inspect files only; cannot edit anything.';
  const EDITS = 'Can edit files without asking for each change.';
  const PLAN = ['plan', 'Plan only', 'Reads and suggests changes without editing files.'];
  const AUTO = ['auto', 'Automatic', 'Checks each action and pauses when it needs your help.'];
  const OTHER_MODES = [['read-only', 'Read only', READ_ONLY],
    ['edits', 'Allow file edits', 'Can edit files in the project without asking. Asks before running commands.']];
  // Every agent also gets "Allow everything"; Free models has no permission setting.
  const MODES = {
    claude: [PLAN, AUTO, ['acceptEdits', 'Allow file edits', 'Can edit files and run common test commands without asking. Other checks still apply.']],
    codex: [['read-only', 'Read only', READ_ONLY],
      ['workspace-write', 'Allow edits in project folder', 'Can edit and create files inside the project folder without asking each time.']],
    gemini: [PLAN, AUTO, ['accept-edits', 'Allow file edits', EDITS]],
    copilot: [['false', 'Read only', READ_ONLY], ['true', 'Allow file edits', EDITS]],
    grok: OTHER_MODES, perplexity: OTHER_MODES, kimi: OTHER_MODES, opencode: OTHER_MODES
  };

  const ACCENTS = [
    { id: 'blue', label: 'Blue', dark: '#7db4ff', light: '#1d5bbf' },
    { id: 'purple', label: 'Purple', dark: '#c0a2ff', light: '#6838b5' },
    { id: 'green', label: 'Green', dark: '#7dd8a0', light: '#1b6d3c' },
    { id: 'orange', label: 'Orange', dark: '#f5aa6e', light: '#a64700' },
    { id: 'pink', label: 'Pink', dark: '#f79ec2', light: '#a8245e' },
    { id: 'teal', label: 'Teal', dark: '#6fd6d0', light: '#0f6666' }
  ];

  let isOpen = false;
  let activeSection = 'accounts';
  let activeProject = '';
  let previousFocus = null;
  let savedTimer = null;
  let recordingKey = null;
  let lastVersions = null;
  let uid = 0;
  const openState = new Map(); // which disclosures are open, kept across redraws
  const nextId = prefix => 'st-' + prefix + '-' + (++uid);

  function flashSaved() {
    savedBadge.hidden = false;
    clearTimeout(savedTimer);
    savedTimer = setTimeout(() => { savedBadge.hidden = true; }, 1600);
  }

  async function save(partial, errorBox) {
    if (errorBox) write(errorBox, '');
    const result = await attempt(() => bridge.saveSettings(partial), false, errorBox);
    if (!result) return false;
    data.settings = result;
    flashSaved();
    render();
    return true;
  }

  async function saveProject(project, values, errorBox) {
    if (errorBox) write(errorBox, '');
    const result = await attempt(() => bridge.projectSettings({ project, values }), false, errorBox);
    if (!result?.ok) return false;
    data.settings = result.settings;
    flashSaved();
    render();
    return true;
  }

  function makeRow(label, help, ctrl, { full = false, forId = null } = {}) {
    const row = create('div', 'settings-row');
    const text = create('div', 'settings-row-text');
    const lbl = forId ? create('label', '', label) : create('span', 'row-label', label);
    if (forId) lbl.htmlFor = forId;
    text.append(lbl);
    if (help) text.append(create('small', '', help));
    const ctrlWrap = create('div', 'settings-row-ctrl' + (full ? ' full' : ''));
    if (ctrl) ctrlWrap.append(ctrl);
    const err = create('p', 'error');
    err.setAttribute('role', 'alert');
    row.append(text, ctrlWrap, err);
    row.errorBox = err;
    row.ctrlWrap = ctrlWrap;
    row.dataset.search = (label + ' ' + (help || '')).toLowerCase();
    return row;
  }

  function makeSelect(options, value, ariaLabel, id) {
    const sel = create('select', 'settings-select');
    if (id) sel.id = id;
    if (ariaLabel) sel.setAttribute('aria-label', ariaLabel);
    for (const o of options) {
      const opt = create('option', '', o.label);
      opt.value = o.value;
      opt.disabled = !!o.disabled;
      sel.append(opt);
    }
    if (options.some(o => o.value === String(value))) sel.value = String(value);
    return sel;
  }

  function makeCheckbox(checked, text, onChange, { id, ariaLabel } = {}) {
    const lbl = create('label', 'settings-check');
    const box = create('input');
    box.type = 'checkbox';
    box.checked = !!checked;
    if (id) box.id = id;
    if (ariaLabel) box.setAttribute('aria-label', ariaLabel);
    box.onchange = () => onChange(box.checked, box);
    lbl.append(box);
    if (text) lbl.append(create('span', '', text));
    return { label: lbl, input: box };
  }

  function makeButton(label, cls, onClick) {
    const b = create('button', 'settings-btn' + (cls ? ' ' + cls : ''), label);
    b.type = 'button';
    b.onclick = onClick;
    return b;
  }

  function buildChoiceControl(current, allowNone, onPick) {
    const wrap = create('div');
    wrap.style.display = 'flex';
    wrap.style.flexWrap = 'wrap';
    wrap.style.gap = '6px';
    wrap.style.alignItems = 'center';

    const list = data.agents.filter(a => a.available && !a.signedOut && a.models?.length);
    const modelSel = create('select', 'settings-select');
    modelSel.setAttribute('aria-label', 'Default model');
    if (allowNone) {
      const noneOpt = create('option', '', allowNone);
      noneOpt.value = '';
      modelSel.append(noneOpt);
    }
    for (const agent of list) {
      const grp = create('optgroup');
      grp.label = agent.name;
      for (const m of agent.models) {
        const opt = create('option', '', agent.name + ' · ' + m.name);
        opt.value = agent.id + '/' + m.id;
        grp.append(opt);
      }
      modelSel.append(grp);
    }

    const effortSel = create('select', 'settings-select');
    effortSel.setAttribute('aria-label', 'Default effort');
    effortSel.style.minWidth = '112px';

    function syncEffort(choiceVal) {
      effortSel.replaceChildren();
      if (!choiceVal) { effortSel.hidden = true; return; }
      const [agentId, ...rest] = choiceVal.split('/');
      const modelId = rest.join('/');
      const model = list.find(a => a.id === agentId)?.models.find(m => m.id === modelId);
      const levels = model?.efforts || [];
      effortSel.hidden = !levels.length;
      if (!levels.length) return;
      for (const o of [{ value: '', label: 'Auto' }, ...levels.map(l => ({ value: l, label: l[0].toUpperCase() + l.slice(1) }))]) {
        const opt = create('option', '', o.label);
        opt.value = o.value;
        effortSel.append(opt);
      }
      effortSel.value = current && current.agent === agentId && current.model === modelId && levels.includes(current.effort)
        ? current.effort : '';
    }

    const initialKey = current?.agent && current?.model ? current.agent + '/' + current.model : '';
    if ([...modelSel.options].some(o => o.value === initialKey)) modelSel.value = initialKey;
    else modelSel.value = '';
    syncEffort(modelSel.value);

    function emit() {
      const val = modelSel.value;
      if (!val) return onPick(null);
      const [agent, ...rest] = val.split('/');
      const model = rest.join('/');
      const effort = effortSel.hidden ? '' : effortSel.value;
      onPick({ agent, model, effort });
    }

    modelSel.onchange = () => { syncEffort(modelSel.value); emit(); };
    effortSel.onchange = emit;
    wrap.append(modelSel, effortSel);
    return wrap;
  }

  function makeToggle(label, help, checked, onChange) {
    const id = nextId('chk');
    const { label: check, input } = makeCheckbox(checked, '', on => onChange(on, row.errorBox), { id });
    const row = makeRow(label, help, check, { forId: id });
    row.input = input;
    return row;
  }

  function makeGroup(title, anchor) {
    const group = create('div', 'settings-group');
    if (anchor) group.dataset.anchor = anchor;
    if (title) {
      const head = create('div', 'settings-group-head');
      head.append(create('h3', '', title));
      group.append(head);
    }
    return group;
  }

  function makeDisclosure(key, title, cls, openAtFirst = false) {
    const box = create('details', cls);
    box.dataset.key = key;
    box.open = openState.get(key) ?? openAtFirst;
    const summary = create('summary', '', title);
    summary.onclick = () => openState.set(key, !box.open); // not ontoggle: search opens boxes too
    box.append(summary);
    return box;
  }

  // Each account's own models, so people with other plans see other lists.
  function modelsBox(agent, errorBox, changed) {
    const box = makeDisclosure('models-' + agent.id, '', 'settings-more quiet');
    box.style.flexBasis = '100%';
    const count = () => {
      const all = data.agents.find(a => a.id === agent.id)?.options || agent.options;
      write(box.firstChild, 'Models (' + all.filter(m => m.on).length + ' of ' + all.length + ')');
    };
    const list = create('div', 'model-list');
    const add = (target, model) => {
      const { label } = makeCheckbox(model.on, model.name, async (on, input) => {
        if (await save({ models: { [agent.id + '/' + model.id]: on } }, errorBox)) {
          await refresh();
          count();
          changed();
        } else input.checked = !on;
      });
      target.append(label);
      if (model.free) target.append(create('small', 'risk-note', 'Free. The provider may keep your prompts and code.'));
      if (model.paid) target.append(create('small', 'risk-note', 'Can charge extra usage credits, depending on your plan.'));
    };
    for (const model of agent.options) if (!model.older) add(list, model);
    const older = agent.options.filter(m => m.older);
    if (older.length) {
      const more = makeDisclosure('older-' + agent.id, 'Older versions', '', older.some(m => m.on));
      const oldList = create('div', 'model-list');
      more.append(oldList);
      for (const model of older) add(oldList, model);
      list.append(more);
    }
    count();
    box.append(list);
    return box;
  }

  function fillAgents(group, changed) {
    const error = create('p', 'error');
    error.setAttribute('role', 'alert');
    const head = create('div', 'settings-group-head');
    const again = makeButton('Refresh models', '', async () => {
      again.disabled = true;
      write(again, 'Checking…');
      const result = await attempt(() => bridge.refreshModels(), false, error);
      await refresh();
      if (result?.ok) {
        fillAgents(group, changed);
        changed();
      } else {
        again.disabled = false;
        write(again, 'Refresh models');
      }
    });
    head.append(create('h2', '', 'Agents'), again);
    const risk = create('p', 'risk-note');
    const listed = data.agents.filter(a => a.available && (a.id !== 'opencode' || a.options?.length));
    const updateRisk = () => {
      const names = listed.filter(a => MODES[a.id] && !a.signedOut && data.settings.enabledAgents.includes(a.id) &&
        String(data.settings[modeKeys[a.id]]) === 'everything').map(a => a.name);
      risk.hidden = !names.length;
      write(risk, 'Allow everything is on for ' + names.join(', ').replace(/, ([^,]*)$/, ' and $1') + '. ' +
        (names.length > 1 ? 'They' : 'It') + ' can run, change or delete anything on this computer without asking.');
    };
    updateRisk();
    group.replaceChildren(head, risk);

    for (const agent of listed) {
      const id = agent.id, name = agent.name, on = data.settings.enabledAgents.includes(id);
      const ctrl = create('div', 'settings-row-ctrl');
      const boxId = nextId('enable');
      const row = makeRow(name, agent.signedOut ? 'Signed out' : '', ctrl, { forId: boxId });
      row.firstChild.style.flexBasis = '90px';
      row.style.alignItems = 'center';
      row.style.rowGap = '6px';
      const extras = [];
      if (!agent.signedOut && MODES[id]) {
        const key = modeKeys[id];
        const modes = [...MODES[id], ['everything', 'Allow everything']];
        const sel = makeSelect(modes.map(([value, label]) => ({ value, label })), String(data.settings[key]), name + ' permissions');
        const describe = () => { sel.title = modes.find(m => m[0] === sel.value)?.[2] || ''; };
        describe();
        sel.onchange = async () => {
          const value = sel.value === 'true' ? true : sel.value === 'false' ? false : sel.value;
          if (value === 'everything' && !await decide('Allow everything for ' + name + '?', name +
            ' can run any command and change or delete any file on this computer without asking, in every project.', 'Allow everything') ||
            !await save({ [key]: value }, row.errorBox)) sel.value = String(data.settings[key]);
          describe();
          updateRisk();
        };
        ctrl.append(sel);
        extras.push(sel);
        row.dataset.search += ' permissions ' + modes.map(m => m[1]).join(' ').toLowerCase();
      }
      if (!agent.signedOut && agent.options?.length) {
        const models = modelsBox(agent, row.errorBox, changed);
        row.insertBefore(models, row.errorBox);
        extras.push(models);
        row.dataset.search += ' models ' + agent.options.map(m => m.name).join(' ').toLowerCase();
      }
      const showExtras = shown => { for (const el of extras) el.hidden = !shown; };
      showExtras(on);
      const { label: check } = makeCheckbox(on, '', async (next, input) => {
        write(error, '');
        const current = data.settings.enabledAgents;
        if (!next && current.length <= 1) {
          input.checked = true;
          write(error, 'At least one agent must stay turned on.');
          return;
        }
        if (await save({ enabledAgents: next ? [...new Set([...current, id])] : current.filter(a => a !== id) }, error)) {
          showExtras(next);
          updateRisk();
        } else input.checked = !next;
      }, { id: boxId, ariaLabel: 'Enable ' + name });
      ctrl.append(check);
      group.append(row);
    }
    group.append(error);
  }

  function renderAgents(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');

    const agentGroup = makeGroup();
    const defGroup = makeGroup();
    const defRow = makeRow('Default model', '', null);
    const drawDefault = () => defRow.ctrlWrap.replaceChildren(
      buildChoiceControl(data.settings.defaultChoice, 'None', next => save({ defaultChoice: next }, defRow.errorBox)));
    drawDefault();
    fillAgents(agentGroup, drawDefault);
    defGroup.append(defRow, makeToggle('Allow subagents by default', 'For projects without their own choice.', s.handoffs?.enabled !== false,
      (on, error) => save({ handoffs: { ...data.settings.handoffs, enabled: on } }, error)));
    section.append(agentGroup, defGroup, usageGroup());

    // Standing instructions
    const instrGroup = makeGroup();
    const instrArea = create('textarea');
    instrArea.id = nextId('instr');
    instrArea.maxLength = 4000;
    instrArea.value = s.instructions || '';
    instrArea.placeholder = 'Added to the start of every new task for all agents.';
    const count = create('span', 'char-count', instrArea.value.length + ' / 4,000');
    const instrWrap = create('div');
    instrWrap.style.display = 'grid';
    instrWrap.style.gap = '4px';
    instrWrap.append(instrArea, count);
    const instrRow = makeRow('Standing instructions', 'Not repeated on follow-up replies.', instrWrap, { full: true, forId: instrArea.id });
    let instrTimer;
    instrArea.oninput = () => {
      write(count, instrArea.value.length.toLocaleString() + ' / 4,000');
      clearTimeout(instrTimer);
      instrTimer = setTimeout(() => save({ instructions: instrArea.value }, instrRow.errorBox), 500);
    };
    instrArea.onblur = () => {
      clearTimeout(instrTimer);
      if (instrArea.value !== (data.settings.instructions || '')) save({ instructions: instrArea.value }, instrRow.errorBox);
    };
    instrGroup.append(instrRow);
    section.append(instrGroup);

    container.append(section);
  }

  function usageGroup() {
    const s = data.settings;
    const group = makeGroup('Limits', 'usage');
    group.append(makeToggle('Reduce AI usage', 'New chats request shorter output and focused reads. Subagents use at most Medium when available.',
      s.saveUsage !== false, (on, error) => save({ saveUsage: on }, error)));
    group.append(makeToggle('Run cooler', 'Agents and checks use at most half of the processor. Large builds take longer.',
      s.runCooler !== false, (on, error) => save({ runCooler: on }, error)));
    const warnOpts = [{ value: 'off', label: 'Off' }];
    for (let n = 50; n <= 95; n += 5) warnOpts.push({ value: String(n), label: n + '%' });
    if (s.warnAt !== 'off' && !warnOpts.some(o => o.value === String(s.warnAt))) {
      warnOpts.push({ value: String(s.warnAt), label: s.warnAt + '%' });
      warnOpts.sort((a, b) => (Number(a.value) || 0) - (Number(b.value) || 0));
    }
    const warnSel = makeSelect(warnOpts, String(s.warnAt ?? 80), 'Limit warning threshold', nextId('warn'));
    const warnRow = makeRow('Warn at limit', 'Notify once per agent, window and reset period.', warnSel, { forId: warnSel.id });
    warnSel.onchange = () => save({ warnAt: warnSel.value === 'off' ? 'off' : Number(warnSel.value) }, warnRow.errorBox);
    const shorten = makeSelect(['off',100000,150000,200000].map(n => ({value:String(n),
      label:n === 'off' ? 'Off' : n.toLocaleString() + ' tokens'})),String(s.shortenAt ?? 150000),'Shorten long chats',nextId('shorten'));
    const shortenRow = makeRow('Shorten long chats','Continue in a fresh session when a chat reaches this size.',shorten,{forId:shorten.id});
    shorten.onchange = () => save({shortenAt:shorten.value === 'off' ? 'off' : Number(shorten.value)},shortenRow.errorBox);
    group.append(shortenRow,warnRow);

    const limitSel = makeSelect([
      { value: 'ask', label: 'Ask me what to do' },
      { value: 'wait', label: 'Continue automatically after reset' },
      { value: 'stop', label: 'Stop the task' }
    ], s.onLimit || 'ask', 'When a usage limit is reached', nextId('onlimit'));
    const limitRow = makeRow('When a limit is reached', 'Automatic continuations run at most 3 times per task.', limitSel, { forId: limitSel.id });
    limitSel.onchange = () => save({ onLimit: limitSel.value }, limitRow.errorBox);
    group.append(limitRow);

    return group;
  }

  function renderProjects(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Projects'));

    const globalGroup = makeGroup('General');
    const folderInput = create('input');
    folderInput.type = 'text';
    folderInput.id = nextId('folder');
    folderInput.value = s.projectsFolder || '';
    folderInput.autocomplete = 'off';
    const folderRow = makeRow('New projects folder', 'Where "New project" creates repositories.', folderInput, { forId: folderInput.id });
    const commitFolder = () => {
      const val = folderInput.value.trim();
      if (!/^[a-z]:[\\/]/i.test(val)) {
        write(folderRow.errorBox, 'Enter a full folder path, including the drive letter.');
        return;
      }
      if (val !== data.settings.projectsFolder) save({ projectsFolder: val }, folderRow.errorBox);
    };
    folderInput.onblur = commitFolder;
    folderInput.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); commitFolder(); } };
    globalGroup.append(folderRow);

    globalGroup.append(makeToggle('Branch per task', 'Run each new task in its own Git worktree so parallel tasks cannot overwrite each other.',
      s.branchPerTask, (on, error) => save({ branchPerTask: on }, error)));

    const patternInput = create('input');
    patternInput.type = 'text';
    patternInput.id = nextId('pattern');
    patternInput.value = s.branchName || '{agent}/{title}';
    patternInput.autocomplete = 'off';
    const patternRow = makeRow('Branch name pattern', 'Use {agent}, {title} or {date}.', patternInput, { forId: patternInput.id });
    const commitPattern = () => {
      const val = patternInput.value.trim();
      if (!val) {
        write(patternRow.errorBox, 'Enter a branch name pattern.');
        return;
      }
      save({ branchName: val }, patternRow.errorBox);
    };
    patternInput.onblur = commitPattern;
    patternInput.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); commitPattern(); } };
    globalGroup.append(patternRow);
    section.append(globalGroup);

    // Per-project settings
    const projGroup = makeGroup();

    if (!data.projects.length) {
      const empty = create('div', 'settings-row');
      empty.append(create('small', '', 'Open a folder first to configure project-specific settings.'));
      projGroup.append(empty);
    } else {
      if (!activeProject || !data.projects.some(p => p.path === activeProject)) {
        activeProject = filter || currentProject || data.projects[0].path;
      }
      const projSel = makeSelect(data.projects.map(p => ({ value: p.path, label: p.name })), activeProject, 'Select project', nextId('proj'));
      const pickRow = makeRow('Project settings', activeProject, projSel, { forId: projSel.id });
      const bodyWrap = create('div');
      projSel.onchange = () => {
        activeProject = projSel.value;
        write(pickRow.querySelector('small'), activeProject);
        fillProject(bodyWrap, activeProject);
      };
      projGroup.append(pickRow, bodyWrap);
      fillProject(bodyWrap, activeProject);
    }

    section.append(projGroup);
    container.append(section);
  }

  function fillProject(target, project) {
    target.replaceChildren();
    const entry = data.settings.projects?.[project] || {};

    const defRow = makeRow('Default model', '', null);
    const saveChoice = next => saveProject(project, { defaultChoice: next }, defRow.errorBox);
    defRow.ctrlWrap.append(buildChoiceControl(entry.defaultChoice, 'Use global default', saveChoice));
    target.append(defRow);

    const runInput = create('input');
    runInput.type = 'text';
    runInput.id = nextId('runcmd');
    runInput.value = entry.runCommand || '';
    runInput.placeholder = 'e.g. npm test';
    const runRow = makeRow('Run command', 'Adds a Run button that launches this command in the terminal.', runInput, { forId: runInput.id });
    const saved = () => data.settings.projects?.[project] || {};
    const commitRun = () => {
      const runCommand = runInput.value.replace(/[\r\n]/g, '');
      if (runCommand !== (saved().runCommand || '')) saveProject(project, { runCommand }, runRow.errorBox);
    };
    runInput.onblur = commitRun;
    runInput.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); commitRun(); } };
    target.append(runRow);

    const checkInput = create('input');
    checkInput.type = 'text';
    checkInput.id = nextId('checkcmd');
    checkInput.value = entry.checkCommand || '';
    checkInput.placeholder = 'e.g. npm test';
    const checkRow = makeRow('Check command', 'Runs after a task changes files. Failures go back to the agent, up to twice.', checkInput, { forId: checkInput.id });
    const commitCheck = () => {
      const checkCommand = checkInput.value.replace(/[\r\n]/g, '').trim();
      if (checkCommand !== (saved().checkCommand || '')) saveProject(project, { checkCommand }, checkRow.errorBox);
    };
    checkInput.onblur = commitCheck;
    checkInput.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); commitCheck(); } };
    target.append(checkRow,chatOptions.notes(project,makeRow,nextId("notes")));
    if (!checkInput.value) bridge.checkHint(project).then(hint => {
      if (!hint?.ok || !hint.command || !checkRow.isConnected || checkInput.value) return;
      const use = makeButton('Use ' + hint.command, '', () => {
        checkInput.value = hint.command;
        use.hidden = true;
        checkInput.focus();
        commitCheck();
      });
      checkInput.oninput = () => { use.hidden = !!checkInput.value; };
      checkRow.ctrlWrap.append(use);
    }, () => {});

    const bptSel = makeSelect([
      { value: 'inherit', label: 'Use global setting' },
      { value: 'true', label: 'On' },
      { value: 'false', label: 'Off' }
    ], entry.branchPerTask === true ? 'true' : entry.branchPerTask === false ? 'false' : 'inherit', 'Branch per task override', nextId('pbpt'));
    const bptRow = makeRow('Branch per task', '', bptSel, { forId: bptSel.id });
    bptSel.onchange = () => saveProject(project, {
      branchPerTask: bptSel.value === 'inherit' ? null : bptSel.value === 'true'
    }, bptRow.errorBox);
    target.append(bptRow);

    const more = makeDisclosure('project-more', 'More', 'settings-more');
    const summary = create('small');
    more.firstChild.append(summary);
    let commands = 0;
    const summarize = () => {
      const folders = saved().folders?.length || 0;
      write(summary, [folders && folders + (folders === 1 ? ' folder' : ' folders'),
        commands && commands + (commands === 1 ? ' allowed command' : ' allowed commands'),
        saved().instructions && 'instructions', saved().branchName && 'branch pattern'].filter(Boolean).join(' · '));
    };
    summarize();

    const pBranch = create('input');
    pBranch.type = 'text';
    pBranch.id = nextId('pbn');
    pBranch.value = entry.branchName || '';
    pBranch.placeholder = 'Inherit global pattern';
    const pBranchRow = makeRow('Branch name pattern', 'Leave empty to use the global pattern.', pBranch, { forId: pBranch.id });
    const commitPBranch = () => {
      const branchName = pBranch.value.trim();
      if (branchName !== (saved().branchName || '')) saveProject(project, { branchName: branchName || null }, pBranchRow.errorBox).then(summarize);
    };
    pBranch.onblur = commitPBranch;
    pBranch.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); commitPBranch(); } };
    more.append(pBranchRow);

    const permSel = makeSelect([
      { value: 'agent', label: 'Use each agent’s setting' },
      { value: 'everything', label: 'Allow everything' }
    ], entry.allowEverything ? 'everything' : 'agent', 'Project permissions', nextId('pperm'));
    const permRow = makeRow('Permissions', 'Allow everything lets all agents, including Free models, run, change or delete anything on this computer without asking.',
      permSel, { forId: permSel.id });
    const permRisk = () => permRow.querySelector('small').classList.toggle('risk-note', permSel.value === 'everything');
    permRisk();
    permSel.onchange = async () => {
      const on = permSel.value === 'everything';
      if (on && !await decide('Allow everything?', 'Agents working in ' + projectName(project) +
        ' can run any command and change or delete any file on this computer without asking.', 'Allow everything') ||
        !await saveProject(project, { allowEverything: on }, permRow.errorBox)) permSel.value = saved().allowEverything ? 'everything' : 'agent';
      permRisk();
    };
    target.append(permRow, more);

    const folderWrap = create('div', 'folder-list');
    const foldersRow = makeRow('Other folders', 'Agents working in this project can also read and change files here.', folderWrap, { full: true });
    const drawFolders = () => {
      const folders = saved().folders || [];
      const set = async next => { if (await saveProject(project, { folders: next }, foldersRow.errorBox)) { drawFolders(); summarize(); } };
      folderWrap.replaceChildren(...folders.map(folder => {
        const line = create('div');
        const remove = iconButton('close', 'Remove ' + folder);
        remove.onclick = () => set(folders.filter(f => f !== folder));
        line.append(create('span', '', folder), remove);
        return line;
      }), makeButton('Add folder', '', async () => {
        const res = await attempt(() => bridge.pickFolder(), true, foldersRow.errorBox);
        if (res?.ok) set([...folders, res.path]);
      }));
    };
    drawFolders();
    more.append(foldersRow);

    const ruleWrap = create('div', 'folder-list');
    const rulesRow = makeRow('Always allowed', 'Commands agents run in this project without asking.', ruleWrap, { full: true });
    rulesRow.hidden = true;
    const drawRules = async () => {
      const res = await attempt(() => bridge.rules(project), true, rulesRow.errorBox);
      if (!res?.ok) return;
      rulesRow.hidden = !res.rules.length;
      commands = res.rules.length;
      summarize();
      ruleWrap.replaceChildren(...res.rules.map(({ agent, rule }) => {
        const line = create('div');
        const remove = iconButton('close', 'Remove ' + rule);
        remove.onclick = async () => {
          if ((await attempt(() => bridge.removeRule({ project, agent, rule }), false, rulesRow.errorBox))?.ok) drawRules();
        };
        line.append(mark(agent), create('code', '', rule), remove);
        return line;
      }));
    };
    drawRules();
    more.append(rulesRow);

    const pInstr = create('textarea');
    pInstr.id = nextId('pinstr');
    pInstr.maxLength = 4000;
    pInstr.value = entry.instructions || '';
    pInstr.placeholder = 'Extra standing instructions for this project only.';
    const count = create('span', 'char-count', pInstr.value.length + ' / 4,000');
    const wrap = create('div');
    wrap.style.display = 'grid';
    wrap.style.gap = '4px';
    wrap.append(pInstr, count);
    const pInstrRow = makeRow('Project instructions', '', wrap, { full: true, forId: pInstr.id });
    let timer;
    pInstr.oninput = () => {
      write(count, pInstr.value.length.toLocaleString() + ' / 4,000');
      clearTimeout(timer);
      timer = setTimeout(() => saveProject(project, { instructions: pInstr.value }, pInstrRow.errorBox).then(summarize), 500);
    };
    pInstr.onblur = () => {
      clearTimeout(timer);
      if (pInstr.value !== (saved().instructions || '')) saveProject(project, { instructions: pInstr.value }, pInstrRow.errorBox).then(summarize);
    };
    more.append(pInstrRow);
  }

  function renderNotifications(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Notifications'));

    const group = create('div', 'settings-group');
    group.append(makeToggle('Notifications', 'Show Windows alerts while Tesseract is unfocused.', s.notify !== false,
      (on, error) => save({ notify: on }, error)));

    const events = [
      ['finished', 'Task finished'],
      ['failed', 'Task failed'],
      ['needsYou', 'Needs you'],
      ['limitWarning', 'Limit warning'],
      ['sound', 'Play sound']
    ];
    for (const [key, label] of events) {
      group.append(makeToggle(label, '', s.notifications?.[key] !== false,
        (on, error) => save({ notifications: { ...data.settings.notifications, [key]: on } }, error)));
    }
    section.append(group);

    // Quiet hours
    const quietGroup = create('div', 'settings-group');
    const q = s.quietHours || { enabled: false, from: '22:00', to: '08:00' };
    quietGroup.append(makeToggle('Quiet hours', 'Needs-you notices wait until quiet hours end; others stay silent.', !!q.enabled,
      (on, error) => { fromInput.disabled = toInput.disabled = !on; return save({ quietHours: { ...data.settings.quietHours, enabled: on } }, error); }));

    const timeCtrl = create('div');
    timeCtrl.style.display = 'flex';
    timeCtrl.style.gap = '8px';
    timeCtrl.style.alignItems = 'center';
    const fromInput = create('input');
    fromInput.type = 'time';
    fromInput.value = q.from || '22:00';
    fromInput.setAttribute('aria-label', 'Quiet hours start');
    const toInput = create('input');
    toInput.type = 'time';
    toInput.value = q.to || '08:00';
    toInput.setAttribute('aria-label', 'Quiet hours end');
    fromInput.disabled = toInput.disabled = !q.enabled;
    timeCtrl.append(fromInput, create('span', 'muted', 'to'), toInput);
    const timeRow = makeRow('Schedule', 'May cross midnight.', timeCtrl);
    fromInput.onchange = () => { if (fromInput.value) save({ quietHours: { ...data.settings.quietHours, from: fromInput.value } }, timeRow.errorBox); };
    toInput.onchange = () => { if (toInput.value) save({ quietHours: { ...data.settings.quietHours, to: toInput.value } }, timeRow.errorBox); };
    quietGroup.append(timeRow);
    section.append(quietGroup);

    container.append(section);
  }

  function renderAppearance(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Appearance'));

    const group = create('div', 'settings-group');
    const themeSel = makeSelect([
      { value: 'dark', label: 'Dark' },
      { value: 'light', label: 'Light' },
      { value: 'system', label: 'Match Windows' }
    ], s.theme || 'dark', 'Theme', nextId('theme'));
    const themeRow = makeRow('Theme', '', themeSel, { forId: themeSel.id });
    themeSel.onchange = async () => {
      await save({ theme: themeSel.value }, themeRow.errorBox);
      paintSwatches();
    };
    group.append(themeRow);

    const swatches = create('div', 'swatches');
    swatches.setAttribute('role', 'group');
    swatches.setAttribute('aria-label', 'Accent color');
    const accentRow = makeRow('Accent color', '', swatches);
    const paintSwatches = () => ACCENTS.forEach((a, i) =>
      swatches.children[i].style.setProperty('--sw', resolvedTheme() === 'light' ? a.light : a.dark));
    for (const a of ACCENTS) {
      const btn = create('button', 'swatch');
      btn.type = 'button';
      btn.setAttribute('aria-pressed', (s.accent || 'blue') === a.id);
      const dot = create('span', 'swatch-dot');
      btn.append(dot, create('span', '', a.label));
      btn.onclick = async () => {
        if (!await save({ accent: a.id }, accentRow.errorBox)) return;
        for (const other of swatches.children) other.setAttribute('aria-pressed', other === btn);
      };
      swatches.append(btn);
    }
    paintSwatches();
    group.append(accentRow);

    const densitySel = makeSelect([
      { value: 'comfortable', label: 'Comfortable' },
      { value: 'compact', label: 'Compact' }
    ], s.density || 'comfortable', 'Density', nextId('density'));
    const densityRow = makeRow('Density', '', densitySel, { forId: densitySel.id });
    densitySel.onchange = () => save({ density: densitySel.value }, densityRow.errorBox);
    group.append(densityRow);

    const sizeSel = makeSelect([
      { value: 'small', label: 'Small' },
      { value: 'normal', label: 'Normal' },
      { value: 'large', label: 'Large' }
    ], s.textSize || 'normal', 'Text size', nextId('txtsize'));
    const sizeRow = makeRow('Text size', '', sizeSel, { forId: sizeSel.id });
    sizeSel.onchange = () => save({ textSize: sizeSel.value }, sizeRow.errorBox);
    group.append(sizeRow);

    section.append(group);
    container.append(section);
  }

  function terminalGroup() {
    const s = data.settings;
    const group = makeGroup('Terminal and editor', 'terminal');
    const shells = Array.isArray(data.shells) ? data.shells : [];
    const shellSel = makeSelect(
      shells.length ? shells.map(sh => ({ value: sh.id, label: sh.name })) : [{ value: '', label: 'None detected', disabled: true }],
      s.shell || shells[0]?.id || '', 'Default shell', nextId('shell')
    );
    shellSel.disabled = !shells.length;
    const shellRow = makeRow('Default shell', '', shellSel, { forId: shellSel.id });
    shellSel.onchange = () => save({ shell: shellSel.value }, shellRow.errorBox);
    group.append(shellRow);

    const fontInput = create('input');
    fontInput.type = 'number';
    fontInput.min = '10';
    fontInput.max = '24';
    fontInput.id = nextId('tfont');
    fontInput.value = String(s.terminalFontSize || 14);
    const fontRow = makeRow('Terminal font size', '', fontInput, { forId: fontInput.id });
    fontInput.onchange = () => {
      const n = Number(fontInput.value);
      if (!Number.isInteger(n) || n < 10 || n > 24) {
        write(fontRow.errorBox, 'Enter a whole number from 10 to 24.');
        return;
      }
      save({ terminalFontSize: n }, fontRow.errorBox);
    };
    group.append(fontRow);

    const editors = Array.isArray(data.editors) ? data.editors : [];
    const editorSel = makeSelect(
      editors.length ? editors.map(ed => ({ value: ed.id, label: ed.name })) : [{ value: '', label: 'None detected', disabled: true }],
      s.editor || editors[0]?.id || '', 'Default editor', nextId('editor')
    );
    editorSel.disabled = !editors.length;
    const editorRow = makeRow('Open files in', '', editorSel, { forId: editorSel.id });
    editorSel.onchange = () => save({ editor: editorSel.value }, editorRow.errorBox);
    group.append(editorRow);
    return group;
  }

  function eventToShortcut(e) {
    if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return null;
    if (e.metaKey) return { error: 'Windows key shortcuts are reserved.' };
    const codeKey = e.code === 'Backquote' ? '`' : '';
    let key = codeKey || (e.key.length === 1 ? e.key.toUpperCase() : e.key.toUpperCase());
    if (!/^([A-Z0-9,.`/]|F([1-9]|1[0-2]))$/.test(key)) {
      return { error: 'Use a letter, number, function key (F1–F12), or , . ` /.' };
    }
    const ctrl = e.ctrlKey, alt = e.altKey, shift = e.shiftKey;
    if (!ctrl && !alt && !/^F\d+$/.test(key)) return { error: 'Include Ctrl or Alt (or press F1–F12).' };
    if (ctrl && alt) return { error: 'Ctrl+Alt shortcuts are reserved by Windows.' };
    if (alt && ['F4', 'F6', 'F8'].includes(key)) return { error: 'That shortcut is reserved by Windows.' };
    if (ctrl && ['A', 'C', 'V', 'X', 'Z', 'Y', 'F4'].includes(key)) return { error: 'That shortcut is reserved for editing or Windows.' };
    return { value: (ctrl ? 'Ctrl+' : '') + (alt ? 'Alt+' : '') + (shift ? 'Shift+' : '') + key };
  }

  function startupGroup() {
    const s = data.settings;
    const group = makeGroup('Startup and closing');
    const login = makeToggle('Open with Windows', data.packaged ? '' : 'Only available in the packaged app, not when running from source.',
      !!s.openAtLogin, (on, error) => save({ openAtLogin: on }, error));
    login.input.disabled = !data.packaged;
    const closeSel = makeSelect([
      { value: 'ask', label: 'Ask every time' },
      { value: 'tray', label: 'Keep running in tray' },
      { value: 'quit', label: 'Stop them and quit' }
    ], s.closeAction || 'ask', 'When closing with running tasks', nextId('closeaction'));
    const closeRow = makeRow('When closing while tasks run', '', closeSel, { forId: closeSel.id });
    closeSel.onchange = () => save({ closeAction: closeSel.value }, closeRow.errorBox);
    group.append(login, makeToggle('Start hidden in tray', '', !!s.startHidden, (on, error) => save({ startHidden: on }, error)), closeRow);
    return group;
  }

  function qrImage({ size, path }) {
    const make = (tag, values) => {
      const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
      for (const [name, value] of Object.entries(values)) el.setAttribute(name, value);
      return el;
    };
    // Cameras need the white edge around the code.
    const svg = make('svg', { viewBox: `-4 -4 ${size + 8} ${size + 8}`, width: 220, height: 220, role: 'img', 'aria-label': 'Code for the camera of your phone', 'shape-rendering': 'crispEdges' });
    svg.append(make('rect', { x: -4, y: -4, width: size + 8, height: size + 8, fill: '#fff' }), make('path', { d: path, fill: '#000' }));
    return svg;
  }

  function phoneGroup() {
    const group = makeGroup('Phone access', 'phone');
    const toggle = makeToggle('Use Tesseract on your phone', 'While this computer is awake. Downloads a small add-on (22 MB) the first time.', false,
      on => run({ action: on ? 'on' : 'off' }));
    const rest = create('div');
    group.append(toggle, rest);
    let shown = '', timer;

    async function run(input, quiet) {
      clearTimeout(timer);
      const busy = !quiet && [toggle.input, ...rest.querySelectorAll('button')];
      for (const el of busy || []) el.disabled = true;
      const status = await attempt(() => bridge.phone(input), false, toggle.errorBox);
      for (const el of busy || []) el.disabled = false;
      if (status) show(status);
      else if (!quiet) toggle.input.checked = !!JSON.parse(shown || '{}').on;
      return status;
    }
    function show(status) {
      toggle.input.checked = status.on;
      // Each step ends by itself, a phone can connect, and a code or the sign-in can end.
      if (status.on) timer = setTimeout(() => { if (isOpen && group.isConnected) run({ action: 'status' }, true); }, 2000);
      const next = JSON.stringify(status);
      if (next === shown) return;
      shown = next;
      rest.replaceChildren();
      if (!status.on) return;

      const step = {
        downloading: ['Downloading the add-on…'],
        starting: ['Connecting…'],
        certificate: ['Preparing the secure page…', 'This can take a minute.'],
        signin: ['Sign in to Tailscale', 'It connects your phone privately to this computer, for free.', 'Sign in'],
        approve: ['Approve this computer in Tailscale', '', 'Open Tailscale'],
        https: ['Allow secure pages in Tailscale', 'You do this once.', 'Open Tailscale'],
        error: ['Phone access does not work yet', status.error]
      }[status.state];
      if (step) {
        const [label, help, open] = step;
        const ctrl = create('div', 'phone-actions');
        ctrl.setAttribute('role', 'status');
        if (open && status.link) ctrl.append(external(status.link, open));
        if (status.state === 'error') ctrl.append(makeButton('Try again', '', () => run({ action: 'on' })));
        rest.append(makeRow(label, help || '', ctrl));
      }
      if (status.state === 'ready') {
        const add = makeRow(status.phones.length ? 'Connect another phone' : 'Connect a phone', '',
          makeButton(status.code ? 'New code' : 'Show code', '', () => run({ action: 'code' })));
        rest.append(add);
        if (status.code || !status.phones.length) {
          const steps = create('ol', 'phone-steps');
          const device = status.address.replace(/^https?:\/\//, '').split(/[.:]/)[0];
          for (const step of [
            'On the phone, install Tailscale from the App Store or Google Play.',
            'Open Tailscale, sign in with the same account as on this computer, and allow the VPN. Keep it on: “' + device + '” must be in its list.',
            (status.code ? 'Scan the code below' : 'Click Show code, scan it') + ' with the phone’s camera and open the link.',
            'iPhone: in Safari, tap Share, then Add to Home Screen, and open Tesseract from there. Android: it connects by itself.'
          ]) steps.append(create('li', '', step));
          rest.append(steps);
        }
        if (status.code) {
          const box = create('div', 'phone-code');
          const text = create('div');
          const address = create('span', 'muted', status.address);
          text.append(create('output', '', status.code.text), address,
            create('p', '', 'The code works once, for 10 minutes. When the phone is connected, it appears here.'),
            create('p', '', 'Page does not open? Tailscale is off on the phone, or signed in with another account. Turn it on and scan again.'));
          if (status.code.qr) box.append(qrImage(status.code.qr));
          box.append(text);
          rest.append(box);
        }
      }
      for (const phone of status.phones) {
        const row = makeRow(phone.name, 'Connected ' + new Date(phone.added).toLocaleDateString('en', { month: 'short', day: 'numeric', year: 'numeric' }) + (phone.push ? ' · Notifications on' : ''),
          makeButton('Remove', 'danger', async () => {
            if (await decide('Remove ' + phone.name + '?', 'It can no longer see or start tasks.', 'Remove')) run({ action: 'forget', id: phone.id });
          }));
        rest.append(row);
      }
    }
    run({ action: 'status' }, true);
    return group;
  }

  function shortcutsGroup() {
    const s = data.settings;
    const current = { ...DEFAULT_SHORTCUTS, ...(s.shortcuts || {}) };
    const group = makeGroup('', 'shortcuts');
    const box = makeDisclosure('shortcuts', 'Shortcuts', 'settings-more');
    group.append(box);
    const groupErr = create('p', 'error');
    groupErr.setAttribute('role', 'alert');
    for (const [actionId, label] of Object.entries(SHORTCUT_LABELS)) {
      const ctrl = create('div');
      ctrl.style.display = 'flex';
      ctrl.style.gap = '6px';
      ctrl.style.alignItems = 'center';

      const keyBtn = create('button', 'shortcut-key', current[actionId]);
      keyBtn.type = 'button';
      keyBtn.setAttribute('aria-label', label + ' shortcut: ' + current[actionId] + '. Click to change.');
      const resetBtn = iconButton('refresh', 'Reset ' + label + ' shortcut');
      const row = makeRow(label, '', ctrl);
      row.dataset.search += ' shortcut';

      const stopRecording = () => {
        if (recordingKey !== actionId) return;
        recordingKey = null;
        keyBtn.classList.remove('recording');
        write(keyBtn, current[actionId]);
      };

      keyBtn.onclick = () => {
        if (recordingKey === actionId) return stopRecording();
        recordingKey = actionId;
        write(row.errorBox, '');
        keyBtn.classList.add('recording');
        write(keyBtn, 'Press keys…');
      };
      keyBtn.onblur = stopRecording;
      keyBtn.onkeydown = async e => {
        if (recordingKey !== actionId) return;
        if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); stopRecording(); return; }
        e.preventDefault();
        e.stopPropagation();
        const parsed = eventToShortcut(e);
        if (!parsed) return;
        if (parsed.error) { write(row.errorBox, parsed.error); return; }
        const clash = Object.entries(current).find(([k, v]) => k !== actionId && v === parsed.value);
        if (clash) {
          write(row.errorBox, parsed.value + ' is already used for "' + SHORTCUT_LABELS[clash[0]] + '".');
          return;
        }
        const ok = await save({ shortcuts: { [actionId]: parsed.value } }, row.errorBox);
        if (ok) {
          current[actionId] = parsed.value;
          stopRecording();
          keyBtn.setAttribute('aria-label', label + ' shortcut: ' + parsed.value + '. Click to change.');
        }
      };

      resetBtn.onclick = async () => {
        const ok = await save({ shortcuts: { [actionId]: null } }, row.errorBox);
        if (ok) {
          current[actionId] = DEFAULT_SHORTCUTS[actionId];
          write(keyBtn, current[actionId]);
        }
      };

      ctrl.append(keyBtn, resetBtn);
      box.append(row);
    }

    const reset = makeButton('Reset all', '', async () => {
      if (!await save({ shortcuts: null }, groupErr)) return;
      renderSection();
    });
    reset.dataset.search = 'reset all shortcuts';
    box.append(reset, groupErr);
    return group;
  }

  function renderGeneral(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'General'), startupGroup(), phoneGroup(), shortcutsGroup());

    const histGroup = makeGroup('History', 'history');
    const sizeSel = makeSelect([
      { value: '100', label: '100 tasks' },
      { value: '300', label: '300 tasks' },
      { value: '1000', label: '1,000 tasks' }
    ], String(s.historySize || 300), 'Keep finished tasks', nextId('hsize'));
    const sizeRow = makeRow('Keep finished tasks', '', sizeSel, { forId: sizeSel.id });
    sizeSel.onchange = () => save({ historySize: Number(sizeSel.value) }, sizeRow.errorBox);
    histGroup.append(sizeRow);

    const clearNote = create('small', 'muted', '');
    const clearCtrl = create('div');
    clearCtrl.style.display = 'flex';
    clearCtrl.style.gap = '8px';
    clearCtrl.style.alignItems = 'center';
    const clearRow = makeRow('Clear finished tasks', 'Removes Tesseract history only. Project files and agent logs stay untouched.', clearCtrl);
    clearCtrl.append(clearNote, makeButton('Clear', 'danger', async () => {
      if (!await decide('Clear all finished tasks?',
        'This removes finished, failed and stopped tasks from Tesseract’s list. Project files are never touched.', 'Clear history')) return;
      const res = await attempt(() => bridge.clearHistory(), false, clearRow.errorBox);
      if (res?.ok) {
        write(clearNote, res.count + (res.count === 1 ? ' task cleared' : ' tasks cleared'));
        refresh();
      }
    }));
    histGroup.append(clearRow);
    section.append(histGroup);

    // Export / Import
    const ioGroup = makeGroup('Backup');

    let includeProjects = false;
    const { label: incChk } = makeCheckbox(false, 'Include projects and folder paths', on => { includeProjects = on; });
    const expRow = makeRow('Export settings', 'Saves settings as JSON without API keys or accounts.', incChk);
    expRow.ctrlWrap.append(makeButton('Export JSON', '', async () => {
      const res = await attempt(() => bridge.exportSettings({ includeProjects }), true, expRow.errorBox);
      if (res?.ok) flashSaved();
    }));
    ioGroup.append(expRow);

    const impRow = makeRow('Import settings', '', null);
    impRow.ctrlWrap.append(makeButton('Import JSON', '', async () => {
      const res = await attempt(() => bridge.importSettings(), true, impRow.errorBox);
      if (res?.ok && res.settings) {
        data.settings = res.settings;
        flashSaved();
        render();
        renderSection();
      }
    }));
    ioGroup.append(impRow);
    section.append(ioGroup);

    // About & Updates
    const aboutGroup = makeGroup();
    const about = makeDisclosure('updates', 'Updates', 'settings-more');
    aboutGroup.append(about);
    const checkBtn = makeButton('Check for updates', '', () => loadVersions(verList, appVer, aboutErr, checkBtn));

    const appVer = create('div', 'settings-row');
    appVer.append(create('strong', '', 'Tesseract'), create('small', 'muted', data.appUpdate?.text || ''));
    appVer.dataset.search = 'tesseract updates about version check ' + (lastVersions?.tools || []).map(t => t.name).join(' ').toLowerCase();

    const verList = create('div', 'version-list');
    const aboutErr = create('p', 'error');
    aboutErr.setAttribute('role', 'alert');
    about.append(appVer, verList, aboutErr, checkBtn);
    section.append(aboutGroup);

    if (lastVersions) drawVersions(verList, appVer, lastVersions, aboutErr, checkBtn);
    container.append(section);
  }

  function drawVersions(list, appVer, info, errorBox, btn) {
    const onUpdated = () => loadVersions(list, appVer, errorBox, btn);
    appVer.replaceChildren(
      create('strong', '', 'Tesseract' + (info.appVersion ? ' ' + info.appVersion : '')),
      create('small', 'muted', data.appUpdate?.text || '')
    );
    list.replaceChildren();
    const header = create('div', 'version-row header');
    header.append(create('span', '', 'Tool'), create('span', '', 'Installed'),
      create('span', 'ver-latest', 'Latest'), create('span', '', ''));
    list.append(header);
    const tools = Array.isArray(info.tools) ? info.tools : [];
    for (const tool of tools) {
      const row = create('div', 'version-row');
      const name = create('span', 'ver-name');
      name.append(mark(tool.id), tool.name);
      row.append(
        name,
        create('span', 'ver-num', tool.installed || 'Unknown'),
        create('span', 'ver-num ver-latest', tool.latest || 'Unknown')
      );
      if (tool.updateAvailable) {
        row.append(makeButton('Update', 'primary', async () => {
          const res = await attempt(() => bridge.accountAction({ agent: tool.id, action: 'update' }), false, errorBox);
          if (res?.ok && res.id) terminalPanel.attach(res, onUpdated);
        }));
      } else {
        row.append(create('small', '', tool.installed === 'Unknown' ? 'Not found' : 'Up to date'));
      }
      if (tool.updateCommand) row.append(create('span', 'ver-cmd', tool.updateCommand));
      list.append(row);
    }
  }

  async function loadVersions(list, appVer, errorBox, btn) {
    btn.disabled = true;
    write(btn, 'Checking…');
    const res = await attempt(() => bridge.versions(), false, errorBox);
    btn.disabled = false;
    write(btn, 'Check for updates');
    if (!res?.ok) return;
    lastVersions = res;
    // Settings may have been redrawn while this was checking.
    if (!list.isConnected) {
      if (isOpen && activeSection === 'general') renderSection();
      return;
    }
    drawVersions(list, appVer, res, errorBox, btn);
  }

  function renderNav(filterText = '') {
    const q = filterText.trim().toLowerCase();
    navEl.replaceChildren();
    const models = (data?.agents || []).flatMap(a => [a.name, ...(a.options || []).map(m => m.name)]).join(' ');
    const matches = SECTIONS.filter(sec => !q ||
      (sec.label + ' ' + sec.keywords + (sec.id === 'agents' ? ' ' + models : '')).toLowerCase().includes(q));
    if (matches.length && !matches.some(sec => sec.id === activeSection)) activeSection = matches[0].id;
    for (const sec of matches) {
      const b = create('button');
      b.type = 'button';
      b.append(icon(sec.icon), create('span', '', sec.label));
      b.dataset.section = sec.id;
      b.setAttribute('aria-pressed', sec.id === activeSection);
      b.onclick = () => {
        activeSection = sec.id;
        renderNav(searchEl.value);
        renderSection();
      };
      navEl.append(b);
    }
  }

  function renderSection() {
    recordingKey = null;
    panelEl.replaceChildren();
    if (!data) return;
    const renderers = {
      accounts: accountsSection.render,
      library: panel => libraryView.render(panel, { makeGroup, makeRow, makeButton, makeCheckbox, makeSelect }),
      agents: renderAgents,
      projects: renderProjects,
      notifications: renderNotifications,
      appearance: container => { renderAppearance(container); container.lastChild.append(terminalGroup()); },
      general: renderGeneral
    };
    (renderers[activeSection] || accountsSection.render)(panelEl);
    return filterPanel();
  }

  // Tells whether a row matches. Without a search every section does.
  function filterPanel() {
    const q = searchEl.value.trim().toLowerCase();
    if (!q) return true;
    const hit = el => el.dataset.search.includes(q);
    const items = [...panelEl.querySelectorAll('[data-search]')];
    if (!items.some(hit)) return false; // the section matched by keyword only
    for (const item of items) item.hidden = !hit(item);
    for (const box of panelEl.querySelectorAll('details')) {
      const inside = [...box.querySelectorAll('[data-search]')];
      const found = inside.length ? inside.some(hit) : box.textContent.toLowerCase().includes(q);
      if (found) box.open = true;
      // A box inside a matching row stays usable even when the words are not in it.
      else if (!box.parentElement.closest('[data-search]')) box.hidden = true;
    }
    for (const group of panelEl.querySelectorAll('.settings-group')) {
      const inside = [...group.querySelectorAll('[data-search]')];
      if (inside.length) group.hidden = inside.every(el => el.hidden);
    }
    return true;
  }

  function setMainVisibility(settingsOpen) {
    for (const el of document.querySelectorAll('.compose-wrap, .workspace-bar, #feed, #browser, #history')) {
      el.hidden = settingsOpen ? true : el.id === 'feed' ? view !== 'tasks' :
        el.id === 'browser' ? view !== 'files' : el.id === 'history' ? view !== 'changes' : false;
    }
    // The style sheet hides the task panel meanwhile, so what is typed there stays.
    viewEl.hidden = !settingsOpen;
    layout();
  }

  function open(section, projectPath) {
    if (!data) return;
    welcomeView.hide();
    if (!isOpen) previousFocus = document.activeElement;
    isOpen = true;
    const target = ALIASES[section] || section;
    if (SECTIONS.some(s => s.id === target)) activeSection = target;
    if (section === 'shortcuts') openState.set('shortcuts', true);
    if (projectPath) activeProject = projectPath;
    searchEl.value = '';
    setMainVisibility(true);
    $('#settings').setAttribute('aria-pressed', 'true');
    renderNav();
    renderSection();
    panelEl.focus({ preventScroll: true });
    if (ALIASES[section]) panelEl.querySelector('[data-anchor="' + section + '"]')?.scrollIntoView({ block: 'start' });
  }

  function close() {
    if (!isOpen) return;
    isOpen = false;
    recordingKey = null;
    setMainVisibility(false);
    if (selected != null && message.value) grow(message);
    $('#settings').setAttribute('aria-pressed', 'false');
    (previousFocus?.isConnected && previousFocus.offsetWidth ? previousFocus : $('#settings')).focus({ preventScroll: true });
    previousFocus = null;
  }

  closeBtn.onclick = close;
  searchEl.oninput = () => {
    renderNav(searchEl.value);
    if (renderSection()) return;
    // Matched by keyword only: go to the first section with a row to show, if there is one.
    const keyword = activeSection;
    const others = [...navEl.children].map(b => b.dataset.section).filter(id => id !== keyword);
    for (activeSection of [...others, keyword]) if (renderSection()) break;
    renderNav(searchEl.value);
  };

  return {
    open, close, flashSaved, filterPanel, parts: { makeRow, makeSelect, makeCheckbox, makeButton, buildChoiceControl, renderAppearance, save },
    isOpen: () => isOpen,
    isRecording: () => recordingKey != null,
    refreshIfOpen: () => { if (isOpen && activeSection !== 'library' && activeSection !== 'accounts' && recordingKey == null && !panelEl.contains(document.activeElement)) renderSection(); }
  };
})();
