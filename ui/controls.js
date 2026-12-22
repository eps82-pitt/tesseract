'use strict';

$('#settings').onclick = () => {
  if (settingsView.isOpen()) settingsView.close();
  else settingsView.open();
};

let collapsed = storage('collapsed') === 'true';
let width = Number(storage('width')) || 0;
const grip = $('#resize');
function layout() {
  document.body.classList.toggle('collapsed',collapsed);
  $('#collapse').title = collapsed ? 'Expand sidebar' : 'Collapse sidebar';
  $('#collapse').setAttribute('aria-label',$('#collapse').title);
  $('#collapse').setAttribute('aria-expanded',!collapsed);
  $('main').inert = narrow.matches && selected != null;
  const max = Math.max(370, innerWidth - $('nav').offsetWidth - 396);
  const size = Math.max(370,Math.min(max,width || Math.round(innerWidth*.44)));
  document.body.style.setProperty('--panel',size + 'px');
  grip.setAttribute('aria-valuemin',370);
  grip.setAttribute('aria-valuemax',max);
  grip.setAttribute('aria-valuenow',size);
  if ($('main').inert && ($('main').contains(document.activeElement) || document.activeElement === document.body)) $('#close').focus();
  if (anchor) positionUsage();
  if (models.matches(':popover-open')) positionMenu(models,modelButton);
}
$('#collapse').onclick = () => {
  collapsed = !collapsed;
  storage('collapsed',collapsed);
  layout();
};
function resize(value) {
  width = Math.max(370,Math.min(+grip.getAttribute('aria-valuemax'),value));
  layout();
}
grip.onpointerdown = e => grip.setPointerCapture(e.pointerId);
grip.onpointermove = e => {
  if (grip.hasPointerCapture(e.pointerId)) resize(innerWidth - e.clientX);
};
grip.onlostpointercapture = () => storage('width',width);
grip.onkeydown = e => {
  if (!['ArrowLeft','ArrowRight'].includes(e.key)) return;
  resize(+grip.getAttribute('aria-valuenow') + (e.key === 'ArrowLeft' ? 20 : -20));
  storage('width',width);
};
addEventListener('resize',layout);
const fallbackShortcuts = {
  newTask:'Ctrl+N', settings:'Ctrl+,', terminal:'Ctrl+`', file:'Ctrl+P', search:'Ctrl+Shift+F', save:'Ctrl+S'
};
function matchesShortcut(e, spec) {
  if (!spec || typeof spec !== 'string') return false;
  const parts = spec.split('+');
  const keyPart = parts.pop().toUpperCase();
  const wantCtrl = parts.includes('Ctrl');
  const wantAlt = parts.includes('Alt');
  const wantShift = parts.includes('Shift');
  if (e.ctrlKey !== wantCtrl || e.altKey !== wantAlt || e.shiftKey !== wantShift || e.metaKey) return false;
  const actual = e.code === 'Backquote' ? '`' : e.key.toUpperCase();
  return actual === keyPart;
}
function updateShortcutLabels() {
  const sc = {...fallbackShortcuts, ...(data?.settings?.shortcuts || {})};
  const kbd = $('#new kbd');
  if (kbd) write(kbd, sc.newTask.replace(/\+/g,' '));
  $('#new').title = 'New task (' + sc.newTask + ')';
  $('#settings').title = 'Settings (' + sc.settings + ')';
  $('#toggle-shell').title = 'Toggle terminal (' + sc.terminal + ')';
  $('#files-tab').title = 'Go to file (' + sc.file + ')';
  $('#search-text').title = 'Search in files (' + sc.search + ')';
  $('#save').title = 'Save (' + sc.save + ')';
}
// On the forms, so nothing else that is open can block it. The file picker inside handles Enter first.
for (const box of [promptBox,message]) box.form.addEventListener('keydown',e => {
  if (e.target !== box || e.key !== 'Enter' || e.defaultPrevented || e.isComposing || e.shiftKey || e.altKey || e.metaKey) return;
  e.preventDefault();
  // insertText keeps the new line in the box's undo history.
  if (e.ctrlKey) document.execCommand('insertText',false,'\n');
  else box.form.requestSubmit();
});
addEventListener('keydown',async e => {
  if (e.defaultPrevented || e.isComposing || $('dialog[open],:popover-open') || !data) return;
  if (typeof settingsView !== 'undefined' && settingsView.isRecording()) return;
  // An open dropdown handles its own keys.
  if (e.target.matches('option,select:open')) return;
  if (e.key === 'Escape' && anchor) return hideUsage();
  if (card.contains(e.target)) return;
  const sc = {...fallbackShortcuts, ...(data.settings.shortcuts || {})};
  if (matchesShortcut(e, sc.terminal)) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    return terminalPanel.toggle();
  }
  if (e.target.closest('#terminal')) return;
  if (matchesShortcut(e, sc.settings)) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    if (settingsView.isOpen()) settingsView.close();
    else settingsView.open();
    return;
  }
  if (e.key === 'Escape' && settingsView.isOpen()) {
    e.preventDefault();
    return settingsView.close();
  }
  if (settingsView.isOpen()) return;
  if (matchesShortcut(e, sc.file)) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    if (await switchView('files')) fileView.find(false);
    return;
  }
  if (matchesShortcut(e, sc.search)) {
    e.preventDefault();
    if ($('main').inert) closeTask(false);
    if (await switchView('files')) fileView.find(true);
    return;
  }
  if (matchesShortcut(e, sc.save) && view === 'files' && !$('main').inert) {
    e.preventDefault();
    return fileView.save();
  }
  if (e.target.closest('.workspace,#tabs') || e.target.matches('select')) return;
  if (matchesShortcut(e, sc.newTask)) {
    e.preventDefault();
    newTask();
  } else if (e.key === 'Escape') {
    if (!$('#notice').hidden) $('#notice').hidden = true;
    else if (selected != null) closeTask();
    else promptBox.blur();
  } else if (view === 'tasks' && ['ArrowUp','ArrowDown'].includes(e.key) && !e.target.matches('textarea,select,input') && !$('main').inert) {
    if (e.target.closest('aside') && !e.target.matches('#close')) return;
    const list = [...document.querySelectorAll('.task')];
    if (!list.length) return;
    e.preventDefault();
    const current = list.indexOf(e.target.closest('.task') || rows.get(selected));
    const next = current < 0 ? 0 : current + (e.key === 'ArrowUp' ? -1 : 1);
    list[Math.max(0,Math.min(next,list.length-1))].focus();
  }
});
