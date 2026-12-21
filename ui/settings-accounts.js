'use strict';
const accountsSection = (() => {
  const SERVICE_ORDER = ['claude', 'codex', 'gemini', 'copilot', 'free', 'github'];
  const STATE_LABELS = {
    connected: 'Connected',
    'signed-out': 'Signed out',
    unknown: 'Unknown'
  };
  let lastRows = null, loading = false, requestSeq = 0;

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

  function serviceLogo(agent) {
    if (['claude', 'codex', 'copilot', 'gemini'].includes(agent)) return mark(agent);
    return icon(agent === 'github' ? 'branch' : 'key');
  }

  function makeButton(label, cls, onClick) {
    const b = create('button', 'settings-btn' + (cls ? ' ' + cls : ''), label);
    b.type = 'button';
    b.onclick = onClick;
    return b;
  }

  function renderFreeModels(row, errorBox, reload) {
    const wrap = create('div', 'account-card');
    wrap.dataset.agent = 'free';
    const top = create('div', 'account-top');
    top.append(serviceLogo('free'));
    const info = create('div', 'account-id');
    const nameLine = create('div', 'account-name-line');
    nameLine.append(create('strong', '', 'Free models'));
    const state = row.running ? 'connected' : row.installed ? 'unknown' : 'signed-out';
    const pill = create('span', 'state-pill ' + state,
      row.running ? 'Running' : row.installed ? 'Installed' : 'Not installed');
    nameLine.append(pill);
    info.append(nameLine, create('span', 'account-meta',
      row.keySaved ? 'API key saved (encrypted)' : 'No API key saved'));
    top.append(info);
    wrap.append(top);

    const warn = create('p', 'settings-note-box',
      'Use free API keys only. Do not connect Claude, ChatGPT or Copilot subscriptions, because that can get those accounts banned. Prompts and code go to outside companies that may keep them.');
    wrap.append(warn);

    const steps = create('div', 'setup-steps');

    const step1 = create('div', 'setup-step');
    step1.append(create('span', 'step-num', '1'), create('span', '', 'Install OmniRoute'));
    step1.append(makeButton(row.installed ? 'Reinstall' : 'Install', '', async () => {
      const res = await attempt(() => bridge.freeModels({ action: 'install' }), false, errorBox);
      if (res?.ok && res.id) terminalPanel.attach(res, reload);
    }));
    steps.append(step1);

    const step2 = create('div', 'setup-step');
    step2.append(create('span', 'step-num', '2'), create('span', '', 'Start local server (127.0.0.1 only)'));
    step2.append(makeButton(row.running ? 'Running' : 'Start server', '', async () => {
      const res = await attempt(() => bridge.freeModels({ action: 'start' }), false, errorBox);
      if (res?.ok) reload();
    }));
    steps.append(step2);

    const step3 = create('div', 'setup-step');
    step3.append(create('span', 'step-num', '3'), create('span', '', 'Add free API keys in the dashboard'));
    step3.append(makeButton('Open dashboard', '', async () => {
      const res = await attempt(() => bridge.freeModels({ action: 'dashboard' }), false, errorBox);
      if (res?.ok) reload();
    }));
    steps.append(step3);

    const step4 = create('div', 'setup-step');
    step4.append(create('span', 'step-num', '4'));
    const keyInput = create('input');
    keyInput.type = 'password';
    keyInput.autocomplete = 'off';
    keyInput.placeholder = row.keySaved ? 'Key saved — paste to replace' : 'Paste OmniRoute key';
    keyInput.setAttribute('aria-label', 'OmniRoute API key');
    keyInput.className = 'settings-input';
    keyInput.style.minWidth = '180px';
    keyInput.style.padding = '5px 9px';
    keyInput.style.borderRadius = '8px';
    keyInput.style.border = '1px solid var(--edge)';
    keyInput.style.background = 'var(--field)';
    step4.append(keyInput);
    step4.append(makeButton('Save key', 'primary', async () => {
      const key = keyInput.value.trim();
      if (!key) { write(errorBox, 'Paste an API key first.'); keyInput.focus(); return; }
      const res = await attempt(() => bridge.freeModels({ action: 'save', key }), false, errorBox);
      keyInput.value = '';
      if (res?.ok) {
        settingsView.flashSaved();
        reload();
      }
    }));
    if (row.keySaved) {
      step4.append(makeButton('Remove key', 'danger', async () => {
        if (!await decide('Remove OmniRoute key?', 'You will need to save a key again to use Free models.', 'Remove key')) return;
        const res = await attempt(() => bridge.freeModels({ action: 'remove' }), false, errorBox);
        if (res?.ok) reload();
      }));
    }
    steps.append(step4);

    const step5 = create('div', 'setup-step');
    step5.append(create('span', 'step-num', '5'), create('span', '', 'Test connection and load models'));
    const modelPreview = create('div', 'model-list-preview');
    modelPreview.hidden = true;
    step5.append(makeButton('Test connection', '', async () => {
      const res = await attempt(() => bridge.freeModels({ action: 'test' }), false, errorBox);
      if (!res?.ok) return;
      modelPreview.replaceChildren();
      if (!res.models?.length) {
        modelPreview.append(create('small', '', 'Add a free API key in OmniRoute first.'));
      } else {
        for (const m of res.models) modelPreview.append(create('span', '', m.name || m.id));
      }
      modelPreview.hidden = false;
    }));
    steps.append(step5, modelPreview);

    wrap.append(steps, errorBox);
    return wrap;
  }

  function renderServiceRow(row, reload) {
    const errorBox = create('p', 'error');
    errorBox.setAttribute('role', 'alert');

    if (row.agent === 'free') return renderFreeModels(row, errorBox, reload);

    const cardEl = create('div', 'account-card');
    cardEl.dataset.agent = row.agent;
    const top = create('div', 'account-top');
    top.append(serviceLogo(row.agent));

    const info = create('div', 'account-id');
    const nameLine = create('div', 'account-name-line');
    nameLine.append(create('strong', '', row.name));
    const pill = create('span', 'state-pill ' + (row.state || 'unknown'), STATE_LABELS[row.state] || 'Unknown');
    nameLine.append(pill);
    if (row.plan) nameLine.append(create('span', 'state-pill', row.plan));
    info.append(nameLine);

    const metaParts = [];
    if (row.account) metaParts.push(row.account);
    else if (row.state === 'signed-out') metaParts.push('Not signed in');
    else if (row.agent === 'copilot' && row.state === 'unknown') metaParts.push('Shows as connected after a successful credits check or job');
    if (metaParts.length) info.append(create('span', 'account-meta', metaParts.join(' · ')));
    top.append(info);

    const actions = create('div', 'account-actions');
    const runAccount = async (payload, onTerminalExit = reload) => {
      const res = await attempt(() => bridge.accountAction(payload), false, errorBox);
      if (!res) return null;
      if (res.ok && res.id) {
        terminalPanel.attach(res, onTerminalExit);
      } else if (res.ok) {
        settingsView.flashSaved();
        reload();
      }
      return res;
    };

    const signIn = makeButton(row.state === 'connected' ? 'Sign in again' : 'Sign in',
      row.state === 'connected' ? '' : 'primary',
      () => runAccount({ agent: row.agent, action: 'signin', profile: row.active || 'default' }));
    actions.append(signIn);

    if (row.agent !== 'copilot' && row.state === 'connected') {
      actions.append(makeButton('Sign out', '', async () => {
        if (!await decide('Sign out of ' + row.name + '?',
          'Opens the terminal to run ' + row.name + '’s own sign-out command.', 'Sign out')) return;
        runAccount({ agent: row.agent, action: 'signout', profile: row.active || 'default' });
      }));
    }
    top.append(actions);
    cardEl.append(top);

    const supportsProfiles = ['claude', 'codex', 'copilot'].includes(row.agent);
    if (supportsProfiles && Array.isArray(row.profiles)) {
      const prow = create('div', 'profile-row');
      const label = create('small', '', 'Account profile');
      const sel = create('select', 'settings-select');
      sel.setAttribute('aria-label', row.name + ' account profile');
      for (const p of row.profiles) {
        const opt = create('option', '', p.name);
        opt.value = p.id;
        sel.append(opt);
      }
      sel.value = row.active || 'default';
      sel.onchange = async () => {
        const target = sel.value;
        const res = await attempt(() => bridge.accountAction({ agent: row.agent, action: 'choose', profile: target }), false, errorBox);
        if (!res?.ok) { sel.value = row.active || 'default'; return; }
        settingsView.flashSaved();
        reload();
      };
      prow.append(label, sel);

      prow.append(makeButton('Add profile', '', async () => {
        const name = await promptText({ title: 'Add ' + row.name + ' profile', label: 'Profile name', okLabel: 'Add profile' });
        if (!name) return;
        const res = await attempt(() => bridge.accountAction({ agent: row.agent, action: 'add', name }), false, errorBox);
        if (!res?.ok) return;
        settingsView.flashSaved();
        await reload();
        if (res.profile?.id && await decide('Sign in to ' + name + '?',
          'Profile "' + name + '" was created. Open the terminal to sign in now?', 'Sign in')) {
          const sign = await attempt(() => bridge.accountAction({ agent: row.agent, action: 'signin', profile: res.profile.id }), false, errorBox);
          if (sign?.ok && sign.id) terminalPanel.attach(sign, reload);
        }
      }));

      const currentProfile = row.profiles.find(p => p.id === (row.active || 'default'));
      if (currentProfile && currentProfile.id !== 'default') {
        prow.append(makeButton('Rename', '', async () => {
          const name = await promptText({
            title: 'Rename profile', label: 'Profile name', initial: currentProfile.name, okLabel: 'Rename'
          });
          if (!name) return;
          const res = await attempt(() => bridge.accountAction({
            agent: row.agent, action: 'rename', profile: currentProfile.id, name
          }), false, errorBox);
          if (res?.ok) { settingsView.flashSaved(); reload(); }
        }));

        prow.append(makeButton('Remove', 'danger', async () => {
          if (row.agent === 'copilot') {
            const first = await bridge.accountAction({ agent: 'copilot', action: 'remove', profile: currentProfile.id }).catch(e => ({ ok: false, error: e.message }));
            if (first?.needsSignOut) {
              const ok = await decide('Remove Copilot profile "' + currentProfile.name + '"?',
                'Copilot has no automatic sign-out command. Make sure you have signed out in Copilot first, then confirm to delete this profile folder.',
                'I signed out — remove');
              if (!ok) return;
              const done = await attempt(() => bridge.accountAction({
                agent: 'copilot', action: 'removeSignedOut', profile: currentProfile.id
              }), false, errorBox);
              if (done?.ok) { settingsView.flashSaved(); reload(); }
            } else if (!first?.ok) {
              write(errorBox, first?.error || 'Could not remove this profile.');
            }
            return;
          }
          if (!await decide('Remove profile "' + currentProfile.name + '"?',
            'Opens the terminal to sign out first, then deletes only this profile’s folder.', 'Sign out and remove')) return;
          runAccount({ agent: row.agent, action: 'remove', profile: currentProfile.id });
        }));
      }
      cardEl.append(prow);
    }

    if (row.agent === 'github' && Array.isArray(row.accounts) && row.accounts.length > 1) {
      const grow = create('div', 'profile-row');
      grow.append(create('small', '', 'Switch GitHub account'));
      const sel = create('select', 'settings-select');
      sel.setAttribute('aria-label', 'GitHub account');
      for (const login of row.accounts) {
        const opt = create('option', '', login);
        opt.value = login;
        sel.append(opt);
      }
      sel.value = row.account || row.accounts[0];
      const switchBtn = makeButton('Switch', '', async () => {
        const target = sel.value;
        if (!target || target === row.account) return;
        const ok = await decide('Switch GitHub account to ' + target + '?',
          'Switching GitHub accounts also changes git pushes and the Copilot credits reading.', 'Switch account');
        if (!ok) { sel.value = row.account || row.accounts[0]; return; }
        runAccount({ agent: 'github', action: 'switch', name: target });
      });
      grow.append(sel, switchBtn);
      cardEl.append(grow);
    }

    cardEl.append(errorBox);
    return cardEl;
  }

  function render(container) {
    const section = create('div', 'settings-section');
    const head = create('div', 'settings-group-head');
    head.append(create('h2', '', 'Accounts'));
    const refreshBtn = makeButton('Refresh status', '', () => load(list, errorBox, true));
    head.append(refreshBtn);
    section.append(head);

    section.append(create('p', 'muted',
      'Tesseract never reads or stores login tokens. Sign-in runs each tool’s own command in the terminal. Switching accounts is always your choice.'));

    const errorBox = create('p', 'error');
    errorBox.setAttribute('role', 'alert');
    const list = create('div', 'settings-group');
    section.append(list, errorBox);
    container.append(section);

    if (lastRows) draw(list, lastRows, () => load(list, errorBox, true));
    load(list, errorBox, false);
  }

  function draw(list, rows, reload) {
    list.replaceChildren();
    const visible = rows
      .filter(r => SHOW_FREE_MODELS || r.agent !== 'free')
      .sort((a, b) => SERVICE_ORDER.indexOf(a.agent) - SERVICE_ORDER.indexOf(b.agent));
    if (!visible.length) {
      const empty = create('div', 'settings-row');
      empty.append(create('small', '', 'No account services reported.'));
      list.append(empty);
      return;
    }
    for (const row of visible) list.append(renderServiceRow(row, reload));
  }

  async function load(list, errorBox, force) {
    const seq = ++requestSeq;
    // Coming back while a check is running joins it, so the page never stays blank.
    if (!loading || force) loading = bridge.accounts();
    const current = loading;
    if (!lastRows) {
      list.replaceChildren(create('div', 'settings-row', 'Checking account status…'));
    }
    const rows = await attempt(() => current, false, errorBox);
    if (loading === current) loading = null;
    if (seq !== requestSeq || !list.isConnected) return;
    if (!Array.isArray(rows)) {
      if (!lastRows) list.replaceChildren(create('div', 'settings-row', 'Could not check account status.'));
      return;
    }
    lastRows = rows;
    draw(list, rows, () => load(list, errorBox, true));
  }

  return { render };
})();
