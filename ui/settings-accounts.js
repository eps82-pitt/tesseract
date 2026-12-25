'use strict';
const accountsSection = (() => {
  const SERVICE_ORDER = ['claude', 'codex', 'gemini', 'copilot', 'grok', 'perplexity', 'kimi', 'opencode', 'free', 'github'];
  const STATE_LABELS = {
    connected: 'Connected',
    'signed-out': 'Signed out',
    unknown: 'Unknown'
  };
  let lastRows = null, loading = false, requestSeq = 0, freeModelsOpen = false;
  const openManage = new Set();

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
    if (logos.includes(agent)) return mark(agent);
    return icon(agent === 'github' ? 'branch' : 'key');
  }

  function makeButton(label, cls, onClick) {
    const b = create('button', 'settings-btn' + (cls ? ' ' + cls : ''), label);
    b.type = 'button';
    b.onclick = onClick;
    return b;
  }

  const COSTS = { free: 'Free', trial: 'Free trial', paid: 'Paid' };
  const costBadge = (cost, label = COSTS[cost] || 'Paid') => create('span', 'state-pill' + (cost === 'free' ? ' connected' : ''), label);

  // Cost, what it is, its sign-up page and the steps. In the order agents are always listed.
  const AGENTS = {
    claude: { cost: 'paid', label: 'Paid plan', url: 'https://claude.com/pricing', text: 'Anthropic’s agent. Needs a paid Claude plan or API billing.' },
    codex: { cost: 'included', label: 'Included with a ChatGPT account', url: 'https://chatgpt.com/pricing', text: 'OpenAI’s agent. It uses the limits of your ChatGPT plan.' },
    gemini: { cost: 'free', label: 'Free plan', url: 'https://antigravity.google/pricing', text: 'Google’s agent. Free with a Google account, with lower limits.' },
    copilot: { cost: 'free', label: 'Free plan', url: 'https://github.com/features/copilot/plans', text: 'GitHub’s agent. The free plan has a small monthly allowance.' },
    grok: { cost: 'paid', label: 'Paid', url: 'https://grok.com', text: 'xAI’s agent. Needs a paid plan.' },
    perplexity: { cost: 'paid', label: 'Paid', url: 'https://docs.perplexity.ai', text: 'Answers with web search. Needs an API key, paid per use. Runs in OpenCode.',
      steps: ['Create an account and add credit.', 'Create an API key.', 'Paste the key below and press Save.'] },
    kimi: { cost: 'paid', label: 'Paid', url: 'https://www.kimi.com', text: 'Moonshot’s agent. Needs a paid plan.' },
    opencode: { cost: 'free', label: 'Free models included', url: 'https://opencode.ai/docs', text: 'An open-source agent. Its free models are listed under Free models. It also takes keys from many services.',
      steps: ['Press Install.', 'To use more models, press Add provider and pick a service.'] }
  };
  const SIGN_IN_STEPS = ['Create an account if you have none.', 'Press Install, if it is shown.', 'Press Sign in and finish in the window that opens.'];

  function webLink(url, label, cls = '') {
    const link = external(url, label);
    link.className = 'settings-btn' + (cls ? ' ' + cls : '');
    return link;
  }

  function stepList() {
    const steps = create('div', 'setup-steps');
    steps.add = (text, ...controls) => {
      const el = create('div', 'setup-step');
      el.append(create('span', 'step-num', String(steps.children.length + 1)), create('span', '', text), ...controls);
      steps.append(el);
      return el;
    };
    return steps;
  }

  function installOpenCode(errorBox, done) {
    return makeButton('Install OpenCode', 'primary', async () => {
      const res = await attempt(() => bridge.freeModels({ action: 'install' }), false, errorBox);
      if (res?.ok && res.id) terminalPanel.attach(res, done);
    });
  }

  function cardHead(name, ...badges) {
    const line = create('div', 'account-name-line');
    line.append(create('h3', '', name), ...badges);
    return line;
  }

  function keyCard(provider, installed, reload) {
    const card = create('div', 'add-card');
    const errorBox = create('p', 'error');
    errorBox.setAttribute('role', 'alert');
    const done = create('p', 'account-meta');
    done.setAttribute('role', 'status');
    const steps = stepList();
    let installStep;
    if (!installed) installStep = steps.add('Install OpenCode, which runs these models.', installOpenCode(errorBox, reload));
    for (const text of provider.steps) steps.add(text);

    const links = create('div', 'account-actions');
    links.append(webLink(provider.signup, 'Create account'), webLink(provider.keyPage, 'Get key'));

    const form = create('form', 'setup-key'), input = create('input', 'key-input');
    input.type = 'password';
    input.autocomplete = 'off';
    input.placeholder = provider.hint;
    input.setAttribute('aria-label', provider.name + ' API key');
    const connect = makeButton('Connect', 'primary');
    connect.type = 'submit';
    form.append(input, connect);
    form.onsubmit = async e => {
      e.preventDefault();
      write(done, '');
      const key = input.value.trim();
      if (!key) { write(errorBox, 'Paste the key first.'); input.focus(); return; }
      connect.disabled = true;
      write(done, 'Checking the key…');
      const res = await attempt(() => bridge.freeModels({ action: 'save', provider: provider.id, key }), false, errorBox);
      connect.disabled = false;
      write(done, '');
      if (!res?.ok) return input.focus();
      input.value = '';
      const models = res.providers?.find(p => p.id === provider.id)?.models.map(m => m.name) || [];
      form.hidden = links.hidden = true;
      steps.replaceChildren(...(installStep ? [installStep] : []));
      write(done, [provider.name + ' is connected.', models.length && 'Now available: ' + models.join(', ') + '.', res.note]
        .filter(Boolean).join(' '));
      settingsView.flashSaved();
      reload();
    };

    card.append(cardHead(provider.name, costBadge(provider.cost), create('span', 'account-meta', provider.card ? 'Card needed' : 'No card needed')),
      create('p', 'account-meta', provider.limits), steps, links, form,
      create('p', 'account-meta', provider.privacy), errorBox, done);
    return {
      el: card,
      update(rows) {
        if (installStep && rows.find(r => r.agent === 'free')?.installed) {
          installStep.lastChild.replaceWith(create('strong', '', 'Installed'));
          installStep = null;
        }
      }
    };
  }

  function agentCard(id, reload) {
    const info = AGENTS[id];
    const card = create('div', 'add-card');
    const steps = stepList();
    for (const text of info.steps || SIGN_IN_STEPS) steps.add(text);
    const links = create('div', 'account-actions');
    links.append(webLink(info.url, 'Create account'));
    const host = create('div'), done = create('p', 'account-meta');
    done.setAttribute('role', 'status');
    let shown;
    const about = create('div', 'account-name-line');
    about.append(costBadge(info.cost, info.label), create('span', 'account-meta', info.text));
    card.append(about, steps, links, host, done);
    return {
      el: card,
      update(rows) {
        const row = rows.find(r => r.agent === id);
        const key = JSON.stringify(row);
        if (!row || key === shown || [...host.querySelectorAll('input')].some(input => input.value && row.state !== 'connected')) return;
        shown = key;
        const connected = !eligible(row);
        steps.hidden = links.hidden = connected;
        write(done, connected ? row.name + ' is connected.' : '');
        host.replaceChildren(...(connected ? [] : [renderServiceRow(row, reload, true)]));
      }
    };
  }

  // OpenCode's own free models are under Free models, so without a provider of the user it is not in use.
  const noProvider = row => row.agent === 'opencode' && !data.agents.find(a => a.id === 'opencode')?.options?.length;
  const eligible = row => row.installed === false || row.state !== 'connected' || noProvider(row);

  // One dropdown for everything that can still be added. It stays put while the rows below reload.
  function adder(reload) {
    const wrap = create('div', 'add-service');
    const line = create('div', 'settings-row');
    const label = create('label', 'row-label', 'Add a service');
    const text = create('div', 'settings-row-text');
    const ctrl = create('div', 'settings-row-ctrl');
    const select = create('select', 'settings-select');
    select.id = label.htmlFor = 'add-service';
    text.append(label);
    ctrl.append(select);
    line.append(text, ctrl);
    const host = create('div');
    wrap.append(line, host);
    let rows = [], card;
    const show = () => {
      const [kind, id] = select.value.split(':');
      const free = rows.find(r => r.agent === 'free');
      card = kind === 'key' ? keyCard(free.providers.find(p => p.id === id), free.installed, reload)
        : kind === 'agent' ? agentCard(id, reload) : null;
      host.replaceChildren(...(card ? [card.el] : []));
      card?.update(rows);
    };
    select.onchange = show;
    wrap.update = next => {
      rows = next;
      const value = select.value;
      const group = (name, options) => {
        if (!options.length) return [];
        const el = create('optgroup');
        el.label = name;
        el.append(...options.map(([value, label]) => {
          const option = create('option', '', label);
          option.value = value;
          return option;
        }));
        return [el];
      };
      const none = create('option', '', 'Choose a service');
      none.value = '';
      const providers = rows.find(r => r.agent === 'free')?.providers || [];
      select.replaceChildren(none,
        ...group('Models with an API key', providers.filter(p => !p.keySaved).map(p => ['key:' + p.id, p.name + ' — ' + (COSTS[p.cost] || 'Paid')])),
        ...group('Agents you sign in to', Object.entries(AGENTS)
          .filter(([id]) => rows.some(r => r.agent === id && eligible(r)))
          .map(([id, info]) => ['agent:' + id, rows.find(r => r.agent === id).name + ' — ' + info.label])));
      // A connected service leaves the list; its card stays to say so.
      select.value = [...select.options].some(o => o.value === value) ? value : '';
      card?.update(rows);
    };
    return wrap;
  }

  function renderFreeModels(row, errorBox, reload) {
    const connected = (row.providers || []).filter(p => p.keySaved);
    if (!connected.length) return null;
    const totalModels = connected.reduce((sum, p) => sum + (p.models?.length || 0), 0);
    const wrap = create('div', 'account-card');
    wrap.dataset.agent = 'free';
    const cardSearch = ['free models', 'test', 'remove', 'key'];
    if (!row.installed) cardSearch.push('opencode', 'install');

    const details = create('details', 'settings-more');
    details.open = freeModelsOpen;
    const summary = create('summary');
    summary.onclick = () => { freeModelsOpen = !details.open; }; // not ontoggle: search opens it too
    summary.append('Free models', create('small', '',
      (connected.length === 1 ? '1 service' : connected.length + ' services') + ' · ' +
      (totalModels === 1 ? '1 model' : totalModels + ' models')));
    details.append(summary);

    for (const provider of connected) {
      const modelNames = (provider.models || []).map(m => m.name);
      const count = modelNames.length;
      const line = create('div', 'free-service');
      line.dataset.search = ['free models', provider.name, ...modelNames, 'test', 'remove', 'key'].join(' ').toLowerCase();
      cardSearch.push(provider.name, ...modelNames);
      const id = create('div', 'account-id');
      const countEl = create('span', 'account-meta', count === 1 ? '1 model' : count + ' models');
      if (modelNames.length) countEl.title = modelNames.join(', ');
      const result = create('span', 'account-meta');
      result.setAttribute('role', 'status');
      id.append(create('strong', '', provider.name), countEl, result);
      const actions = create('div', 'account-actions');
      const test = makeButton('Test', '', async () => {
        write(result, 'Testing…');
        const res = await attempt(() => bridge.freeModels({ action: 'test', provider: provider.id }), false, errorBox);
        write(result, res?.ok ? res.note || 'Connection works.' : '');
      });
      const remove = makeButton('Remove', 'danger', async () => {
        if (!await decide('Remove ' + provider.name + '?', 'Its key is deleted from this computer.', 'Remove')) return;
        const res = await attempt(() => bridge.freeModels({ action: 'remove', provider: provider.id }), false, errorBox);
        if (res?.ok) { settingsView.flashSaved(); reload(); }
      });
      test.setAttribute('aria-label', 'Test ' + provider.name);
      remove.setAttribute('aria-label', 'Remove ' + provider.name);
      if (!provider.noKey) actions.append(test, remove);
      line.append(id, actions);
      details.append(line);
    }
    wrap.dataset.search = cardSearch.join(' ').toLowerCase();
    wrap.append(details);
    if (!row.installed) {
      const install = create('div', 'profile-row');
      install.append(create('small', '', 'OpenCode is needed to run these models.'), installOpenCode(errorBox, reload));
      wrap.append(install);
    }
    wrap.append(errorBox);
    return wrap;
  }

  // What each one needs, for somebody who has not used it here before.
  const NEEDS = {
    claude: 'Claude account', codex: 'ChatGPT account', gemini: 'Google account', copilot: 'GitHub account',
    grok: 'Grok account', perplexity: 'API key, paid per use. Runs in OpenCode.', kimi: 'Kimi account',
    opencode: 'DeepSeek, Qwen, Mistral, OpenRouter and many more'
  };

  function keyForm(errorBox, saved) {
    const form = create('form', 'setup-key'), input = create('input', 'key-input'), link = create('a', '', 'Get a key');
    link.href = 'https://console.perplexity.ai/project/keys';
    link.target = '_blank';
    input.type = 'password';
    input.autocomplete = 'off';
    input.placeholder = 'Perplexity API key';
    input.setAttribute('aria-label', 'Perplexity API key');
    const submit = makeButton('Save', 'primary');
    submit.type = 'submit';
    form.onsubmit = async e => {
      e.preventDefault();
      write(errorBox, '');
      const res = await attempt(() => bridge.accountAction({ agent: 'perplexity', action: 'saveKey', key: input.value }), false, errorBox);
      if (res?.ok) saved();
      else input.focus();
    };
    form.append(input, submit, link);
    return form;
  }

  function isListed(row) {
    if (row.agent === 'free') return (row.providers || []).some(p => p.keySaved);
    if (row.agent === 'github') return true;
    if (row.installed === false || noProvider(row)) return false;
    if (row.state === 'connected' || row.state === 'unknown') return true;
    const enabled = data.settings?.enabledAgents;
    return row.state === 'signed-out' && Array.isArray(enabled) && enabled.includes(row.agent);
  }

  function manageButton(row, panel) {
    const show = () => {
      panel.hidden = !openManage.has(row.agent);
      button.setAttribute('aria-expanded', String(!panel.hidden));
    };
    const button = makeButton('Manage', '', () => {
      if (!openManage.delete(row.agent)) openManage.add(row.agent);
      show();
    });
    button.setAttribute('aria-label', 'Manage ' + row.name);
    show();
    return button;
  }

  function renderServiceRow(row, reload, inAdder = false) {
    const errorBox = create('p', 'error');
    errorBox.setAttribute('role', 'alert');

    if (row.agent === 'free') return renderFreeModels(row, errorBox, reload);

    const cardEl = create('div', 'account-card');
    cardEl.dataset.agent = row.agent;
    const searchTerms = [row.name, row.agent, row.account, row.plan];
    if (Array.isArray(row.profiles)) searchTerms.push(...row.profiles.map(p => p.name));
    if (Array.isArray(row.accounts)) searchTerms.push(...row.accounts);

    const top = create('div', 'account-top');
    top.append(serviceLogo(row.agent));

    const info = create('div', 'account-id');
    const nameLine = create('div', 'account-name-line');
    nameLine.append(create('strong', '', row.name));
    if (row.installed === false) {
      nameLine.append(create('span', 'state-pill', 'Not installed'));
    } else if (row.state !== 'connected') {
      nameLine.append(create('span', 'state-pill ' + (row.state || 'unknown'), STATE_LABELS[row.state] || 'Unknown'));
    }
    info.append(nameLine);

    const metaParts = [];
    if (row.installed === false) metaParts.push(NEEDS[row.agent]);
    else {
      if (row.account) metaParts.push(row.account);
      if (row.plan) metaParts.push(row.plan);
      if (!metaParts.length && row.state === 'signed-out') metaParts.push('Not signed in');
      if (row.agent === 'copilot' && row.state === 'unknown') {
        metaParts.push('Shows as connected after a successful credits check or job');
      }
    }
    if (metaParts.length) info.append(create('span', 'account-meta', metaParts.join(' · ')));
    top.append(info);

    const topActions = create('div', 'account-actions');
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
      searchTerms.push('install', NEEDS[row.agent]);
      if (row.agent !== 'github') topActions.append(makeButton('Install', '', () => runAccount({ agent: row.agent, action: 'install' })));
      top.append(topActions);
      cardEl.dataset.search = searchTerms.filter(Boolean).join(' ').toLowerCase();
      cardEl.append(top, errorBox);
      return cardEl;
    }

    if (row.agent === 'perplexity') {
      searchTerms.push('key');
      if (row.state === 'connected') {
        searchTerms.push('remove');
        const manageActions = create('div', 'account-actions');
        manageActions.append(makeButton('Remove key', 'danger', () => runAccount({ agent: 'perplexity', action: 'removeKey' })));
        const panel = create('div', 'account-manage');
        panel.append(manageActions);
        if (!inAdder) {
          topActions.append(manageButton(row, panel));
          top.append(topActions);
        }
        cardEl.append(top, panel, errorBox);
      } else {
        searchTerms.push('sign in');
        cardEl.append(top, keyForm(errorBox, () => { settingsView.flashSaved(); reload(); }), errorBox);
      }
      cardEl.dataset.search = searchTerms.filter(Boolean).join(' ').toLowerCase();
      return cardEl;
    }

    const signedOut = row.state === 'signed-out';
    const managePanel = create('div', 'account-manage');
    const manageActions = create('div', 'account-actions');

    const signInLabel = row.agent === 'opencode' ? 'Add provider' : row.state === 'connected' ? 'Sign in again' : 'Sign in';
    const signIn = makeButton(signInLabel, row.state === 'connected' ? '' : 'primary',
      () => runAccount({ agent: row.agent, action: 'signin', profile: row.active || 'default' }));
    searchTerms.push('sign in');
    if (inAdder || signedOut) topActions.append(signIn);
    else manageActions.append(signIn);

    const supportsProfiles = ['claude', 'codex', 'copilot'].includes(row.agent);
    if (supportsProfiles) {
      searchTerms.push('switch', 'add account');
      manageActions.append(makeButton('Add another account', '', async () => {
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
    if (!['copilot', 'kimi'].includes(row.agent) && row.state === 'connected') {
      searchTerms.push('sign out');
      manageActions.append(makeButton('Sign out', '', async () => {
        if (!await decide('Sign out of ' + row.name + '?',
          'Opens the terminal to run ' + row.name + '’s own sign-out command.', 'Sign out')) return;
        runAccount({ agent: row.agent, action: 'signout', profile: row.active || 'default' });
      }));
    }

    let profileRow = null;
    // With one account there is nothing to choose.
    if (supportsProfiles && row.profiles?.length > 1) {
      profileRow = create('div', 'profile-row');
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
      profileRow.append(label, sel);

      const currentProfile = row.profiles.find(p => p.id === (row.active || 'default'));
      if (currentProfile && currentProfile.id !== 'default') {
        searchTerms.push('rename', 'remove');
        manageActions.append(makeButton('Rename', '', async () => {
          const name = await promptText({
            title: 'Rename account', label: 'Name', initial: currentProfile.name, okLabel: 'Rename'
          });
          if (!name) return;
          const res = await attempt(() => bridge.accountAction({
            agent: row.agent, action: 'rename', profile: currentProfile.id, name
          }), false, errorBox);
          if (res?.ok) { settingsView.flashSaved(); reload(); }
        }));

        manageActions.append(makeButton('Remove', 'danger', async () => {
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
    }

    let githubRow = null;
    if (row.agent === 'github' && Array.isArray(row.accounts) && row.accounts.length > 1) {
      searchTerms.push('switch');
      githubRow = create('div', 'profile-row');
      githubRow.append(create('small', '', 'Switch GitHub account'));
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
      githubRow.append(sel, switchBtn);
    }

    if (manageActions.children.length) managePanel.append(manageActions);
    if (githubRow) managePanel.append(githubRow);

    if (!inAdder && managePanel.children.length) {
      topActions.append(manageButton(row, managePanel));
    }

    top.append(topActions);
    cardEl.append(top);
    if (profileRow) cardEl.append(profileRow);
    if (managePanel.children.length) cardEl.append(managePanel);
    cardEl.append(errorBox);
    cardEl.dataset.search = searchTerms.filter(Boolean).join(' ').toLowerCase();
    return cardEl;
  }

  // The start page lists what is still missing until one agent works.
  function setup(host, all) {
    const agents = data.agents.filter(a => a.id !== 'free' && (all || a.enabled !== false));
    const key = JSON.stringify(agents.map(a => [a.id, a.available, a.signedOut, a.connected, !!a.models.length]));
    if (host.dataset.key === key) return;
    host.dataset.key = key;
    const errorBox = create('p', 'error');
    errorBox.setAttribute('role', 'alert');
    host.replaceChildren(...agents.map(agent => {
      const row = create('div', 'account-top');
      const info = create('div', 'account-id');
      const ready = agent.available && agent.connected && agent.models.length;
      info.append(create('strong', '', agent.name));
      if (!ready) info.append(create('span', 'account-meta', NEEDS[agent.id]));
      row.append(serviceLogo(agent.id), info);
      const action = !agent.available ? 'install' : ready ? '' : 'signin';
      if (!action) row.append(create('span', 'state-pill connected', 'Ready'));
      else if (action === 'signin' && agent.id === 'perplexity' && agent.signedOut) row.append(keyForm(errorBox, refresh));
      else if (action === 'signin' && agent.id === 'perplexity') row.append(create('span', 'state-pill', 'Checking'));
      else row.append(makeButton(action === 'install' ? 'Install' : agent.id === 'opencode' ? 'Add provider' : 'Sign in', '', async () => {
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
    const refreshBtn = makeButton('Refresh', '', () => load(list, errorBox, true));
    const headActions = create('div', 'account-actions');
    headActions.append(makeButton('Setup guide', '', () => welcomeView.open()), refreshBtn);
    head.append(headActions);
    section.append(head);

    section.append(create('p', 'muted',
      'Sign-in runs in the terminal. Tesseract doesn’t store login tokens.'));

    const errorBox = create('p', 'error');
    errorBox.setAttribute('role', 'alert');
    const list = create('div', 'settings-group');
    const add = adder(() => load(list, errorBox, true));
    list.adder = add;
    section.append(add, list, errorBox);
    container.append(section);

    if (lastRows) draw(list, lastRows, () => load(list, errorBox, true));
    load(list, errorBox, false);
  }

  function draw(list, rows, reload) {
    list.adder.update(rows);
    list.replaceChildren();
    const visible = rows
      .filter(isListed)
      .sort((a, b) => SERVICE_ORDER.indexOf(a.agent) - SERVICE_ORDER.indexOf(b.agent));
    if (!visible.length) {
      const empty = create('div', 'settings-row');
      empty.append(create('small', '', 'No account services reported.'));
      list.append(empty);
      return;
    }
    for (const row of visible) {
      const el = renderServiceRow(row, reload);
      if (el) list.append(el);
    }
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
    // A key may be new or gone, so the usage card asks again.
    if (force) freeAsked = 0;
    // Redrawing would wipe a key that is being entered.
    if (!force && [...list.querySelectorAll('input'), ...list.adder.querySelectorAll('input')].some(input => input.value)) return;
    draw(list, rows, () => load(list, errorBox, true));
    settingsView.filterPanel();
  }

  return { render, setup };
})();
