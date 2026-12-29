'use strict';
const SHELL = ['/','/app.js','/style.css','/icon.png'];

self.addEventListener('install',e => e.waitUntil(caches.open('shell').then(c => c.addAll(SHELL)).then(() => self.skipWaiting())));
self.addEventListener('activate',e => e.waitUntil(self.clients.claim()));

// Newest first. The copy only opens the page while the computer sleeps, so it can say so.
self.addEventListener('fetch',e => {
  const url = new URL(e.request.url);
  if (e.request.method !== 'GET' || url.origin !== location.origin || !SHELL.includes(url.pathname)) return;
  e.respondWith((async () => {
    const cache = await caches.open('shell');
    try {
      const answer = await fetch(e.request,{signal:AbortSignal.timeout(5000)});
      if (!answer.ok) throw new Error(answer.status);
      if (!url.search) await cache.put(url.pathname,answer.clone());
      return answer;
    } catch {
      return await cache.match(url.pathname) || Response.error();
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
