'use strict';
const attachments = (() => {
  // Agents and the task list need some text, so files sent alone get this.
  const alone = 'See attached.';
  function setup(box,key,project) {
    const form = box.form, clip = iconButton('clip','Attach files');
    const chips = create('div','chips'), error = create('p','error');
    const menu = create('div','attachment-menu'), picker = create('div','attachment-menu suggestions');
    const uploads = new Map(), pending = new Set();
    let paths, fetching, folder, mention, index;
    error.setAttribute('role','alert');
    clip.setAttribute('aria-haspopup','true');
    menu.popover = 'auto';
    menu.id = box.id + '-attachments';
    clip.popoverTargetElement = menu;
    const pick = create('button','','Choose files…'), reference = create('button','','Mention a project file');
    pick.type = reference.type = 'button';
    pick.prepend(icon('folder'));
    reference.prepend(create('i','','@'));
    menu.append(pick,reference);
    menu.onbeforetoggle = () => requestAnimationFrame(() => {
      if (!menu.matches(':popover-open')) return;
      positionMenu(menu,clip);
      pick.focus();
    });
    menu.onkeydown = e => {
      if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
        e.preventDefault();
        (e.target === pick ? reference : pick).focus();
      }
    };
    picker.id = box.id + '-suggestions';
    picker.popover = 'manual';
    picker.setAttribute('role','listbox');
    picker.setAttribute('aria-label','Project files');
    box.setAttribute('aria-controls',picker.id);
    box.setAttribute('aria-autocomplete','list');
    box.after(clip,menu,picker);
    form.append(chips,error);

    const list = (id = key()) => uploads.get(id) || [];
    function render() {
      const files = list();
      chips.replaceChildren();
      if (files.length && box === promptBox) composer.classList.add('expanded');
      for (const file of files) {
        const chip = create('span','chip'), remove = iconButton('close','Remove ' + file.name);
        chip.title = file.name;
        const name = create('span','',file.name);
        if (file.thumbnail) {
          const img = create('img');
          img.src = file.thumbnail;
          img.alt = '';
          chip.append(img);
        } else chip.append(icon('file'));
        chip.append(name,remove);
        remove.onclick = () => { sent([file.id]); box.focus(); };
        chips.append(chip);
      }
      if (pending.has(key())) chips.append(create('small','','Attaching files…'));
      clip.disabled = pending.has(key());
      form.classList.toggle('attaching',!!chips.childElementCount || !!error.textContent);
    }
    function sent(ids,id = key()) {
      const keep = list(id).filter(f => !ids.includes(f.id));
      if (keep.length) uploads.set(id,keep);
      else uploads.delete(id);
      if (key() === id) render();
    }
    async function upload(items) {
      const id = key();
      if (pending.has(id)) return;
      pending.add(id);
      render();
      const target = create('p');
      await attempt(async () => {
        if (!items) {
          const response = await bridge.pickFiles();
          if (!response?.ok) return response;
          if (list(id).length + response.files.length > 10) throw new Error('Attach up to 10 files per message.');
          uploads.set(id,list(id).concat(response.files));
          return;
        }
        if (items.length + list(id).length > 10) throw new Error('Attach up to 10 files per message.');
        for (const item of items) {
          if (item.size > 20*1024*1024) throw new Error(item.name + ' is larger than 20 MB.');
          const data = new Uint8Array(await item.arrayBuffer());
          const response = await bridge.attach({name:item.name || 'pasted-image.png',data});
          if (!response?.ok) return response;
          const file = {...response.file};
          uploads.set(id,[...list(id),file]);
          if (file.image) {
            // Store only a tiny preview in a draft, never the original image.
            try {
              const bitmap = await createImageBitmap(item,{resizeWidth:48,resizeHeight:48});
              const canvas = create('canvas');
              canvas.width = canvas.height = 48;
              canvas.getContext('2d').drawImage(bitmap,0,0);
              bitmap.close();
              file.thumbnail = canvas.toDataURL();
            } catch { /* The name still identifies an unsupported image. */ }
          }
        }
      },!items,target);
      pending.delete(id);
      if (key() === id) {
        write(error,target.textContent);
        render();
      } else if (target.textContent) alertUser(target.textContent);
    }
    pick.onclick = () => { menu.hidePopover(); box.focus(); upload(); };
    form.addEventListener('paste',e => {
      const images = [...e.clipboardData.files].filter(file => file.type.startsWith('image/'));
      if (!images.length) return;
      e.preventDefault();
      upload(images);
    });
    form.ondragover = e => {
      if (!e.dataTransfer.types.includes('Files')) return;
      e.preventDefault();
      form.classList.add('dragging');
    };
    form.ondragleave = e => { if (!form.contains(e.relatedTarget)) form.classList.remove('dragging'); };
    form.ondrop = e => {
      form.classList.remove('dragging');
      if (!e.dataTransfer.files.length) return;
      e.preventDefault();
      box.focus();
      upload([...e.dataTransfer.files]);
    };

    function dismiss() {
      if (picker.matches(':popover-open')) picker.hidePopover();
      picker.replaceChildren();
      box.removeAttribute('aria-activedescendant');
      mention = paths = fetching = null;
    }
    function highlightOption(next) {
      const options = picker.querySelectorAll('[role=option]');
      if (!options.length) return;
      options[index]?.setAttribute('aria-selected','false');
      index = (next+options.length)%options.length;
      options[index].setAttribute('aria-selected','true');
      box.setAttribute('aria-activedescendant',options[index].id);
      options[index].scrollIntoView({block:'nearest'});
    }
    function insert(path) {
      const {start,end} = mention;
      box.setRangeText('@' + path + ' ',start,end,'end');
      dismiss();
      box.focus();
      box.dispatchEvent(new Event('input'));
    }
    async function suggest() {
      const end = box.selectionStart;
      const match = /(?:^|\s)@([^\s@]*)$/.exec(box.value.slice(0,end));
      if (!match || end !== box.selectionEnd || !project() || document.activeElement !== box) return dismiss();
      const term = match[1].toLowerCase();
      const request = mention = {start:end-term.length-1,end};
      folder = project();
      if (!paths) {
        const id = key(), problem = create('p');
        fetching ||= attempt(() => bridge.files(folder),false,problem).then(found => {
          if (key() === id) write(error,problem.textContent);
          return found;
        });
        const result = await fetching;
        if (mention !== request) return;
        if (!result) return dismiss();
        paths = result.files;
      }
      const matches = paths.filter(path => path.toLowerCase().includes(term)).slice(0,60);
      picker.replaceChildren();
      if (!matches.length) picker.append(create('small','','No matching files'));
      matches.forEach((path,i) => {
        const option = create('div','suggestion',path);
        option.setAttribute('role','option');
        option.id = picker.id + '-' + i;
        option.onclick = () => insert(path);
        picker.append(option);
      });
      if (!picker.matches(':popover-open')) picker.showPopover();
      positionMenu(picker,box);
      highlightOption(0);
    }
    reference.onclick = () => {
      menu.hidePopover();
      box.focus();
      const space = /\S$/.test(box.value.slice(0,box.selectionStart));
      box.setRangeText(space ? ' @' : '@',box.selectionStart,box.selectionEnd,'end');
      box.dispatchEvent(new Event('input'));
    };
    picker.onmousedown = e => e.preventDefault();
    box.addEventListener('input',suggest);
    box.addEventListener('blur',dismiss);
    box.addEventListener('click',dismiss);
    box.addEventListener('keydown',e => {
      if (!mention || e.isComposing) return;
      if (['ArrowLeft','ArrowRight','Home','End'].includes(e.key)) return dismiss();
      if (!['ArrowDown','ArrowUp','Enter','Tab','Escape'].includes(e.key)) return;
      const option = picker.querySelector('[aria-selected=true]');
      if ((!option && ['Enter','Tab'].includes(e.key)) || (e.ctrlKey && e.key === 'Enter')) return dismiss();
      e.preventDefault();
      e.stopPropagation();
      if (e.key === 'Escape') dismiss();
      else if (e.key === 'Enter' || e.key === 'Tab') option?.click();
      else highlightOption(index + (e.key === 'ArrowUp' ? -1 : 1));
    });
    function close() {
      dismiss();
      if (menu.matches(':popover-open')) menu.hidePopover();
      write(error,'');
      chips.replaceChildren();
    }
    function prune() {
      for (const id of uploads.keys()) if (!jobs.has(id)) uploads.delete(id);
    }
    return {error,render,close,upload,sent,prune,restore(id,files) { uploads.set(id,files); if (id === key()) render(); },ids:() => list().map(f => f.id),pending:() => pending.has(key()),
      active:() => !!(pending.has(key()) || list().length || mention),
      projectChanged:() => { if (folder !== project()) dismiss(); }};
  }
  return {
    alone,
    composer:setup(promptBox,() => 'composer',() => currentProject),
    reply:setup(message,() => selected,() => jobs.get(selected)?.project)
  };
})();
