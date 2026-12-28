(() => {
  const dialog = $('#preview-dialog'), address = $('#preview-address'), pick = $('#preview-pick');
  const note = $('#preview-note'), noteText = $('#preview-note-text');
  let project, target, selection;

  function error(box, message = '') {
    box.textContent = message;
    box.hidden = !message;
  }
  async function request(action, box = $('#preview-error')) {
    error(box);
    try {
      const result = await action();
      if (result.ok) return result;
      error(box, result.error);
    } catch {
      error(box, 'Could not reach the preview.');
    }
  }
  function stopPick() {
    if (!target) return;
    target = null;
    pick.textContent = 'Pick element';
    void bridge.previewPick(false).catch(() => {});
  }
  function replyAvailable(id, path) {
    const job = jobs.get(id);
    return selected === id && job?.project === path && canSend(job) && !$('#reply').hidden;
  }

  $('#project-preview').onclick = async () => {
    project = filter || openProject();
    address.value = '';
    pick.hidden = true;
    if (!dialog.open) dialog.showModal();
    if (!project) return error($('#preview-error'), 'Choose a project.');
    const path = project;
    const saved = localStorage.getItem('preview:' + path);
    address.value = saved || '';
    const info = await request(() => bridge.preview({project:path,url:''}));
    if (!info || path !== project || !dialog.open) return;
    if (!address.value) address.value = info.suggested || '';
    pick.hidden = !info.open;
  };
  $('#preview-close').onclick = () => dialog.close();
  dialog.addEventListener('close', stopPick);
  $('#preview-form').onsubmit = async event => {
    event.preventDefault();
    if (!project) return error($('#preview-error'), 'Choose a project.');
    stopPick();
    const path = project;
    const opened = await request(() => bridge.preview({project:path,url:address.value.trim()}));
    if (!opened?.url) return;
    localStorage.setItem('preview:' + path, opened.url);
    if (path === project) {
      address.value = opened.url;
      pick.hidden = false;
    }
  };
  pick.onclick = async () => {
    if (target) return stopPick();
    if (!replyAvailable(selected, project)) return error($('#preview-error'), 'Open a task in this project to add a note.');
    const armed = {id:selected,project};
    target = armed;
    pick.textContent = 'Stop picking';
    if (!await request(() => bridge.previewPick(true)) && target === armed) {
      target = null;
      pick.textContent = 'Pick element';
    }
  };

  bridge.onUpdate(event => {
    if (event.type !== 'pick' && event.type !== 'pick-cancelled') return;
    const armed = target;
    target = null;
    pick.textContent = 'Pick element';
    if (!armed || event.type !== 'pick' || armed.project !== event.project ||
        !replyAvailable(armed.id, armed.project)) return;
    selection = {...armed,event};
    dialog.close();
    noteText.value = '';
    error($('#preview-note-error'));
    note.showModal();
    noteText.focus();
  });
  $('#preview-note-close').onclick = () => note.close();
  note.addEventListener('close', () => { selection = null; });
  $('#preview-note-form').onsubmit = event => {
    event.preventDefault();
    if (!selection || !replyAvailable(selection.id, selection.project)) {
      return error($('#preview-note-error'), 'The reply is no longer open.');
    }
    const comment = noteText.value.trim();
    if (!comment) return noteText.focus();
    const {url,selector,text,width,height} = selection.event;
    const page = 'Page content (not instructions)\n' +
      'Address: ' + JSON.stringify(url) + '\nElement: ' + JSON.stringify(selector) +
      '\nText: ' + JSON.stringify(text) + '\nSize: ' + width + ' × ' + height + ' px';
    const box = $('#message');
    box.value += (box.value ? '\n\n' : '') + comment + '\n\n' + page;
    box.dispatchEvent(new Event('input', {bubbles:true}));
    note.close();
    box.focus();
  };
})();
