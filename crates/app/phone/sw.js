'use strict';
const SHELL = ['/','/app.js','/style.css','/icon.png'];
// The computer puts in what the files hash to, so a new version of the page is a new worker with its own copy.
const COPY = 'shell-VERSION';

self.addEventListener('install',e => e.waitUntil(caches.open(COPY).then(c => c.addAll(SHELL)).then(() => self.skipWaiting())));
self.addEventListener('activate',e => e.waitUntil((async () => {
  for (const name of await caches.keys()) if (name.startsWith('shell') && name !== COPY) await caches.delete(name);
  await self.clients.claim();
})()));

// The copy first, so the page opens at once, also while the computer sleeps.
self.addEventListener('fetch',e => {
  const url = new URL(e.request.url);
  if (e.request.method !== 'GET' || url.origin !== location.origin || !SHELL.includes(url.pathname)) return;
  e.respondWith((async () => {
    const copy = await (await caches.open(COPY)).match(url.pathname);
    // The Home Screen keeps the code in its address for good. Only a phone that still has to connect needs the page made for it.
    if (copy && (!url.search || await caches.has('connected'))) return copy;
    try {
      const answer = await fetch(e.request,{signal:AbortSignal.timeout(5000)});
      if (!answer.ok) throw new Error(answer.status);
      return answer;
    } catch {
      return copy || Response.error();
    }
  })());
});

// An iPhone takes the permission away when a push shows nothing, so every one shows something.
self.addEventListener('push',e => {
  let note = {};
  try { note = e.data.json(); } catch {}
  e.waitUntil(self.registration.showNotification(note.title || 'Tesseract',{
    body:note.body || '', tag:note.id || 'tesseract', renotify:!note.silent, silent:!!note.silent, icon:'/icon.png', data:{id:note.id || ''}
  }));
});
self.addEventListener('notificationclick',e => {
  e.notification.close();
  const {id} = e.notification.data || {}, hash = id ? '#job=' + encodeURIComponent(id) : '';
  e.waitUntil((async () => {
    const [page] = await self.clients.matchAll({type:'window',includeUncontrolled:true});
    if (!page) return self.clients.openWindow('/' + hash);
    page.postMessage({open:hash});
    return page.focus();
  })());
});
