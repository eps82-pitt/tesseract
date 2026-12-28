'use strict';
// The Team tab: one task and every agent under it, as an organization chart.
const teamView = (() => {
  const panel = $('#company'), chart = $('#company-chart'), tree = $('#company-tree');
  const picker = $('#company-picker'), select = picker.querySelector('select'), stopAll = $('#company-stop');
  const live = isActive;
  let current = '', shown = '', marked = null, tabStop = '', frame = 0, cols = 1;
  let nodes = new Map();

  function families() {
    const reports = new Map(), roots = [];
    for (const j of jobs.values()) {
      // findRoot ends at a missing parent and picks one member of a loop, so every task is reached once.
      if (findRoot(j,jobs) === j.id) roots.push(j);
      else if (reports.has(j.parentId)) reports.get(j.parentId).push(j);
      else reports.set(j.parentId,[j]);
    }
    const list = [];
    for (const job of roots) {
      if (!reports.has(job.id)) continue;
      const all = [];
      const add = (j,parent) => {
        const node = {job:j,parent,at:all.length};
        all.push(node);
        node.kids = (reports.get(j.id) || []).sort((a,b) => date(a.started)-date(b.started) || a.id.localeCompare(b.id))
          .map(child => add(child,node));
        return node;
      };
      const root = add(job,null);
      if (!filter || all.some(n => n.job.project === filter)) list.push({root,all,working:all.some(n => live(n.job))});
    }
    return list.sort((a,b) => b.working-a.working || date(b.root.job.started)-date(a.root.job.started));
  }
  const levels = node => node.kids.reduce((most,kid) => Math.max(most,1+levels(kid)),0);
  const under = node => [node,...node.kids.flatMap(under)];
  // A finished manager or a chat outside the app can't be stopped here, so the agents under it are.
  const stoppable = node => live(node.job) && node.job.source === 'app' ? [node.job.id] : node.kids.flatMap(stoppable);
  function placeName(node) {
    const {role,team} = node.job;
    if (role === 'manager') return team || 'Manager';
    if (role === 'reviewer') return 'Reviewer';
    if (!node.parent && !role) return 'Lead';
    return team && team !== node.parent?.job.team ? team : 'Worker';
  }

  async function stop(id) {
    const node = nodes.get(id);
    if (!node) return;
    const count = under(node).filter(n => live(n.job)).length;
    if (!await decide(node.parent ? 'Stop ' + placeName(node) + '?' : 'Stop all agents?',
      count === 1 ? '1 agent will stop working.' : count + ' agents will stop working.','Stop')) return;
    const now = nodes.get(id);
    if (now) await Promise.all(stoppable(now).map(job => attempt(() => bridge.stop(job))));
  }

  function build({job}) {
    const item = create('li'), cell = create('div','company-cell'), card = create('button','company-card');
    const end = iconButton('stop','Stop');
    card.type = 'button';
    card.dataset.id = job.id;
    card.onclick = () => openTask(job.id);
    card.onfocus = () => { tabStop = job.id; tabStops(); };
    const foot = create('span','company-foot');
    foot.append(create('span','state'),create('span','company-model'));
    card.append(mark(job.agent),create('span','company-place'),create('time'),create('span','company-title'),create('span','company-step'),create('span','company-step'),foot);
    end.classList.add('company-end');
    end.onclick = () => stop(job.id);
    cell.append(card,end);
    item.append(cell,create('ul'));
    return item;
  }
  function update(item,node) {
    const j = node.job, [card,end] = item.firstElementChild.children;
    const [,where,time,title,step,numbers,foot] = card.children, [state,model] = foot.children;
    remark(card.children[0],j.agent);
    const status = needsYou(j) ? 'waiting' : j.status;
    if (card.dataset.status !== status) card.dataset.status = status;
    if (card.dataset.role !== (j.role || '')) card.dataset.role = j.role || '';
    write(where,placeName(node));
    write(time,age(j));
    write(title,j.title);
    step.hidden = j.status === 'done' || j.status === 'stopped';
    write(step,step.hidden ? '' : preview(j));
    write(numbers,[copyLabel(j),facts(j)].filter(Boolean).join(' · '));
    numbers.hidden = !numbers.textContent;
    stateLabel(state,j);
    write(model,modelName(j));
    const tip = [j.title,step.textContent,model.textContent].filter(Boolean).join('\n');
    if (card.title !== tip) card.title = tip;
    card.setAttribute('aria-pressed',selected === j.id);
    end.hidden = !node.parent || !node.kids.length || !stoppable(node).length;
    if (!end.hidden && end.title !== 'Stop ' + placeName(node)) end.setAttribute('aria-label',end.title = 'Stop ' + placeName(node));
    const list = item.lastElementChild;
    list.hidden = !node.kids.length;
    sync(list,node.kids,n => n.job.id,build,update);
  }
  const cards = () => tree.querySelectorAll('.company-card');
  const find = id => [...cards()].find(card => card.dataset.id === id);
  function tabStops() {
    if (!nodes.has(tabStop)) tabStop = shown;
    for (const card of cards()) card.tabIndex = card.nextElementSibling.tabIndex = card.dataset.id === tabStop ? 0 : -1;
  }

  // Side by side while there is room, then in even rows. Shrinks a little when it is too tall.
  function fit(root) {
    const list = tree.firstElementChild.lastElementChild, count = root.kids.length, deep = levels(root)-1;
    const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
    const lay = zoom => {
      const least = 12*rem + deep*26 + 14, room = chart.clientWidth/zoom - 56 + 14;
      const rows = Math.ceil(count/Math.max(1,Math.floor(room/least)));
      cols = Math.ceil(count/rows);
      tree.style.zoom = zoom;
      for (const [name,value] of [['--cols',cols],['--rows',rows],['--deep',deep]]) list.style.setProperty(name,value);
      list.classList.toggle('rows',rows > 1);
      [...list.children].forEach((item,i) => {
        item.classList.toggle('row-start',i % cols === 0);
        item.classList.toggle('row-end',i % cols === cols-1 || i === count-1);
      });
      return chart.scrollHeight <= chart.clientHeight;
    };
    [1,.9,.8].some(lay);
  }

  function draw() {
    frame = 0;
    if (!data || view !== 'team' || !panel.offsetWidth) return;
    const list = families();
    const family = list.find(f => f.root.job.id === current) ||
      list.find(f => f.all.some(n => n.job.id === selected)) || list[0];
    $('#company-empty').hidden = !!family;
    $('#company-bar').hidden = chart.hidden = !family;
    if (!family) {
      nodes = new Map();
      shown = current = '';
      tree.replaceChildren();
      return;
    }
    const {root,all} = family;
    current = root.job.id;
    nodes = new Map(all.map(n => [n.job.id,n]));
    picker.hidden = list.length < 2;
    setOptions(select,list.map(f => ({value:f.root.job.id,label:f.root.job.title})),current);
    write(picker.querySelector('span'),root.job.title);
    const waiting = all.filter(n => needsYou(n.job)).length;
    const working = all.filter(n => n.job.status === 'running' && !needsYou(n.job)).length;
    const tokens = all.reduce((sum,{job:{usage}}) => sum + (usage?.input || 0) + (usage?.output || 0),0);
    write($('#company-summary'),[amount(all.length,'agent'),working && working + ' working',
      waiting && waiting + (waiting === 1 ? ' needs you' : ' need you'),
      tokenText(tokens)].filter(Boolean).join(' · '));
    stopAll.hidden = !stoppable(root).length;
    sync(tree,[root],n => n.job.id,build,update);
    fit(root);
    if (shown !== current) {
      shown = current;
      marked = null;
      chart.scrollTop = 0;
    }
    tabStops();
    if (selected !== marked) {
      marked = selected;
      find(selected)?.scrollIntoView({block:'nearest',inline:'nearest'});
    }
  }
  function refresh() {
    if (view === 'team' && !frame) frame = requestAnimationFrame(draw);
  }
  // Also runs when the tab opens or Settings closes.
  new ResizeObserver(refresh).observe(panel);

  // In rows under the lead, stacked below that.
  function target(node,key) {
    const beside = step => node.parent?.kids[node.parent.kids.indexOf(node) + step];
    if (!node.parent) return key === 'ArrowDown' ? node.kids[0] : null;
    if (!node.parent.parent) return {ArrowUp:beside(-cols) || node.parent,ArrowDown:node.kids[0] || beside(cols),ArrowLeft:beside(-1),ArrowRight:beside(1)}[key];
    const all = [...nodes.values()], next = all[node.at+1];
    return {ArrowUp:all[node.at-1],ArrowDown:next?.parent?.parent ? next : null,ArrowLeft:node.parent,ArrowRight:node.kids[0]}[key];
  }
  tree.onkeydown = e => {
    const card = e.target.closest('.company-card');
    if (!card || !e.key.startsWith('Arrow') || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    const node = target(nodes.get(card.dataset.id),e.key);
    if (node) find(node.job.id).focus();
  };
  chart.onpointerdown = e => {
    const box = chart.getBoundingClientRect();
    if (e.button || e.pointerType !== 'mouse' || e.target.closest('button') ||
      e.clientX >= box.left + chart.clientWidth || e.clientY >= box.top + chart.clientHeight) return;
    const from = {x:e.clientX + chart.scrollLeft,y:e.clientY + chart.scrollTop};
    chart.setPointerCapture(e.pointerId);
    chart.classList.add('panning');
    chart.onpointermove = move => {
      chart.scrollLeft = from.x - move.clientX;
      chart.scrollTop = from.y - move.clientY;
    };
  };
  chart.onlostpointercapture = () => {
    chart.onpointermove = null;
    chart.classList.remove('panning');
  };
  select.onchange = () => {
    current = select.value;
    refresh();
  };
  stopAll.onclick = () => stop(current);

  return {
    refresh,
    // Coming back to a finished family shows the working one instead.
    open() {
      if (![...nodes.values()].some(n => live(n.job))) current = '';
      refresh();
    },
    async show(id) {
      const j = jobs.get(id);
      if (!j || !await switchView('team',!filter || j.project === filter ? filter : '')) return;
      if (narrow.matches) closeTask(false);
      current = findRoot(j,jobs);
      tabStop = id;
      refresh();
    },
    focus(id) {
      const card = view === 'team' ? find(id) : null;
      card?.focus({preventScroll:true});
      return !!card;
    }
  };
})();
