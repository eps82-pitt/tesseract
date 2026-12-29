'use strict';
// Turn a small Markdown subset into text nodes and known elements only.
function external(url,label) {
  const link = create('a','',label);
  if (/^https:\/\//i.test(url) && URL.canParse(url)) {
    link.href = url;
    link.target = '_blank';
    link.rel = 'noopener noreferrer';
  }
  return link;
}
function inline(el,text) {
  const tokens = /(\x60[^\x60\n]+\x60|\*\*.+?\*\*|\[[^\]\n]+\]\(https:\/\/[^\s)]+\)|\[[^\]\n]+\]\([^)\n]+\)|https:\/\/[^\s<>]+[^\s<>.,;:!?)])/gi;
  for (const part of text.split(tokens)) {
    const link = /^\[(.+)\]\((https:\/\/.+)\)$/i.exec(part);
    const file = !link && /^\[(.+)\]\((.+)\)$/.exec(part);
    if (link) el.append(external(link[2],link[1]));
    else if (file) {
      // Agents link to files by their full path, which a page cannot open.
      el.append(create('code','',file[1].replaceAll('\x60','')));
      el.lastChild.title = file[2];
    }
    else if (/^https:\/\//i.test(part)) el.append(external(part,part));
    else if (part.startsWith('\x60') && part.endsWith('\x60') && part.length > 2) el.append(create('code','',part.slice(1,-1)));
    else if (part.startsWith('**') && part.endsWith('**') && part.length > 4) el.append(create('strong','',part.slice(2,-2)));
    else el.append(part);
  }
}
function markdown(el,text) {
  if (el.source === text) return;
  el.source = text;
  el.replaceChildren();
  let block, code;
  const lines = text.split(/\r?\n/);
  const cells = line => line.trim().replace(/^\||\|$/g,'').split('|').map(s => s.trim());
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i], heading = /^(#{1,6})\s+(.+)/.exec(line);
    if (/^\s*\x60{3}/.test(line)) {
      if (code) code = null;
      else {
        code = create('pre');
        el.append(code);
      }
      block = null;
    } else if (code) code.append(line + '\n');
    else if (!line.trim()) block = null;
    else if (heading) {
      inline(el.appendChild(create('h' + heading[1].length)),heading[2]);
      block = null;
    } else if (line.includes('|') && lines[i+1]?.includes('|') && cells(lines[i+1]).every(s => /^:?-{3,}:?$/.test(s))) {
      const table = create('table');
      const row = (line,tag) => {
        const tr = table.insertRow();
        for (const value of cells(line)) inline(tr.appendChild(create(tag)),value);
      };
      row(line,'th');
      i++;
      while (lines[i+1]?.includes('|')) row(lines[++i],'td');
      el.append(table);
      block = null;
    } else {
      const match = /^\s*([-*+]|\d+\.)\s+(.*)/.exec(line);
      const type = match ? (match[1].endsWith('.') ? 'ol' : 'ul') : 'p';
      if (block?.localName !== type) {
        block = create(type);
        el.append(block);
      }
      if (match) inline(block.appendChild(create('li')),match[2]);
      else {
        if (block.childNodes.length) block.append(' ');
        inline(block,line);
      }
    }
  }
}
function detail() {
  const el = create('details');
  const summary = create('summary');
  summary.append(icon('right'),create('span','label'));
  el.append(summary,create('div','detail'));
  return el;
}
const WORK = {read:['Read','file'], edit:['Edited','file'], run:['Ran','command'], search:['Searched','time']};
function workSummary(items) {
  const counts = {};
  for (const {kind} of items) counts[kind] = (counts[kind] || 0) + 1;
  const text = Object.entries(counts).map(([kind,n]) => WORK[kind][0] + ' ' + amount(n,WORK[kind][1])).join(', ');
  return text[0] + text.slice(1).toLowerCase();
}
// A long task shows its latest rows; the button above them brings back the rest.
const LATEST = 6;
let shownSteps = [], allSteps = false;
// One row holds what the agent said and the work that followed. Problems and handoffs get their own.
function showSteps(steps) {
  shownSteps = steps;
  const runs = [];
  for (const s of steps) {
    const kind = s.blocked ? 'blocked' : s.ok === false ? 'error' : s.kind;
    const last = runs.at(-1);
    if (!Object.hasOwn(WORK,kind)) runs.push({id:s.id,kind,said:s,items:[]});
    else if (last?.kind === 'say' || last && !last.said) last.items.push(s);
    else runs.push({id:s.id,kind,items:[s]});
  }
  write($('#step-count'),String(steps.length));
  const earlier = $('#earlier-steps'), hidden = Math.max(0,runs.length - LATEST);
  earlier.hidden = !hidden;
  write(earlier,allSteps ? 'Show less' : 'Show ' + hidden + ' earlier');
  sync($('#steps'),allSteps ? runs : runs.slice(-LATEST),r => r.id,() => {
    const el = detail();
    el.firstChild.prepend(create('time'),create('i','step-icon'));
    el.firstChild.querySelector('.label').append(create('span'),create('small'));
    return el;
  },(el,{kind,said,items}) => {
    const s = said || items[0], work = said ? items : items.length > 1 ? items : [];
    const head = el.firstChild, [title,summary] = head.querySelector('.label').children;
    write(head.querySelector('time'),clock.format(new Date(s.at)));
    write(title,said ? (kind === 'say' ? plain(s.text) : s.text) : work.length ? workSummary(work) : s.text);
    write(summary,said && work.length ? workSummary(work) : '');
    const mixed = !said && work.some(item => item.kind !== kind) ? 'run' : kind;
    if (el.dataset.kind !== mixed) {
      el.dataset.kind = mixed;
      head.children[1].replaceChildren(icon({error:'failed',session:'history'}[mixed] || mixed));
    }
    const parts = [...(said || !work.length ? [s] : []),...work];
    const fill = () => {
      if (!el.open) return el.lastChild.replaceChildren();
      sync(el.lastChild,parts,item => item.id,item => item === s && !(work.length && !said) ? create('div','step-text') : stepRow(),
        (row,item) => row.localName === 'details' ? row.show(item) : showOutput(row,item,fill));
    };
    el.ontoggle = e => { if (e.target === el) fill(); };
    fill();
  });
}
// Long output stays out of the document until its own row is opened.
function stepRow() {
  const row = detail();
  row.className = 'step-row';
  row.show = item => {
    write(row.querySelector('.label'),item.text);
    const fill = () => {
      if (!row.open) return row.lastChild.replaceChildren();
      if (!row.lastChild.firstChild) row.lastChild.append(create('div'));
      showOutput(row.lastChild.firstChild,item,fill);
    };
    row.ontoggle = fill;
    fill();
  };
  return row;
}
function showOutput(el,item,again) {
  // Live updates leave step output out, so fetch it once and keep what is shown.
  if (item.detail === undefined) {
    if (!el.firstChild) {
      el.append(create('pre','','Loading…'));
      loadOutput([item],again);
    }
    return;
  }
  if (item.kind === 'say') return markdown(el,item.detail || item.text);
  if (!el.firstChild) el.append(create('pre'));
  write(el.firstChild,item.detail || new Date(item.at).toLocaleString());
}
$('#earlier-steps').onclick = () => {
  allSteps = !allSteps;
  showSteps(shownSteps);
};
async function loadOutput(items,done) {
  const id = selected;
  const full = await bridge.job(id).catch(() => null);
  if (selected !== id) return;
  const output = new Map(full?.steps.map(s => [s.id,s.detail]));
  for (const item of items) item.detail = output.get(item.id) ?? '';
  done();
}
async function showDiff(el) {
  const area = el.lastChild, notable = el.closest('#files'), {project,file:{path,diff}} = el;
  if (!el.open || area.dataset.loaded) return;
  // Only the newest reading may draw: the file or its folder can change meanwhile.
  const read = el.read = {};
  area.dataset.loaded = 'yes';
  if (!area.firstChild) area.textContent = 'Loading…';
  try {
    const {text,error} = diff == null ? await bridge.diff(project,path) : {text:diff};
    if (!el.isConnected || el.read !== read) return;
    if (error) throw new Error(error);
    if (area.source === text && area.querySelector('pre')) return;
    area.source = text;
    if (!text) area.textContent = 'No text changes to show.';
    else if (notable) lineNotes.show(area,diffLines(text),path);
    else area.replaceChildren(diffLines(text));
  } catch (error) {
    if (el.read !== read) return;
    area.textContent = error.message || 'Couldn’t read this file. Reopen it to try again.';
    delete area.dataset.loaded;
  }
  if (notable) lineNotes.place(area,path);
}
// Lines inside a hunk get .at: their number in the new file, or in the old one when they were removed.
function diffLines(text) {
  const pre = create('pre','diff');
  let oldLine, newLine, oldLeft = 0, newLeft = 0;
  for (const line of text.split(/\r?\n/)) {
    const inside = oldLeft > 0 || newLeft > 0, removed = line.startsWith('-');
    const type = !inside && /^(@@|\+\+\+ |--- |diff )/.test(line) ? 'hint' : line.startsWith('+') ? 'plus' : removed ? 'minus' : '';
    const row = create('span',type,line + '\n');
    pre.append(row);
    if (!inside) {
      const hunk = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
      if (hunk) [oldLine,oldLeft,newLine,newLeft] = [+hunk[1],+(hunk[2] ?? 1),+hunk[3],+(hunk[4] ?? 1)];
    } else if (!line.startsWith('\\')) {
      row.at = {line:removed ? oldLine : newLine,removed,quote:line.slice(1)};
      if (type !== 'plus') { oldLine++; oldLeft--; }
      if (!removed) { newLine++; newLeft--; }
    }
  }
  return pre;
}
const tellAbout = (id,text) => alertUser((jobs.get(id)?.title || 'Task') + ' · ' + text);
// An error stays with its task: once another one is open, the notice names the task instead.
async function attemptFor(id,box,action) {
  const problem = create('p');
  if (selected === id) write(box,'');
  const result = await attempt(action,false,problem);
  if (problem.textContent) {
    if (selected === id) write(box,problem.textContent);
    else tellAbout(id,problem.textContent);
  }
  return result;
}
let changesRequest = 0, jobRequest = 0, wtRequest = 0;
const undoButton = create('button','','Undo changes'), undoResult = create('p','muted'), moreFiles = create('p','muted');
undoButton.id = 'undo';
undoButton.type = 'button';
undoButton.hidden = true;
undoResult.setAttribute('role','status');
$('#scope').after(undoButton,undoResult);
$('#files').after(moreFiles);
const names = list => list.slice(0,20).join(', ') + (list.length > 20 ? ' and ' + (list.length - 20) + ' more' : '');
async function undo(path) {
  // What the user looks at now, not what the agent may have done by the time they confirm.
  const id = selected, turn = shownTurn;
  if (turn == null) return;
  if (!await decide(path ? 'Undo changes to this file?' : 'Undo changes?',path ?
    path + ' goes back to how it was before the last turn, your own edits in that time included. A new file is deleted. If it changed again since then, it stays as it is.' :
    'Every file that changed in this folder during the last turn goes back to how it was, your own edits in that time included. New files are deleted. Files that changed again since then stay as they are.','Undo changes')) return;
  undoButton.disabled = true;
  const done = await attemptFor(id,undoResult,() => bridge.undoChanges(id,path,turn));
  undoButton.disabled = false;
  if (selected !== id) return;
  if (done) write(undoResult,[done.restored + (done.restored === 1 ? ' file' : ' files') + ' put back.',
    done.kept.length && 'Left alone: ' + names(done.kept) + '.',
    done.failed.length && 'Could not be written, close them and try again: ' + names(done.failed) + '.'].filter(Boolean).join(' '));
  turnRead = null;
  await showChanges(jobs.get(id));
  if (document.activeElement === document.body) $('#review').focus({preventScroll:true});
}
undoButton.onclick = () => undo();
const [turnButton,allButton] = $('#change-scope').children;
// The last turn is read once and kept until another one ends, not again on every refresh.
let showAll = false, turnRead = null, shownTurn = null;
turnButton.onclick = allButton.onclick = e => {
  showAll = e.currentTarget === allButton;
  if (!showAll) turnRead = null;
  showChanges(jobs.get(selected));
};
// A combined or discarded copy is removed; its work is then in the folder it came from.
function workFolder(j) {
  let folder = j.folder || j.project, owner;
  while ((owner = [...jobs.values()].find(o => o.copy?.path === folder)) && owner.copy.state !== 'open') folder = owner.copy.folder;
  return folder;
}
// Without a last turn there is only the list of all changes.
async function attemptTurn(id) {
  try { return await bridge.turnChanges(id); }
  catch { return null; }
}
async function showChanges(j) {
  const {id,project} = j, target = workFolder(j), place = target !== project && (j.worktree ? 'branch copy' : 'its own copy');
  const request = ++changesRequest;
  if (turnRead?.id !== id) turnRead = {id,answer:attemptTurn(id)};
  let result;
  const turn = await turnRead.answer;
  const byTurn = !!turn?.ok && !showAll;
  if (byTurn) result = {isGit:true,more:turn.more,files:turn.files.map(f => ({...f,additions:f.added,deletions:f.removed}))};
  else {
    try { result = await bridge.changes(target); }
    catch { /* Show the error inline only if this panel is still open. */ }
  }
  if (request !== changesRequest || selected !== id) return;
  $('#change-scope').hidden = !turn?.ok;
  turnButton.setAttribute('aria-pressed',byTurn);
  allButton.setAttribute('aria-pressed',!byTurn);
  shownTurn = byTurn ? turn.turn ?? null : null;
  undoButton.hidden = shownTurn == null || !jobs.get(id)?.undo || isActive(jobs.get(id));
  const list = result?.files || [], files = $('#files');
  write($('#total'),String(list.length + (result?.more || 0)));
  write(moreFiles,result?.more ? 'and ' + result.more + ' more' : '');
  moreFiles.hidden = !result?.more;
  write($('#scope'),!result ? 'Couldn’t load changes.' : !result.isGit ? 'This folder doesn’t track changes.' :
    byTurn ? (list.length ? '' : 'No changes in the last turn.') :
    list.length ? 'Current changes across ' + (place || projectName(project)) :
    place ? 'No uncommitted changes in ' + (j.worktree ? 'this ' : '') + place + '.' : 'No changes in this project.');
  // The same file has another diff and other buttons in the other list.
  if (files.dataset.turn !== String(byTurn)) files.replaceChildren();
  files.dataset.turn = byTurn;
  renderDiffs(files,target,list,null,byTurn);
  lineNotes.follow();
}
const resolveButton = create('button','primary','Ask the agent to resolve');
resolveButton.type = 'button';
resolveButton.hidden = true;
$('#wt-commit-merge').after(resolveButton);
resolveButton.onclick = async () => {
  const j = jobs.get(selected), base = j.worktree.baseBranch;
  resolveButton.disabled = true;
  const sent = await attemptFor(j.id,$('#wt-error'),() => bridge.reply({id:j.id,files:[],text:'Merging this task into the branch "' + base + '" stopped on a conflict, and nothing was merged. ' +
    'In this folder, merge "' + base + '" into the current branch, resolve the conflicts so that both sides keep working, run the tests and commit the merge. ' +
    'Do not change the main project folder.'}));
  resolveButton.disabled = false;
  if (sent && selected === j.id) resolveButton.hidden = true;
};
async function updateWorktree(j) {
  const bar = $('#worktree-bar');
  if (!j?.worktree || !j.folder) {
    bar.hidden = true;
    return;
  }
  bar.hidden = false;
  write($('#wt-branch'), j.worktree.branch || 'task branch');
  // The list refreshes right after a failed merge, which must not hide the reason.
  if (bar.dataset.job !== j.id) {
    write($('#wt-error'), '');
    resolveButton.hidden = true;
    bar.querySelector('.identity')?.remove();
  }
  bar.dataset.job = j.id;
  write($('#wt-status'), 'Checking…');
  $('#wt-commit-merge').hidden = true;
  $('#wt-merge').hidden = false;
  const active = ['running','queued'].includes(j.status);
  $('#wt-merge').disabled = $('#wt-remove').disabled = active;
  if (active) resolveButton.hidden = true;
  const req = ++wtRequest;
  const res = await bridge.worktree({id:j.id, action:'status'}).catch(() => null);
  if (req !== wtRequest || selected !== j.id) return;
  if (!res?.ok) {
    write($('#wt-status'), res?.error || 'Could not check the copy.');
    return;
  }
  if (res.missing) {
    write($('#wt-status'), 'Copy missing');
    $('#wt-merge').disabled = true;
    return;
  }
  const parts = [];
  if (res.uncommitted > 0) parts.push(res.uncommitted + ' uncommitted');
  if (res.unmerged > 0) parts.push(res.unmerged + ' unmerged');
  write($('#wt-status'), parts.length ? parts.join(' · ') : 'Clean and merged');
  if (res.uncommitted > 0) {
    $('#wt-merge').hidden = true;
    $('#wt-commit-merge').hidden = false;
    $('#wt-commit-merge').disabled = active;
  }
}
$('#wt-open-changes').onclick = () => {
  const j = jobs.get(selected);
  if (!j?.folder) return;
  $('#changes').scrollIntoView({block:'nearest',behavior:'smooth'});
  showChanges(j);
};
async function runWorktreeMerge(action) {
  const j = jobs.get(selected);
  if (!j?.worktree) return;
  $('#wt-merge').disabled = $('#wt-commit-merge').disabled = resolveButton.hidden = true;
  $('#worktree-bar .identity')?.remove();
  write($('#wt-error'), '');
  let res;
  try { res = await bridge.worktree({id:j.id, action}); }
  catch (err) { res = {ok:false, error:err.message || 'Merge failed.'}; }
  if (selected !== j.id) {
    if (!res?.ok) tellAbout(j.id,res?.error || 'Could not merge.');
    return;
  }
  $('#wt-merge').disabled = $('#wt-commit-merge').disabled = false;
  if (res?.needsCommit) {
    $('#wt-merge').hidden = true;
    $('#wt-commit-merge').hidden = false;
    write($('#wt-error'), res.error || 'Uncommitted changes need to be committed first.');
    return;
  }
  if (res?.needsIdentity) {
    write($('#wt-error'), res.error);
    askIdentity($('#worktree-bar'),j.project,res,() => runWorktreeMerge(action));
    return;
  }
  if (!res?.ok) {
    resolveButton.hidden = !res?.conflict || !canSend(jobs.get(j.id));
    const extra = res?.conflict ? (res.verified ? ' Main folder verified unchanged.' : ' Check the main folder in Git before continuing.') : '';
    write($('#wt-error'), (res?.error || 'Could not merge.') + extra);
    return;
  }
  $('#wt-commit-merge').hidden = true;
  $('#wt-merge').hidden = false;
  write($('#wt-status'), res.alreadyMerged ? 'Already merged' : 'Merged into ' + (res.branch || 'main branch'));
  showChanges(j);
}
$('#wt-merge').onclick = () => runWorktreeMerge('merge');
$('#wt-commit-merge').onclick = () => runWorktreeMerge('commitAndMerge');
$('#wt-remove').onclick = async () => {
  const j = jobs.get(selected);
  if (!j?.worktree) return;
  write($('#wt-error'), '');
  let res;
  try { res = await bridge.worktree({id:j.id, action:'remove'}); }
  catch (err) { res = {ok:false, error:err.message || 'Could not remove copy.'}; }
  if (selected !== j.id) {
    if (!res?.ok) tellAbout(j.id,res?.error || 'Could not remove branch copy.');
    return;
  }
  if (res?.needsConfirm) {
    const parts = [];
    if (res.uncommitted > 0) parts.push(res.uncommitted + (res.uncommitted === 1 ? ' uncommitted change' : ' uncommitted changes'));
    if (res.unmerged > 0) parts.push(res.unmerged + (res.unmerged === 1 ? ' unmerged commit' : ' unmerged commits'));
    if (res.ignored > 0) parts.push('files that Git ignores');
    const detail = 'This branch copy holds ' + (parts.join(' and ') || 'unsaved work') + '. Removing it deletes only the copy folder; the Git branch will be kept.';
    if (!await decide('Remove branch copy?', detail, 'Remove copy')) return;
    res = await attemptFor(j.id, $('#wt-error'), () => bridge.worktree({id:j.id, action:'confirmRemove'}));
  } else if (!res?.ok) {
    write($('#wt-error'), res?.error || 'Could not remove branch copy.');
    return;
  }
  if (res?.ok) await refresh();
};
function renderDiffs(parent,project,list,checkbox,canUndo) {
  sync(parent,list,f => f.path,f => {
    const el = detail();
    el.firstChild.prepend(icon('file'));
    el.firstChild.append(create('span','plus'),create('span','minus'));
    el.ontoggle = () => showDiff(el);
    if (!checkbox && !canUndo) return el;
    const row = create('div',canUndo ? 'patch undoable' : 'patch');
    if (canUndo) {
      const button = create('button','','Undo');
      button.type = 'button';
      button.setAttribute('aria-label','Undo ' + f.path);
      button.onclick = () => undo(f.path);
      row.append(el,button);
    } else row.append(checkbox(f.path),el);
    return row;
  },(row,f) => {
    const el = checkbox ? row.lastChild : canUndo ? row.firstChild : row;
    el.file = f;
    el.project = project;
    if (canUndo) row.lastChild.hidden = shownTurn == null || isActive(jobs.get(selected));
    const head = el.firstChild;
    head.title = f.path + ' · ' + f.status;
    write(head.querySelector('.label'),f.path);
    write(head.querySelector('.plus'),f.additions == null ? '' : '+' + f.additions);
    write(head.querySelector('.minus'),f.deletions == null ? '' : '−' + f.deletions);
    const revision = [project,f.status,f.additions,f.deletions].join('/');
    // The same counts can hide a different edit, so a diff is read again each time.
    if (el.revision !== revision || el.lastChild.dataset.loaded) {
      el.revision = revision;
      delete el.lastChild.dataset.loaded;
      el.read = null;
      showDiff(el);
    }
  });
}
const roleName = j => [j.role && ({manager:'Manager',reviewer:'Reviewer'}[j.role] || 'Worker'),j.team].filter(Boolean).join(' · ');
const compact = new Intl.NumberFormat('en',{notation:'compact',maximumSignificantDigits:3});
const tokenText = n => n ? compact.format(n).replace('K','k') + ' tokens' : '';
const took = ms => ms < 60000 ? Math.max(1,Math.round(ms/1000)) + ' s' : Math.round(ms/60000) + ' min';
const facts = j => [tokenText((j.usage?.input || 0) + (j.usage?.output || 0)),j.ended && took(date(j.ended) - date(j.started))].filter(Boolean).join(' · ');
const costText = n => !(n > 0) ? '' : n < .01 ? '<$0.01' : '$' + n.toFixed(2);
const contextUse = j => j.context?.size > 0 && j.context.used > 0 ? Math.min(100,Math.round(j.context.used/j.context.size*100)) : 0;
function showFacts(j,loading) {
  const [numbers,cost,context] = $('#facts').children, used = contextUse(j);
  // A subagent also shows how long it worked, like its card.
  write(numbers,j.role ? facts(j) : tokenText((j.usage?.input || 0) + (j.usage?.output || 0)));
  write(cost,costText(j.usage?.costUsd));
  write(context,used < 50 ? '' : 'Context ' + used + '%');
  context.classList.toggle('high',used >= 85);
  $('#facts').hidden = loading || !$('#facts').textContent;
}
const isActive = j => j.status === 'running' || j.status === 'queued';
const copyLabel = j => j.copy?.state !== 'open' ? '' : isActive(j) ? 'Own copy' : 'Not combined';
let copyDone = null;
function showCopy(j) {
  const label = copyLabel(j);
  if (isActive(j)) copyDone = null;
  const state = label || {combined:'Combined',discarded:'Discarded'}[j.copy?.state] || '';
  $('#copy').hidden = !state;
  write($('#copy-state'),state);
  $('#copy .wt-actions').hidden = label !== 'Not combined';
  if (copyDone !== j.id) write($('#copy-result'),'');
}
async function combine(discard) {
  const id = selected, buttons = $('#copy .wt-actions').children;
  if (discard && !await decide('Discard this copy?','The changes this agent made in its own copy are deleted.','Discard')) return;
  for (const b of buttons) b.disabled = true;
  const done = await attemptFor(id,$('#copy-error'),() => bridge.combine(discard ? {id,discard:true} : {id}));
  for (const b of buttons) b.disabled = false;
  if (selected !== id || !done) return;
  copyDone = id;
  write($('#copy-result'),discard ? '' : [amount(done.files.length,'file') + ' combined.',
    done.conflicts.length && 'Resolve the conflicts in ' + names(done.conflicts) + '.',
    done.ignored?.length && 'Not brought over: ' + names(done.ignored) + '.'].filter(Boolean).join(' '));
  await loadTask(id,true);
  if (selected === id && document.activeElement === document.body) $('#review').focus({preventScroll:true});
}
$('#copy-combine').onclick = () => combine(false);
$('#copy-discard').onclick = () => combine(true);
// Asked once per project. "No thanks" saves an empty command, so there is nothing more to ask.
const lacksCheck = j => j.source === 'app' && !j.subagent && !j.readOnly && !isActive(j) && !j.check && !!j.filesChanged?.length &&
  data.settings.projects?.[j.project]?.checkCommand == null;
async function offerCheck(j) {
  const offer = $('#check-offer');
  if (!lacksCheck(j)) { offer.hidden = true; return; }
  const hint = await bridge.checkHint(j.project).catch(() => null);
  if (selected !== j.id) return;
  const command = hint?.command || '';
  offer.hidden = !command || !lacksCheck(jobs.get(j.id) || j);
  if (offer.hidden) return;
  write(offer.querySelector('span'),'Run ' + command + ' after each change?');
  const save = async checkCommand => {
    const result = await attemptFor(j.id,offer.querySelector('.error'),() => bridge.projectSettings({project:j.project,values:{checkCommand}}));
    if (!result) return;
    data.settings = result.settings;
    if (selected === j.id) offer.hidden = true;
  };
  $('#check-use').onclick = () => save(command);
  $('#check-no').onclick = () => save('');
}
let shownCheck;
function showCheck(j) {
  offerCheck(j);
  const c = shownCheck = j.check, bad = c?.state === 'failed' || c?.state === 'timeout';
  $('#check').hidden = !c;
  if (!c) return;
  const state = $('#check-state'), tone = {running:'running',passed:'done',stopped:'stopped'}[c.state] || 'failed';
  if (state.dataset.state !== c.state) {
    state.dataset.state = c.state;
    state.className = 'state ' + tone;
    state.replaceChildren(icon(tone === 'stopped' ? 'stop' : tone),{running:'Checking…',passed:'Checks passed',failed:'Checks failed',
      timeout:'Checks took too long',stopped:'Checks stopped'}[c.state] || 'Checks failed');
  }
  state.title = c.command || '';
  write($('#check-note'),c.state === 'running' ? '' : [c.ms && took(c.ms),c.flaky && 'after a retry'].filter(Boolean).join(' · '));
  $('#check-stop').hidden = c.state !== 'running';
  $('#check-send').hidden = !bad || isActive(j) || !canSend(j);
  const tests = c.testsChanged || [];
  write($('#check-tests'),tests.length ? 'Tests changed: ' + names(tests) : '');
  $('#check-output').hidden = !c.output;
  write($('#check-output pre'),c.output || '');
}
// The end of the output is what matters.
$('#check-output').ontoggle = () => { const pre = $('#check-output pre'); pre.scrollTop = pre.scrollHeight; };
$('#check-stop').onclick = async e => {
  const button = e.currentTarget, id = selected;
  button.disabled = true;
  await attemptFor(id,$('#check-error'),() => bridge.stopCheck(id));
  button.disabled = false;
};
$('#check-send').onclick = async e => {
  const button = e.currentTarget, id = selected, {state,command,output = ''} = shownCheck;
  button.disabled = true;
  await attemptFor(id,$('#check-error'),() => bridge.reply({id,files:[],text:['The checks ' + (state === 'timeout' ? 'took too long' : 'failed') + ': ' + command,
    output.trim(),'Fix the cause. Do not weaken the checks.'].filter(Boolean).join('\n\n')}));
  button.disabled = false;
};
function updateFamilyLinks(j) {
  const parentSec = $('#parent-link');
  const parentJob = j.parentId && j.parentId !== j.id ? jobs.get(j.parentId) : null;
  parentSec.hidden = !parentJob;
  if (parentJob) {
    const btn = create('button');
    btn.type = 'button';
    btn.append(mark(parentJob.agent), create('span', '', 'Parent: ' + parentJob.title));
    btn.onclick = () => openTask(parentJob.id);
    parentSec.replaceChildren(btn);
  } else {
    parentSec.replaceChildren();
  }
  const subSec = $('#subagents-section');
  // The task list shows each of them.
  const children = [...jobs.values()].filter(c => c.parentId === j.id && c.id !== j.id);
  subSec.hidden = !children.length;
  const running = children.filter(c => c.status === 'running').length;
  write($('#subagent-total'),children.length + (running ? ' · ' + running + ' running' : ''));
}
function updateHeading(j, loading) {
  const title = $('#title');
  // Keep the full text during reloads. Task summaries can truncate the prompt.
  if (loading && title.textContent) return;
  const appTask = j.source === 'app' && !j.subagent;
  const prompt = loading ? '' : j.prompt.trim();
  const expand = !appTask && prompt.startsWith(j.title.replace(/…$/,''));
  write(title,expand ? prompt : j.title || prompt);
  title.classList.toggle('long',title.textContent.length > 140);
  const original = $('#original-prompt');
  original.hidden = !appTask || !prompt || prompt === title.textContent.trim();
  write($('#original-prompt p'),original.hidden ? '' : j.prompt);
}
function showApproval(j,need) {
  const actions = $('#approval-actions');
  write($('#approval p'),need.reason || agentName(j.agent) + ' wants to use ' + need.tool + '.');
  write($('#asked'),need.tool + '\n' + need.command);
  write($('#asked-rule'),'“Always allow” saves ' + need.rule + ' for this project.');
  $('#asked-rule').hidden = !need.rule;
  // Updates arrive several times a second. New buttons each time would lose a click.
  // Agents number their requests from the start again in each task.
  const key = j.id + '/' + need.id;
  if (actions.dataset.request === key) return;
  actions.dataset.request = key;
  $('.approval-details').scrollTop = 0;
  actions.replaceChildren(...[['Allow once','once'],...(need.rule ? [['Always allow','always']] : []),['Deny','deny']].map(([label,choice]) => {
    const button = create('button',choice === 'once' ? 'primary' : '',label);
    button.type = 'button';
    button.onclick = async () => {
      for (const b of actions.children) b.disabled = true;
      if (!await attempt(() => bridge.answerPermission({id:j.id,request:need.id,choice}))) {
        for (const b of actions.children) b.disabled = false;
      }
    };
    return button;
  }));
}
function review(j, loading = false) {
  write($('#by'),[roleName(j),modelName(j),j.effort && j.effort[0].toUpperCase() + j.effort.slice(1)].filter(Boolean).join(' · '));
  write($('#where'),projectName(j.project));
  updateHeading(j,loading);
  stateLabel($('#status'),j);
  write($('#elapsed'),idle(j) || age(j));
  showFacts(j,loading);
  updateFamilyLinks(j);
  if (loading) $('#check').hidden = $('#check-offer').hidden = $('#plan').hidden = $('#copy').hidden = true;
  $('#stall-warning').hidden = !j.stuck || !!j.need || loading;
  if (j.stuck) write($('#stall-warning span'),j.stuck.message);
  const need = needsYou(j) && j.need;
  const approval = need?.kind === 'approval';
  const approvalCard = $('#approval');
  if (!approval && !approvalCard.hidden) delete $('#approval-actions').dataset.request;
  approvalCard.hidden = !approval;
  $('#question').hidden = !need || approval;
  const limitActions = $('#limit-actions');
  limitActions.hidden = true;
  write($('#limit-error'), '');
  if (approval) showApproval(j,need);
  else if (need) {
    const h = $('#question h2');
    const isLimit = need.kind === 'limit';
    if (h.dataset.kind !== need.kind) {
      h.dataset.kind = need.kind;
      h.replaceChildren(icon(isLimit ? 'limit' : need.kind),
        isLimit ? 'Usage limit reached' : 'Needs a choice');
    }
    write($('#question p'),loading ? '' : need.text);
    if (isLimit && !loading) {
      limitActions.replaceChildren();
      const waitLabel = need.resetsAt && date(need.resetsAt) > Date.now()
        ? 'Wait (resets ' + localTime(need.resetsAt) + ')' : 'Wait';
      const waitBtn = create('button', 'primary', waitLabel);
      waitBtn.type = 'button';
      waitBtn.disabled = !need.resetsAt;
      waitBtn.onclick = async () => {
        const res = await attemptFor(j.id, $('#limit-error'), () => bridge.limitChoice({id:j.id, choice:'wait'}));
        if (res?.ok) refresh();
      };
      const anotherBtn = create('button', '', 'Use another model');
      anotherBtn.type = 'button';
      anotherBtn.onclick = () => chatOptions.switchAtLimit(j,limitActions);
      const stopBtn = create('button', '', 'Stop');
      stopBtn.type = 'button';
      stopBtn.onclick = async () => {
        const res = await attemptFor(j.id, $('#limit-error'), () => bridge.limitChoice({id:j.id, choice:'stop'}));
        if (res?.ok) refresh();
      };
      limitActions.append(waitBtn, anotherBtn, stopBtn);
      limitActions.hidden = false;
    }
    $('#read-only').hidden = isLimit || canSend(j);
    write($('#read-only'),j.source === 'terminal' ? 'Reply in the window where you started this task.' : 'This task can’t accept replies. Start a new task to continue.');
  }
  const reply = $('#reply');
  const wasHidden = reply.hidden;
  reply.hidden = !canSend(j);
  remark($('#author .mark'),j.agent);
  chatOptions.show(j,!reply.hidden);
  lineNotes.allow(canSend(j));
  if (wasHidden && !reply.hidden && message.value) grow(message);
  $('#message').placeholder = need ? 'Write your reply' : j.status === 'running' ? 'Send a message while it works' : 'Send a message';
  $('#message').setAttribute('aria-label',$('#message').placeholder);
  const queued = j.status === 'queued';
  $('#continue').hidden = !j.interrupted || isActive(j) || !canSend(j);
  $('#retry').hidden = !['failed','stopped'].includes(j.status);
  $('#task-menu').hidden = !['done','failed','stopped','needs-you'].includes(j.status);
  $('#stop').hidden = j.status !== 'running' && !queued;
  write($('#stop span'),queued ? 'Cancel' : 'Stop');
  $('#stop').disabled = j.source !== 'app';
  $('#stop').title = $('#stop').disabled ? 'Only tasks started here can be stopped here.' : queued ? 'Cancel this task' : 'Stop this task';
  $('#loading').hidden = !loading;
  $('#activity').hidden = loading;
  if (loading) $('#conversation').hidden = true;
  $('#outcome').hidden = loading || (!!need && (!j.result || j.result === need.text));
  if (loading) return;
  write($('#outcome h2'),j.status === 'running' || queued ? 'Now' : 'Result');
  markdown($('#result'),queued ? preview(j) : j.result || preview(j));
  showConversation(j,jobSearch.value);
  showSteps(j.steps);
  showCheck(j);
  showCopy(j);
  $('#plan').hidden = !j.plan?.text;
  markdown($('#plan div'),j.plan?.text || '');
}
$('#stall-warning button').onclick = () => {
  allSteps = true;
  showSteps(shownSteps);
  const item = [...document.querySelectorAll('#steps [data-kind=error]')].at(-1);
  if (!item) return;
  item.open = true;
  item.firstChild.focus({preventScroll:true});
  item.scrollIntoView({block:'start'});
};
function clearDetails() {
  markdown($('#result'),'');
  $('#question p').textContent = '';
  allSteps = false;
  $('#steps').replaceChildren();
  $('#step-count').textContent = '';
}
// A task already on screen is updated in place, which keeps open steps and the scroll position.
async function loadTask(id,shown = false) {
  const request = ++jobRequest;
  if (!shown) {
    clearDetails();
    write($('#loading'),'Loading task…');
    review(jobs.get(id),true);
  }
  let full;
  try { full = await bridge.job(id); }
  catch { /* Missing and unreadable records have the same recovery. */ }
  if (selected !== id || request !== jobRequest) return;
  if (full?.id !== id || !Array.isArray(full.steps)) {
    if (shown) review(jobs.get(id));
    else write($('#loading'),'Couldn’t load this task. Reopen it to try again.');
    return;
  }
  review(full);
}
const progress = j => JSON.stringify([j.status,j.lastActivity,j.result,j.need?.text,j.check?.state,j.check?.at,j.plan?.at,j.copy?.state,
  j.usage,j.context,j.interrupted,j.next]);
function updateTask(previous) {
  const j = jobs.get(selected);
  if (!j || j === previous) return;
  if (previous && (isActive(previous) && !isActive(j) || JSON.stringify(previous.undo) !== JSON.stringify(j.undo))) turnRead = null;
  if (isActive(j)) {
    undoButton.hidden = true;
    if (previous && !isActive(previous)) write(undoResult,'');
  }
  if (j.status === 'running') {
    ++jobRequest;
    review(j);
  } else if (!previous || progress(j) !== progress(previous)) {
    loadTask(selected,$('#loading').hidden);
  }
}
function clearPanel() {
  ++jobRequest;
  ++changesRequest;
  ++wtRequest;
  clearDetails();
  write($('#title'),'');
  conversationView = null;
  $('#conversation').replaceChildren();
  $('#original-prompt').open = false;
  $('#original-prompt').hidden = true;
  write($('#original-prompt p'),'');
  lineNotes.close();
  $('#plan').open = $('#check-output').open = false;
  $('#plan').hidden = $('#check').hidden = $('#check-offer').hidden = $('#copy').hidden = $('#change-scope').hidden = true;
  copyDone = turnRead = shownTurn = null;
  undoButton.hidden = true;
  write(undoResult,'');
  // A call for the task just left may still run; the next task's buttons don't wait for it.
  for (const button of [undoButton,resolveButton,$('#check-stop'),$('#check-send'),$('#continue'),...$('#copy .wt-actions').children]) button.disabled = false;
  write($('#check-error'),'');
  write($('#check-offer .error'),'');
  write($('#copy-error'),'');
  $('#files').replaceChildren();
  $('#message').value = '';
  $('#worktree-bar').hidden = true;
  $('#parent-link').hidden = true;
  $('#parent-link').replaceChildren();
  $('#subagents-section').hidden = true;
  write($('#wt-error'),'');
  write($('#limit-error'),'');
  attachments.reply.close();
}
function openTask(id) {
  const j = jobs.get(id);
  if (!j) return;
  welcomeView.hide();
  settingsView.close();
  if (selected !== id) {
    rows.get(selected)?.setAttribute('aria-pressed',false);
    clearPanel();
    selected = id;
    finishedButton();
    rows.get(id)?.setAttribute('aria-pressed',true);
    $('aside').hidden = false;
    teamView.refresh();
    $('#author').replaceChildren(mark(j.agent));
    $('#message').value = drafts.get(id) || '';
    attachments.reply.render();
    lineNotes.render();
    $('#total').textContent = '';
    $('#scope').textContent = 'Loading…';
    const ed = editorInfo();
    write($('#open'), 'Open in ' + ed.name);
    loadTask(id);
    updateWorktree(j);
    grow($('#message'));
    $('#review').scrollTop = 0;
    showChanges(j);
    gitView.count(filter || openProject());
    layout();
  }
  rows.get(id)?.scrollIntoView({block:'nearest'});
  if (narrow.matches || j.need) (j.need && canSend(j) ? message : $('#close')).focus();
}
function closeTask(restore = true) {
  if (selected == null) return;
  const row = rows.get(selected);
  row?.setAttribute('aria-pressed',false);
  const closed = selected;
  selected = null;
  teamView.refresh();
  clearPanel();
  $('aside').hidden = true;
  gitView.count(filter || openProject());
  layout();
  if (restore && !teamView.focus(closed)) (view === 'tasks' ? row || promptBox : $('#tabs [aria-selected=true]')).focus({preventScroll:true});
}
$('#close').onclick = () => closeTask();
$('#open-team').onclick = () => teamView.show(selected);
$('#open').onclick = () => {
  const j = jobs.get(selected);
  if (!j) return;
  const ed = editorInfo();
  attempt(() => bridge.openIn(workFolder(j), ed.id));
};
$('#stop').onclick = () => attempt(() => bridge.stop(selected));
$('#continue').onclick = async e => {
  const button = e.currentTarget, id = selected;
  button.disabled = true;
  const sent = await attemptFor(id,attachments.reply.error,() => bridge.reply({id,files:[],text:'Continue where you stopped. Check first what is already done.'}));
  button.disabled = false;
  if (sent && selected === id) ($('#reply').hidden ? $('#close') : message).focus();
};
$('#retry').onclick = async () => {
  const id = selected;
  const job = await attempt(() => bridge.job(id));
  if (selected !== id) return;
  if (!job?.prompt) return alertUser('Couldn’t find the original task. Open a new task to try again.');
  if (!data.projects.some(p => p.path === job.project)) return alertUser('Open this project folder again to retry the task.');
  if ((promptBox.value || attachments.composer.active()) &&
      !await decide('Replace your draft?', 'The original task will replace the text and attachments in the composer.', 'Replace')) return;
  if (!await chooseProject(job.project,'tasks')) return;
  // The same agent tries again, not whichever was picked last.
  const agent = visibleAgents().find(a => a.id === job.agent && a.available);
  if (agent?.models.some(m => m.id === job.model)) remember(job.agent,job.model,job.autoEffort ? '' : job.effort || '');
  attachments.composer.sent(attachments.composer.ids());
  promptBox.value = job.prompt;
  savePrompt();
  promptBox.focus();
  grow(promptBox);
};
const message = $('#message');
message.oninput = () => {
  // Deleting first keeps the newest drafts when the list is cut.
  drafts.delete(selected);
  if (message.value) drafts.set(selected,message.value);
  saveMap('replies',drafts);
  grow(message);
};
const sending = new Set();
// Finished tasks continue, running ones get the message while they work.
function canSend(j) {
  if (j?.need?.kind === 'approval' || j?.need?.kind === 'limit') return false;
  return j?.source === 'app' && j.status === 'running' ? !j.need : !!j?.canReply;
}
$('#reply').onsubmit = async event => {
  event.preventDefault();
  const id = selected, text = message.value.trim();
  if (sending.has(id) || attachments.reply.pending() || !canSend(jobs.get(id))) return;
  // A note that is still being typed goes along.
  lineNotes.close();
  const notes = lineNotes.list(id), files = attachments.reply.ids();
  if (!text && !notes.length && !files.length) return message.focus();
  sending.add(id);
  const result = await attemptFor(id,attachments.reply.error,() => bridge.reply({id,...chatOptions.values(id),text:[text,...notes.map(lineNotes.text)].filter(Boolean).join('\n\n') || attachments.alone,files}));
  sending.delete(id);
  if (result?.ok) {
    attachments.reply.sent(files,id);
    lineNotes.sent(id,notes);
  }
  if (result?.ok && (drafts.get(id) || '').trim() === text) {
    drafts.delete(id);
    saveMap('replies',drafts);
    if (id === selected) {
      message.value = '';
      message.style.height = '';
      if ($('#reply').hidden) $('#close').focus();
    }
  }
};
