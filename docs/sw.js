// App shell cache. Models are cached separately by the worker.
const SHELL = 'tlm-shell-1.7.4';
const ORT = 'tlm-ort-1.20.1';
const FILES = ['./', 'index.html', 'byakaran.html', 'style.css', 'app.js', 'tlm.js', 'texttools.js', 'texttools.json', 'manifest.webmanifest', 'favicon.svg', 'icon-192.png',
  'js/core.js', 'js/ui.js', 'js/dictionary.js', 'js/store.js', 'js/models.js', 'js/guard.js', 'js/compose-context.js', 'js/write.js', 'js/voice.js', 'js/convert.js', 'js/check.js', 'js/tools.js', 'js/preeti.js', 'js/docx.js', 'js/shapes.js', 'js/cheatsheet-data.js', 'js/cheatsheet.js', 'js/keyboard-data.js', 'js/keyboard-controller.js', 'js/keyboard.js', 'js/model-loader.js', 'js/byakaran-session.js', 'js/byakaran-page.js', 'js/gguf-session.js', 'wasm/tlm_wasm.js', 'wasm/tlm_wasm.wasm', 'wasm/tlm_byakaran.js', 'wasm/tlm_byakaran_bg.wasm', 'js/worker.js'];

self.addEventListener('install', (e) => {
  e.waitUntil(caches.open(SHELL).then((c) => c.addAll(FILES)).then(() => self.skipWaiting()));
});

self.addEventListener('activate', (e) => {
  e.waitUntil(
    caches.keys()
      .then((ks) => Promise.all(ks.filter((k) => (k.startsWith('tlm-shell-') && k !== SHELL) || (k.startsWith('tlm-ort-') && k !== ORT)).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (e) => {
  const req = e.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.hostname === 'cdn.jsdelivr.net' && url.pathname.includes('onnxruntime-web')) {
    e.respondWith(caches.open(ORT).then(async (c) => {
      const hit = await c.match(req);
      if (hit) return hit;
      const r = await fetch(req);
      if (r.ok) c.put(req, r.clone());
      return r;
    }));
    return;
  }
  if (url.origin !== location.origin) return;
  e.respondWith(caches.open(SHELL).then(async (c) => {
    const hit = await c.match(req, { ignoreSearch: true });
    const net = fetch(req).then((r) => { if (r.ok) c.put(req, r.clone()); return r; }).catch(() => hit);
    return hit || net;
  }));
});
