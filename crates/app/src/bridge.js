// Runs before the page: `window.mc`, the only way from the page to the app.
(() => {
  const invoke = (...args) => window.__TAURI_INTERNALS__.invoke(...args).catch(err => { throw Error(String(err)); });
  const mc = {}, listeners = new Set();
  for (const method of __METHODS__) mc[method] = (...args) => invoke('call', {method,args});
  // File contents travel as they are, not as a list of numbers.
  mc.attach = ({name,data}) => invoke('attach', data, {headers:{'x-name':encodeURIComponent(name)}});
  mc.dictate = async () => { await invoke('dictate'); return {ok:true}; };
  mc.onUpdate = callback => {
    if (typeof callback !== 'function') throw TypeError('Expected an update callback');
    listeners.add(callback);
    return () => listeners.delete(callback);
  };
  const fixed = (name, value) => Object.defineProperty(window, name, {value});
  fixed('mc', Object.freeze(mc));
  fixed('mcWindow', action => invoke('window', {action}));
  fixed('__mcUpdate', event => { for (const callback of [...listeners]) callback(event); });
  // The page can refuse to close while it holds unsaved text.
  fixed('__mcClosing', () => invoke('closing', {blocked:!dispatchEvent(new Event('beforeunload', {cancelable:true}))}));
})();
