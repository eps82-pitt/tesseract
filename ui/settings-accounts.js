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
    const ready = row.installed && row.keySaved;
    const wrap = create('div', 'account-card');
    wrap.dataset.agent = 'free';
    const top = create('div', 'account-top');
    const info = create('div', 'account-id');
    const nameLine = create('div', 'account-name-line');
    nameLine.append(create('strong', '', 'Free models'),
      create('span', 'state-pill' + (ready ? ' connected' : ''), ready ? 'Ready' : 'Not set up'));
    const models = data.agents.find(a => a.id === 'free')?.models.map(m => m.name).join(', ');
    info.append(nameLine, create('span', 'account-meta',
      (ready && models ? models + '. ' : '') + 'Slower than the others, but uses none of your plans.'));
    const actions = create('div', 'account-actions');
    top.append(serviceLogo('free'), info, actions);
    wrap.append(top);

    const result = create('p', 'account-meta');
    result.setAttribute('role', 'status');
    async function test() {
      write(errorBox, '');
      write(result, 'Testing…');
      const res = await attempt(() => bridge.freeModels({ action: 'test' }), false, errorBox);
      write(result, !res?.ok ? '' : res.models?.length ? 'Connection works.' : 'Connected, but no model is available. Add a free NVIDIA key in OmniRoute.');
    }
    const openOmni = () => makeButton('Open OmniRoute', '', () =>
      attempt(() => bridge.freeModels({ action: 'dashboard' }), false, errorBox));

    if (ready) {
      actions.append(makeButton('Test', '', test), openOmni(), makeButton('Remove key', 'danger', async () => {
        if (!await decide('Remove OmniRoute key?', 'You will need to paste a key again to use Free models.', 'Remove key')) return;
        const res = await attempt(() => bridge.freeModels({ action: 'remove' }), false, errorBox);
        if (res?.ok) reload();
      }));
      const allowed = data.projects.filter(p => data.settings.projects?.[p.path]?.allowFreeModels).map(p => p.name);
      const projects = create('div', 'profile-row');
      projects.append(create('small', '', allowed.length ? 'Allowed in: ' + allowed.join(', ') : 'Not allowed in any project yet'),
        makeButton('Choose projects', allowed.length ? '' : 'primary', () => settingsView.open('projects')));
      wrap.append(projects);
    } else {
      const steps = create('div', 'setup-steps');
      const step = (text, ...controls) => {
        const el = create('div', 'setup-step');
        el.append(create('span', 'step-num', String(steps.children.length + 1)), create('span', '', text), ...controls);
        steps.append(el);
      };
      step('Install OmniRoute, the app that connects to them.', row.installed ? create('strong', '', 'Installed')
        : makeButton('Install', 'primary', async () => {
          const res = await attempt(() => bridge.freeModels({ action: 'install' }), false, errorBox);
          if (res?.ok && res.id) terminalPanel.attach(res, reload);
        }));
      const omni = openOmni();
      step('In OmniRoute, add a free NVIDIA key, then create an OmniRoute key.', omni);
      const keyInput = create('input', 'key-input');
      keyInput.type = 'password';
      keyInput.autocomplete = 'off';
      keyInput.placeholder = 'OmniRoute key';
      keyInput.setAttribute('aria-label', 'OmniRoute key');
      const connect = makeButton('Save', 'primary', async () => {
        const key = keyInput.value.trim();
        if (!key) { write(errorBox, 'Paste the OmniRoute key first.'); keyInput.focus(); return; }
        const res = await attempt(() => bridge.freeModels({ action: 'save', key }), false, errorBox);
        if (!res?.ok) return;
        settingsView.flashSaved();
        reload();
      });
      step('Paste the OmniRoute key here.', keyInput, connect);
      omni.disabled = keyInput.disabled = connect.disabled = !row.installed;
      wrap.append(steps);
    }
    wrap.append(create('p', 'account-meta', 'Your prompts and code go to outside companies that may keep them. '
      + 'In OmniRoute, only add free API keys: connecting a Claude, ChatGPT or Copilot login can get that account banned.'),
    result, errorBox);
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
    const pill = create('span', 'state-pill ' + (row.state || 'unknown'),
      row.installed === false ? 'Not installed' : STATE_LABELS[row.state] || 'Unknown');
    nameLine.append(pill);
    if (row.plan) nameLine.append(create('span', 'state-pill', row.plan));
    info.append(nameLine);

    const metaParts = [];
    if (row.installed === false) { /* The label says it. */ }
    else if (row.account) metaParts.push(row.account);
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

    if (row.installed === false) {
      if (row.agent !== 'github') actions.append(makeButton('Install', 'primary', () => runAccount({ agent: row.agent, action: 'install' })));
      top.append(actions);
      cardEl.append(top, errorBox);
      return cardEl;
    }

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
    if (supportsProfiles) {
      actions.append(makeButton('Add another account', '', async () => {
        const name = await promptText({ title: 'Add another ' + row.name + ' account', label: 'Name, such as School', okLabel: 'Add account' });
        if (!name) return;
        const res = await attempt(() => bridge.accountAction({ agent: row.agent, action: 'add', name }), false, errorBox);
        if (!res?.ok) return;
        settingsView.flashSaved();
        await reload();
        if (res.profile?.id && await decide('Sign in to ' + name + '?',
          'Opens the terminal to sign in to this account now.', 'Sign in')) {
          const sign = await attempt(() => bridge.accountAction({ agent: row.agent, action: 'signin', profile: res.profile.id }));
          if (sign?.ok && sign.id) terminalPanel.attach(sign, reload);
        }
      }));
    }
    // With one account there is nothing to choose.
    if (supportsProfiles && row.profiles?.length > 1) {
      const prow = create('div', 'profile-row');
      const label = create('small', '', 'Account in use');
      const sel = create('select', 'settings-select');
      sel.setAttribute('aria-label', row.name + ' account in use');
      for (const p of row.profiles) {
        const opt = create('option', '', p.id === 'default' ? 'This computer’s login' : p.name);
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

      const currentProfile = row.profiles.find(p => p.id === (row.active || 'default'));
      if (currentProfile && currentProfile.id !== 'default') {
        prow.append(makeButton('Rename', '', async () => {
          const name = await promptText({
            title: 'Rename account', label: 'Name', initial: currentProfile.name, okLabel: 'Rename'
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
              const ok = await decide('Remove Copilot account "' + currentProfile.name + '"?',
                'Copilot has no automatic sign-out command. Make sure you have signed out in Copilot first, then confirm to delete this account’s folder.',
                'I signed out — remove');
              if (!ok) return;
              const done = await attempt(() => bridge.accountAction({
                agent: 'copilot', action: 'removeSignedOut', profile: currentProfile.id
              }), false, errorBox);
              if (done?.ok) { settingsView.flashSaved(); reload(); }
            } else if (!first?.ok) {
              write(errorBox, first?.error || 'Could not remove this account.');
            }
            return;
          }
          if (!await decide('Remove account "' + currentProfile.name + '"?',
            'Opens the terminal to sign out first, then deletes only this account’s folder.', 'Sign out and remove')) return;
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

  // The start page lists what is still missing until one agent works.
  function setup(host) {
    const agents = data.agents.filter(a => a.id !== 'free' && a.enabled !== false);
    const key = JSON.stringify(agents.map(a => [a.id, a.available, a.signedOut, a.connected]));
    if (host.dataset.key === key) return;
    host.dataset.key = key;
    const errorBox = create('p', 'error');
    errorBox.setAttribute('role', 'alert');
    host.replaceChildren(...agents.map(agent => {
      const row = create('div', 'account-top');
      const info = create('div', 'account-id');
      info.append(create('strong', '', agent.name));
      row.append(serviceLogo(agent.id), info);
      const action = !agent.available ? 'install' : agent.signedOut ? 'signin' : '';
      if (!action) row.append(create('span', 'state-pill' + (agent.connected ? ' connected' : ''), agent.connected ? 'Ready' : 'Installed'));
      else row.append(makeButton(action === 'install' ? 'Install' : 'Sign in', '', async () => {
        write(errorBox, '');
        const res = await attempt(() => bridge.accountAction({ agent: agent.id, action }), false, errorBox);
        if (res?.ok && res.id) terminalPanel.attach(res);
      }));
      return row;
    }), errorBox);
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
    // Redrawing would wipe a key that is being entered.
    if (!force && [...list.querySelectorAll('input')].some(input => input.value)) return;
    draw(list, rows, () => load(list, errorBox, true));
  }

  return { render, setup };
})();
