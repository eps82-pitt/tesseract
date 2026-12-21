'use strict';
const gitView = (() => {
  const countLabel = $('#change-count'), patches = $('#patches'), status = $('#git-status');
  const message = $('#commit-message'), error = $('#git-error'), result = $('#git-result');
  const commit = $('#commit'), push = $('#push'), branch = $('#new-branch');
  const messages = new Map(), pending = new Map();
  let project, counted, state, request = 0, timer;
  const secret = path => /(^|\/)(\.env[^/]*|[^/]*\.pem|credentials[^/]*\.json)$/i.test(path);
  const chosen = () => [...patches.querySelectorAll('input:checked')].map(box => box.value);
  function controls() {
    const total = chosen().length;
    const working = pending.has(project);
    write($('#checked'),total + ' selected');
    const blocked = !state?.isGit || working || state.merging || state.rebasing || state.inProgress;
    commit.disabled = !!blocked || !total || !message.value.trim() || state.detached;
    branch.disabled = !!blocked;
    push.disabled = working || !state?.isGit || state.detached || (!state.ahead && !!state.upstream);
    $('#refresh-git').disabled = working;
  }
  function checkbox(path) {
    const box = create('input');
    box.type = 'checkbox';
    box.value = path;
    box.checked = !secret(path);
    box.title = 'Include ' + path + (box.checked ? '' : ' · May contain secrets');
    box.setAttribute('aria-label',box.title);
    box.onchange = controls;
    return box;
  }
  function showCount(files) {
    write(countLabel,files?.length ? String(files.length) : '');
  }
  async function count(path,force = false) {
    if (path === counted && !force) return;
    if (path !== counted) showCount();
    counted = path;
    if (!path || view === 'changes') return;
    const id = ++request;
    try {
      const response = await bridge.changes(path);
      if (id === request) showCount(response.files);
    } catch { /* The Changes tab shows the full error when opened. */ }
  }
  async function refresh(manual = false) {
    if (!project) return count(filter || currentProject,true);
    const id = ++request;
    if (manual) {
      write(result,'');
      write(error,'');
    }
    const problem = create('p');
    const response = await attempt(() => bridge.gitState(project),false,problem);
    if (id !== request) return;
    state = response;
    if (!state) { write(status,problem.textContent); controls(); return; }
    const files = state.files || [];
    showCount(files);
    write($('#branch'),state.detached ? 'No active branch' : state.branch || projectName(project));
    $('#branch').title = $('#branch').textContent;
    $('#publish').hidden = branch.hidden = !state.isGit;
    write($('#push span'),String(state.ahead || 0));
    push.title = (state.ahead || 0) + ' commits waiting to be pushed';
    const notes = [];
    if (!state.isGit) notes.push('This folder doesn’t track changes with Git.');
    else {
      if (state.merging || state.rebasing || state.inProgress) notes.push('Finish the merge or rebase before committing or switching branches.');
      if (state.detached) notes.push('Create a branch before committing or pushing changes.');
      if (state.behind) notes.push('The remote branch is ahead by ' + state.behind + (state.behind === 1 ? ' commit.' : ' commits.'));
      if (files.some(f => secret(f.path))) notes.push('Some files may contain secrets. Check them before including them.');
      if (!files.length) notes.push('No changes yet');
    }
    write(status,notes.join(' '));
    if (manual) for (const el of patches.querySelectorAll('details')) el.revision = null;
    renderDiffs(patches,project,files,checkbox);
    controls();
  }
  function schedule() {
    if (!timer) timer = setTimeout(() => { timer = null; refresh(); },1200);
  }
  async function publish(action) {
    if (pending.has(project) || !state) return;
    const path = project, files = chosen(), text = message.value;
    const committing = action === commit;
    if (committing && files.some(secret)) {
      const names = files.filter(secret).join(', ');
      if (!await decide('Include possible secrets?',names + ' may contain passwords or private keys. Anyone with access to this repository could see them.', 'Commit anyway')) return;
    }
    const urlBeforePush = state.pullRequestUrl;
    pending.set(path,committing ? 'Committing…' : 'Pushing…');
    ++request;
    controls();
    write(error,'');
    write(result,pending.get(path));
    const problem = create('p');
    const response = await attempt(() => committing ? bridge.commit({project:path,files,message:text}) : bridge.push(path),false,problem);
    pending.delete(path);
    if (response?.ok && committing && messages.get(path) === text) messages.delete(path);
    if (project !== path) {
      if (!response?.ok) alertUser(projectName(path) + ' · ' + problem.textContent);
      return refresh();
    }
    write(error,problem.textContent);
    write(result,'');
    if (response?.ok) {
      if (committing && message.value === text) message.value = '';
      write(result,committing ? 'Changes committed.' : 'Pushed to the remote branch.');
      const url = response.pullRequestUrl || urlBeforePush;
      if (!committing && /^https:\/\/github\.com\/[^/]+\/[^/]+\/compare\//.test(url)) {
        result.append(' ',external(url,'Open pull request'));
      }
      if (jobs.get(selected)?.project === path) refreshChanges();
    }
    await refresh();
  }
  message.oninput = () => {
    if (message.value) messages.set(project,message.value);
    else messages.delete(project);
    controls();
  };
  push.onclick = commit.onclick = e => publish(e.currentTarget);
  branch.onclick = () => newProject(project);
  $('#refresh-git').onclick = () => refresh(true);
  addEventListener('focus',() => { if (data) schedule(); });
  function open(path) {
    project = counted = path;
    write(result,pending.get(path) || '');
    message.value = messages.get(path) || '';
    write($('#branch'),projectName(path));
    write(status,'Loading changes…');
    controls();
    return refresh();
  }
  function leave() {
    ++request;
    project = state = null;
    patches.replaceChildren();
    write(error,'');
    write(result,'');
  }
  return {open,leave,count,refresh,schedule};
})();
