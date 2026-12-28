'use strict';

function conversationMessages(j) {
  const messages = [];
  const result = j.result?.trim();
  const name = p => !p ? 'Agent' : [p.agent && agentName(p.agent),p.title].filter(Boolean).join(' · ');
  const party = job => job && {agent:job.agent,title:job.subagent ? job.title : ''};
  const starter = j.subagent ? name(party(jobs.get(j.parentId))) : 'You';
  // The chat may have moved to another agent since.
  const self = at => name({...party(j),agent:j.sessions?.find(s => s.ended && date(at) <= date(s.ended))?.agent || j.agent});
  function add(role,text,at,from,to) {
    if (typeof text !== 'string' || !text.trim()) return;
    if (role === 'user') from = from ? name(from) : 'You', to = self(at);
    else if (role === 'agent') from = name(from), to = name(to);
    else if (role === 'assistant') {
      from = self(at);
      // Only its result reaches the agent that started a subagent.
      to = !j.subagent || text.trim() === result ? starter : '';
    }
    messages.push({role,text,at,from,to});
  }
  if (Array.isArray(j.messages)) {
    for (const {role,text,at,from,to} of j.messages) {
      if (['user','assistant','system','agent'].includes(role)) add(role,text,at,from,to);
    }
  } else {
    for (const step of j.steps || []) {
      if (step.kind === 'session' && step.text !== 'Context shortened') add('system',step.text,step.at);
      if (step.kind !== 'say') continue;
      const user = step.text === 'You replied';
      add(user ? 'user' : 'assistant',step.detail || (!user && step.text),step.at);
    }
  }
  messages.sort((a,b) => date(a.at) - date(b.at));
  if (j.prompt?.trim()) messages.unshift({role:'user',text:j.prompt,at:j.started,from:starter,to:self(j.started)});
  if (result && !messages.some(m => m.role === 'assistant' && m.text.trim() === result)) {
    add('assistant',j.result,j.ended || j.lastActivity);
  }
  return messages;
}

function markMatches(root,pattern) {
  const found = [], nodes = [], walk = document.createTreeWalker(root,NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) nodes.push(walk.currentNode);
  for (const node of nodes) {
    const text = node.data, parts = [];
    let start = 0;
    for (const match of text.matchAll(pattern)) {
      const mark = create('mark','',match[0]);
      parts.push(text.slice(start,match.index),mark);
      found.push(mark);
      start = match.index + match[0].length;
    }
    if (parts.length) node.replaceWith(...parts,text.slice(start));
  }
  return found;
}

let conversationView;
function showConversation(j,query = '') {
  const root = $('#conversation');
  if (!conversationView || conversationView.id !== j.id) {
    conversationView = buildConversation(root,j.id);
  }
  const messages = conversationMessages(j);
  root.hidden = !messages.length;
  conversationView.update(messages,query.trim());
}

function buildConversation(root,id) {
  const panel = create('details');
  const summary = create('summary');
  const count = create('span');
  summary.append(create('span','label','Conversation'),icon('right'),count);
  const bar = create('div','conversation-search');
  const input = create('input');
  input.type = 'search';
  input.maxLength = 4000;
  input.placeholder = 'Find in conversation';
  input.setAttribute('aria-label',input.placeholder);
  const status = create('output');
  const prev = create('button','','↑'), next = create('button','','↓');
  for (const button of [prev,next]) {
    button.type = 'button';
    button.title = button === prev ? 'Previous match' : 'Next match';
    button.setAttribute('aria-label',button.title);
  }
  bar.append(input,status,prev,next);
  const list = create('ol');
  list.tabIndex = 0;
  list.setAttribute('aria-label','Conversation messages');
  panel.append(summary,bar,list);
  root.replaceChildren(panel);

  let messages = [], globalQuery = '', term = '', hits = [], current = 0;
  function select(index,scroll) {
    hits[current]?.classList.remove('current');
    current = hits.length ? (index + hits.length) % hits.length : 0;
    const hit = hits[current];
    write(status,!term ? '' : hit ? (current+1) + ' of ' + hits.length : 'No matches');
    prev.disabled = next.disabled = hits.length < 2;
    hit?.classList.add('current');
    if (scroll && hit && panel.open) {
      hit.scrollIntoView({block:'nearest',container:'nearest'});
    }
  }

  const same = (a,b) => ['role','text','at','from','to'].every(key => a[key] === b[key]);
  function render(rows,searchChanged) {
    const value = input.value.trim();
    const changed = value !== term;
    if (!changed && !searchChanged && rows.length === messages.length &&
        rows.every((m,i) => same(m,messages[i]))) return;
    term = value;
    const pattern = term && new RegExp(term.replace(/[.*+?^${}()|[\]\\]/g,'\\$&'),'giu');
    const firstMatch = !hits.length;
    hits[current]?.classList.remove('current');
    hits = [];
    rows.forEach((row,i) => {
      const {role,text,at,from,to} = row, old = messages[i];
      const item = list.children[i] || list.appendChild(create('li'));
      if (changed || !old || !same(old,row)) {
        if (role === 'system') {
          item.replaceChildren(create('small','muted',text));
          item.matchesFound = [];
          return;
        }
        const author = create('strong','',from + (to ? ' → ' + to : ''));
        const body = create('div');
        item.replaceChildren(author);
        if (at != null && Number.isFinite(date(at))) {
          const stamp = new Date(at);
          const time = create('time','',clock.format(stamp));
          time.dateTime = stamp.toISOString();
          time.title = stamp.toLocaleString();
          item.append(time);
        }
        item.append(body);
        // What the user typed stays as typed.
        if (role === 'user') body.append(text);
        else {
          body.className = 'markdown';
          markdown(body,text);
        }
        item.matchesFound = pattern ? markMatches(body,pattern) : [];
      }
      for (const mark of item.matchesFound) hits.push(mark);
    });
    messages = rows;
    while (list.children.length > rows.length) list.lastChild.remove();
    write(count,rows.length + (rows.length === 1 ? ' message' : ' messages'));
    const reveal = hits.length && globalQuery && term === globalQuery && (searchChanged || firstMatch);
    if (reveal) panel.open = true;
    select(changed || searchChanged ? 0 : Math.min(current,hits.length-1),changed || reveal || firstMatch);
    if (reveal) {
      const found = hits[0].closest('li');
      hits[0].scrollIntoView({block:'center'});
      found.classList.add('found');
      found.onanimationend = () => found.classList.remove('found');
    }
  }
  input.oninput = () => render(messages,false);
  prev.onclick = () => select(current-1,true);
  next.onclick = () => select(current+1,true);
  input.onkeydown = e => {
    if (e.key !== 'Enter' || e.isComposing) return;
    e.preventDefault();
    select(current + (e.shiftKey ? -1 : 1),true);
  };
  return {id,search(query) { this.update(messages,query); },update(rows,query) {
    const changed = globalQuery !== query;
    if (changed) input.value = globalQuery = query;
    render(rows,changed);
  }};
}
