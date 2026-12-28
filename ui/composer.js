'use strict';
function pickers() {
  const options = data.projects.map(p => ({value:p.path,label:p.name}));
  if (!options.length) options.push({value:'',label:'No projects',disabled:true});
  options.push({value:'new',label:'New project'});
  // A restored draft goes back to the project it was typed for.
  setOptions(projectSelect,options,projectSelect.value || filter || (promptBox.value && storage('promptProject')));
  if (!data.projects.length) projectSelect.value = '';
  if (models.matches(':popover-open')) buildModels();
}
function choice() {
  const path = projectSelect.value;
  const saved = data.settings.modelByProject[path] || data.settings.projects?.[path]?.defaultChoice || data.settings.defaultChoice;
  const agent = saved && visibleAgents().find(a => a.id === saved.agent && a.available);
  const model = agent?.models.find(m => m.id === saved.model);
  if (model) return {agent,model,effort:model.efforts.includes(saved.effort) ? saved.effort : ''};
}
function remember(agent,model,effort = '') {
  const path = projectSelect.value;
  const value = {agent,model,effort};
  data.settings.modelByProject[path] = value;
  showPicks();
  attempt(() => bridge.saveSettings({modelByProject:{[path]:value}}));
}
function subagentsEnabled(project) {
  const byProj = data?.settings?.subagentsByProject;
  if (project && byProj && typeof byProj[project] === 'boolean') return byProj[project];
  return data?.settings?.handoffs?.enabled !== false;
}
function showPicks() {
  const path = currentProject = projectSelect.value;
  const picked = choice();
  const subOn = subagentsEnabled(path);
  $('#folder-picker span').textContent = path ? projectName(path) : 'No projects';
  $('#folder-picker').title = path || 'New project';
  modelButton.disabled = !path;
  $('#agent-picker span').textContent = picked?.model.name || 'Choose model';
  modelButton.title = picked ? picked.agent.name + ' · ' + picked.model.name : 'Choose model';
  modelButton.setAttribute('aria-label',modelButton.title);
  $('#chosen-mark').replaceChildren(...(picked ? [mark(picked.agent.id)] : []));
  const levels = picked?.model.efforts || [];
  $('#effort-picker').hidden = !levels.length;
  setOptions(effort,[{value:'',label:'Auto'}, ...levels.map(value => ({value,label:value[0].toUpperCase()+value.slice(1)}))],picked?.effort);
  $('#effort-picker span').textContent = effort.selectedOptions[0].text;
  $('#effort-picker').title = 'Effort · ' + (effort.value ? effort.selectedOptions[0].text : 'Auto picks a level for each task');
  const subToggle = $('#subagents-toggle');
  subToggle.disabled = !path || !picked;
  subToggle.setAttribute('aria-pressed', String(!subToggle.disabled && subOn));
  subToggle.title = !path || !picked ? 'Allow this agent to start subagents'
    : subOn ? 'Subagents on — click to work alone'
    : 'Subagents off — click to allow subagents';
  $('#agent-note').textContent = !path ? 'Open a folder or create a project to get started.' :
    !picked ? 'Choose a model to start this task.' :
    data.settings.projects?.[path]?.allowEverything ||
    data.settings[modeKeys[picked.agent.id]] === 'everything' ? 'Allow everything is on: this agent can do anything without asking' :
    subOn ? picked.agent.name + ' picks subagents by strength and remaining usage' :
    picked.agent.name + ' works on this task alone';
  $('#start').disabled = !path || !picked || busy;
  const runCmd = data.settings.projects?.[filter || path]?.runCommand;
  $('#run-command').hidden = !runCmd;
  if (runCmd) $('#run-command').title = 'Run: ' + runCmd;
  if (path) storage('promptProject',path);
  gitView.count(filter || openProject());
  attachments.composer.projectChanged();
}
$('#subagents-toggle').onclick = () => {
  const path = projectSelect.value;
  const picked = choice();
  if (!path || !picked) return;
  const next = !subagentsEnabled(path);
  data.settings.subagentsByProject ||= {};
  data.settings.subagentsByProject[path] = next;
  showPicks();
  attempt(() => bridge.saveSettings({subagentsByProject:{[path]:next}}));
};
$('#app-update').onclick = () => attempt(() => bridge.restartToUpdate());
$('#run-command').onclick = () => terminalPanel.runCommand(filter || currentProject);
projectSelect.onchange = async () => {
  const path = projectSelect.value;
  projectSelect.value = currentProject;
  if (path === 'new') return newProject();
  if (view !== 'tasks') return chooseProject(path);
  projectSelect.value = path;
  showPicks();
};
effort.onchange = () => {
  const picked = choice();
  if (picked) remember(picked.agent.id,picked.model.id,effort.value);
};

function positionMenu(menu,button) {
  const rect = button.getBoundingClientRect();
  const above = rect.top > innerHeight - rect.bottom;
  menu.style.maxHeight = Math.max(100,(above ? rect.top : innerHeight - rect.bottom) - 18) + 'px';
  menu.style.left = Math.max(10,Math.min(rect.left,innerWidth - menu.offsetWidth - 10)) + 'px';
  menu.style.top = (above ? rect.top - menu.offsetHeight - 6 : rect.bottom + 6) + 'px';
}
function highlight(option) {
  models.querySelector('.highlight')?.classList.remove('highlight');
  if (!option) return models.removeAttribute('aria-activedescendant');
  option.classList.add('highlight');
  models.setAttribute('aria-activedescendant',option.id);
  option.scrollIntoView({block:'nearest'});
}
// The list serves the composer and, borrowed, the plan editor.
const composerModels = {button:modelButton, picked:choice, pick:(agent,model) => remember(agent,model)};
let modelsFor = composerModels;
function buildModels(last = false) {
  const picked = modelsFor.picked(), active = models.querySelector('.highlight')?.key;
  models.replaceChildren();
  let match, count = 0;
  const ready = visibleAgents().filter(a => a.models.length);
  if (!ready.length) models.append(create('p','','No agent is ready yet. Install one or sign in.'));
  for (const agent of ready) {
    const group = create('div');
    group.setAttribute('role','group');
    group.setAttribute('aria-label',agent.name);
    const heading = create('h2');
    heading.append(mark(agent.id),agent.name);
    group.append(heading);
    for (const model of agent.models) {
      const option = create('div','model');
      option.id = 'model-' + count++;
      option.key = agent.id + '/' + model.id;
      option.name = model.name.toLowerCase();
      option.setAttribute('role','option');
      const current = picked?.agent.id === agent.id && picked.model.id === model.id;
      option.setAttribute('aria-selected',current);
      option.append(create('span','',model.name));
      if (active === option.key) match = option;
      option.onclick = () => {
        if (!current) modelsFor.pick(agent.id,model.id);
        closeModels();
      };
      group.append(option);
    }
    models.append(group);
  }
  const manage = create('div','model manage');
  manage.id = 'model-' + count++;
  manage.key = 'manage';
  manage.name = 'manage models';
  manage.setAttribute('role','option');
  manage.setAttribute('aria-selected',false);
  manage.append(create('span','',ready.length ? 'Manage models' : 'Set up agents'));
  manage.onclick = () => {
    closeModels();
    settingsView.open(ready.length ? 'agents' : 'accounts');
  };
  // Settings can't be opened from under a dialog.
  const composing = modelsFor === composerModels;
  if (composing) models.append(manage);
  if (composing && ready.length) {
    const connect = create('div','model');
    connect.id = 'model-' + count++;
    connect.key = 'connect';
    connect.name = 'connect another ai';
    connect.setAttribute('role','option');
    connect.setAttribute('aria-selected',false);
    connect.append(create('span','','Connect another AI'));
    connect.onclick = () => {
      closeModels();
      settingsView.open('accounts');
    };
    models.append(connect);
  }
  positionMenu(models,modelsFor.button);
  highlight(match || models.querySelector('[aria-selected=true]') || models.querySelectorAll('.model')[last ? count-1 : 0]);
}
let search = '', typedAt = 0;
function openModels(last = false,target = composerModels) {
  search = '';
  modelsFor = target;
  // Inside the dialog, or it could not be clicked or focused.
  if (target !== composerModels) target.button.after(models);
  models.showPopover();
  target.button.setAttribute('aria-expanded','true');
  models.focus();
  buildModels(last);
}
function closeModels(restore = true) {
  models.hidePopover();
  models.replaceChildren();
  const {button} = modelsFor;
  button.setAttribute('aria-expanded','false');
  if (modelsFor !== composerModels) modelButton.after(models);
  modelsFor = composerModels;
  if (restore) button.focus();
}
modelButton.onclick = () => models.matches(':popover-open') ? closeModels() : openModels();
models.onfocusout = e => {
  if (e.relatedTarget !== modelsFor.button && models.matches(':popover-open')) closeModels(false);
};
models.onmousedown = e => e.preventDefault();
const modelKeys = (e,target = modelsFor) => {
  if (e.ctrlKey || e.altKey || e.metaKey) return;
  const open = models.matches(':popover-open');
  const typing = e.key.length === 1 && e.key !== ' ';
  if (e.key === 'Tab' && open) return closeModels();
  if (!typing && !['ArrowUp','ArrowDown','Home','End','Enter',' ','Escape'].includes(e.key)) return;
  if (!open && e.key === 'Escape') return;
  e.preventDefault();
  e.stopPropagation();
  if (!open) {
    openModels(e.key === 'ArrowUp',target);
    if (!typing && e.key !== 'End' && e.key !== 'Home') return;
  }
  const list = [...models.querySelectorAll('.model')], active = models.querySelector('.highlight');
  if (e.key === 'Escape') return closeModels();
  if (e.key === 'Enter' || e.key === ' ') return active?.click();
  if (typing) {
    search = (Date.now() - typedAt < 850 ? search : '') + e.key.toLowerCase();
    typedAt = Date.now();
    const match = list.find(o => o.name.startsWith(search)) || list.find(o => o.name.includes(search));
    if (match) highlight(match);
    return;
  }
  const next = list.indexOf(active) + (e.key === 'ArrowUp' ? -1 : 1);
  highlight(e.key === 'Home' ? list[0] : e.key === 'End' ? list.at(-1) : list[(next + list.length) % list.length]);
};
modelButton.onkeydown = e => modelKeys(e,composerModels);
models.onkeydown = e => modelKeys(e);
const composer = $('#composer'), promptBox = $('#prompt');
function grow(box) {
  box.style.height = 'auto';
  box.style.height = box.scrollHeight + 'px';
}
promptBox.onfocus = () => {
  composer.classList.add('expanded');
  grow(promptBox);
};
const savePrompt = () => storage('prompt',promptBox.value);
promptBox.value = storage('prompt') || '';
if (promptBox.value) composer.classList.add('expanded');
promptBox.oninput = () => {
  grow(promptBox);
  savePrompt();
};
function foldComposer() {
  if (document.body.classList.contains('touring')) return;
  // :focus-within misses open menus, which would move the box under the pointer. A draft also keeps it open.
  if (!promptBox.value && !composer.contains(document.activeElement) && !composer.querySelector(':popover-open,select:open') &&
      !attachments.composer.active()) composer.classList.remove('expanded');
}
// Let a pointer click land before moving the rows under it.
composer.addEventListener('focusout', () => requestAnimationFrame(() => {
  if (!document.querySelector('button:active')) foldComposer();
}));
addEventListener('click', foldComposer);
async function newTask() {
  if (!await switchView('tasks')) return;
  closeTask(false);
  if (!data.projects.length) return addProject();
  if (!promptBox.value) {
    if (filter) $('#project').value = filter;
    showPicks();
  }
  promptBox.focus();
}
$('#new').onclick = newTask;
async function addProject() {
  const result = await attempt(() => bridge.addProject(), true);
  if (!result?.path) return;
  await refresh();
  if (await chooseProject(result.path)) promptBox.focus();
}
$('#add').onclick = $('#first').onclick = addProject;
const creation = $('#create-project'), projectNameInput = $('#project-name');
function newProject(branch = '') {
  creation.project = typeof branch === 'string' ? branch : '';
  write($('#project-title'),creation.project ? 'New branch' : 'New project');
  $('#creation label').firstChild.textContent = creation.project ? 'Branch name' : 'Project name';
  write($('#creation .primary'),creation.project ? 'Create branch' : 'Create project');
  projectNameInput.value = '';
  $('#creation p').hidden = true;
  write($('#destination'),creation.project ? 'Creates and switches to a new branch in ' + projectName(branch) + '.' :
    'Creates a Git repository in ' + data.settings.projectsFolder);
  creation.showModal();
}
$('#new-project').onclick = newProject;
$('#cancel-project').onclick = () => creation.close();
$('#creation').onsubmit = async e => {
  e.preventDefault();
  const submit = $('#creation .primary');
  if (submit.disabled) return;
  submit.disabled = true;
  const project = creation.project;
  const result = await attempt(() => project ? bridge.newBranch({project,name:projectNameInput.value}) : bridge.newProject(projectNameInput.value));
  submit.disabled = false;
  if (project) {
    if (result?.ok) { creation.close(); gitView.refresh(true); }
    else projectNameInput.focus();
    return;
  }
  if (!result?.path) return projectNameInput.focus();
  creation.close();
  await refresh();
  if (await chooseProject(result.path)) promptBox.focus();
};
composer.onsubmit = async event => {
  event.preventDefault();
  const prompt = promptBox.value.trim(), project = projectSelect.value, picked = choice();
  if (busy || attachments.composer.pending() || !project || !prompt) return promptBox.focus();
  if (!picked) return openModels();
  busy = true;
  if (!await switchView('tasks')) { busy = false; return; }
  const files = attachments.composer.ids(), shown = filter;
  const subagents = subagentsEnabled(project);
  showPicks();
  const payload = {project,agent:picked.agent.id,model:picked.model.id,effort:picked.effort,prompt,files,subagents};
  const compare = comparison.choice();
  if (compare) payload.compare = compare;
  let result;
  try {
    result = await bridge.start(payload);
    if (result?.ok === false && result.needsConfirm) {
      const ok = await decide('Start in a clean branch copy?',
        result.error || 'Uncommitted changes in the main folder will not be carried over.', 'Start anyway');
      if (ok) result = await bridge.start({...payload, confirmed:true});
      else { busy = false; showPicks(); return; }
    }
    if (result?.ok === false) throw new Error(result.error || 'Couldn’t start that task.');
  } catch (err) {
    write(attachments.composer.error, err.message || 'Couldn’t connect. Try again.');
    result = null;
  }
  busy = false;
  showPicks();
  if (!result?.ok) return;
  attachments.composer.sent(files);
  if (promptBox.value.trim() === prompt) {
    promptBox.value = '';
    savePrompt();
    promptBox.style.height = '';
    composer.classList.remove('expanded');
  }
  // Starting can take a while. Stay where the user went meanwhile.
  if (filter && filter === shown) filter = project;
  if (!jobs.has(result.id)) await refresh();
  render();
  openTask(result.id);
  if (result.compare) {
    comparison.clear();
    comparison.open(result.id);
  }
  if (document.activeElement === promptBox && !promptBox.value) rows.get(result.id)?.focus();
};
