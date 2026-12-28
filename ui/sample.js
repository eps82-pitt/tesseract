(() => {
  const variant = location.hash;
  if (window.mc && !variant.startsWith('#sample')) return;

  const empty = variant.startsWith('#sample-empty');
  const paths = ['Weather-App', 'Story-Maker', 'Booking-Bot'].map(name => 'C:\\Users\\Alex\\dev\\' + name);
  const [well, town, bot] = paths;
  const folder = path => ({ path, name: path.split('\\').pop(), isGit: true });
  const projects = empty ? [] : paths.map(folder);
  const levels = ['low','medium','high','xhigh'];
  const models = {
    Claude: ['Opus 5.6','Sonnet 5.6','Haiku 5.5'].map(name => ({
      id:name.split(' ')[0].toLowerCase(), name, note:'', efforts:[...levels,'max']
    })),
    Codex: [
      {id:'gpt-6.2-sol',name:'6.2 Sol',note:'Coding and complex reasoning',efforts:levels},
      {id:'gpt-6.1-terra',name:'6.1 Terra',note:'Long coding tasks',efforts:levels},
      {id:'gpt-6-luna',name:'6 Luna',note:'Quick edits and smaller tasks',efforts:levels.slice(0,3)}
    ],
    Gemini: [
      {id:'gemini-4-helium',name:'Gemini Helium',note:'',efforts:['low','medium','high']},
      {id:'gemini-4-hydrogen',name:'Gemini Hydrogen',note:'',efforts:['low','medium','high']}
    ],
    Copilot: [{id:'auto',name:'Auto',note:'',efforts:[]}],
    Grok: [{id:'grok-4.6',name:'Grok 4.6',note:'',efforts:levels}],
    Perplexity: [{id:'perplexity-agent/perplexity/sonar',name:'Sonar',note:'',efforts:[]}],
    Kimi: [{id:'kimi-k3',name:'Kimi K3',note:'',efforts:[]}],
    OpenCode: [{id:'deepseek/deepseek-v4',name:'DeepSeek V4',note:'',efforts:[]}],
    'Free models': [{id:'nvidia/nemotron-3.5-super',name:'nvidia/nemotron-3.5-super',note:'',efforts:[]}]
  };
  const agentIds = {'Free models':'free'};
  const agents = Object.entries(models).map(([name,models]) => {
    const id = agentIds[name] || name.toLowerCase();
    return {
      id, name, signedOut:false, connected:true, options:models.map(m => ({id:m.id,name:m.name,on:true,older:false,paid:false})), models, available: true, enabled: true,
      note: id === 'free' ? 'Free limits vary by service' : ''
    };
  });
  // A new computer has Claude at most. The demo has the four agents most people know.
  const fresh = variant.startsWith('#sample-empty-welcome');
  for (const a of agents) if (a.id !== 'free' && !(fresh ? ['claude'] : ['claude','codex','gemini','copilot']).includes(a.id)) {
    Object.assign(a,{available:false,connected:false,note:'Not installed'});
  }
  const defaultShortcuts = {
    newTask:'Ctrl+N', settings:'Ctrl+,', terminal:'Ctrl+`', file:'Ctrl+P', search:'Ctrl+Shift+F', save:'Ctrl+S'
  };
  const shells = [
    {id:'powershell', name:'Windows PowerShell'},
    {id:'pwsh', name:'PowerShell 7'},
    {id:'cmd', name:'Command Prompt'},
    {id:'bash', name:'Git Bash'}
  ];
  const editors = [
    {id:'vscode', name:'VS Code'},
    {id:'cursor', name:'Cursor'},
    {id:'explorer', name:'File Explorer'}
  ];
  const settings = {
    projectsFolder:'C:\\Users\\Alex\\dev', projects:{}, modelByProject:{}, subagentsByProject:{}, defaultChoice:null, models:{},
    enabledAgents:agents.map(a => a.id).filter(id => id !== 'free'), welcomed:!fresh, instructions:'',
    handoffs:{enabled:true, first:'codex'},
    claudeMode:'auto', codexMode:'workspace-write', copilotEdits:true, geminiMode:'auto',
    grokMode:'edits', perplexityMode:'edits', kimiMode:'edits', opencodeMode:'edits',
    shortenAt:150000, warnAt:80, onLimit:'ask',
    branchPerTask:false, branchName:'{agent}/{title}',
    notifications:{finished:true, failed:true, needsYou:true, limitWarning:true, sound:true},
    quietHours:{enabled:false, from:'22:00', to:'08:00'},
    openAtLogin:false, startHidden:false, closeAction:'ask',
    theme:variant.includes('-light') ? 'light' : 'dark', accent:'blue', density:'comfortable', textSize:'normal',
    shell:'powershell', terminalFontSize:14, editor:'vscode',
    shortcuts:{...defaultShortcuts},
    historySize:300, notify:true, maxRunning:3, saveUsage:true, runCooler:true
  };
  if (!empty) {
    settings.projects[well] = { runCommand:'npm test' };
  }
  const today = { claude: { tokens: 128420, jobs: 4 }, codex: { tokens: 42810, jobs: 3 },
    gemini: { tokens: 31560, jobs: 2 }, copilot: { jobs: 2 },
    grok: { tokens: 0, jobs: 0 }, perplexity: { tokens: 0, jobs: 0 }, kimi: { tokens: 0, jobs: 0 }, opencode: { tokens: 0, jobs: 0 }, free: { tokens: 126992, jobs: 1, week: { tokens: 251384, jobs: 2 } } };
  if (empty) for (const count of [...Object.values(today), today.free.week]) count.jobs = count.tokens = 0;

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
    return {readAt:ago(2),note:'',profile:'default',windows:[
      {id:id === 'claude' ? 'five_hour' : 'primary',name:'5-hour limit',usedPercent:short,resetsAt:ago(-170),forecast},
      {id:id === 'claude' ? 'seven_day' : 'secondary',name:'Weekly limit',usedPercent:weekly,resetsAt:ago(-5800),
        forecast:forecast.lasts ? forecast : {runsOutAt:ago(-2850)}}
    ]};
  }
  const limits = empty ? {} : {
    claude:limitsFor('claude',21,16,{lasts:true}),
    codex:limitsFor('codex',63,39,{runsOutAt:ago(-75)}),
    copilot:{readAt:ago(8),note:'1 of 200 credits used',profile:'default',windows:[
      {id:'monthly',name:'Monthly credits',usedPercent:0.5,resetsAt:ago(-14400),forecast:null}
    ]},
    gemini:limitsFor('gemini',12,8,{lasts:true}),
    grok:{readAt:ago(3),note:'',profile:'default',windows:[{id:'plan',name:'Weekly limit',usedPercent:88,resetsAt:ago(-5800),forecast:null}]},
    free:{readAt:null,note:'Free limits vary by service',profile:'default',windows:[]}
  };
  let serial = 0;
  function step(min, kind, text, detail = '') {
    return { id: String(++serial), at: ago(min), kind, text, detail, ok: kind !== 'error' };
  }
  function job(id, project, agent, title, start, end, result, extra = {}) {
    const model = {claude:'sonnet',codex:'gpt-6.2-sol',copilot:'auto'}[agent];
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
    next:{text:'Check that offline searches sync after reconnecting.',files:[]},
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
    }),
    job('edge-cases', well,'copilot','Review empty-state test cases',14,9,'Checked empty, duplicate and 20-search cases.',{
      parentId:'tests', source:'app', subagent:true, canReply:false,
      steps:[step(14,'read','Read searches.test.js'),step(9,'say','Checked empty, duplicate and 20-search cases.')]
    }), helper,
    job('waiting',town,'codex','Check the diner lighting',2,null,'',{
      status:'queued', now:'Waiting for a free slot', steps:[], lastActivity:ago(2)
    }),
    job('login',bot,'claude','Fix the expired login',42,12,'The session ends after **one hour**. I can use the saved sign-in or show a prompt when it expires.',{
      context:{used:157210,size:200000},status:'needs-you', need:{kind:'question',text:question},
      steps:[step(41,'read','Read client.py'),step(30,'search','Found the one-hour timeout','SESSION_TTL = 3600'),step(12,'say',question)]
    }),
    job('approve',well,'claude','Update the packages',6,null,'',{
      need:{kind:'approval',id:'sample',tool:'Bash',text:'Allow Bash? npm view vite version',command:'npm view vite version',
        reason:'This command requires approval',rule:'Bash(npm view *)'},
      steps:[step(6,'read','Read package.json'),{...step(3,'run','Blocked: Delete the build folder','rm -rf dist\nThe user denied this.'),ok:false,blocked:true}]
    }),
    job('limit-hit',well,'codex','Refactor forecast caching layer',28,9,'5-hour usage limit reached. Try again after the reset.',{
      status:'needs-you', canReply:false,
      need:{kind:'limit',text:'Codex reached its 5-hour usage limit.',resetsAt:ago(-95)},
      steps:[step(27,'read','Read src/api.js'),step(18,'edit','Updated cache helper'),step(9,'error','Usage limit reached','Resets in ~95 min')]
    }),
    job('wt-task',well,'claude','Add keyboard shortcuts to Explorer',95,62,'Added arrow navigation and Enter handling to the Explore search list.',{
      folder:'C:\\Users\\Alex\\AppData\\Tesseract\\worktrees\\Weather-App-wt-task1',
      worktree:{
        path:'C:\\Users\\Alex\\AppData\\Tesseract\\worktrees\\Weather-App-wt-task1',
        folder:'C:\\Users\\Alex\\AppData\\Tesseract\\worktrees\\Weather-App-wt-task1',
        branch:'claude/add-keyboard-shortcuts',
        baseBranch:'saved-searches'
      },
      steps:[step(94,'read','Read src/explore.js'),step(72,'edit','Added key handlers'),step(62,'say','Finished keyboard shortcuts in its own branch.')]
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
    job('scene',town,'codex','Smooth the opening camera move',235,202,'Set the opening pan to `4 seconds`.\n\n```lua\nlocal duration = 4\n```',{undo:{files:1,shared:false}}),
    job('remind',bot,'claude','Check reminder times',372,355,'All reminders use the restaurant’s local time.')
  ];
  const turns = new Map();
  const diffOf = (path,patch) => {
    const count = sign => patch.split('\n').filter(line => line[0] !== sign).length;
    return '--- a/' + path + '\n+++ b/' + path + '\n@@ -1,' + count('+') + ' +1,' + count('-') + ' @@\n' + patch;
  };
  // The Team tab's demo. README pictures use #sample, which stays without it.
  const company = [];
  if (!variant || variant.startsWith('#sample-team')) {
    const member = (id,parentId,role,team,agent,model,title,start,end,tokens,text,extra = {}) => {
      const j = job(id,well,agent,title,start,end,end == null ? '' : text,{parentId,role,team,model,source:'app',subagent:true,canReply:false,
        now:text,usage:{input:tokens,output:Math.round(tokens/9),costUsd:null},steps:[step(start,'read','Read the brief'),step(end ?? 0,'say',text)],...extra});
      company.push(j);
      return j;
    };
    member('co',null,undefined,undefined,'claude','opus','Launch weather alerts for saved places',21,null,64200,'Waiting for Backend and Quality assurance',{subagent:false,subagents:true});
    member('co-design','co','manager','Design','gemini','gemini-4-helium','Design the alert cards and settings',19,8,38400,'Alert cards and settings are ready to build.');
    member('co-cards','co-design','worker','Design','gemini','gemini-4-hydrogen','Draw the alert card in both themes',17,11,15100,'Four alert levels, each with its own icon.');
    member('co-copy','co-design','worker','Design','claude','haiku','Write the alert texts',16,12,6800,'Texts for 12 kinds of alerts.');
    member('co-front','co','manager','Frontend','claude','sonnet','Build the alerts page',15,null,41700,'Checking the settings form');
    member('co-list','co-front','worker','Frontend','codex','gpt-6.2-sol','Show active alerts on each saved place',12,null,33900,'Editing src/alerts.js');
    member('co-form','co-front','worker','Frontend','copilot','auto','Add alert settings',11,3,0,'Alerts can be turned on for each place.');
    member('co-back','co','manager','Backend','codex','gpt-6.2-sol','Fetch alerts and send notifications',14,null,52300,'Reviewing the alert schedule');
    member('co-feed','co-back','worker','Backend','codex','gpt-6.1-terra','Read alerts from the National Weather Service',12,null,47500,'Handling expired alerts');
    member('co-fixtures','co-feed','worker','Backend','claude','haiku','Collect sample alerts for the tests',7,null,9400,'Saving a flood warning');
    member('co-push','co-back','worker','Backend','claude','sonnet','Send a notification for each new alert',10,null,21600,'Adding the notification library',{
      need:{kind:'approval',id:'co-1',tool:'Bash',text:'Allow Bash? npm install web-push',command:'npm install web-push',reason:'This command requires approval',rule:'Bash(npm install *)'}
    });
    member('co-qa','co','manager','Quality assurance','claude','opus','Check the finished feature',6,null,18800,'Writing the test plan');
    member('co-tests','co-qa','worker','Quality assurance','codex','gpt-6-luna','Test alerts across time zones',5,null,12700,'Running the time zone tests');
    member('co-screen','co-qa','worker','Quality assurance','copilot','auto','Check the page with a screen reader',5,2,0,'The browser closed before the check finished.',{status:'failed'});
    member('co-review','co','reviewer','Quality assurance','claude','opus','Review the alert settings',3,1,22400,'One problem: `saveAlerts` ignores a failed request.');
    const between = (from,to,minutes,text) => {
      const [a,b] = [from,to].map(id => company.find(j => j.id === id));
      const party = j => ({id:j.id,agent:j.agent,title:j.subagent ? j.title : ''});
      // A subagent has its brief and its report as its own prompt and result.
      for (const j of [a,b].filter(j => a.parentId !== b.id && b.parentId !== a.id || j === company[0])) (j.messages ||= []).push({role:'agent',text,at:ago(minutes),from:party(a),to:party(b)});
    };
    between('co','co-back',14,'Fetch the alerts and send a notification for each new one.');
    between('co-front','co-back',9,'Which field holds the alert level?');
    between('co-back','co-front',8,'`severity`, from 1 to 4.');
    between('co-review','co',1,'One problem: `saveAlerts` ignores a failed request.');
    jobs.push(...company);
    jobs.push(job('cut',bot,'claude','Send booking reminders',64,51,'',{status:'stopped',interrupted:true,
      usage:{input:31800,output:2400,costUsd:0.27},steps:[step(63,'read','Read client.py'),step(51,'edit','Added reminders.py')]}));
    const using = (id,input,costUsd,context) => Object.assign(jobs.find(j => j.id === id),{usage:{input,output:Math.round(input/9),costUsd},context});
    using('co',64200,1.86,{used:182000,size:200000});
    using('forecast',48200,0.42,{used:124000,size:200000});
    using('scene',20100,null,{used:9000,size:0});
    // Checks, review and own copies, each state once.
    const output = 'FAIL tests/forecast.test.js\n  shows the high before the low\n\n    Expected: "54° / 43°"\n    Received: "43° / 54°"\n\nTests: 1 failed, 13 passed';
    const check = (id,state,ms,extra = {}) => {
      jobs.find(j => j.id === id).check = {state,command:'npm test',at:ago(1),ms,round:0,output:'Tests: 14 passed',...extra};
    };
    check('forecast','failed',42000,{round:2,code:1,output,testsChanged:['tests/forecast.test.js','package.json']});
    check('diner','timeout',600000,{output:'Loading the diner…'});
    check('scene','passed',8000,{flaky:true});
    check('remind','passed',95000);
    check('wt-task','running',0,{output:''});
    turns.set('forecast',{files:files.map(({path,additions:added,deletions:removed,status,patch}) => ({path,added,removed,status,diff:diffOf(path,patch)})),more:0,turn:'turn-1'});
    turns.set('scene',{files:[{path:'src/camera.lua',status:'modified',added:1,removed:1,diff:diffOf('src/camera.lua','-local duration = 2\n+local duration = 4')}],more:3,turn:'turn-1'});
    jobs.find(j => j.id === 'forecast').undo = {files:3,shared:false};
    jobs.find(j => j.id === 'scene').undo.files = 4;
    jobs.find(j => j.id === 'co').plan = {at:ago(20),by:'co',text:'## Weather alerts\n\n1. Design the alert card and its **four levels**\n2. Read alerts from the National Weather Service\n3. Build the page and its settings\n4. Review and test everything together'};
    const copy = id => ({path:'C:\\Users\\Alex\\AppData\\Tesseract\\worktrees\\' + id,folder:well,state:'open'});
    for (const id of ['co-list','co-form','co-cards']) { const j = jobs.find(j => j.id === id); j.copy = copy(id); j.folder = j.copy.path; }
  }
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
  const progress = {
    'co-list':['Editing src/alerts.js','Checked long place names','Ran the page tests','Editing src/place.js'],
    'co-feed':['Handling expired alerts','Read the alert feed','Ran the feed tests'],
    'co-fixtures':['Saving a flood warning','Saving a heat advisory','Saving a winter storm watch'],
    'co-tests':['Running the time zone tests','Testing the clock change','Testing alerts that cross midnight']
  };
  let turn = 0;
  if (company.length) timers.set('company',setInterval(() => {
    const [id,texts] = Object.entries(progress)[turn % 4], j = find(id);
    if (j?.status === 'running') {
      j.usage.input += 1800;
      advance(j,step(0,'run',texts[(Math.floor(turn++ / 4) + 1) % texts.length]));
    } else turn++;
  }, 2500));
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
    delete j.check;
    delete j.interrupted;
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
    if (j.agent === 'free') today.free.week.jobs++;
    advance(j, step(0,'read','Reading project notes'));
    emit();
    timers.set(j.id,setTimeout(() => {
      timers.delete(j.id);
      if (j.status !== 'running') return;
      j.ended = ago(0);
      j.status = 'done';
      if (turns.has(j.id)) turns.get(j.id).turn = String(++serial);
      j.canReply = true;
      j.result = 'Sample task complete. No project files were changed.';
      advance(j, step(0,'say',j.result));
      if (sendAfter.delete(j.id) && j.next) {
        const {text,files} = j.next;
        delete j.next;
        sample.reply({id:j.id,text,files:files.map(f => f.id)});
      }
      drain();
    }, 9000));
  }

  const preview = variant.match(/-(usage|models|files|search|changes|terminal|attach|settings(?:-accounts|-agents|-usage|-projects|-notifications|-appearance|-terminal|-shortcuts|-history)?|worktree|limit|team|planned|compare)\b/)?.[1];
  if (preview && !empty) settings.modelByProject[well] = {agent:'claude',model:'sonnet',effort:'high'};
  const repositories = new Map(), shellsMap = new Map(), copies = new Map();
  const success = {ok:true};
  const fail = error => ({ok:false,error});
  const accountState = {
    claude:{name:'Claude',state:'connected',account:'alex@example.com',plan:'Pro',active:'default',
      profiles:[{id:'default',name:'Default'},{id:'work-1',name:'Work'}]},
    codex:{name:'Codex',state:'connected',account:'alex@example.com',plan:'',active:'default',
      profiles:[{id:'default',name:'Default'}]},
    gemini:{name:'Gemini',state:'connected',account:'alex@example.com',plan:'',active:'default',
      profiles:[{id:'default',name:'Default'}]},
    copilot:{name:'Copilot',state:'connected',account:'',plan:'',active:'default',
      profiles:[{id:'default',name:'Default'},{id:'side-1',name:'Personal'}]},
    github:{name:'GitHub',state:'connected',account:'alexdev',plan:'',active:'default',
      profiles:[{id:'default',name:'Default'}],accounts:['alexdev','alex-work']}
  };
  const freeState = {installed:false, providers:[
    ['openrouter','OpenRouter','free',false,'https://openrouter.ai','https://openrouter.ai/keys','sk-or-…'],
    ['google','Google AI Studio','free',false,'https://aistudio.google.com','https://aistudio.google.com/apikey','AIza…'],
    ['nvidia','NVIDIA','free',false,'https://build.nvidia.com','https://build.nvidia.com/settings/api-keys','nvapi-…'],
    ['cerebras','Cerebras','trial',true,'https://cloud.cerebras.ai','https://cloud.cerebras.ai','csk-…'],
  ].map(([id,name,cost,card,signup,keyPage,hint]) => ({id,name,cost,card,signup,keyPage,hint,keySaved:false,models:[],
    limits:'Limited requests each minute and each day.',
    privacy:'Your prompts and code go to ' + name + ', which may keep them.',
    steps:['Create an account at ' + name + '.','Open the key page and create a key.','Paste the key below and press Connect.']}))};
  const worktreeState = new Map([
    ['wt-task',{branch:'claude/add-keyboard-shortcuts',uncommitted:2,ignored:1,unmerged:1,merged:false,removed:false}]
  ]);
  function repo(project) {
    project = jobs.find(j => j.copy?.path === project)?.project || project;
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
      'README.md':'# Weather-App\n\nFind local forecasts and keep saved searches in sync across devices.\n',
      'package.json':'{\n  "name": "weather-app",\n  "version": "1.0.0"\n}\n'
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
  const allowed = [{project:well,agent:'claude',rule:'Bash(npm view *)'},{project:well,agent:'codex',rule:'npm run build'}];
  const projectNotes = new Map([[well,{text:'Run npm test before merging.',suggested:['Weather fixtures use UTC.']}]]);
  const sendAfter = new Set();
  let previewPage, previewTimer;
  const plans = empty ? [] : [
    {id:'plan-weekly',project:well,agent:'codex',model:'gpt-6.2-sol',effort:'',subagents:false,readOnly:false,
      prompt:'Run the search tests and summarize any failures.',when:{kind:'weekly',day:0,time:'09:00'},
      on:true,last:Date.now()-5*86400000,next:Date.now()+2*86400000},
    {id:'plan-daily',project:town,agent:'claude',model:'sonnet',effort:'',subagents:false,readOnly:true,
      prompt:'Review recent changes for slow scene loads.',when:{kind:'weekdays',time:'17:30'},on:false}
  ];
  const comparisonChanges = new Map();
  function sampleCopy(j,peer,group) {
    j.compare = group;
    j.comparePeer = peer.id;
    j.folder = 'demo-worktrees/' + j.id;
    j.copy = {folder:j.project,path:j.folder,state:'open'};
    comparisonChanges.set(j.folder,[]);
  }
  if (!empty && (!variant || variant.includes('-compare'))) {
    const prompt = 'Keep Explore search filters on reload';
    const a = job('compare-codex',well,'codex',prompt,18,12,'Saved filters in the URL and added a reload test.',
      {usage:{input:10520,output:1240},check:{state:'passed',command:'npm test',output:'18 tests passed.'}});
    const b = job('compare-claude',well,'claude',prompt,18,10,'Saved filters locally. Storage errors fall back to the default filters.',
      {usage:{input:13290,output:1560},check:{state:'passed',command:'npm test',output:'17 tests passed.'}});
    sampleCopy(a,b,'compare-demo');
    sampleCopy(b,a,'compare-demo');
    comparisonChanges.set(a.folder,[files[0],files[2]]);
    comparisonChanges.set(b.folder,[files[0]]);
    jobs.push(a,b);
  }
  const sample = {
    async notes(project) {
      return {ok:true,text:'',suggested:[],...structuredClone(projectNotes.get(project))};
    },
    async saveNotes({project,text,accept,dismiss}) {
      const {suggested} = await sample.notes(project);
      if (accept && suggested.includes(accept)) text = [text,accept].filter(Boolean).join('\n');
      if (text.length > 8000) return fail('Use up to 8,000 characters.');
      projectNotes.set(project,{text,suggested:suggested.filter(s => s !== accept && s !== dismiss)});
      return sample.notes(project);
    },
    async cancelNext(id) {
      const j = find(id);
      if (!j?.next) return fail('There is no waiting message.');
      const next = j.next;
      delete j.next;
      sendAfter.delete(id);
      emit(j);
      return {ok:true,...next};
    },
    async preview({project,url}) {
      if (!projects.some(p => p.path === project)) return {ok:false,error:'Choose a project.'};
      if (!url) return {ok:true, suggested:'http://localhost:5173/', open:previewPage?.project === project};
      let address;
      try { address = new URL(url); } catch {}
      if (!address || !['http:', 'https:'].includes(address.protocol) || address.username || address.password ||
          !['localhost', '127.0.0.1', '[::1]'].includes(address.hostname)) {
        return {ok:false,error:'Enter an http or https address on localhost, 127.0.0.1 or [::1].'};
      }
      previewPage = {project,url:address.href};
      return {ok:true,url:address.href};
    },
    async previewPick(on) {
      clearTimeout(previewTimer);
      if (!previewPage) return {ok:false,error:'Open the preview first.'};
      if (on) {
        const page = previewPage;
        previewTimer = setTimeout(() => terminalEvent({type:'pick', ...page, selector:'#search',
          text:'Search saved reports', width:236, height:36}), 300);
      }
      return {ok:true};
    },
    selected: empty || preview || variant.includes('-home') ? null : lead.id,
    sampleView: preview,
    async showPreview() {
      if (preview === 'planned') return $('#planned').click();
      if (preview === 'compare') { openTask('compare-codex'); return comparison.open('compare-codex'); }
      if (preview === 'worktree') return openTask('wt-task');
      if (preview === 'limit') return openTask('limit-hit');
      if (preview === 'team') return switchView('team');
      if (preview?.startsWith('settings')) {
        const section = preview.split('-')[1] || 'accounts';
        return settingsView.open(section);
      }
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
    async state() {
      const agentList = agents.map(a => ({...a, enabled: settings.enabledAgents.includes(a.id)}));
      return structuredClone({projects, jobs:jobs.map(summary), agents:agentList, settings, shells, editors,
        packaged:false, usage:{today,limits}});
    },
    async job(id) { return structuredClone(find(id) || null); },
    async schedules() {
      for (const plan of plans) {
        if (!projects.some(p => p.path === plan.project)) {
          Object.assign(plan,{on:false,next:null,reason:'The project was removed.'});
        } else if (!settings.enabledAgents.includes(plan.agent)) {
          Object.assign(plan,{on:false,next:null,reason:'The agent is disabled.'});
        }
      }
      return {ok:true,schedules:structuredClone(plans)};
    },
    async scheduleAction(input) {
      const index = plans.findIndex(plan => plan.id === input.id), plan = plans[index];
      if (input.action === 'save') {
        if (!input.prompt?.trim() || !input.when?.time) return fail('Enter a task and choose a time.');
        const next = input.when.kind === 'once' ? new Date(input.when.date + 'T' + input.when.time).getTime() : Date.now()+86400000;
        if (!Number.isFinite(next) || next <= Date.now()) return fail('Choose a time in the future.');
        const saved = {...input,id:plan?.id || 'plan-' + ++serial,on:true,next,reason:null};
        if (plan) plans[index] = saved;
        else plans.push(saved);
      } else if (!plan) return fail('This plan is gone.');
      else if (input.action === 'remove') plans.splice(index,1);
      else if (input.action === 'switch') {
        plan.on = !plan.on;
        plan.next = plan.on ? Date.now()+86400000 : null;
      } else if (input.action === 'runNow') {
        if (jobs.some(j => j.schedule === plan.id && ['running','queued'].includes(j.status))) return fail('This plan already has a task running.');
        plan.last = Date.now();
        const result = await sample.start({...plan,scheduleId:plan.id});
        if (!result.ok) return result;
      } else return fail('Choose a plan action.');
      return sample.schedules();
    },
    async compareAction({id,action,confirmed}) {
      const j = find(id), other = find(j?.comparePeer);
      if (!other || j.copy?.state !== 'open') return fail('Choose an open comparison copy.');
      if ([j,other].some(job => ['running','queued'].includes(job.status))) return fail('Wait for both tasks to finish.');
      if (action === 'keep') {
        if (other.copy.state === 'combined') return fail('You already kept the other result.');
        j.copy.state = 'combined';
        for (const change of comparisonChanges.get(j.folder) || []) {
          const projectRepo = repo(j.project);
          projectRepo.changes = [change,...projectRepo.changes.filter(f => f.path !== change.path)];
        }
      } else if (action === 'discard' && confirmed) j.copy.state = 'discarded';
      else return fail('Confirm that you want to discard the copy.');
      j.canReply = false;
      emit(j);
      return {ok:true,conflicts:[],ignored:[]};
    },
    async start({project,agent,model,effort = '',prompt,files = [],subagents = false,confirmed = false,compare,readOnly,scheduleId}) {
      if (!settings.enabledAgents.includes(agent)) return fail('That agent is disabled.');
      const item = agents.find(a => a.available && a.id === agent)?.models.find(m => m.id === model);
      if (!projects.some(p => p.path === project) || !item || (effort && !item.efforts.includes(effort)) || !prompt.trim()) return {ok:false,error:'Check the project, model, effort and task.'};
      const branch = settings.projects[project]?.branchPerTask ?? settings.branchPerTask;
      if (compare && branch) return fail('Turn off Branch per task to compare two agents.');
      if (compare && readOnly) return fail('Compare is unavailable for read-only tasks.');
      if (branch && !confirmed && repo(project).changes.length) {
        return {ok:false,needsConfirm:true,error:'Uncommitted changes in the main folder will not be carried over.'};
      }
      const j = job(String(++serial),project,agent,prompt.split('\n')[0].slice(0,80),0,null,'',{prompt:attached(prompt,files),model,effort,subagents:!!subagents,steps:[]});
      if (scheduleId) j.schedule = scheduleId;
      settings.subagentsByProject[project] = !!subagents;
      if (compare) {
        if (!agents.some(a => a.id === compare.agent && a.models.some(m => m.id === compare.model))) return fail('Choose a valid second model.');
        const other = job(String(++serial),project,compare.agent,j.title,0,null,'',
          {prompt:j.prompt,model:compare.model,effort:compare.effort,subagents:!!subagents,steps:[]});
        const group = 'comparison-' + j.id;
        sampleCopy(j,other,group);
        sampleCopy(other,j,group);
        jobs.unshift(j,other);
        other.status = 'queued';
        schedule(j);
        schedule(other);
        return {ok:true,id:j.id,compare:group,ids:[j.id,other.id]};
      }
      jobs.unshift(j);
      return schedule(j);
    },
    async reply({id,text,files = [],agent,model,effort,after}) {
      const j = find(id), running = j?.status === 'running' && j.source === 'app' && !j.need;
      if (!(running || j?.canReply || (agent && j?.need?.kind === 'limit')) || !text.trim()) return fail('Enter a reply.');
      if (after) {
        if (!running || j.next) return fail('Cannot queue this message.');
        j.next = {text,files:files.map(id => copies.get(id))};
        sendAfter.add(id);
        emit(j);
        return {ok:true,id};
      }
      if (!running && ((agent && (agent !== j.agent || model !== j.model)) || j.context?.used >= settings.shortenAt)) {
        (j.sessions ||= []).push({agent:j.agent,model:j.model,sessionId:'sample-' + serial++,ended:j.ended});
        j.steps.push(step(0,'session','Continued in a fresh session'));
        delete j.context;
      }
      if (agent) Object.assign(j,{agent,model,effort});
      j.steps.push(step(0,'say','You replied',attached(text,files)));
      if (running) { emit(j); return {ok:true,id}; }
      return schedule(j);
    },
    async stop(id) {
      const j = find(id);
      if (!j || !['running','queued'].includes(j.status)) return {ok:false};
      sendAfter.delete(id);
      clearTimeout(timers.get(id));
      timers.delete(id);
      j.ended = ago(0);
      const queued = j.status === 'queued';
      if (queued) queue.splice(queue.indexOf(j),1);
      j.status = 'stopped';
      j.need = null;
      for (const child of jobs) if (child.parentId === id) sample.stop(child.id);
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
      return {isGit:true,branch:r.branch,files:(comparisonChanges.get(path) || r.changes).map(({patch,...f}) => f)};
    },
    async gitState(project) {
      const {ahead,remote,branch,upstream} = repo(project);
      return {ok:true,...await sample.changes(project),detached:false,ahead,behind:repo(project).behind || 0,remote,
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
    async pull(project) {
      repo(project).behind = 0;
      return success;
    },
    async setIdentity({name,email}) {
      return name.trim() && email.includes('@') ? success : fail('Enter your name and a valid email address.');
    },
    async checkHint(project) { return {ok:true,command:project === bot ? 'pytest' : project === well ? 'npm test' : ''}; },
    async stopCheck(id) {
      const {check} = find(id);
      if (check?.state !== 'running') return fail('No check is running.');
      check.state = 'stopped';
      emit(find(id));
      return success;
    },
    async turnChanges(id) {
      const turn = turns.get(id);
      return turn ? {ok:true,...structuredClone(turn)} : fail('There is no last turn to show.');
    },
    async combine({id,discard}) {
      const j = find(id);
      if (j?.copy?.state !== 'open') return fail('This agent has no open copy.');
      if (j.status === 'running') return fail('This agent is still working.');
      j.copy.state = discard ? 'discarded' : 'combined';
      emit(j);
      return {ok:true,files:discard ? [] : ['src/settings.js','src/alerts.js','src/alerts.css'],conflicts:discard ? [] : ['src/alerts.js'],ignored:discard ? [] : ['.env','node_modules']};
    },
    async undoChanges(id,path,seen) {
      const j = find(id), turn = turns.get(id);
      if (turn && turn.turn !== seen) return fail('The agent changed files again since then. Look at the new changes first.');
      if (path && turn) {
        turn.files = turn.files.filter(f => f.path !== path);
        const r = repo(j.project);
        r.changes = r.changes.filter(f => f.path !== path);
        if (--j.undo.files < 1) { delete j.undo; turns.delete(id); }
        emit(j);
        return {ok:true,restored:1,kept:[],failed:[]};
      }
      turns.delete(id);
      const {files} = j.undo;
      delete j.undo;
      emit(j);
      return {ok:true,restored:files,kept:[],failed:[]};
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
      const f = (comparisonChanges.get(path) || repo(path).changes).find(f => f.path === file);
      return {text:f ? diffOf(file,f.patch) : ''};
    },
    async terminals() { return structuredClone([...shellsMap.values()]); },
    async termOpen({project,cols,rows,shell:shellId,run:runSaved}) {
      if (shellsMap.size >= 8) return fail('Close a terminal before starting another.');
      const chosen = shells.find(s => s.id === (shellId || settings.shell)) || shells[0];
      const id = String(++serial), title = project.split('\\').pop() + ' · ' + chosen.name;
      const entry = {id,title,project,cols,rows,buffer:'',line:''};
      shellsMap.set(id,entry);
      const prompt = 'PS ' + project + '> ';
      const cmd = runSaved && settings.projects[project]?.runCommand ? settings.projects[project].runCommand : 'npm test';
      echo(entry,chosen.name + '\r\n\r\n' + prompt + cmd + '\r\n\r\n  \x1b[32m✓\x1b[0m Saves searches across devices\r\n  \x1b[32m✓\x1b[0m Shows an empty list for a new account\r\n\r\n14 tests passed in 3.1 seconds\r\n' + prompt);
      return {ok:true,id,title};
    },
    async termInput({id,data}) {
      const shell = shellsMap.get(id);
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
      if (!shellsMap.has(id)) return fail('This terminal has closed.');
      Object.assign(shellsMap.get(id),{cols,rows});
      return success;
    },
    async termClose(id) {
      shellsMap.delete(id);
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
    async refreshModels() { return {ok:true}; },
    async pickFolder() { return {ok:true,path:'C:\\Users\\Alex\\dev\\shared-assets'}; },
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
    async openIn(project,target) {
      const name = editors.find(e => e.id === target)?.name || target;
      return {ok:false,error:'Opening in ' + name + ' is unavailable in the sample.'};
    },
    async saveSettings({modelByProject,subagentsByProject,projects:projOverrides,notifications,quietHours,handoffs,shortcuts,...partial}) {
      const limit = settings.maxRunning;
      if (modelByProject) Object.assign(settings.modelByProject,modelByProject);
      if (subagentsByProject) Object.assign(settings.subagentsByProject,subagentsByProject);
      if (projOverrides) {
        for (const [p,v] of Object.entries(projOverrides)) {
          settings.projects[p] = {...settings.projects[p], ...v};
          for (const k of Object.keys(settings.projects[p])) if (settings.projects[p][k] === null) delete settings.projects[p][k];
        }
      }
      if (notifications) Object.assign(settings.notifications,notifications);
      if (quietHours) Object.assign(settings.quietHours,quietHours);
      if (handoffs) Object.assign(settings.handoffs,handoffs);
      if (shortcuts === null) settings.shortcuts = {...defaultShortcuts};
      else if (shortcuts) {
        for (const [k,v] of Object.entries(shortcuts)) settings.shortcuts[k] = v === null ? defaultShortcuts[k] : v;
      }
      Object.assign(settings,partial);
      if (settings.maxRunning > limit) drain();
      emit();
      return structuredClone(settings);
    },
    async projectSettings({project,values}) {
      if (!projects.some(p => p.path === project)) return fail('Choose a known project.');
      const next = await sample.saveSettings({projects:{[project]:values}});
      return {ok:true,settings:next};
    },
    async accounts() {
      const order = ['claude','codex','gemini','copilot'];
      const rows = order.map(id => ({agent:id, ...structuredClone(accountState[id])}));
      for (const id of ['grok','perplexity','kimi','opencode']) {
        const a = agents.find(a => a.id === id);
        rows.push({agent:id,name:a.name,installed:a.available,state:a.connected ? 'connected' : 'signed-out',account:'',plan:'',active:'default',profiles:[{id:'default',name:'Default'}]});
      }
      for (const row of rows) row.installed = agents.find(a => a.id === row.agent).available;
      rows.push({agent:'free', name:'Free models', ...structuredClone(freeState)});
      rows.push({agent:'github', ...structuredClone(accountState.github)});
      return rows;
    },
    async accountAction({agent,action,profile,name}) {
      const openSampleTerm = (title, message) => {
        const id = String(++serial);
        const entry = {id,title,project:settings.projectsFolder,cols:100,rows:28,buffer:'',line:''};
        shellsMap.set(id,entry);
        echo(entry,title + '\r\n' + message + '\r\n(Type "exit" to finish)\r\n');
        return {ok:true,id,title};
      };
      const found = agents.find(a => a.id === agent);
      if (action === 'install' && found) {
        Object.assign(found,{available:true,signedOut:true,note:''});
        setTimeout(emit);
      }
      if (found && ['signin','saveKey','removeKey'].includes(action)) {
        Object.assign(found,{signedOut:action === 'removeKey',connected:action !== 'removeKey'});
        setTimeout(emit);
        if (action !== 'signin') return {ok:true};
        if (!accountState[agent]) return openSampleTerm(found.name + ' account','Sample signin session.');
      }
      if (action === 'install') return openSampleTerm('Install ' + agent, 'Sample install command started for ' + agent + '.');
      if (action === 'update') return openSampleTerm('Update ' + agent, 'Sample update command started for ' + agent + '.');
      const row = accountState[agent];
      if (!row) return fail('Choose a known service.');
      if (action === 'add') {
        if (!name?.trim()) return fail('Enter a profile name.');
        const p = {id:'prof-' + (++serial), name:name.trim()};
        row.profiles.push(p);
        return {ok:true,profile:p};
      }
      if (action === 'rename') {
        const p = row.profiles.find(x => x.id === profile);
        if (!p || p.id === 'default') return fail('Cannot rename this profile.');
        if (!name?.trim()) return fail('Enter a profile name.');
        p.name = name.trim();
        return {ok:true,profile:p};
      }
      if (action === 'choose' || action === 'switch') {
        if (agent === 'github') return openSampleTerm('Switch GitHub account', 'Switched to ' + (name || profile) + '.');
        row.active = profile || 'default';
        emit();
        return {ok:true,active:row.active};
      }
      if (agent === 'copilot' && action === 'remove') {
        return {ok:false,needsSignOut:true,error:'Sign out in Copilot first, then confirm removal.'};
      }
      if (agent === 'copilot' && action === 'removeSignedOut') {
        row.profiles = row.profiles.filter(x => x.id !== profile);
        if (row.active === profile) row.active = 'default';
        return {ok:true,active:row.active};
      }
      if (['signin','signout','remove'].includes(action)) {
        if (action === 'remove') {
          row.profiles = row.profiles.filter(x => x.id !== profile);
          if (row.active === profile) row.active = 'default';
        }
        return openSampleTerm(row.name + ' account', 'Sample ' + action + ' session.');
      }
      return fail('Unsupported action.');
    },
    library: () => libraryView.demo('library'),
    skillAction: v => libraryView.demo('skill', v),
    pluginAction: v => libraryView.demo('plugin', v),
    connectionAction: v => libraryView.demo('connection', v),
    async freeModels({action,provider,key}) {
      const answer = () => ({ok:true,...structuredClone(freeState)});
      if (action === 'install') {
        freeState.installed = true;
        const id = String(++serial);
        const entry = {id,title:'Install OpenCode',project:settings.projectsFolder,cols:100,rows:28,buffer:'',line:''};
        shellsMap.set(id,entry);
        echo(entry,'winget install --id SST.opencode --exact\r\n(Sample mode. Type "exit" to finish)\r\n');
        return {...answer(),id,title:entry.title};
      }
      if (action === 'status') return answer();
      if (action === 'left') return {...answer(),left:{openrouter:{limit:50,left:38}}};
      const found = freeState.providers.find(p => p.id === provider);
      if (!found) return fail('Choose a known service.');
      if (action === 'save') {
        if (!key?.trim()) return fail('Enter a key.');
        if (key.includes('bad')) return fail('The service did not accept this key.');
        found.keySaved = true;
        found.models = [{id:found.id + '/qwen3-coder',name:'Qwen3 Coder'},{id:found.id + '/gpt-oss-120b',name:'GPT OSS 120B'}];
      } else if (action === 'remove') { found.keySaved = false; found.models = []; }
      else if (action === 'test') return found.keySaved ? answer() : fail('Connect this service first.');
      else return fail('Unsupported action.');
      const agent = agents.find(a => a.id === 'free');
      agent.models = freeState.providers.flatMap(p => p.models.map(m => ({...m,note:'',efforts:[]})));
      agent.available = agent.connected = !!agent.models.length;
      setTimeout(emit);
      return answer();
    },
    async dictate() { return fail('Voice typing works in the app.'); },
    async rules(project) { return {ok:true,rules:structuredClone(allowed.filter(r => r.project === project))}; },
    async removeRule({project,agent,rule}) {
      const i = allowed.findIndex(r => r.project === project && r.agent === agent && r.rule === rule);
      if (i < 0) return fail('This rule was already removed.');
      allowed.splice(i,1);
      return {ok:true};
    },
    async answerPermission({id,request,choice}) {
      const j = find(id);
      if (j?.need?.id !== request) return fail('This request was already answered.');
      j.need = null;
      advance(j,{...step(0,'run',(choice === 'deny' ? 'Blocked: ' : '') + 'Check the newest version'),ok:choice !== 'deny',blocked:choice === 'deny'});
      return {ok:true};
    },
    async limitChoice({id,choice,...model}) {
      const j = find(id);
      if (!j || j.need?.kind !== 'limit') return fail('Choose a task waiting at a limit.');
      if (choice === 'another') return sample.reply({id,...model,text:'Continue where you stopped.'});
      if (choice === 'wait') {
        j.notBefore = ago(-96);
        j.ended = null;
        return schedule(j);
      }
      j.status = 'stopped';
      j.need = null;
      j.ended = ago(0);
      emit(j);
      return {ok:true};
    },
    async worktree({id,action}) {
      const j = find(id), wt = worktreeState.get(id);
      if (!j || !wt || wt.removed) return fail('Choose a task with a branch copy.');
      if (action === 'status') return {ok:true,...wt};
      if (action === 'merge') {
        if (wt.uncommitted > 0) return {ok:false,needsCommit:true,uncommitted:wt.uncommitted,error:'This task has ' + wt.uncommitted + ' uncommitted changes. Commit in the task\'s copy first, or that work would be left out.'};
        wt.merged = true; wt.unmerged = 0;
        return {ok:true,branch:j.worktree.baseBranch,merged:wt.branch};
      }
      if (action === 'commitAndMerge') {
        wt.uncommitted = 0; wt.merged = true; wt.unmerged = 0;
        return {ok:true,branch:j.worktree.baseBranch,merged:wt.branch};
      }
      if (action === 'remove') {
        if (wt.uncommitted > 0 || wt.unmerged > 0) {
          return {ok:false,needsConfirm:true,uncommitted:wt.uncommitted,unmerged:wt.unmerged,ignored:wt.ignored,error:'This branch copy has uncommitted or unmerged work.'};
        }
        wt.removed = true; delete j.worktree; delete j.folder; emit(j);
        return {ok:true,removed:true,branch:wt.branch};
      }
      if (action === 'confirmRemove') {
        wt.removed = true; delete j.worktree; delete j.folder; emit(j);
        return {ok:true,removed:true,branch:wt.branch};
      }
      return fail('Choose a supported branch action.');
    },
    async clearHistory() {
      let count = 0;
      for (let i = jobs.length - 1; i >= 0; i--) {
        if (['done','failed','stopped'].includes(jobs[i].status)) { jobs.splice(i,1); count++; }
      }
      emit();
      return {ok:true,count};
    },
    async searchJobs(text) {
      const q = String(text || '').trim().toLowerCase();
      const ids = jobs.filter(j => !q || [j.title,...conversationMessages(j).map(m => m.text)].some(s => s.toLowerCase().includes(q))).map(j => j.id);
      return {ok:true,ids};
    },
    async exportSettings({includeProjects} = {}) {
      return {ok:true, included:!!includeProjects};
    },
    async importSettings() {
      return {ok:true, settings:structuredClone(settings)};
    },
    async versions() {
      return {
        ok:true, appVersion:'0.1.0',
        tools:[
          {id:'claude',name:'Claude',installed:'2.1.12',latest:'2.1.15',updateAvailable:true,updateCommand:'claude update'},
          {id:'codex',name:'Codex',installed:'0.42.0',latest:'0.42.0',updateAvailable:false,updateCommand:'npm install -g @openai/codex@latest'},
          {id:'gemini',name:'Gemini',installed:'1.6.0',latest:'1.6.0',updateAvailable:false,updateCommand:'winget upgrade --id Google.AntigravityCLI --exact'},
          {id:'copilot',name:'Copilot',installed:'1.0.8',latest:'1.0.10',updateAvailable:true,updateCommand:'npm install -g @github/copilot@latest'}
        ]
      };
    },
    onUpdate(cb) { listeners.add(cb); return () => listeners.delete(cb); }
  };
  // The app exposes the real bridge as a read-only property.
  if (!Reflect.set(window, 'mc', sample)) window.sampleMC = sample;
})();
