'use strict';
(() => {
  const buttons = [...document.querySelectorAll('[data-dictate]')];
  let pending;
  const visible = box => box.getClientRects().length && !box.disabled && !box.readOnly;
  for (const button of buttons) {
    button.onpointerdown = e => e.preventDefault();
    button.onclick = async () => {
      if (!pending && button.getAttribute('aria-pressed') !== 'true') {
        const box = $('#' + button.dataset.dictate);
        if (!visible(box)) return;
        box.focus();
        pending = {box, value:box.value, start:box.selectionStart, end:box.selectionEnd, selected};
      }
      if (await attempt(() => bridge.dictate()) === null) pending = null;
    };
  }
  window.startDictation = () => {
    const available = buttons.filter(b => visible(b) && visible($('#' + b.dataset.dictate)));
    const button = available.find(b => b.dataset.dictate === document.activeElement.id) || available[0];
    if (button && !document.querySelector('dialog[open]')) button.click();
    else alertUser('Open the composer or a reply to dictate.');
  };
  window.voiceUpdate = (phase, text, external) => {
    const listening = phase === 'Listening';
    const finished = phase === 'Ready' || phase === 'Dictation stopped' || phase === 'Whisper installed';
    for (const button of buttons) {
      button.disabled = !finished && !listening;
      button.setAttribute('aria-pressed', String(listening));
      button.title = finished ? 'Dictate locally (Ctrl+Alt+D)' : listening ? 'Stop dictation (Ctrl+Alt+D)' : phase;
      button.setAttribute('aria-label', button.title);
      button.dataset.voice = finished ? '' : listening ? 'Stop' : phase;
    }
    if (!finished) return;
    const target = pending;
    pending = null;
    if (external) return;
    if (phase !== 'Ready') return alertUser(text);
    if (!target || !text) return;
    const {box, value, start, end} = target;
    if (value !== box.value || !visible(box) || (box.id === 'message' && target.selected !== selected)) {
      return alertUser('The draft changed. Your dictation was: ' + text);
    }
    const before = /\S$/.test(value.slice(0,start)) ? ' ' : '';
    const after = /^[\p{L}\p{N}]/u.test(value.slice(end)) ? ' ' : '';
    box.setRangeText(before + text + after, start, end, 'end');
    box.dispatchEvent(new Event('input', {bubbles:true}));
  };
})();
