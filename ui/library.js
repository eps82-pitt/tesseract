'use strict';
const libraryView = (() => {
  const NAMES = {claude:'Claude',codex:'Codex',gemini:'Gemini',copilot:'Copilot'};
  let skills = null, plugins = null, connections = null, problem = '', loaded = 0, loading = false;
  const AGENT_SKILLS = ['addyosmani/agent-skills','702dac3bb2282d8c88c003acb15070e21331cd08'];
  // Checked at these versions. The switch adds exactly this version; "Check for updates" looks for a newer one.
  const MORE_SKILLS = [
    ['systematic-debugging','Find the cause of a bug before fixing it','obra/superpowers','522986dabe61efd8bee711a6ffe30df679cf6195','skills/systematic-debugging'],
    ['code-review-and-quality','Review a change before it is merged',...AGENT_SKILLS,'skills/code-review-and-quality'],
    ['tdd','Write the test first, then the code','mattpocock/skills','558baad362af1352fb24c7998d758ba15ed8d581','skills/engineering/tdd'],
    ['frontend-design','Pages and apps that do not look generic','anthropics/skills','719bc4d770751e89b8937629f83a2f87bcdef070','skills/frontend-design'],
    ['documentation-and-adrs','Write docs and record decisions',...AGENT_SKILLS,'skills/documentation-and-adrs'],
    ['api-and-interface-design','Design APIs that are easy to use and change',...AGENT_SKILLS,'skills/api-and-interface-design'],
    ['react-best-practices','Faster React and Next.js code, by Vercel','vercel-labs/agent-skills','18e8440f8e9eebe072fe1617bf19af957e942a97','skills/react-best-practices']
  ].map(([name,help,repo,commit,path]) => ({name,help,commit,source:'https://github.com/' + repo + '/tree/main/' + path,link:'https://github.com/' + repo + '/tree/' + commit + '/' + path}));
  const MORE_PLUGINS = [
    ['context7','Current docs for libraries','upstash/context7','context7-marketplace','It sends what it looks up to the Context7 web service.'],
    ['chrome-devtools-mcp','Test and debug pages in Chrome','ChromeDevTools/chrome-devtools-mcp','chrome-devtools-plugins','It needs Node.js and Chrome, and sends usage statistics to Google.'],
    ['security-guidance','Warns about unsafe code','anthropics/claude-plugins-official','claude-plugins-official','It needs Python, and its reviews use some of your Claude limit.'],
    ['ponytail','Less code for the same result','DietrichGebert/ponytail','ponytail','']
  ].map(([name,help,repo,market,note]) => ({name,help,note,id:name + '@' + market,source:name + '@' + repo,link:'https://github.com/' + repo}));
  let panel = null, parts = null, found = null, editing = null, source = '', pluginSource = '';

  function take(answer) {
    if (answer.skills) skills = answer.skills;
    if (answer.connections) connections = answer.connections;
    if (Array.isArray(answer.plugins)) plugins = answer.plugins;
    else if (answer.plugins) plugins = plugins.map(p => p.agent === answer.plugins.agent ? answer.plugins : p);
  }
  async function load() {
    if (loading) return;
    loading = true;
    const error = create('p');
    // The agents take a moment to list their plugins, so the skills come first.
    const quick = await attempt(() => bridge.skillAction({action:'list'}),false,error);
    if (quick?.ok) { take(quick); draw(); }
    const all = await attempt(() => bridge.library(),false,error);
    if (all?.ok) take(all);
    loading = false;
    loaded = Date.now();
    problem = error.textContent;
    draw();
  }
  async function act(method,input,errorBox,button) {
    if (button) button.disabled = true;
    const answer = await attempt(() => bridge[method](input),false,errorBox);
    if (button) button.disabled = false;
    if (!answer?.ok) return null;
    take(answer);
    return answer;
  }
  /** For changes that show in the lists. */
  async function change(method,input,errorBox,control) {
    const answer = await act(method,input,errorBox,control);
    if (answer) {
      settingsView.flashSaved();
      draw();
    }
    return answer;
  }
  const button = (label,run,cls = '') => parts.makeButton(label,cls,e => run(e.currentTarget));
  function field(label,placeholder,value = '',type = 'text') {
    const el = create(type === 'textarea' ? 'textarea' : 'input');
    if (type !== 'textarea') el.type = type;
    Object.assign(el,{placeholder,value,autocomplete:'off',spellcheck:false});
    el.setAttribute('aria-label',label);
    return el;
  }
  function alertLine() {
    const el = create('p','error');
    el.setAttribute('role','alert');
    return el;
  }
  /** On or off for one line. Shows the old state again when it did not work. */
  function onOff(el,name,on,run,text = '') {
    const {label,input} = parts.makeCheckbox(on,text,async (_,box) => { if (!await run(box)) box.checked = on; },{ariaLabel:name});
    input.setAttribute('role','switch');
    el.append(label);
  }
  /** Something from GitHub that is not here yet. Its switch adds it. */
  function offer({name,help,link},add) {
    const row = parts.makeRow(name,help,null), said = create('small','account-meta'), about = external(link,'GitHub');
    said.setAttribute('role','status');
    about.setAttribute('aria-label',name + ' on GitHub');
    row.ctrlWrap.append(said,about);
    onOff(row.ctrlWrap,name,false,async box => {
      write(row.errorBox,'');
      box.disabled = true;
      const done = await add(row.errorBox,() => write(said,'Adding…'));
      box.disabled = false;
      write(said,'');
      if (done) { settingsView.flashSaved(); draw(); }
      return done;
    });
    return row;
  }
  function addLine(group,label,help,input,name,run) {
    const row = parts.makeRow(label,help,null), form = create('form','settings-row-ctrl'), go = create('button','settings-btn',name);
    form.append(input,go);
    form.onsubmit = e => { e.preventDefault(); run(go,row.errorBox); };
    row.ctrlWrap.append(form);
    group.append(row);
    return row;
  }

  // Skills
  async function look(input,errorBox,control) {
    const answer = await act('skillAction',{action:'preview',...input},errorBox,control);
    if (!answer) return;
    found = {...input,commit:answer.commit,items:answer.items};
    draw();
    panel?.querySelector('.library-found')?.scrollIntoView({block:'nearest'});
  }
  function foundCard() {
    const card = create('div','add-card library-found'), error = alertLine();
    for (const item of found.items) {
      const line = create('div','library-item'), files = create('details','settings-more quiet');
      const same = !item.changed.length;
      files.append(create('summary','',item.files.length === 1 ? '1 file' : item.files.length + ' files'),
        create('p','account-meta',item.files.join(', ')),create('pre','library-text',item.text));
      line.append(create('strong','',item.name));
      if (!same) line.append(button(item.replace ? 'Update' : 'Add',async b => {
        const {source,commit} = found;
        const answer = await act('skillAction',{action:'install',source,commit,name:item.name,hash:item.hash,prior:item.prior},error,b);
        if (!answer) return;
        found.items = found.items.filter(i => i !== item);
        if (!found.items.length) found = null;
        settingsView.flashSaved();
        draw();
      },'primary'));
      line.append(create('small','account-meta',same ? 'Up to date' : item.replace ? 'Changed: ' + item.changed.join(', ') + '. The old version is kept.' : ''),files);
      card.append(line);
    }
    card.append(error,button('Close',() => { found = null; draw(); }));
    return card;
  }
  function skillRow(skill) {
    const {name,own,copies = []} = skill, shared = copies[0]?.agent === 'Shared', several = copies.length > 1;
    const help = skill.synced ? 'From claude.ai' : skill.conflict ? 'There are different versions. Choose which one to keep. The others are kept aside.'
      : several ? 'There are ' + copies.length + ' copies' : own ? '' : !shared ? 'Only ' + copies[0].agent : skill.needsShare ? 'Only Codex, Copilot and OpenCode' : '';
    const row = parts.makeRow(name,help,null);
    const run = (action,control,keep) => change('skillAction',{action,name,keep},row.errorBox,control);
    const finish = () => { onOff(row.ctrlWrap,name,skill.on,box => run(skill.on ? 'off' : 'on',box)); return row; };
    if (skill.synced) return finish();
    if (skill.source && skill.on && !several) row.ctrlWrap.append(button('Check for updates',b => look({source:skill.source.source,name},row.errorBox,b)));
    if (skill.conflict) for (const copy of copies)
      row.ctrlWrap.append(button('Keep ' + ({Shared:'the shared one',Off:'the one that is off'}[copy.agent] || copy.agent),b => run('share',b,copy.folder)));
    else if (several) row.ctrlWrap.append(button('Join',b => run('share',b,copies[0].folder)));
    else if (skill.on && (!shared || skill.needsShare)) row.ctrlWrap.append(button(own ? 'Use outside Tesseract too' : 'Share with all agents',b => run('share',b)));
    return finish();
  }
  const moreSkills = () => MORE_SKILLS.filter(({name}) => !skills.some(s => s.name.toLowerCase() === name)).map(skill => offer(skill,async (error,busy) => {
    const {name,source,commit} = skill;
    busy();
    const seen = await act('skillAction',{action:'preview',source,commit,name},error), item = seen?.items[0];
    return item && act('skillAction',{action:'install',source,commit,name,hash:item.hash,prior:item.prior},error);
  }));

  // Plugins
  /** Which managers can add this, as in plugins.rs. */
  function accepts(agent,source) {
    const word = '[\\w][\\w.-]*', is = pattern => new RegExp('^' + pattern + '$').test(source);
    if (is(word + '@' + word)) return true;
    if (is(word + '@(https://github\\.com/)?' + word + '/' + word)) return agent === 'claude';
    if (is('https://github\\.com/' + word + '/' + word)) return agent === 'gemini' || agent === 'copilot';
    if (is(word + '/' + word)) return agent === 'copilot';
    return is(word) && (agent === 'claude' || agent === 'copilot');
  }
  function addPlugin(group) {
    const input = field('Plugin to add','name@marketplace or link',pluginSource), targets = create('div','settings-row-ctrl'), said = create('p','account-meta');
    said.setAttribute('role','status');
    const row = addLine(group,'Add a plugin','A plugin can run programs on this computer. Add only what you trust.',input,'Add',async (go,error) => {
      const source = input.value.trim(), chosen = [...targets.querySelectorAll(':checked')].map(box => box.value);
      write(error,chosen.length ? '' : targets.childElementCount ? 'Choose an agent.' : 'Enter a plugin that one of your agents can add.');
      write(said,'');
      if (!chosen.length) return;
      go.disabled = true;
      const results = [];
      for (const agent of chosen) {
        write(said,'Adding to ' + NAMES[agent] + '…');
        const problem = create('p'), answer = await act('pluginAction',{action:'add',agent,source},problem);
        results.push(NAMES[agent] + ': ' + (answer ? 'added' : problem.textContent));
      }
      go.disabled = false;
      pluginSource = '';
      draw();
      write(panel?.querySelector('.library-added') || said,results.join(' · '));
    });
    said.classList.add('library-added');
    const offer = () => {
      targets.replaceChildren(...plugins.filter(p => accepts(p.agent,input.value.trim())).map(({agent}) => {
        const {label,input:box} = parts.makeCheckbox(true,NAMES[agent],() => {});
        box.value = agent;
        return label;
      }));
    };
    input.oninput = () => { pluginSource = input.value; offer(); };
    offer();
    row.append(targets,said);
  }
  function pluginRow(name,all) {
    const row = parts.makeRow(name,all.every(p => p.synced) ? 'From claude.ai' : '',null);
    for (const plugin of all) {
      const {agent,id} = plugin, line = create('div','library-agent');
      const run = (action,control) => change('pluginAction',{action,agent,name:id},row.errorBox,control);
      if (plugin.switch) onOff(line,name + ' in ' + NAMES[agent],plugin.on,box => run(plugin.on ? 'disable' : 'enable',box),NAMES[agent]);
      else line.append(create('span','',NAMES[agent] + (plugin.on ? '' : ' (off)')));
      if (!plugin.fixed) {
        const remove = iconButton('trash','Remove ' + name + ' from ' + NAMES[agent]);
        remove.onclick = async () => {
          if (await decide('Remove ' + name + ' from ' + NAMES[agent] + '?','The other agents keep theirs.','Remove')) run('remove',remove);
        };
        line.append(remove);
      }
      row.ctrlWrap.append(line);
    }
    const inside = new Map(all.flatMap(p => p.skills).map(path => [path.split(/[\\/]/).pop(),path]));
    if (inside.size) {
      const box = create('details','settings-more quiet library-inside'), list = create('div','settings-row-ctrl');
      box.append(create('summary','','Share its skills (' + inside.size + ')'),list);
      for (const [skill,path] of inside) {
        const share = button(skill,b => look({source:path},row.errorBox,b));
        share.title = 'Share a copy with all agents';
        list.append(share);
      }
      row.append(box);
    }
    return row;
  }

  const morePlugins = () => {
    const claude = plugins.find(p => p.agent === 'claude')?.items;
    return !claude ? [] : MORE_PLUGINS.filter(({id}) => !claude.some(p => p.id === id)).map(plugin => offer({...plugin,help:plugin.help + ' · Claude'},async (error,busy) => {
      if (!await decide('Add ' + plugin.name + '?',('A plugin can run programs on this computer. ' + plugin.note).trim(),'Add')) return null;
      busy();
      return act('pluginAction',{action:'add',agent:'claude',source:plugin.source},error);
    }));
  };

  // Connections
  function connectionForm() {
    const old = editing.id ? editing : null, card = create('form','add-card library-form'), error = alertLine();
    const kind = parts.makeSelect([{value:'program',label:'Program on this computer'},{value:'web',label:'Web address'}],editing.kind || 'program','Type');
    const name = field('Name','Name',editing.name), command = field('Program','Program, such as npx',editing.command);
    const args = field('Arguments, one per line','Arguments, one per line',(editing.args || []).join('\n'),'textarea');
    const url = field('Address','https://',editing.url), keys = create('div','library-keys');
    function addKey(key = '',saved = false) {
      const line = create('div','library-key'), remove = iconButton('close','Remove this key');
      const value = field('Value',saved ? 'Saved' : 'Value','','password');
      line.append(field('Key name',kind.value === 'web' ? 'Header, such as Authorization' : 'Name, such as API_KEY',key),value,remove);
      line.saved = saved && key;
      remove.onclick = () => line.remove();
      keys.append(line);
      return line;
    }
    for (const key of editing.secrets || []) addKey(key,true);
    const shape = () => {
      command.hidden = args.hidden = kind.value === 'web';
      url.hidden = !command.hidden;
    };
    kind.onchange = () => { shape(); keys.replaceChildren(); };
    shape();
    const more = button('Add a key',() => addKey().firstChild.focus()), save = create('button','settings-btn primary','Save'), actions = create('div','account-actions');
    actions.append(save,button('Cancel',() => { editing = null; draw(); }));
    card.append(create('h3','',old ? 'Edit ' + old.name : 'New connection'),kind,name,command,args,url,keys,more,error,actions);
    card.onsubmit = async e => {
      e.preventDefault();
      const values = {};
      for (const line of keys.children) {
        const [key,value] = line.querySelectorAll('input'), label = key.value.trim();
        if (label || value.value) values[label] = value.value || (line.saved === label ? null : '');
      }
      const input = {action:'save',id:old?.id,name:name.value.trim(),on:old ? old.on : true,kind:kind.value,
        ...(kind.value === 'web' ? {url:url.value.trim(),headers:values} : {command:command.value.trim(),args:args.value.split('\n').map(a => a.trim()).filter(Boolean),env:values})};
      if (!await act('connectionAction',input,error,save)) return;
      editing = null;
      settingsView.flashSaved();
      draw();
    };
    return card;
  }
  function connectionRow(connection) {
    const {id,name} = connection, row = parts.makeRow(name,connection.url || [connection.command,...connection.args].join(' '),null);
    const said = create('small','account-meta');
    said.setAttribute('role','status');
    row.ctrlWrap.append(said,button('Test',async b => {
      write(said,'Testing…');
      const answer = await act('connectionAction',{action:'test',id},row.errorBox,b);
      write(said,answer ? 'It works' : '');
    }),button('Edit',() => { editing = {...connection}; draw(); panel.querySelector('.library-form input')?.focus(); }),button('Remove',async b => {
      if (await decide('Remove ' + name + '?','Its saved keys are deleted too.','Remove')) change('connectionAction',{action:'remove',id},row.errorBox,b);
    }));
    onOff(row.ctrlWrap,name,connection.on,box => change('connectionAction',{action:'switch',id,on:!connection.on},row.errorBox,box));
    return row;
  }

  function draw() {
    if (!panel?.isConnected) return;
    const top = panel.parentElement.scrollTop, focused = panel.contains(document.activeElement) && document.activeElement.getAttribute('aria-label');
    const mine = parts.makeGroup('Skills'), theirs = parts.makeGroup('Plugins'), servers = parts.makeGroup('Connections (MCP)');
    const wait = () => create('p','account-meta library-wait',problem || 'Loading…');
    if (skills) {
      const input = field('Folder or GitHub link','Folder or GitHub link',source);
      input.oninput = () => { source = input.value; };
      addLine(mine,'Add skills','',input,'Find',(go,error) => {
        if (source.trim()) look({source:source.trim()},error,go);
        else write(error,'Enter a folder or a GitHub link.');
      });
      if (found) mine.append(foundCard());
      mine.append(...skills.map(skillRow),...moreSkills());
    } else mine.append(wait());
    if (plugins) {
      addPlugin(theirs);
      const names = new Map();
      for (const {agent,items,error} of plugins) {
        if (error) {
          const row = parts.makeRow(NAMES[agent],'',null);
          write(row.errorBox,error);
          theirs.append(row);
        }
        for (const plugin of items || []) names.set(plugin.name,[...(names.get(plugin.name) || []),{...plugin,agent}]);
      }
      theirs.append(...[...names].map(([name,all]) => pluginRow(name,all)),...morePlugins());
    } else theirs.append(wait());
    if (connections) {
      if (!editing) servers.firstChild.append(button('Add',() => { editing = {}; draw(); panel.querySelector('.library-form select')?.focus(); }));
      servers.append(create('p','account-meta library-wait','Every new task that can change files gets these. Agents still ask before they use one, as their permissions say.'));
      // One form for as long as it is open, so that nothing typed is lost.
      if (editing) servers.append(editing.form ||= connectionForm());
      servers.append(...connections.map(connectionRow));
    } else servers.append(wait());
    panel.replaceChildren(create('h2','','Skills and plugins'),create('p','account-meta','These switches only count in Tesseract.'),mine,theirs,servers);
    settingsView.filterPanel();
    panel.parentElement.scrollTop = top;
    if (focused) panel.querySelector('[aria-label="' + CSS.escape(focused) + '"]')?.focus({preventScroll:true});
  }
  function render(container,tools) {
    parts = tools;
    panel = create('div','settings-section');
    container.append(panel);
    draw();
    // Searching draws this again with each letter.
    if (Date.now() - loaded > 30000) load();
  }

  // The list of skills behind a slash
  const menu = create('div','attachment-menu suggestions');
  menu.popover = 'manual';
  menu.id = 'skill-suggestions';
  menu.setAttribute('role','listbox');
  menu.setAttribute('aria-label','Skills');
  menu.onmousedown = e => e.preventDefault();
  document.body.append(menu);
  let at = 0, request = 0, asked = 0, owner = null;
  function close() {
    request++;
    if (menu.matches(':popover-open')) menu.hidePopover();
    owner?.removeAttribute('aria-activedescendant');
    owner = null;
  }
  function pick(next) {
    const options = [...menu.children];
    at = (next + options.length) % options.length;
    options.forEach((option,i) => option.setAttribute('aria-selected',i === at));
    options[at].scrollIntoView({block:'nearest'});
    owner.setAttribute('aria-activedescendant',options[at].id);
  }
  async function suggest(box) {
    close();
    const token = request;
    if (!/^\/[\w.-]*$/.test(box.value)) return;
    if (!skills || Date.now() - asked > 30000) {
      const answer = await bridge.skillAction({action:'list'}).catch(() => null);
      if (!answer?.ok) return;
      take(answer);
      asked = Date.now();
    }
    const term = box.value.slice(1).toLowerCase(), matches = skills.filter(s => s.on && s.name.toLowerCase().includes(term));
    if (token !== request || document.activeElement !== box || !matches.length) return;
    menu.replaceChildren(...matches.map(({name},i) => {
      const option = create('div','suggestion','/' + name);
      option.setAttribute('role','option');
      option.id = menu.id + '-' + i;
      option.onclick = () => {
        close();
        box.value = '/' + name + ' ';
        box.dispatchEvent(new Event('input',{bubbles:true}));
        box.focus();
      };
      return option;
    }));
    owner = box;
    menu.showPopover();
    positionMenu(menu,box);
    pick(0);
  }
  for (const box of [$('#prompt'),$('#message')]) {
    box.addEventListener('input',() => suggest(box));
    box.addEventListener('blur',close);
    // First, because Enter would send the message.
    box.addEventListener('keydown',e => {
      if (owner !== box || e.isComposing || e.ctrlKey || !['ArrowDown','ArrowUp','Enter','Tab','Escape'].includes(e.key)) return;
      const option = menu.children[at];
      // The whole name is there already.
      if (e.key === 'Enter' && option.textContent === box.value) return close();
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === 'Escape') close();
      else if (e.key === 'Enter' || e.key === 'Tab') option.click();
      else pick(at + (e.key === 'ArrowUp' ? -1 : 1));
    },true);
  }

  // The demo
  const shared = [{agent:'Shared',folder:'shared'}];
  const sample = {
    ok:true,
    skills:[
      {name:'accessibility',on:false,own:true,copies:[{agent:'Off',folder:'off'}]},
      {name:'commit-messages',on:true,conflict:true,copies:[...shared,{agent:'Claude',folder:'claude'}]},
      {name:'release-notes',on:true,copies:[{agent:'Claude',folder:'claude'}]},
      {name:'review',on:true,copies:shared,source:{source:'https://github.com/example/skills/tree/main/review'}},
      {name:'design-guide',on:true,synced:true}
    ],
    plugins:[
      {agent:'claude',items:[{id:'browser-tools@example',name:'browser-tools',on:true,switch:true,skills:['plugins/browser-tools/skills/check-layout','plugins/browser-tools/skills/screenshots']},
        {id:'team-notes@synced',name:'team-notes',on:true,switch:true,synced:true,fixed:true,skills:[]}]},
      {agent:'codex',items:[{id:'browser-tools@example',name:'browser-tools',on:true,switch:true,skills:[]},{id:'documents@example',name:'documents',on:true,switch:true,skills:[]}]},
      {agent:'gemini',items:[]},
      {agent:'copilot',items:[{id:'browser-tools',name:'browser-tools',on:false,fixed:true,skills:[]}]}
    ],
    connections:[{id:'docs',name:'docs',kind:'web',url:'https://docs.example.org/mcp',on:true,secrets:['Authorization']},
      {id:'database',name:'database',kind:'program',command:'npx',args:['-y','example-database-mcp'],on:false,secrets:['DATABASE_URL']}]
  };
  async function demo(type,input = {}) {
    const {action,name,agent,source:from = '',id} = input, copy = key => ({ok:true,[key]:structuredClone(sample[key])});
    if (type === 'library') return structuredClone(sample);
    if (type === 'skill') {
      const known = sample.skills.find(s => s.name === name);
      if (action === 'preview') {
        const skill = name || from.replace(/[\\/]+$/,'').split(/[\\/]/).pop();
        return {ok:true,commit:'',items:[{name:skill,hash:'1',prior:'',files:['SKILL.md','checklist.md'],changed:known ? ['checklist.md'] : ['SKILL.md','checklist.md'],replace:!!known,
          text:'---\nname: ' + skill + '\n---\nCheck spacing, contrast and keyboard use. Work through checklist.md.'}]};
      }
      if (action === 'install' && !known) sample.skills.unshift({name,on:true,own:true,copies:[{agent:'Tesseract',folder:'own'}],source:{source:from}});
      else if (action === 'on' || action === 'off') known.on = action === 'on';
      else if (action === 'share') Object.assign(known,{own:false,conflict:false,copies:shared});
      return copy('skills');
    }
    if (type === 'plugin') {
      const own = sample.plugins.find(p => p.agent === agent), plugin = own.items.find(p => p.id === name);
      if (action === 'add') own.items.push({name:from.split('@')[0].split('/').pop(),id:MORE_PLUGINS.find(p => p.source === from)?.id || from,on:true,switch:agent === 'claude' || agent === 'codex',skills:[]});
      else if (action === 'remove') own.items = own.items.filter(p => p !== plugin);
      else plugin.on = action === 'enable';
      return {ok:true,plugins:structuredClone(own)};
    }
    const old = sample.connections.find(c => c.id === id);
    if (action === 'save') {
      const {env,headers,action:_,...kept} = input, next = {...kept,id:id || name,secrets:Object.keys(env || headers)};
      if (!name) return {ok:false,error:'Use a new name with letters, numbers, - and _.'};
      sample.connections = old ? sample.connections.map(c => c === old ? next : c) : [...sample.connections,next];
    } else if (action === 'remove') sample.connections = sample.connections.filter(c => c !== old);
    else if (action === 'switch') old.on = input.on;
    return copy('connections');
  }
  return {render,demo};
})();
