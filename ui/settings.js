'use strict';

const settingsView = (() => {
  const viewEl = $('#settings-view');
  const navEl = $('#settings-nav');
  const panelEl = $('#settings-panel');
  const searchEl = $('#settings-search');
  const savedBadge = $('#settings-saved');
  const closeBtn = $('#settings-close');

  const SECTIONS = [
    { id: 'accounts', label: 'Accounts', icon: 'shield', keywords: 'account login sign in out profile claude codex gemini copilot grok perplexity kimi opencode github oauth key setup guide' },
    { id: 'agents', label: 'Agents', icon: 'sliders', keywords: 'enable disable default model effort permissions claude codex copilot gemini grok perplexity kimi opencode subagents instructions' },
    { id: 'usage', label: 'Usage', icon: 'bell', keywords: 'limit warn warning threshold percent on limit wait ask stop reset save tokens effort subagents' },
    { id: 'projects', label: 'Projects and Git', icon: 'branch', keywords: 'folder project branch worktree pattern run command default instructions free models' },
    { id: 'notifications', label: 'Notifications', icon: 'bell', keywords: 'notify alert finished failed needs you limit warning sound quiet hours' },
    { id: 'appearance', label: 'Appearance', icon: 'palette', keywords: 'theme dark light system windows accent color colour density compact comfortable text size' },
    { id: 'terminal', label: 'Terminal and editor', icon: 'terminal', keywords: 'shell powershell cmd bash font size editor vscode cursor visual studio explorer open in' },
    { id: 'shortcuts', label: 'Shortcuts', icon: 'key', keywords: 'keyboard hotkey binding keybind reset' },
    { id: 'history', label: 'History and updates', icon: 'history', keywords: 'tasks retention clear export import json about version update' },
    { id: 'problems', label: 'Reported problems', icon: 'question', keywords: 'report bug issue error fix agents' }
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

  function buildChoiceControl(current, allowNone, onPick, allowFree = false) {
    const wrap = create('div');
    wrap.style.display = 'flex';
    wrap.style.flexWrap = 'wrap';
    wrap.style.gap = '6px';
    wrap.style.alignItems = 'center';

    const list = data.agents.filter(a => (allowFree || a.id !== 'free') && a.available && !a.signedOut && a.models?.length);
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

  // Each account's own models, so people with other plans see other lists.
  function fillModels(group, changed) {
    const head = create('div', 'settings-group-head');
    const again = makeButton('Check again', '', async () => {
      again.disabled = true;
      write(again, 'Checking…');
      const result = await attempt(() => bridge.refreshModels(), false, error);
      await refresh();
      if (result?.ok) {
        fillModels(group, changed);
        changed();
      } else {
        again.disabled = false;
        write(again, 'Check again');
      }
    });
    head.append(create('h3', '', 'Models'), again);
    const error = create('p', 'error');
    error.setAttribute('role', 'alert');
    group.replaceChildren(head);
    for (const agent of data.agents) {
      if (!agent.available || agent.signedOut || agent.enabled === false || !agent.options?.length) continue;
      const boxes = create('div', 'model-list');
      const add = (target, model) => {
        const { label } = makeCheckbox(model.on, model.name, async (on, box) => {
          if (await save({ models: { [agent.id + '/' + model.id]: on } }, error)) {
            await refresh();
            changed();
          } else box.checked = !on;
        });
        target.append(label);
        if (model.free) target.append(create('small', 'risk-note', 'Free. The provider may keep your prompts and code.'));
        if (model.paid) target.append(create('small', 'risk-note', 'Can charge extra usage credits, depending on your plan.'));
      };
      for (const model of agent.options) if (!model.older) add(boxes, model);
      const older = agent.options.filter(m => m.older);
      if (older.length) {
        const more = create('details'), list = create('div', 'model-list');
        more.open = older.some(m => m.on);
        more.append(create('summary', '', 'Older versions'), list);
        for (const model of older) add(list, model);
        boxes.append(more);
      }
      group.append(makeRow(agent.name, '', boxes, { full: true }));
    }
    group.append(error);
  }

  function renderAgents(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Agents'));

    // Enable / disable agents
    const enabledGroup = create('div', 'settings-group');
    const enabledHead = create('div', 'settings-group-head');
    enabledHead.append(create('h3', '', 'Available agents'));
    enabledGroup.append(enabledHead);
    const enabledErr = create('p', 'error');
    enabledErr.setAttribute('role', 'alert');

    for (const agent of data.agents) {
      const checked = s.enabledAgents.includes(agent.id);
      const { label } = makeCheckbox(checked, 'Enabled', async (on, box) => {
        write(enabledErr, '');
        const current = data.settings.enabledAgents;
        if (!on && current.length <= 1) {
          box.checked = true;
          write(enabledErr, 'At least one agent must stay turned on.');
          return;
        }
        const next = on ? [...new Set([...current, agent.id])] : current.filter(id => id !== agent.id);
        const ok = await save({ enabledAgents: next }, enabledErr);
        if (!ok) box.checked = !on;
      }, { ariaLabel: 'Enable ' + agent.name });
      const row = makeRow(agent.name,
        agent.available && agent.signedOut ? 'Signed out. Sign in under Accounts.' : agent.available ? agent.id === 'free' ? 'Show in the picker for projects that allow them.' : 'Show in the picker, sidebar usage and subagents.' : (agent.note || 'Not installed on this computer.'),
        label);
      enabledGroup.append(row);
    }
    section.append(enabledGroup, enabledErr);

    const modelGroup = create('div', 'settings-group');
    section.append(modelGroup);

    // Defaults & Subagents
    const defGroup = create('div', 'settings-group');
    const defRow = makeRow('Default model', 'Prefills the composer when a project has no saved choice.', null);
    defRow.ctrlWrap.append(buildChoiceControl(s.defaultChoice, 'None', next => save({ defaultChoice: next }, defRow.errorBox)));
    defGroup.append(defRow);
    fillModels(modelGroup, () => defRow.ctrlWrap.replaceChildren(
      buildChoiceControl(data.settings.defaultChoice, 'None', next => save({ defaultChoice: next }, defRow.errorBox))));

    const subRow = makeRow('Allow subagents by default', 'Initial state of the Subagents switch for projects without a saved choice.', null);
    const { label: subToggle } = makeCheckbox(s.handoffs?.enabled !== false, 'Enabled', async on => {
      await save({ handoffs: { ...data.settings.handoffs, enabled: on } }, subRow.errorBox);
    });
    subRow.ctrlWrap.append(subToggle);
    defGroup.append(subRow);
    section.append(defGroup);

    // Permissions per agent
    const permGroup = create('div', 'settings-group');
    const permHead = create('div', 'settings-group-head');
    permHead.append(create('h3', '', 'Permissions'));
    permGroup.append(permHead);

    const allowAll = { value: 'everything', label: 'Allow everything' };
    const allowAllHelp = 'Can run, change or delete anything on this computer without asking.';
    const savePermission = async (sel, key, name, row, help) => {
      const value = sel.value === 'true' ? true : sel.value === 'false' ? false : sel.value;
      help();
      if (value === 'everything' && !await decide('Allow everything for ' + name + '?', name +
        ' can run any command and change or delete any file on this computer without asking, in every project.', 'Allow everything') ||
        !await save({ [key]: value }, row.errorBox)) sel.value = String(data.settings[key]);
      help();
    };
    const claudeSel = makeSelect([
      { value: 'auto', label: 'Automatic' },
      { value: 'acceptEdits', label: 'Allow file edits' },
      { value: 'plan', label: 'Plan only' },
      allowAll
    ], s.claudeMode, 'Claude permissions', nextId('claude'));
    const claudeRow = makeRow('Claude', '', claudeSel, { forId: claudeSel.id });
    const updateClaudeHelp = () => {
      const small = claudeRow.querySelector('small') || claudeRow.firstChild.appendChild(create('small'));
      small.className = ['acceptEdits', 'everything'].includes(claudeSel.value) ? 'risk-note' : '';
      write(small, {
        auto: 'Checks each action and pauses when it needs your help.',
        acceptEdits: 'Can edit files and run common test commands without asking. Other checks still apply.',
        plan: 'Reads and suggests changes without editing files.',
        everything: allowAllHelp
      }[claudeSel.value]);
    };
    updateClaudeHelp();
    claudeSel.onchange = () => savePermission(claudeSel, 'claudeMode', 'Claude', claudeRow, updateClaudeHelp);
    permGroup.append(claudeRow);

    const codexSel = makeSelect([
      { value: 'workspace-write', label: 'Allow edits in project folder' },
      { value: 'read-only', label: 'Read only' },
      allowAll
    ], s.codexMode, 'Codex permissions', nextId('codex'));
    const codexRow = makeRow('Codex', '', codexSel, { forId: codexSel.id });
    const updateCodexHelp = () => {
      const small = codexRow.querySelector('small') || codexRow.firstChild.appendChild(create('small'));
      small.className = codexSel.value !== 'read-only' ? 'risk-note' : '';
      write(small, codexSel.value === 'everything' ? allowAllHelp : codexSel.value === 'workspace-write'
        ? 'Can edit and create files inside the project folder without asking each time.'
        : 'Can inspect files only; cannot edit anything.');
    };
    updateCodexHelp();
    codexSel.onchange = () => savePermission(codexSel, 'codexMode', 'Codex', codexRow, updateCodexHelp);
    permGroup.append(codexRow);

    const geminiSel = makeSelect([
      { value: 'auto', label: 'Automatic' },
      { value: 'accept-edits', label: 'Allow file edits' },
      { value: 'plan', label: 'Plan only' },
      allowAll
    ], s.geminiMode, 'Gemini permissions', nextId('gemini'));
    const geminiRow = makeRow('Gemini', '', geminiSel, { forId: geminiSel.id });
    const updateGeminiHelp = () => {
      const small = geminiRow.querySelector('small') || geminiRow.firstChild.appendChild(create('small'));
      small.className = ['accept-edits', 'everything'].includes(geminiSel.value) ? 'risk-note' : '';
      write(small, {
        auto: 'Checks each action and pauses when it needs your help.',
        'accept-edits': 'Can edit files without asking for each change.',
        plan: 'Reads and suggests changes without editing files.',
        everything: allowAllHelp
      }[geminiSel.value]);
    };
    updateGeminiHelp();
    geminiSel.onchange = () => savePermission(geminiSel, 'geminiMode', 'Gemini', geminiRow, updateGeminiHelp);
    permGroup.append(geminiRow);

    const copilotSel = makeSelect([
      { value: 'true', label: 'Allow file edits' },
      { value: 'false', label: 'Read only' },
      allowAll
    ], String(s.copilotEdits), 'Copilot permissions', nextId('copilot'));
    const copilotRow = makeRow('Copilot', '', copilotSel, { forId: copilotSel.id });
    const updateCopilotHelp = () => {
      const small = copilotRow.querySelector('small') || copilotRow.firstChild.appendChild(create('small'));
      small.className = copilotSel.value !== 'false' ? 'risk-note' : '';
      write(small, copilotSel.value === 'everything' ? allowAllHelp : copilotSel.value === 'true'
        ? 'Can edit files without asking for each change.'
        : 'Can inspect files only; cannot edit anything.');
    };
    updateCopilotHelp();
    copilotSel.onchange = () => savePermission(copilotSel, 'copilotEdits', 'Copilot', copilotRow, updateCopilotHelp);
    permGroup.append(copilotRow);

    for (const id of ['grok', 'perplexity', 'kimi', 'opencode']) {
      const agent = data.agents.find(a => a.id === id), key = modeKeys[id];
      if (!agent?.available) continue;
      const sel = makeSelect([{ value: 'edits', label: 'Allow file edits' }, { value: 'read-only', label: 'Read only' }, allowAll],
        s[key], agent.name + ' permissions', nextId(id));
      const row = makeRow(agent.name, ' ', sel, { forId: sel.id });
      const help = () => {
        const small = row.querySelector('small');
        small.className = sel.value === 'read-only' ? '' : 'risk-note';
        write(small, { edits: 'Can edit files in the project without asking. Asks before running commands.',
          'read-only': 'Can inspect files only; cannot edit anything.', everything: allowAllHelp }[sel.value]);
      };
      help();
      sel.onchange = () => savePermission(sel, key, agent.name, row, help);
      permGroup.append(row);
    }
    section.append(permGroup);

    // Standing instructions
    const instrGroup = create('div', 'settings-group');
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

  function renderUsage(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Usage'));

    const group = create('div', 'settings-group');
    const saver = makeRow('Reduce AI usage', 'New chats request shorter output and focused reads. Subagents use at most Medium when available.', null);
    const { label } = makeCheckbox(s.saveUsage !== false, 'Enabled', on => save({saveUsage:on},saver.errorBox));
    saver.ctrlWrap.append(label);
    group.append(saver);
    const warnOpts = [{ value: 'off', label: 'Off' }];
    for (let n = 50; n <= 95; n += 5) warnOpts.push({ value: String(n), label: n + '%' });
    if (s.warnAt !== 'off' && !warnOpts.some(o => o.value === String(s.warnAt))) {
      warnOpts.push({ value: String(s.warnAt), label: s.warnAt + '%' });
    }
    const warnSel = makeSelect(warnOpts, String(s.warnAt ?? 80), 'Limit warning threshold', nextId('warn'));
    const warnRow = makeRow('Warn at limit', 'Notify once per agent, window and reset period.', warnSel, { forId: warnSel.id });
    warnSel.onchange = () => save({ warnAt: warnSel.value === 'off' ? 'off' : Number(warnSel.value) }, warnRow.errorBox);
    group.append(warnRow);

    const limitSel = makeSelect([
      { value: 'ask', label: 'Ask me what to do' },
      { value: 'wait', label: 'Continue automatically after reset' },
      { value: 'stop', label: 'Stop the task' }
    ], s.onLimit || 'ask', 'When a usage limit is reached', nextId('onlimit'));
    const limitRow = makeRow('When a limit is reached', 'Automatic continuations run at most 3 times per task.', limitSel, { forId: limitSel.id });
    limitSel.onchange = () => save({ onLimit: limitSel.value }, limitRow.errorBox);
    group.append(limitRow);

    section.append(group);
    container.append(section);
  }

  function renderProjects(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Projects and Git'));

    const globalGroup = create('div', 'settings-group');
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

    const branchRow = makeRow('Branch per task', 'Run each new task in its own Git worktree so parallel tasks cannot overwrite each other.', null);
    const { label: branchCheck } = makeCheckbox(s.branchPerTask, 'Enabled', on => save({ branchPerTask: on }, branchRow.errorBox));
    branchRow.ctrlWrap.append(branchCheck);
    globalGroup.append(branchRow);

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
    const projGroup = create('div', 'settings-group');
    const projHead = create('div', 'settings-group-head');
    projHead.append(create('h3', '', 'Per-project settings'));
    projGroup.append(projHead);

    if (!data.projects.length) {
      const empty = create('div', 'settings-row');
      empty.append(create('small', '', 'Open a folder first to configure project-specific settings.'));
      projGroup.append(empty);
    } else {
      if (!activeProject || !data.projects.some(p => p.path === activeProject)) {
        activeProject = filter || currentProject || data.projects[0].path;
      }
      const projSel = makeSelect(data.projects.map(p => ({ value: p.path, label: p.name })), activeProject, 'Select project', nextId('proj'));
      const pickRow = makeRow('Project', activeProject, projSel, { forId: projSel.id });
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

    const defRow = makeRow('Default model', 'Overrides the global default for this project.', null);
    const saveChoice = next => saveProject(project, { defaultChoice: next }, defRow.errorBox);
    defRow.ctrlWrap.append(buildChoiceControl(entry.defaultChoice, 'Use global default', saveChoice, !!entry.allowFreeModels));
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

    const pBranch = create('input');
    pBranch.type = 'text';
    pBranch.id = nextId('pbn');
    pBranch.value = entry.branchName || '';
    pBranch.placeholder = 'Inherit global pattern';
    const pBranchRow = makeRow('Branch name pattern', 'Leave empty to use the global pattern.', pBranch, { forId: pBranch.id });
    const commitPBranch = () => {
      const branchName = pBranch.value.trim();
      if (branchName !== (saved().branchName || '')) saveProject(project, { branchName: branchName || null }, pBranchRow.errorBox);
    };
    pBranch.onblur = commitPBranch;
    pBranch.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); commitPBranch(); } };
    target.append(pBranchRow);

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
    target.append(permRow);

    const folderWrap = create('div', 'folder-list');
    const foldersRow = makeRow('Other folders', 'Agents working in this project can also read and change files here.', folderWrap, { full: true });
    const drawFolders = () => {
      const folders = saved().folders || [];
      const set = async next => { if (await saveProject(project, { folders: next }, foldersRow.errorBox)) drawFolders(); };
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
    target.append(foldersRow);

    const ruleWrap = create('div', 'folder-list');
    const rulesRow = makeRow('Always allowed', 'Commands agents run in this project without asking.', ruleWrap, { full: true });
    rulesRow.hidden = true;
    const drawRules = async () => {
      const res = await attempt(() => bridge.rules(project), true, rulesRow.errorBox);
      if (!res?.ok) return;
      rulesRow.hidden = !res.rules.length;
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
    target.append(rulesRow);

    const freeRow = makeRow('Allow free models', 'Prompts and code go to outside companies that may keep them.', null);
    const { label: freeCheck } = makeCheckbox(!!entry.allowFreeModels, 'Allowed', async on => {
      await saveProject(project, { allowFreeModels: on }, freeRow.errorBox);
      // The default model list above depends on this.
      const now = saved();
      defRow.ctrlWrap.replaceChildren(buildChoiceControl(now.defaultChoice, 'Use global default', saveChoice, !!now.allowFreeModels));
    });
    freeRow.ctrlWrap.append(freeCheck);
    target.append(freeRow);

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
      timer = setTimeout(() => saveProject(project, { instructions: pInstr.value }, pInstrRow.errorBox), 500);
    };
    pInstr.onblur = () => {
      clearTimeout(timer);
      if (pInstr.value !== (saved().instructions || '')) saveProject(project, { instructions: pInstr.value }, pInstrRow.errorBox);
    };
    target.append(pInstrRow);
  }

  function renderNotifications(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Notifications'));

    const group = create('div', 'settings-group');
    const masterRow = makeRow('Notifications', 'Show Windows alerts while Tesseract is unfocused.', null);
    const { label: masterToggle } = makeCheckbox(s.notify !== false, 'Enabled', on => save({ notify: on }, masterRow.errorBox));
    masterRow.ctrlWrap.append(masterToggle);
    group.append(masterRow);

    const events = [
      ['finished', 'Task finished'],
      ['failed', 'Task failed'],
      ['needsYou', 'Needs you'],
      ['limitWarning', 'Limit warning'],
      ['sound', 'Play sound']
    ];
    for (const [key, label] of events) {
      const row = makeRow(label, '', null);
      const { label: chk } = makeCheckbox(s.notifications?.[key] !== false, 'On',
        on => save({ notifications: { ...data.settings.notifications, [key]: on } }, row.errorBox),
        { ariaLabel: label });
      row.ctrlWrap.append(chk);
      group.append(row);
    }
    section.append(group);

    // Quiet hours
    const quietGroup = create('div', 'settings-group');
    const q = s.quietHours || { enabled: false, from: '22:00', to: '08:00' };
    const quietRow = makeRow('Quiet hours', 'Needs-you notices wait until quiet hours end; others stay silent.', null);
    const { label: qToggle } = makeCheckbox(!!q.enabled, 'Enabled',
      on => save({ quietHours: { ...data.settings.quietHours, enabled: on } }, quietRow.errorBox));
    quietRow.ctrlWrap.append(qToggle);
    quietGroup.append(quietRow);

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
    timeCtrl.append(fromInput, create('span', 'muted', 'to'), toInput);
    const timeRow = makeRow('Schedule', 'May cross midnight.', timeCtrl);
    fromInput.onchange = () => { if (fromInput.value) save({ quietHours: { ...data.settings.quietHours, from: fromInput.value } }, timeRow.errorBox); };
    toInput.onchange = () => { if (toInput.value) save({ quietHours: { ...data.settings.quietHours, to: toInput.value } }, timeRow.errorBox); };
    quietGroup.append(timeRow);
    section.append(quietGroup);

    // Startup and closing
    const startGroup = create('div', 'settings-group');
    const startHead = create('div', 'settings-group-head');
    startHead.append(create('h3', '', 'Startup and closing'));
    startGroup.append(startHead);

    const loginRow = makeRow('Open with Windows',
      data.packaged ? 'Launch Tesseract automatically when you sign in to Windows.' : 'Only available in the packaged app, not when running from source.', null);
    const { label: loginChk, input: loginBox } = makeCheckbox(!!s.openAtLogin, 'Enabled',
      on => save({ openAtLogin: on }, loginRow.errorBox));
    loginBox.disabled = !data.packaged;
    loginRow.ctrlWrap.append(loginChk);
    startGroup.append(loginRow);

    const hiddenRow = makeRow('Start hidden in tray', '', null);
    const { label: hiddenChk } = makeCheckbox(!!s.startHidden, 'Enabled',
      on => save({ startHidden: on }, hiddenRow.errorBox));
    hiddenRow.ctrlWrap.append(hiddenChk);
    startGroup.append(hiddenRow);

    const closeSel = makeSelect([
      { value: 'ask', label: 'Ask every time' },
      { value: 'tray', label: 'Keep running in tray' },
      { value: 'quit', label: 'Stop them and quit' }
    ], s.closeAction || 'ask', 'When closing with running tasks', nextId('closeaction'));
    const closeRow = makeRow('When closing while tasks run', '', closeSel, { forId: closeSel.id });
    closeSel.onchange = () => save({ closeAction: closeSel.value }, closeRow.errorBox);
    startGroup.append(closeRow);
    section.append(startGroup);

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

  function renderTerminal(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Terminal and editor'));

    const group = create('div', 'settings-group');
    const shells = Array.isArray(data.shells) ? data.shells : [];
    const shellSel = makeSelect(
      shells.length ? shells.map(sh => ({ value: sh.id, label: sh.name })) : [{ value: '', label: 'None detected', disabled: true }],
      s.shell || shells[0]?.id || '', 'Default shell', nextId('shell')
    );
    shellSel.disabled = !shells.length;
    const shellRow = makeRow('Default shell', 'Detected shells on this computer.', shellSel, { forId: shellSel.id });
    shellSel.onchange = () => save({ shell: shellSel.value }, shellRow.errorBox);
    group.append(shellRow);

    const fontInput = create('input');
    fontInput.type = 'number';
    fontInput.min = '10';
    fontInput.max = '24';
    fontInput.id = nextId('tfont');
    fontInput.value = String(s.terminalFontSize || 14);
    const fontRow = makeRow('Terminal font size', '10 to 24 pixels.', fontInput, { forId: fontInput.id });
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
    const editorRow = makeRow('Open in', 'Used by the Open button in task and file views.', editorSel, { forId: editorSel.id });
    editorSel.onchange = () => save({ editor: editorSel.value }, editorRow.errorBox);
    group.append(editorRow);

    section.append(group);
    container.append(section);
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

  function renderShortcuts(container) {
    const s = data.settings;
    const current = { ...DEFAULT_SHORTCUTS, ...(s.shortcuts || {}) };
    const section = create('div', 'settings-section');
    const head = create('div', 'settings-group-head');
    head.append(create('h2', '', 'Shortcuts'));
    const groupErr = create('p', 'error');
    groupErr.setAttribute('role', 'alert');
    head.append(makeButton('Reset all', '', async () => {
      if (!await save({ shortcuts: null }, groupErr)) return;
      renderSection();
    }));
    section.append(head);

    const group = create('div', 'settings-group');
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
      group.append(row);
    }

    section.append(group, groupErr);
    container.append(section);
  }

  function renderHistory(container) {
    const s = data.settings;
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'History and updates'));

    const histGroup = create('div', 'settings-group');
    const sizeSel = makeSelect([
      { value: '100', label: '100 tasks' },
      { value: '300', label: '300 tasks' },
      { value: '1000', label: '1,000 tasks' }
    ], String(s.historySize || 300), 'Keep finished tasks', nextId('hsize'));
    const sizeRow = makeRow('Keep finished tasks', 'Older finished records are removed automatically.', sizeSel, { forId: sizeSel.id });
    sizeSel.onchange = () => save({ historySize: Number(sizeSel.value) }, sizeRow.errorBox);
    histGroup.append(sizeRow);

    const clearNote = create('small', 'muted', '');
    const clearCtrl = create('div');
    clearCtrl.style.display = 'flex';
    clearCtrl.style.gap = '8px';
    clearCtrl.style.alignItems = 'center';
    const clearRow = makeRow('Clear finished tasks', 'Removes Tesseract history only. Project files and agent logs stay untouched.', clearCtrl);
    clearCtrl.append(clearNote, makeButton('Clear finished tasks', 'danger', async () => {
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
    const ioGroup = create('div', 'settings-group');
    const ioHead = create('div', 'settings-group-head');
    ioHead.append(create('h3', '', 'Backup settings'));
    ioGroup.append(ioHead);

    let includeProjects = false;
    const { label: incChk } = makeCheckbox(false, 'Include projects and folder paths', on => { includeProjects = on; });
    const expRow = makeRow('Export settings', 'Saves settings as JSON without API keys or accounts.', incChk);
    expRow.ctrlWrap.append(makeButton('Export JSON', '', async () => {
      const res = await attempt(() => bridge.exportSettings({ includeProjects }), true, expRow.errorBox);
      if (res?.ok) flashSaved();
    }));
    ioGroup.append(expRow);

    const impRow = makeRow('Import settings', 'Loads a previously exported JSON file.', null);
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
    const aboutGroup = create('div', 'settings-group');
    const aboutHead = create('div', 'settings-group-head');
    aboutHead.append(create('h3', '', 'About and updates'));
    const checkBtn = makeButton('Check for updates', '', () => loadVersions(verList, appVer, aboutErr, checkBtn));
    aboutHead.append(checkBtn);
    aboutGroup.append(aboutHead);

    const appVer = create('div', 'settings-row');
    appVer.append(create('strong', '', 'Tesseract'), create('small', 'muted', data.appUpdate?.text || ''));
    aboutGroup.append(appVer);

    const verList = create('div', 'version-list');
    const aboutErr = create('p', 'error');
    aboutErr.setAttribute('role', 'alert');
    aboutGroup.append(verList, aboutErr);
    section.append(aboutGroup);

    if (lastVersions) drawVersions(verList, appVer, lastVersions, aboutErr, checkBtn);
    container.append(section);
  }

  function renderProblems(container) {
    const section = create('div', 'settings-section');
    section.append(create('h2', '', 'Reported problems'),
      create('p', 'muted', 'Agents report here when Tesseract itself gets in their way. Reports stay on this computer.'));
    const group = create('div', 'settings-group');
    const reports = data.reports || [];
    if (!reports.length) group.append(create('p', 'muted', 'No problems reported.'));
    for (const r of reports) {
      const agent = data.agents.find(a => a.id === r.agent)?.name || r.agent;
      const row = makeRow(agent + ' · ' + new Date(r.at).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }), r.title, null);
      row.dataset.search += ' ' + r.text.toLowerCase();
      const text = create('p', 'report-text', r.text);
      const actions = create('div', 'settings-row-ctrl');
      const copy = makeButton('Copy', '', async () => {
        const details = 'Tesseract ' + (r.version || '') + ', ' + agent + ' (' + r.model + ')' + (r.readOnly ? ', read-only' : '');
        if (await attempt(async () => { await navigator.clipboard.writeText('Problem in Tesseract:\n' + r.text + '\n\n' + details +
          '\n\nOnce this is fixed and checked, end your answer with this line:\nTesseract fixed: ' + r.id); return true; }, false, row.errorBox)) write(copy, 'Copied');
      });
      if (jobs.has(r.task)) actions.append(makeButton('Open task', '', () => { close(); openTask(r.task); }));
      actions.append(copy, makeButton('Remove', '', async () => {
        if (!(await attempt(() => bridge.removeReport(r.id), false, row.errorBox))?.ok) return;
        await refresh();
        renderSection();
        panelEl.focus({ preventScroll: true });
      }));
      row.ctrlWrap.replaceWith(text, actions);
      group.append(row);
    }
    section.append(group);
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
      if (isOpen && activeSection === 'history') renderSection();
      return;
    }
    drawVersions(list, appVer, res, errorBox, btn);
  }

  function renderNav(filterText = '') {
    const q = filterText.trim().toLowerCase();
    navEl.replaceChildren();
    const matches = SECTIONS.filter(sec => !q || (sec.label + ' ' + sec.keywords).toLowerCase().includes(q));
    if (matches.length && !matches.some(sec => sec.id === activeSection)) activeSection = matches[0].id;
    for (const sec of matches) {
      const b = create('button');
      b.type = 'button';
      b.append(icon(sec.icon), create('span', '', sec.label));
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
      agents: renderAgents,
      usage: renderUsage,
      projects: renderProjects,
      notifications: renderNotifications,
      appearance: renderAppearance,
      terminal: renderTerminal,
      shortcuts: renderShortcuts,
      history: renderHistory,
      problems: renderProblems
    };
    (renderers[activeSection] || accountsSection.render)(panelEl);
    const q = searchEl.value.trim().toLowerCase();
    if (q) {
      const rows = [...panelEl.querySelectorAll('.settings-row')];
      const anyHit = rows.some(row => row.dataset.search?.includes(q));
      if (anyHit) {
        for (const row of rows) {
          if (row.dataset.search) row.hidden = !row.dataset.search.includes(q);
        }
        for (const group of panelEl.querySelectorAll('.settings-group')) {
          const groupRows = [...group.querySelectorAll('.settings-row')];
          if (groupRows.length && groupRows.every(r => r.hidden)) group.hidden = true;
        }
      }
    }
  }

  function setMainVisibility(settingsOpen) {
    for (const el of document.querySelectorAll('.compose-wrap, .workspace-bar, #feed, #browser, #history')) {
      el.hidden = settingsOpen ? true : el.id === 'feed' ? view !== 'tasks' :
        el.id === 'browser' ? view !== 'files' : el.id === 'history' ? view !== 'changes' : false;
    }
    viewEl.hidden = !settingsOpen;
  }

  function open(section, projectPath) {
    if (!data) return;
    welcomeView.hide();
    if (narrow.matches && selected != null) closeTask(false);
    if (!isOpen) previousFocus = document.activeElement;
    isOpen = true;
    if (section && SECTIONS.some(s => s.id === section)) activeSection = section;
    if (projectPath) activeProject = projectPath;
    searchEl.value = '';
    setMainVisibility(true);
    $('#settings').setAttribute('aria-pressed', 'true');
    renderNav();
    renderSection();
    panelEl.focus({ preventScroll: true });
  }

  function close() {
    if (!isOpen) return;
    isOpen = false;
    recordingKey = null;
    setMainVisibility(false);
    $('#settings').setAttribute('aria-pressed', 'false');
    (previousFocus?.isConnected && previousFocus.offsetWidth ? previousFocus : $('#settings')).focus({ preventScroll: true });
    previousFocus = null;
  }

  closeBtn.onclick = close;
  searchEl.oninput = () => {
    renderNav(searchEl.value);
    renderSection();
  };

  return {
    open, close, flashSaved, parts: { makeRow, makeSelect, makeCheckbox, makeButton, buildChoiceControl, renderAppearance, save },
    isOpen: () => isOpen,
    isRecording: () => recordingKey != null,
    refreshIfOpen: () => { if (isOpen && activeSection !== 'accounts' && activeSection !== 'shortcuts' && !panelEl.contains(document.activeElement)) renderSection(); }
  };
})();
