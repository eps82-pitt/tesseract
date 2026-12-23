// The buttons of the desktop app's window. In a browser there are none.
'use strict';
if (window.mcWindow) {
  document.documentElement.style.setProperty('--bar','36px');
  const paths = {minimize:'M1 5.5h9',maximize:'M1.5 1.5h8v8h-8z',close:'M1.5 1.5l8 8m0-8l-8 8'};
  for (const [action,path] of Object.entries(paths)) {
    const button = document.createElement('button');
    button.className = 'window-button';
    button.dataset.action = action;
    // Not a stop on the way through the page with Tab: Alt+F4 and Win+arrows do the same.
    button.tabIndex = -1;
    button.setAttribute('aria-label',action[0].toUpperCase() + action.slice(1));
    button.innerHTML = '<svg viewBox="0 0 11 11" width="11" height="11" aria-hidden="true"><path d="' + path + '" fill="none" stroke="currentColor"/></svg>';
    button.onclick = () => window.mcWindow(action);
    document.querySelector('#titlebar').append(button);
  }
}
