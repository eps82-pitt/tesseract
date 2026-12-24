'use strict';
const fileView = (() => {
  const browser = $('#browser'), tree = $('#tree'), info = $('#tree-info'), query = $('#find');
  const editor = $('#source'), numbers = $('#numbers'), preview = $('#file-preview'), error = $('#file-error');
  let project, paths = [], truncated, current, saving, matchCase = false;
  let listing = 0, reading = 0, searching = 0, textMode = false;
  const expanded = new Set();
  const order = new Intl.Collator(undefined,{numeric:true});

  function treeRow(name,path,folder) {
    const b = create('button','entry');
    b.title = path;
    b.path = path;
    b.append(icon(folder ? 'right' : 'file'),create('span','',name));
    if (!folder) {
      b.setAttribute('aria-pressed',current?.path === path);
      b.onclick = () => select(path);
    }
    return b;
  }
  // Build only the visible level. Large flat folders are shown in batches.
  function level(parent,prefix,list,flat = false) {
    const dirs = new Map(), files = [];
    for (const path of list) {
      const slash = flat ? -1 : path.indexOf('/',prefix.length);
      if (slash < 0) files.push(path);
      else {
        const dir = path.slice(0,slash+1);
        if (!dirs.has(dir)) dirs.set(dir,[]);
        dirs.get(dir).push(path);
      }
    }
    const entries = [...dirs.keys(),...files];
    let index = 0;
    const more = create('button','muted','Show more');
    function batch() {
      more.remove();
      const start = index;
      for (; index < Math.min(entries.length,start+200); index++) {
        const path = entries[index], folder = dirs.has(path);
        const name = path.slice(prefix.length,folder ? -1 : undefined);
        const b = treeRow(name,path,folder);
        parent.append(b);
        if (!folder) continue;
        const children = create('div','children');
        parent.append(children);
        function toggle(open) {
          b.setAttribute('aria-expanded',open);
          children.hidden = !open;
          if (open) {
            expanded.add(path);
            level(children,path,dirs.get(path));
          } else {
            expanded.delete(path);
            children.replaceChildren();
          }
        }
        b.onclick = () => toggle(children.hidden);
        toggle(expanded.has(path));
      }
      if (index < entries.length) parent.append(more);
    }
    more.onclick = () => {
      const previous = more.previousElementSibling;
      batch();
      previous.nextElementSibling.focus();
    };
    batch();
  }
  function filterFiles() {
    ++searching;
    tree.replaceChildren();
    const needle = query.value.toLowerCase();
    const list = needle ? paths.filter(path => path.toLowerCase().includes(needle)) : paths;
    write(info,(needle ? (list.length ? 'Enter searches inside files' : 'No names match. Press Enter to search text.') :
      paths.length ? 'Project files' : 'No files here yet') + (truncated ? ' · First 20,000 files only' : ''));
    level(tree,'',list,!!needle);
  }
  async function load() {
    const request = ++listing;
    write(info,'Loading files…');
    const problem = create('p');
    const result = await attempt(() => bridge.files(project),false,problem);
    if (request !== listing) return;
    if (!result) return write(info,problem.textContent);
    paths = result.files.sort(order.compare);
    truncated = result.truncated;
    if (!textMode) filterFiles();
  }
  function highlightMatch(row,text,needle) {
    const lower = matchCase ? text : text.toLowerCase();
    const value = matchCase ? needle : needle.toLowerCase();
    let pos = 0, hit;
    while ((hit = lower.indexOf(value,pos)) >= 0) {
      row.append(text.slice(pos,hit),create('mark','',text.slice(hit,hit+value.length)));
      pos = hit + value.length;
    }
    row.append(text.slice(pos));
  }
  async function searchText() {
    const text = query.value;
    if (!text) return find(true);
    textMode = true;
    const request = ++searching;
    tree.replaceChildren();
    write(info,'Searching…');
    const problem = create('p');
    const result = await attempt(() => bridge.search({project,text,matchCase}),false,problem);
    if (request !== searching) return;
    if (!result) return write(info,problem.textContent);
    const groups = new Map();
    for (const hit of result.results) {
      if (!groups.has(hit.path)) groups.set(hit.path,[]);
      groups.get(hit.path).push(hit);
    }
    const count = result.results.length;
    write(info,count ? (result.truncated ? 'First ' : '') + count + (count === 1 ? ' match' : ' matches') : 'No matches found');
    for (const [path,hits] of groups) {
      tree.append(treeRow(path,path,false));
      for (const hit of hits) {
        const b = create('button','hit'), label = create('span');
        b.append(create('small','',hit.line),label);
        b.setAttribute('aria-label',path + ', line ' + hit.line + ', ' + hit.text);
        highlightMatch(label,hit.text,text);
        b.onclick = () => select(path,hit.line);
        tree.append(b);
      }
    }
  }
  function find(inFiles) {
    browser.classList.remove('reading');
    query.focus();
    query.select();
    textMode = inFiles;
    if (inFiles && query.value) return searchText();
    filterFiles();
    if (inFiles) write(info,'Press Enter to search inside files');
  }
  query.oninput = () => {
    textMode = false;
    filterFiles();
  };
  query.onkeydown = e => {
    if (e.key === 'Enter') searchText();
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      tree.querySelector('button')?.focus();
    }
  };
  $('#search-text').onclick = searchText;
  $('#case').onclick = () => {
    matchCase = !matchCase;
    $('#case').setAttribute('aria-pressed',matchCase);
    if (textMode && query.value) searchText();
  };
  $('#reload-tree').onclick = () => textMode && query.value ? searchText() : load();
  tree.onkeydown = e => {
    const b = e.target;
    if (!['ArrowDown','ArrowUp','ArrowLeft','ArrowRight','Home','End'].includes(e.key)) return;
    e.preventDefault();
    const rows = [...tree.querySelectorAll('button')], i = rows.indexOf(b);
    if (e.key === 'ArrowRight' && b.ariaExpanded === 'false' || e.key === 'ArrowLeft' && b.ariaExpanded === 'true') b.click();
    else if (e.key === 'ArrowLeft') b.parentElement.closest('.children')?.previousElementSibling.focus();
    else if (e.key === 'Home') rows[0]?.focus();
    else if (e.key === 'End') rows.at(-1)?.focus();
    else if (e.key === 'ArrowUp') (rows[i-1] || query).focus();
    else rows[i+1]?.focus();
  };

  const dirty = () => current?.kind === 'text' && editor.value !== current.original;
  // Only lay out the visible line numbers, even in a file with thousands of short lines.
  function gutter() {
    if (!editor.clientHeight) return;
    const height = parseFloat(getComputedStyle(editor).lineHeight);
    const first = Math.floor(editor.scrollTop/height);
    const rows = Math.min(Math.ceil(editor.clientHeight/height)+1,numbers.count-first);
    numbers.style.transform = 'translateY(' + (first*height-editor.scrollTop) + 'px)';
    write(numbers,Array.from({length:rows},(_,i) => i+first+1).join('\n'));
  }
  new ResizeObserver(gutter).observe(editor);
  function update() {
    const changed = dirty(), value = editor.value;
    $('#dirty').hidden = !changed;
    $('#save').disabled = !!saving || !changed;
    numbers.count = 1;
    for (let i = value.indexOf('\n'); i >= 0; i = value.indexOf('\n',i+1)) numbers.count++;
    numbers.style.width = 'calc(' + String(numbers.count).length + 'ch + 22px)';
    gutter();
  }
  editor.oninput = update;
  editor.onscroll = gutter;
  editor.onkeydown = e => {
    if (e.key === 'Escape') return $('#close-file').focus();
    if (e.key !== 'Tab' || e.shiftKey || editor.readOnly) return;
    e.preventDefault();
    // Keep indentation in the textarea's native undo history.
    document.execCommand('insertText',false,current.indent);
  };
  function clearFile() {
    ++reading;
    current = null;
    $('#file-bar').hidden = $('#editor').hidden = $('#editor-tip').hidden = true;
    browser.classList.remove('reading');
    editor.value = numbers.textContent = error.textContent = $('#filename').textContent = '';
    numbers.count = 0;
    preview.hidden = false;
    preview.textContent = 'Choose a file to open it here.';
    tree.querySelector('[aria-pressed=true]')?.setAttribute('aria-pressed','false');
  }
  function show(path,file,line) {
    current = {path,stamp:file.stamp,kind:file.kind};
    browser.classList.add('reading');
    $('#file-bar').hidden = false;
    write($('#filename'),path);
    $('#filename').title = path;
    for (const b of tree.querySelectorAll('.entry[aria-pressed]')) b.setAttribute('aria-pressed',b.path === path);
    const text = file.kind === 'text';
    $('#editor').hidden = $('#editor-tip').hidden = $('#save').hidden = !text;
    preview.hidden = text;
    preview.replaceChildren();
    if (text) {
      editor.value = file.text;
      current.original = editor.value;
      current.indent = /^\t/m.test(file.text) ? '\t' : '  ';
      editor.setAttribute('aria-label','Editing ' + path);
      editor.scrollTop = editor.scrollLeft = 0;
      update();
      goToLine(line);
    } else {
      $('#dirty').hidden = true;
      if (file.kind === 'image') {
        const image = create('img');
        image.alt = path;
        image.src = file.url;
        preview.append(image);
      } else {
        const edId = data.settings.editor || 'vscode';
        const edName = data.editors?.find(e => e.id === edId)?.name || 'VS Code';
        const open = create('button','','Open in ' + edName);
        open.prepend(icon('external'));
        open.onclick = () => attempt(() => bridge.openIn(project,edId),false,error);
        preview.append(file.kind === 'large' ? 'This file is too large to edit here (over 1 MB).' :
          'This is a binary file. It can’t be shown as text.',open);
      }
      $('#close-file').focus();
    }
  }
  function goToLine(line) {
    editor.focus({preventScroll:true});
    if (!line) return;
    const value = editor.value;
    let start = 0;
    for (let i = 1; i < line; i++) {
      const end = value.indexOf('\n',start);
      if (end < 0) break;
      start = end+1;
    }
    const end = value.indexOf('\n',start);
    editor.setSelectionRange(start,end < 0 ? value.length : end);
    editor.scrollTop = (line-1)*parseFloat(getComputedStyle(editor).lineHeight) - editor.clientHeight/3;
  }
  // An agent may have changed the open file. Unsaved edits stay: Save already warns.
  async function reload() {
    const opened = current, stamp = opened?.stamp;
    if (!opened || saving || dirty()) return;
    const file = await bridge.readFile(project,opened.path).catch(() => null);
    if (current !== opened || opened.stamp !== stamp || saving || dirty() || !file?.ok || file.stamp === stamp) return;
    if (file.kind !== opened.kind) return show(opened.path,file);
    opened.stamp = file.stamp;
    if (file.kind === 'image') preview.querySelector('img').src = file.url;
    if (file.kind !== 'text') return;
    const {selectionStart,selectionEnd,scrollTop,scrollLeft} = editor;
    editor.value = file.text;
    opened.original = editor.value;
    editor.setSelectionRange(selectionStart,selectionEnd);
    editor.scrollTop = scrollTop;
    editor.scrollLeft = scrollLeft;
    update();
  }
  addEventListener('focus',reload);
  async function select(path,line) {
    if (current?.path === path) {
      browser.classList.add('reading');
      await reload();
      if (current?.path === path && current.kind === 'text') goToLine(line);
      return;
    }
    if (!await canLeave()) return;
    clearFile();
    const request = ++reading;
    write(preview,'Opening file…');
    browser.classList.add('reading');
    $('#file-bar').hidden = false;
    $('#save').hidden = $('#dirty').hidden = true;
    write($('#filename'),path);
    const problem = create('p');
    const file = await attempt(() => bridge.readFile(project,path),false,problem);
    if (request !== reading) return;
    write(error,problem.textContent);
    if (file) show(path,file,line);
    else write(preview,'Choose another file or try again.');
  }
  async function writeChanges() {
    const {path,stamp} = current, text = editor.value;
    let result = await attempt(() => bridge.writeFile({project,path,text,stamp}),false,error,true);
    if (result?.conflict) {
      const latest = await attempt(() => bridge.readFile(project,path),false,error);
      if (!latest) return false;
      const choice = await decide('This file changed outside Tesseract',
        'Reload to see the version on disk and lose your edits, or overwrite it with your edits.', 'Reload','Overwrite');
      if (choice === 'Reload') {
        show(path,latest);
        return false;
      }
      if (!choice) return false;
      result = await attempt(() => bridge.writeFile({project,path,text,stamp:latest.stamp}),false,error);
      if (result?.conflict) {
        write(error,'The file changed again. Save again to review the latest version.');
        return false;
      }
    }
    if (!result?.ok) return false;
    current.stamp = result.stamp;
    current.original = text;
    gitView.schedule();
    return true;
  }
  async function save() {
    if (saving) return saving;
    if (!dirty()) return true;
    browser.classList.add('reading');
    editor.readOnly = $('#save').disabled = true;
    saving = writeChanges();
    try { return await saving; }
    finally {
      saving = null;
      editor.readOnly = false;
      update();
    }
  }
  $('#save').onclick = save;
  async function canLeave() {
    if (saving) return saving;
    if (!dirty()) return true;
    const choice = await decide('Save changes?', 'You have unsaved edits in ' + current.path + '.', 'Discard','Save');
    return choice === 'Discard' || (choice === 'Save' && save());
  }
  $('#close-file').onclick = async () => {
    if (await canLeave()) { clearFile(); query.focus(); }
  };
  $('#back-files').onclick = () => {
    browser.classList.remove('reading');
    (tree.querySelector('[aria-pressed=true]') || query).focus();
  };
  let closing = false, approved = false;
  addEventListener('beforeunload',e => {
    if (approved || !dirty()) return;
    e.preventDefault();
    e.returnValue = false;
    if (closing) return;
    closing = true;
    setTimeout(async () => {
      if (await canLeave()) {
        approved = true;
        await attempt(() => bridge.closeNow(),false,error);
        approved = false;
      }
      closing = false;
    });
  });
  async function open(path) {
    project = path;
    query.value = '';
    textMode = false;
    clearFile();
    await load();
  }
  async function leave() {
    if (!await canLeave()) return false;
    ++listing;
    ++searching;
    clearFile();
    tree.replaceChildren();
    expanded.clear();
    paths = [];
    project = null;
    return true;
  }
  return {open,leave,find,save,select,searchText,reload};
})();
