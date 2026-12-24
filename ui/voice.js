'use strict';
// Windows' own voice typing (Win+H) writes wherever the cursor is, so put it there first.
for (const button of document.querySelectorAll('[data-dictate]')) {
  // The text field keeps the focus.
  button.onpointerdown = e => e.preventDefault();
  button.onclick = async () => {
    const box = $('#' + button.dataset.dictate);
    box.focus();
    box.setSelectionRange(box.value.length,box.value.length);
    await attempt(() => bridge.dictate());
  };
}
