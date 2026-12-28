(() => {
  // This script runs in the page's world. The host treats its results as untrusted.
  window.addEventListener('click', event => {
    if (event.composedPath().some(node => node instanceof HTMLInputElement && node.type === 'file')) {
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  }, true);
  for (const name of ['showOpenFilePicker', 'showSaveFilePicker', 'showDirectoryPicker']) {
    Object.defineProperty(window, name, {value: undefined});
  }
  const showPicker = HTMLInputElement.prototype.showPicker;
  if (showPicker) Object.defineProperty(HTMLInputElement.prototype, 'showPicker', {
    value() { if (this.type !== 'file') return showPicker.call(this); }
  });

  if (window !== window.top || !/^https?:$/.test(location.protocol)) return;
  let active = false, result = null, outline;
  function finish(value) {
    active = false;
    result = value;
    outline?.remove();
    outline = null;
  }
  function element(event) {
    return event.composedPath().find(node => node instanceof Element);
  }
  function selector(node) {
    const parts = [];
    for (let el = node; el && parts.length < 4; el = el.parentElement) {
      if (el.id && el.id.length <= 60) { parts.unshift('#' + CSS.escape(el.id)); break; }
      const siblings = el.parentElement?.children;
      const index = siblings ? Array.prototype.indexOf.call(siblings, el) + 1 : 0;
      parts.unshift(CSS.escape(el.localName) + (index ? ':nth-child(' + index + ')' : ''));
    }
    return Array.from(parts.join(' > ').replace(/[\x00-\x1f\x7f]/g, '')).slice(0, 240).join('');
  }
  window.addEventListener('pointermove', event => {
    if (!active || !event.isTrusted) return;
    const rect = element(event)?.getBoundingClientRect();
    if (!rect) return;
    if (!outline) {
      outline = document.createElement('div');
      outline.style.cssText = 'position:fixed;z-index:2147483647;pointer-events:none;outline:2px solid #438bff;background:#438bff22';
      document.documentElement.append(outline);
    }
    Object.assign(outline.style, {left: rect.x + 'px', top: rect.y + 'px', width: rect.width + 'px', height: rect.height + 'px'});
  }, true);
  window.addEventListener('keydown', event => {
    if (!active || !event.isTrusted || event.key !== 'Escape') return;
    event.preventDefault();
    event.stopImmediatePropagation();
    finish(null);
  }, true);
  window.addEventListener('click', event => {
    if (!active || !event.isTrusted) return;
    const node = element(event);
    if (!node) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    const {width, height} = node.getBoundingClientRect();
    const text = (node.innerText ?? node.textContent ?? '').slice(0, 2000).trim();
    finish({selector:selector(node), text:Array.from(text).slice(0, 1000).join(''),
      width:Math.round(width), height:Math.round(height)});
  }, true);
  Object.defineProperty(window, '__tessPreview', {value(action) {
    if (action === 'start') {
      finish(null);
      active = true;
    } else if (action === 'cancel') {
      finish(null);
    } else if (action === 'read') {
      return active ? 'waiting' : result;
    }
  }});
})();
