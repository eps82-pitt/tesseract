'use strict';

const chatOptions = (() => {
  const panel = $('#chat-options');
  let key, current, options = {};
  function button(label,click) {
    const b = create('button','',label);
    b.type = 'button';
    b.onclick = click;
    return b;
  }
  function picker(label,choose) {
    const box = create('div','settings-row-ctrl');
    const menu = settingsView.parts.buildChoiceControl(null,label,choose);
    const [model,effort] = menu.querySelectorAll('select');
    model.setAttribute('aria-label','Reply model');
    effort.setAttribute('aria-label','Reply effort');
    box.append(menu);
    return box;
  }
  function switchAtLimit(j,actions) {
    let picked;
    const send = button('Continue',async () => {
      send.disabled = true;
      const res = await attemptFor(j.id,$('#limit-error'),() => bridge.limitChoice({id:j.id,choice:'another',...picked}));
      if (res?.ok) refresh();
      else send.disabled = false;
    });
    send.disabled = true;
    const menu = picker('Choose a model',choice => {
      picked = choice;
      send.disabled = !choice || (choice.agent === j.agent && choice.model === j.model);
    });
    actions.replaceChildren(menu,send,button('Cancel',refresh));
    menu.querySelector('select').focus();
  }
  function show(j,canSend) {
    const working = j.status === 'running' || j.check?.state === 'running';
    const state = JSON.stringify([j.id,j.agent,j.model,j.next,canSend,working,data.agents.map(a => [a.id,a.available,a.signedOut,a.models?.length])]);
    if (state === key) return;
    key = state;
    current = j.id;
    options = {};
    panel.replaceChildren();
    if (j.next) {
      const box = create('div','pending-message');
      const error = create('div','error');
      async function cancel(edit) {
        if (edit && (message.value || attachments.reply.active())) {
          write(error,'Send or clear your draft first.');
          return;
        }
        const res = await attemptFor(j.id,error,() => bridge.cancelNext(j.id));
        if (!res?.ok || !edit) return;
        attachments.reply.restore(j.id,res.files);
        drafts.set(j.id,res.text);
        saveMap('replies',drafts);
        if (selected === j.id) {
          message.value = res.text;
          grow(message);
          message.focus();
        }
      }
      box.append(create('span','',[j.next.text,...j.next.files.map(f => f.name)].join(' · ')),
        button('Edit',() => cancel(true)),button('Remove',() => cancel(false)));
      panel.append(box,error);
    }
    if (!canSend || j.subagent) return;
    if (!working) {
      panel.append(picker('Keep ' + modelName(j),choice => { options = choice || {}; }));
    } else if (!j.next) {
      const label = create('label'), after = create('input');
      after.type = 'checkbox';
      after.onchange = () => { options = after.checked ? {after:true} : {}; };
      label.append(after,' Send after this turn');
      panel.append(label);
    }
  }
  function notes(project,makeRow,id) {
    const area = create('textarea'), wrap = create('div'), list = create('div');
    area.id = id;
    area.maxLength = 8000;
    area.disabled = true;
    const row = makeRow('Project notes','Shared with new tasks and subagents.',wrap,{full:true,forId:id});
    let timer, saved = '';
    const save = async () => {
      clearTimeout(timer);
      const text = area.value;
      if (text === saved) return;
      const result = await attempt(() => bridge.saveNotes({project,text}),false,row.errorBox);
      if (result?.ok) saved = text;
    };
    area.oninput = () => {
      clearTimeout(timer);
      timer = setTimeout(save,500);
    };
    area.onblur = save;
    wrap.append(area,list);
    async function update(action) {
      clearTimeout(timer);
      area.disabled = true;
      const result = await attempt(() => action ? bridge.saveNotes({project,text:area.value,...action}) : bridge.notes(project),false,row.errorBox);
      if (!result?.ok) {
        if (action) area.disabled = false;
        return;
      }
      area.value = saved = result.text;
      area.disabled = false;
      list.replaceChildren();
      if (result.suggested.length) list.append(create('small','','Suggested by agents'));
      for (const note of result.suggested) {
        const item = create('div','pending-message');
        item.append(create('span','',note),button('Accept',() => update({accept:note})),button('Dismiss',() => update({dismiss:note})));
        list.append(item);
      }
    }
    update();
    return row;
  }
  return {show,switchAtLimit,notes,values:id => id === current ? options : {}};
})();
