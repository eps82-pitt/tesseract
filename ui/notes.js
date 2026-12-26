'use strict';
// Notes on lines of a diff. They wait above the reply box and go out with the next reply.
const lineNotes = (() => {
  const saved = savedMap('notes');
  const chips = create('div','chips'), form = create('form','note-form'), field = create('textarea');
  const cancel = create('button','','Cancel');
  let draft = null, allowed = false, warned = false, timer;
  chips.id = 'notes';
  chips.setAttribute('role','group');
  chips.setAttribute('aria-label','Notes');
  $('#reply').prepend(chips);
  field.rows = 2;
  field.placeholder = 'Add a note';
  cancel.type = 'button';
  form.append(field,cancel,create('button','primary','Add note'));

  const list = id => saved.get(id) || [];
  const where = note => note.path + ':' + note.line;
  // The minus sign tells the agent that the line and its number are from before the change.
  const text = note => where(note) + '\n> ' + (note.removed ? '-' : '') + note.quote + '\n' + note.text;
  const needText = () => { message.required = !list(selected).length && !field.value.trim(); };
  // The open note is saved with the others while it is typed, so it is one of them after a restart.
  function withDraft() {
    const {id,...note} = draft || {}, typed = field.value.trim();
    return typed && draft ? new Map(saved).set(id,[...list(id),{...note,text:typed}]) : saved;
  }
  function save() {
    const value = JSON.stringify([...withDraft()]);
    storage('notes',value);
    if (warned || value === '[]' || storage('notes') === value) return;
    warned = true;
    alertUser('Storage is full. Notes stay only until Tesseract closes.');
  }
  function set(id,notes) {
    saved.delete(id);
    if (notes.length) saved.set(id,notes);
    save();
    if (id === selected) render();
  }
  function render() {
    needText();
    chips.replaceChildren(...list(selected).map(note => {
      const chip = create('span','chip'), remove = iconButton('close','Remove note on ' + where(note));
      chip.title = text(note);
      chip.append(icon('say'),create('span','',where(note).split('/').pop() + ' ' + note.text),remove);
      remove.onclick = () => {
        set(selected,list(selected).filter(n => n !== note));
        message.focus();
      };
      return chip;
    }));
  }
  const lines = pre => [...pre?.children || []].filter(row => row.at);
  function focusLine(row) {
    for (const other of row.parentNode.querySelectorAll(':scope>[tabindex="0"]')) other.tabIndex = -1;
    row.tabIndex = 0;
    row.focus();
  }
  // What was typed is never lost: it becomes a note, also when its line is gone or the task closes.
  function close() {
    clearTimeout(timer);
    const id = draft?.id, notes = withDraft().get(id) || [];
    draft = null;
    form.remove();
    field.value = field.style.height = '';
    if (id != null) set(id,notes);
  }
  function done() {
    const row = form.previousElementSibling;
    close();
    if (row) focusLine(row);
  }
  function open(row) {
    if (!allowed) return;
    if (form.previousElementSibling !== row) {
      close();
      draft = {id:selected,path:row.closest('details').file.path,...row.at};
      field.setAttribute('aria-label','Note on ' + where(draft));
      row.after(form);
    }
    field.focus();
  }
  form.onsubmit = e => {
    e.preventDefault();
    if (field.value.trim()) done();
  };
  cancel.onclick = () => { field.value = ''; done(); };
  field.oninput = () => { grow(field); needText(); save(); };
  form.onkeydown = e => {
    if (e.isComposing) return;
    if (e.key === 'Escape') cancel.onclick();
    else if (e.key === 'Enter' && e.target === field && !e.shiftKey) form.requestSubmit();
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  // One Tab stop per diff; the arrow keys move between its lines.
  const label = (row,{line,removed,quote}) => 'Line ' + line + ', ' +
    (removed ? 'removed' : row.className === 'plus' ? 'added' : 'unchanged') + ', ' + (quote.trim() || 'blank line');
  function arm(pre) {
    lines(pre).forEach((row,i) => {
      if (allowed) {
        row.setAttribute('role','button');
        row.setAttribute('aria-label',label(row,row.at));
        row.tabIndex = i ? -1 : 0;
      } else {
        row.removeAttribute('role');
        row.removeAttribute('aria-label');
        row.removeAttribute('tabindex');
      }
    });
  }
  function show(area,pre,path) {
    const focused = document.activeElement, at = lines(area.querySelector('.diff')).indexOf(focused);
    pre.setAttribute('role','group');
    pre.setAttribute('aria-label','Lines of ' + path);
    pre.onclick = e => {
      clearTimeout(timer);
      const row = e.target.closest('.diff>span');
      if (!row?.at || e.detail > 1 || !getSelection().isCollapsed) return;
      // A second click selects a word instead.
      timer = setTimeout(() => { if (row.isConnected && getSelection().isCollapsed) open(row); },e.detail ? 250 : 0);
    };
    pre.onkeydown = e => {
      if (!e.target.at || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
      const all = lines(pre), i = all.indexOf(e.target);
      const next = {ArrowUp:all[i-1],ArrowDown:all[i+1],Home:all[0],End:all.at(-1),Enter:e.target,' ':e.target};
      if (!Object.hasOwn(next,e.key)) return;
      e.preventDefault();
      if (next[e.key] === e.target && (e.key === 'Enter' || e.key === ' ')) open(e.target);
      else if (next[e.key]) focusLine(next[e.key]);
    };
    arm(pre);
    area.replaceChildren(pre);
    place(area,path);
    if (focused === field && form.isConnected) field.focus({preventScroll:true});
    else if (at >= 0 && allowed) focusLine(lines(pre)[Math.min(at,lines(pre).length-1)]);
  }
  // A diff that was drawn again gets the open note back, at its line or the nearest one left.
  function place(area,path) {
    if (!draft || draft.id !== selected || draft.path !== path || form.isConnected) return;
    const all = lines(area.querySelector('.diff')), same = all.filter(row => row.at.removed === draft.removed && row.at.quote === draft.quote);
    const row = (same.length ? same : all).sort((a,b) => Math.abs(a.at.line-draft.line) - Math.abs(b.at.line-draft.line))[0];
    if (!row) return close();
    if (same.length) draft.line = row.at.line;
    row.after(form);
  }
  // After the list of files changed.
  function follow() {
    if (!draft || form.isConnected) return;
    const file = [...$('#files').querySelectorAll('details')].find(el => el.file.path === draft.path);
    if (file) file.open = true;
    else close();
  }
  return {list,text,render,show,place,follow,close,
    sent:(id,notes) => set(id,list(id).filter(n => !notes.includes(n))),
    allow(on) {
      if (on === allowed) return;
      allowed = on;
      for (const pre of $('#files').querySelectorAll('.diff')) arm(pre);
    },
    prune() {
      for (const id of saved.keys()) if (!jobs.has(id)) saved.delete(id);
      save();
    }};
})();
