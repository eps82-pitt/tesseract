(() => {
  const variant = location.hash;
  if (window.mc && !variant.startsWith('#sample')) return;

  const empty = variant.startsWith('#sample-empty');
  const paths = ['WellCast', 'in-this-town', 'Reservation-Bot'].map(name => 'C:\\Users\\Alex\\dev\\' + name);
  const [well, town, bot] = paths;
  const folder = path => ({ path, name: path.split('\\').pop(), isGit: true });
  const projects = empty ? [] : paths.map(folder);
  const levels = ['low','medium','high','xhigh'];
  const models = {
    Claude: ['Fable','Opus','Sonnet','Haiku'].map(name => ({
      id:name.toLowerCase(), name, note:name === 'Sonnet' ? 'claude-sonnet-4-6' : '', efforts:[...levels,'max']
    })),
    Codex: [
      {id:'gpt-5.4',name:'GPT-5.4',note:'Coding and complex reasoning',efforts:levels},
      {id:'gpt-5.3-codex',name:'GPT-5.3-Codex',note:'Long coding tasks',efforts:levels},
      {id:'gpt-5.4-mini',name:'GPT-5.4 mini',note:'Quick edits and smaller tasks',efforts:levels.slice(0,3)}
    ],
    Gemini: [],
    Copilot: [{id:'auto',name:'Auto',note:'The student plan does not include model selection.',efforts:[]}]
  };
  const agents = Object.entries(models).map(([name,models]) => ({
    id: name.toLowerCase(), name, models, available: name !== 'Gemini', note: name === 'Gemini' ? 'Not set up yet' : ''
  }));
  const settings = { projectsFolder:'C:\\Users\\Alex\\dev', modelByProject:{}, claudeMode: 'auto', notify: true, maxRunning: 3,
    theme: variant.includes('-light') ? 'light' : 'dark', textSize: 'normal' };
  const today = { claude: { tokens: 128420, jobs: 4 }, codex: { tokens: 42810, jobs: 3 },
    copilot: { jobs: 2 }, gemini: { jobs: 0 } };
  if (empty) for (const count of Object.values(today)) count.jobs = count.tokens = 0;

  const listeners = new Set();
  function summary(j) {
    return j.status === 'running' ? j : {
      ...j, steps: [], prompt: j.prompt.slice(0,300), result: j.result.slice(0,300),
      need: j.need && {...j.need, text:j.need.text.slice(0,300)}
    };
  }
  const emit = job => listeners.forEach(cb => cb(job ? { type: 'job', job: structuredClone(summary(job)) } : { type: 'state' }));
  const ago = min => new Date(Date.now() - min * 60000).toISOString();
  function limitsFor(id,short,weekly,forecast) {
    return {readAt:ago(2),note:'',windows:[
      {id:id === 'claude' ? 'five_hour' : 'primary',name:'5-hour limit',usedPercent:short,resetsAt:ago(-170),forecast},
      {id:id === 'claude' ? 'seven_day' : 'secondary',name:'Weekly limit',usedPercent:weekly,resetsAt:ago(-5800),
        forecast:forecast.lasts ? forecast : {runsOutAt:ago(-2850)}}
    ]};
  }
  const limits = empty ? {} : {
    claude:limitsFor('claude',21,16,{lasts:true}),
    codex:limitsFor('codex',63,39,{runsOutAt:ago(-75)}),
    copilot:{readAt:ago(8),note:'1 of 200 credits used',windows:[
      {id:'monthly',name:'Monthly credits',usedPercent:0.5,resetsAt:ago(-14400),forecast:null}
    ]},
    gemini:{readAt:null,note:'Not set up yet',windows:[]}
  };
  let serial = 0;
  function step(min, kind, text, detail = '') {
    return { id: String(++serial), at: ago(min), kind, text, detail, ok: kind !== 'error' };
  }
  function job(id, project, agent, title, start, end, result, extra = {}) {
    const model = {claude:'sonnet',codex:'gpt-5.4',copilot:'auto'}[agent];
    return { id, project, agent, model, effort:'', title, prompt: title, result, parentId: null, source: 'app',
      started: ago(start), ended: end == null ? null : ago(end), lastActivity: ago(end ?? 0),
      status: end == null ? 'running' : 'done', need: null, now: '', filesChanged: [],
      canReply: ['codex','claude'].includes(agent) && end != null, usage: {input: 0, output: 0, costUsd: null},
      steps: [step(start, 'read', 'Read the project notes'), step(end ?? 0, 'say', result || 'Started work')], ...extra };
  }
  const files = [
    ['src/explore.js', 18, 4, 'modified', '-renderEmpty();\n+const saved = await loadSearches(user.id);\n+renderSaved(saved);'],
    ['src/searches.js', 32, 0, 'added', '+export async function loadSearches(id) {\n+  return api.get(`/users/${id}/searches`);\n+}'],
    ['tests/searches.test.js', 46, 2, 'modified', '-expect(list).toBeEmpty();\n+expect(list).toHaveLength(1);\n+expect(list[0].title).toBe("Morning");']
  ].map(([path, additions, deletions, status, patch]) => ({path, additions, deletions, status, patch}));
  const lead = job('lead', well, 'claude', 'Add saved searches to Explore', 24, null,
    'You can now **save, rename and delete searches** from Explore. Saved searches sync across devices.\n\nAll **14 tests passed**. Copilot is checking the layout on smaller screens.', {
    now: 'Checking how saved searches sync', filesChanged: files.slice(0,2).map(f => f.path),
    steps: [
      ...['explore.js','search.js','account.js','api.js','watchlist.js','theme.css'].map((path, i) => step(24-i/3, 'read', 'Read ' + path, 'src/' + path)),
      step(21,'say','Decided to save searches with the account','This keeps them in sync, just like watchlists.'),
      step(19,'handoff','Handed the tests to Codex','Cover saving, renaming, deleting and the limit of 20 searches.'),
      step(15,'edit','Edited explore.js',files[0].patch), step(13,'edit','Added searches.js',files[1].patch),
      step(8,'handoff','Asked Copilot to check the layout','Check the saved list at phone and tablet widths.'),
      step(4,'run','Ran the tests','14 passed in 3.1 seconds.'),
      step(0,'say','Checking how saved searches sync','Comparing the list on two devices.')
    ]
  });
  const helper = job('layout', well, 'copilot', 'Check the mobile layout', 8, null, '', {
    parentId: 'lead', source: 'handoff', now: 'Reviewing the list on a phone',
    steps: [step(8,'read','Read explore.css'),step(1,'run','Checked the layout at 390 pixels')]
  });
  const question = 'Should I sign you back in automatically or ask each time?';
  const jobs = empty ? [] : [
    lead,
    job('tests', well,'codex','Write tests for saved searches',19,5,'14 tests passed, including the 20-search limit.',{
      parentId:'lead', source:'handoff', canReply:false, filesChanged:[files[2].path],
      steps:[step(19,'read','Read the search rules'),step(12,'edit','Added tests for saved searches',files[2].patch),step(5,'run','All 14 tests passed','14 passed in 3.1 seconds.')]
    }), helper,
    job('waiting',town,'codex','Check the diner lighting',2,null,'',{
      status:'queued', now:'Waiting for a free slot', steps:[], lastActivity:ago(2)
    }),
    job('login',bot,'claude','Fix the expired login',42,12,'The session ends after **one hour**. I can use the saved sign-in or show a prompt when it expires.',{
      status:'needs-you', need:{kind:'question',text:question},
      steps:[step(41,'read','Read client.py'),step(30,'search','Found the one-hour timeout','SESSION_TTL = 3600'),step(12,'say',question)]
    }),
    job('diner',town,'codex','Build the diner interior',57,32,
      'Added booth seating, counter lights and a tiled floor.\n\n' +
      'The center aisle is wide enough for two characters to pass. I moved the first booth away from the door so it stays out of the opening shot.\n\n' +
      'I walked the route from the entrance to the counter and checked the view from each booth. The neon sign is visible from all six seats.'),
    job('export',bot,'copilot','Export next week’s bookings',78,48,'The booking service timed out. No file was saved.',{
      status:'failed', steps:[step(75,'run','Requested bookings'),step(48,'error','The booking service timed out','No response after three attempts.')]
    }),
    job('forecast',well,'claude','Simplify the weekly forecast',166,130,
      '## Weekly forecast\n\nDaily highs and lows now come first.\n\n| Day | High | Low |\n| --- | --- | --- |\n| Mon | 54° | 43° |\n| Tue | 57° | 46° |\n\nForecast data comes from the [National Weather Service](https://www.weather.gov/).'),
    job('scene',town,'codex','Smooth the opening camera move',235,202,'Set the opening pan to `4 seconds`.\n\n```lua\nlocal duration = 4\n```'),
    job('remind',bot,'claude','Check reminder times',372,355,'All reminders use the restaurant’s local time.')
  ];
  const find = id => jobs.find(j => j.id === id);
  const queue = jobs.filter(j => j.status === 'queued');
  function advance(j, s) {
    j.steps.push(s);
    if (j.steps.length > 500) j.steps.splice(50,j.steps.length-500);
    j.now = s.text;
    j.lastActivity = s.at;
    emit(j);
  }
  const checks = ['Checked long search names', 'Measured the space between buttons', 'Checked the empty list', 'Tested landscape view'];
  let index = 0;
  const timers = new Map();
  if (!empty) timers.set(helper.id,setInterval(() => {
    if (helper.status !== 'running') return;
    const width = [360,390,430,768,820][Math.floor(index / checks.length) % 5];
    advance(helper, step(0,'run',checks[index++ % checks.length], 'Screen width: ' + width + ' pixels'));
  }, 5500));
  addEventListener('pagehide', () => {
    for (const timer of timers.values()) clearTimeout(timer);
    timers.clear();
    listeners.clear();
  }, {once:true});

  function schedule(j) {
    j.status = 'queued';
    j.need = j.ended = null;
    j.canReply = false;
    j.now = 'Waiting for a free slot';
    j.lastActivity = ago(0);
    queue.push(j);
    drain();
    if (j.status === 'queued') emit(j);
    return {ok:true, id:j.id};
  }
  function drain() {
    let slots = settings.maxRunning - jobs.filter(j => j.source === 'app' && j.status === 'running').length;
    while (slots-- > 0 && queue.length) run(queue.shift());
  }
  function run(j) {
    j.status = 'running';
    j.result = '';
    today[j.agent].jobs++;
    advance(j, step(0,'read','Reading project notes'));
    emit();
    timers.set(j.id,setTimeout(() => {
      timers.delete(j.id);
      if (j.status !== 'running') return;
      j.ended = ago(0);
      j.status = 'done';
      j.canReply = j.agent !== 'copilot';
      j.result = 'Sample task complete. No project files were changed.';
      advance(j, step(0,'say',j.result));
      drain();
    }, 9000));
  }

  const preview = variant.match(/-(usage|models|files|search|changes|terminal|attach)\b/)?.[1];
  if (preview && !empty) settings.modelByProject[well] = {agent:'claude',model:'sonnet',effort:'high'};
  const repositories = new Map(), shells = new Map(), copies = new Map();
  const success = {ok:true};
  const fail = error => ({ok:false,error});
  function repo(project) {
    if (repositories.has(project)) return repositories.get(project);
    const content = project === well ? {
      'src/explore.js':[
        "import { loadSearches } from './searches.js';",
        "import { renderSaved, renderEmpty } from './views.js';",
        '',
        'export async function explore(user) {',
        '  const saved = await loadSearches(user.id);',
        '',
        '  if (!saved.length) {',
        '    renderEmpty();',
        '    return;',
        '  }',
        '',
        '  renderSaved(saved);',
        '}',''
      ].join('\n'),
      'src/searches.js':"import { api } from './api.js';\n\nexport async function loadSearches(id) {\n  return api.get('/users/' + id + '/searches');\n}\n",
      'src/views.js':"export function renderSaved(saved) {\n  list.replaceChildren(...saved.map(searchCard));\n}\n\nexport function renderEmpty() {\n  list.textContent = 'No saved searches yet';\n}",
      'src/api.js':"export const api = { get: url => fetch(url).then(r => r.json()) };",
      'src/theme.css':'body {\n  font-family: system-ui, sans-serif;\n}\n',
      'tests/searches.test.js':"test('shows saved searches', async () => {\n  const saved = await loadSearches('alex');\n  expect(saved).toHaveLength(1);\n  expect(saved[0].title).toBe('Morning');\n});",
      'assets/forecast.svg':{kind:'image',url:'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="220" height="140"><circle cx="97" cy="67" r="52" fill="#f2c14e"/><rect x="72" y="72" width="133" height="46" rx="23" fill="#b2afaa"/></svg>')},
      'assets/archive.zip':{kind:'binary'}, 'assets/observations.csv':{kind:'large'},
      'README.md':'# WellCast\n\nFind local forecasts and keep saved searches in sync across devices.\n',
      'package.json':'{\n  "name": "wellcast",\n  "version": "1.0.0"\n}\n'
    } : project === town ? {'src/diner.lua':'local tables = 6\n','README.md':'# In this town\n'} :
      project === bot ? {'client.py':'SESSION_TTL = 3600\n','README.md':'# Reservation Bot\n'} : {};
    const name = project.split('\\').pop();
    const repository = {content, stamps:{}, changes:project === well ? structuredClone(files) : [],
      branch:project === well ? 'saved-searches' : 'main',ahead:project === well ? 2 : 0,
      remote:paths.includes(project) ? 'https://github.com/alex/' + name : '',upstream:true};
    repositories.set(project,repository);
    return repository;
  }
  function terminalEvent(event) { listeners.forEach(cb => cb(event)); }
  function echo(shell,data) {
    shell.buffer = (shell.buffer + data).slice(-200000);
    terminalEvent({type:'term',id:shell.id,data});
  }
  function attached(text,ids) {
    return !ids.length ? text : text + '\n\nAttached files:\n' + ids.map(id => {
      const file = copies.get(id);
      return file.name + ': C:\\Users\\Alex\\AppData\\Tesseract\\attachments\\' + id + '-' + file.name;
    }).join('\n');
  }
  const sample = {
    selected: empty || preview || variant.includes('-home') ? null : lead.id,
    preview,
    async showPreview() {
      if (preview === 'terminal') return terminalPanel.toggle();
      if (preview === 'attach') {
        promptBox.value = 'Update the Explore page to match this design and the notes.';
        promptBox.focus();
        return attachments.composer.upload();
      }
      await switchView(preview === 'changes' ? 'changes' : 'files');
      if (preview === 'changes') {
        $('#commit-message').value = 'Show saved searches on the Explore page';
        $('#commit-message').oninput();
        $('#patches details').open = true;
      } else if (preview === 'search') {
        $('#find').value = 'saved';
        await fileView.searchText();
        await fileView.select('src/explore.js',5);
      } else {
        [...document.querySelectorAll('#tree .entry')].find(b => b.path === 'src/')?.click();
        await fileView.select('src/explore.js');
      }
    },
    left: ago(60),
    async state() { return structuredClone({projects, jobs:jobs.map(summary), agents, settings, usage:{today,limits}}); },
    async job(id) { return structuredClone(find(id) || null); },
    async start({project,agent,model,effort = '',prompt,files = []}) {
      const item = agents.find(a => a.available && a.id === agent)?.models.find(m => m.id === model);
      if (!projects.some(p => p.path === project) || !item || (effort && !item.efforts.includes(effort)) || !prompt.trim()) return {ok:false,error:'Check the project, model, effort and task.'};
      const j = job(String(++serial),project,agent,prompt.split('\n')[0].slice(0,80),0,null,'',{prompt:attached(prompt,files),model,effort,steps:[]});
      jobs.unshift(j);
      return schedule(j);
    },
    async reply({id,text,files = []}) {
      const j = find(id);
      if (!j?.canReply || !text.trim()) return {ok:false};
      j.steps.push(step(0,'say','You replied',attached(text,files)));
      return schedule(j);
    },
    async stop(id) {
      const j = find(id);
      if (!j || !['running','queued'].includes(j.status)) return {ok:false};
      clearTimeout(timers.get(id));
      timers.delete(id);
      j.ended = ago(0);
      const queued = j.status === 'queued';
      if (queued) queue.splice(queue.indexOf(j),1);
      j.status = 'stopped';
      advance(j,step(0,'say',queued ? 'Canceled by you' : 'Stopped by you'));
      if (!queued) drain();
      return {ok:true};
    },
    async remove(id) {
      const j = find(id);
      if (!j || ['running','queued'].includes(j.status)) return {ok:false};
      jobs.splice(jobs.indexOf(j),1);
      emit();
      return {ok:true};
    },
    async files(project) { return {ok:true,files:Object.keys(repo(project).content),truncated:false}; },
    async readFile(project,path) {
      const r = repo(project), item = r.content[path];
      if (item == null) return fail('This file no longer exists.');
      return {ok:true,stamp:r.stamps[path] || 1,...(typeof item === 'string' ? {kind:'text',text:item} : item)};
    },
    async writeFile({project,path,text,stamp}) {
      const r = repo(project);
      if (typeof r.content[path] !== 'string') return fail('Choose a text file.');
      if (stamp !== (r.stamps[path] || 1)) return {ok:false,conflict:true};
      const before = r.content[path].split('\n'), after = text.split('\n');
      const minus = before.filter(line => !after.includes(line)), plus = after.filter(line => !before.includes(line));
      const change = {path,status:'modified',additions:plus.length,deletions:minus.length,
        patch:[...minus.map(s => '-' + s),...plus.map(s => '+' + s)].join('\n')};
      r.changes = [change,...r.changes.filter(f => f.path !== path)];
      r.content[path] = text;
      r.stamps[path] = stamp + 1;
      return {ok:true,stamp:stamp+1};
    },
    async search({project,text,matchCase}) {
      const results = [];
      const normalize = s => matchCase ? s : s.toLowerCase();
      for (const [path,value] of Object.entries(repo(project).content)) {
        if (typeof value !== 'string') continue;
        value.split('\n').forEach((line,i) => {
          if (normalize(line).includes(normalize(text))) results.push({path,line:i+1,text:line.slice(0,300)});
        });
      }
      return {ok:true,results:results.slice(0,1000),truncated:results.length > 1000};
    },
    async attach({name,data}) {
      if (data.byteLength > 20*1024*1024) return fail('Files must be 20 MB or smaller.');
      const file = {id:String(++serial),name,image:/\.(png|jpe?g|webp|gif)$/i.test(name)};
      copies.set(file.id,file);
      return {ok:true,file};
    },
    async pickFiles() {
      const files = [];
      for (const name of ['Explore mockup.png','Design notes.md']) files.push((await sample.attach({name,data:new Uint8Array()})).file);
      return {ok:true,files};
    },
    async changes(path) {
      const r = repo(path);
      return {isGit:true,branch:r.branch,files:r.changes.map(({patch,...f}) => f)};
    },
    async gitState(project) {
      const {ahead,remote,branch,upstream} = repo(project);
      return {ok:true,...await sample.changes(project),detached:false,ahead,behind:0,remote,
        upstream:upstream && remote ? 'origin/' + branch : '',pullRequestUrl:remote && branch !== 'main' ? remote + '/compare/' + encodeURIComponent(branch) + '?expand=1' : ''};
    },
    async commit({project,files,message}) {
      const r = repo(project);
      if (!files.length || !message.trim()) return fail('Select a file and describe your changes.');
      r.changes = r.changes.filter(f => !files.includes(f.path));
      r.ahead++;
      return success;
    },
    async push(project) {
      const r = repo(project);
      if (!r.remote) return fail('Set up a remote repository first.');
      r.ahead = 0;
      r.upstream = true;
      return {ok:true,pullRequestUrl:(await sample.gitState(project)).pullRequestUrl};
    },
    async newBranch({project,name}) {
      const r = repo(project);
      if (!/^[\w][\w./-]*$/.test(name) || name.includes('..') || name.endsWith('/')) return fail('Choose a branch name without spaces or special characters.');
      if (name === r.branch || name === 'main') return fail('That branch already exists.');
      r.branch = name;
      r.upstream = false;
      return success;
    },
    async diff(path,file) {
      const f = repo(path).changes.find(f => f.path === file);
      return {text:f ? '--- a/' + file + '\n+++ b/' + file + '\n@@ -1,1 +1,2 @@\n' + f.patch : ''};
    },
    async terminals() { return structuredClone([...shells.values()]); },
    async termOpen({project,cols,rows}) {
      if (shells.size >= 8) return fail('Close a terminal before starting another.');
      const id = String(++serial), title = project.split('\\').pop() + ' · PowerShell';
      const shell = {id,title,project,cols,rows,buffer:'',line:''};
      shells.set(id,shell);
      const prompt = 'PS ' + project + '> ';
      echo(shell,'Windows PowerShell\r\n\r\n' + prompt + 'npm test\r\n\r\n  \x1b[32m✓\x1b[0m Saves searches across devices\r\n  \x1b[32m✓\x1b[0m Shows an empty list for a new account\r\n\r\n14 tests passed in 3.1 seconds\r\n' + prompt);
      return {ok:true,id,title};
    },
    async termInput({id,data}) {
      const shell = shells.get(id);
      if (!shell) return fail('This terminal has closed.');
      for (const char of data) {
        if (char === '\r' || char === '\n' || char === '\x03') {
          if (shell.line === 'exit') return sample.termClose(id);
          const output = char === '\x03' ? '^C' : shell.line.replace(/^echo /,'');
          echo(shell,'\r\n' + (output ? output + '\r\n' : '') + 'PS ' + shell.project + '> ');
          shell.line = '';
        } else if (char === '\x7f' || char === '\b') {
          if (shell.line) echo(shell,'\b \b');
          shell.line = shell.line.slice(0,-1);
        } else if (char >= ' ') { shell.line += char; echo(shell,char); }
      }
      return success;
    },
    async termResize({id,cols,rows}) {
      if (!shells.has(id)) return fail('This terminal has closed.');
      Object.assign(shells.get(id),{cols,rows});
      return success;
    },
    async termClose(id) {
      shells.delete(id);
      terminalEvent({type:'term-exit',id,code:0});
      return success;
    },
    async closeNow() { window.close(); return success; },
    async newProject(name) {
      if (!name.trim() || name.length > 255 || name.includes('..') || /[<>:"/\\|?*\x00-\x1f]|[. ]$/.test(name) ||
          /^(con|prn|aux|nul|conin\$|conout\$|clock\$|(?:com|lpt)[1-9¹²³]) *(\.|$)/i.test(name)) {
        return {ok:false,error:'Choose a valid Windows folder name.'};
      }
      const path = settings.projectsFolder.replace(/[\\/]+$/,'') + '\\' + name;
      if (projects.some(p => p.path.toLowerCase() === path.toLowerCase())) return {ok:false,error:'That name already exists.'};
      projects.push(folder(path));
      emit();
      return {ok:true,path};
    },
    async addProject() {
      const path = paths.find(path => !projects.some(p => p.path === path)) || 'C:\\Users\\Alex\\dev\\Project ' + (++serial);
      projects.push(folder(path));
      emit();
      return {ok:true,path};
    },
    async removeProject(path) {
      const i = projects.findIndex(p => p.path === path);
      if (i === -1) return {ok:false};
      projects.splice(i,1);
      emit();
      return {ok:true};
    },
    async openIn() { return {ok:false,error:'Opening a folder is unavailable in the sample.'}; },
    async saveSettings({modelByProject,...partial}) {
      const limit = settings.maxRunning;
      Object.assign(settings.modelByProject,modelByProject);
      Object.assign(settings,partial);
      if (settings.maxRunning > limit) drain();
      emit();
      return structuredClone(settings);
    },
    onUpdate(cb) { listeners.add(cb); return () => listeners.delete(cb); }
  };
  // Electron may expose the real bridge as a read-only property.
  if (!Reflect.set(window, 'mc', sample)) window.sampleMC = sample;
})();
