'use strict';
// Git needs these once. They are saved for this repository only.
function askIdentity(parent,project,known,done) {
  parent.querySelector('.identity')?.remove();
  const form = create('form','identity tools'), error = create('p','error'), save = create('button','primary','Save and commit');
  error.setAttribute('role','alert');
  const [name,email] = [['Your name',known.name],['Email',known.email]].map(([label,value]) => {
    const input = create('input','key-input');
    input.placeholder = label;
    input.setAttribute('aria-label',label);
    input.value = value || '';
    return input;
  });
  form.append(name,email,save,error);
  form.onsubmit = async e => {
    e.preventDefault();
    save.disabled = true;
    const saved = await attempt(() => bridge.setIdentity({project,name:name.value,email:email.value}),false,error);
    save.disabled = false;
    if (!saved || !form.isConnected) return;
    form.remove();
    done();
  };
  parent.append(form);
  (name.value ? email : name).focus();
}
const gitView = (() => {
  const countLabel = $('#change-count'), patches = $('#patches'), status = $('#git-status');
  const message = $('#commit-message'), error = $('#git-error'), result = $('#git-result');
  const commit = $('#commit'), push = $('#push'), branch = $('#new-branch');
  const pull = create('button','','Pull'), more = create('p','muted');
  pull.id = 'pull';
  push.before(pull);
  patches.after(more);
  const messages = savedMap('commits'), pending = new Map(), unticked = new Map(), rejected = new Set();
  let project, counted, state, request = 0, timer;
  const secret = path => /(^|\/)(\.env[^/]*|[^/]*\.pem|credentials[^/]*\.json)$/i.test(path);
  const chosen = () => [...patches.querySelectorAll('input:checked')].map(box => box.value);
  function controls() {
    const total = chosen().length;
    const working = pending.has(project);
    write($('#checked'),total + (state?.more ? ' of ' + (state.files.length + state.more) : '') + ' selected');
    const blocked = !state?.isGit || working || state.merging || state.rebasing || state.inProgress;
    commit.disabled = !!blocked || !total || !message.value.trim() || state.detached;
    branch.disabled = !!blocked;
    push.disabled = working || !state?.isGit || state.detached || (!state.ahead && !!state.upstream) || !state.remote;
    pull.hidden = !state?.isGit || !state.upstream || (!state.behind && !rejected.has(project));
    pull.disabled = !!blocked || state.detached;
    $('#refresh-git').disabled = working;
  }
  function checkbox(path) {
    const box = create('input');
    box.type = 'checkbox';
    box.value = path;
    box.checked = !secret(path) && !unticked.get(project)?.has(path);
    box.title = 'Include ' + path + (secret(path) ? ' · May contain secrets' : '');
    box.setAttribute('aria-label',box.title);
    box.onchange = () => {
      if (!unticked.has(project)) unticked.set(project,new Set());
      unticked.get(project)[box.checked ? 'delete' : 'add'](path);
      controls();
    };
    return box;
  }
  function showCount(list) {
    write(countLabel,list?.files?.length ? String(list.files.length + (list.more || 0)) : '');
  }
  async function count(path,force = false) {
    if (path === counted && !force) return;
    if (path !== counted) showCount();
    counted = path;
    if (!path || view === 'changes') return;
    const id = ++request;
    try {
      const response = await bridge.changes(path);
      if (id === request) showCount(response);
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
    showCount(state);
    write($('#branch'),state.detached ? 'No active branch' : state.branch || projectName(project));
    $('#branch').title = $('#branch').textContent;
    $('#publish').hidden = branch.hidden = !state.isGit;
    write($('#push span'),String(state.ahead || 0));
    push.title = state.remote ? (state.ahead || 0) + ' commits waiting to be pushed' : 'This project has no remote repository to push to.';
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
    // A file that is no longer changed counts as new when it changes again.
    if (state.isGit && !state.more) {
      const listed = new Set(files.map(f => f.path));
      for (const path of unticked.get(project) || []) if (!listed.has(path)) unticked.get(project).delete(path);
    }
    renderDiffs(patches,project,files,checkbox);
    write(more,state.more ? 'and ' + state.more + ' more' : '');
    more.hidden = !state.more;
    controls();
  }
  function schedule() {
    if (!timer) timer = setTimeout(() => { timer = null; refresh(); },1200);
  }
  async function publish(action) {
    if (pending.has(project) || !state) return;
    const path = project, files = chosen(), text = message.value;
    const committing = action === commit, pulling = action === pull;
    if (committing && files.some(secret)) {
      const names = files.filter(secret).join(', ');
      if (!await decide('Include possible secrets?',names + ' may contain passwords or private keys. Anyone with access to this repository could see them.', 'Commit anyway')) return;
    }
    const urlBeforePush = state.pullRequestUrl;
    pending.set(path,committing ? 'Committing…' : pulling ? 'Pulling…' : 'Pushing…');
    $('#publish .identity')?.remove();
    ++request;
    controls();
    write(error,'');
    write(result,pending.get(path));
    const problem = create('p');
    let answer;
    const response = await attempt(async () => answer = await (committing ? bridge.commit({project:path,files,message:text}) :
      pulling ? bridge.pull(path) : bridge.push(path)),false,problem);
    pending.delete(path);
    if (answer?.rejected) rejected.add(path);
    else if (response?.ok && !committing) rejected.delete(path);
    if (response?.ok && committing && messages.get(path) === text) {
      messages.delete(path);
      saveMap('commits',messages);
    }
    if (project !== path) {
      if (!response?.ok) alertUser(projectName(path) + ' · ' + problem.textContent);
      return refresh();
    }
    write(error,problem.textContent);
    write(result,'');
    if (answer?.needsIdentity) askIdentity($('#publish'),path,answer,() => publish(commit));
    if (response?.ok) {
      if (committing && message.value === text) message.value = '';
      write(result,committing ? 'Changes committed.' : pulling ? 'Pulled the newest commits.' : 'Pushed to the remote branch.');
      const url = response.pullRequestUrl || urlBeforePush;
      if (!committing && !pulling && /^https:\/\/github\.com\/[^/]+\/[^/]+\/compare\//.test(url)) {
        result.append(' ',external(url,'Open pull request'));
      }
      if (jobs.get(selected)?.project === path) refreshChanges();
    }
    await refresh();
  }
  message.oninput = () => {
    if (message.value) messages.set(project,message.value);
    else messages.delete(project);
    saveMap('commits',messages);
    controls();
  };
  push.onclick = pull.onclick = commit.onclick = e => publish(e.currentTarget);
  branch.onclick = () => newProject(project);
  $('#refresh-git').onclick = () => refresh(true);
  addEventListener('focus',() => { if (data) schedule(); });
  function clear() {
    patches.replaceChildren();
    more.hidden = true;
    $('#publish .identity')?.remove();
  }
  function open(path) {
    // The same file name in another project is another file.
    if (project !== path) { state = null; clear(); }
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
    clear();
    write(error,'');
    write(result,'');
  }
  return {open,leave,count,refresh,schedule};
})();
