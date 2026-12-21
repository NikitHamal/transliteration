const $ = (id) => document.getElementById(id);
document.querySelectorAll('#guide-tabs button').forEach((btn) => btn.addEventListener('click', () => {
  const tab = btn.dataset.tab;
  document.querySelectorAll('#guide-tabs button').forEach((b) => {
    const on = b.dataset.tab === tab;
    b.classList.toggle('on', on);
    b.setAttribute('aria-selected', String(on));
  });
  document.querySelectorAll('.g-panel').forEach((p) => p.classList.toggle('on', p.id === 'g-' + tab));
}));
const call = (m) => new Promise((res) => { try { chrome.runtime.sendMessage(m, (x) => res(chrome.runtime.lastError ? { error: chrome.runtime.lastError.message } : x || {})); } catch (e) { res({ error: String(e) }); } });
(async () => {
  $('ver').textContent = 'v' + chrome.runtime.getManifest().version + ' · no network · no tracking';
  const v = await chrome.storage.local.get(['enabled', 'lang', 'danda', 'bar', 'disabledHosts', 'pref', 'enWords']);
  const paintLearned = (p, e) => { $('learned').textContent = Object.keys(p || {}).length + ' choices · ' + Object.keys(e || {}).length + ' English words'; };
  paintLearned(v.pref, v.enWords);
  $('forget').addEventListener('click', async () => { await chrome.storage.local.set({ pref: {}, enWords: {} }); paintLearned({}, {}); });
  let host = '';
  try { const [tab] = await chrome.tabs.query({ active: true, currentWindow: true }); host = new URL(tab.url).hostname; } catch { /* chrome:// pages */ }
  const off = new Set(v.disabledHosts || []);
  let lang = v.lang || 'ne';
  $('enabled').checked = v.enabled !== false; $('danda').checked = v.danda !== false; $('bar').checked = v.bar !== false;
  $('host').textContent = host || 'this site'; $('siteoff').checked = off.has(host); $('siteoff').disabled = !host;
  const paintLang = () => document.querySelectorAll('#lang button').forEach((b) => b.classList.toggle('on', b.dataset.v === lang));
  paintLang();
  const save = async () => {
    if (host) { $('siteoff').checked ? off.add(host) : off.delete(host); }
    await chrome.storage.local.set({ enabled: $('enabled').checked, lang, danda: $('danda').checked, bar: $('bar').checked, disabledHosts: [...off] });
    chrome.action.setBadgeText({ text: $('enabled').checked ? '' : 'off' });
  };
  for (const id of ['enabled', 'bar', 'danda', 'siteoff']) $(id).addEventListener('change', save);
  document.querySelectorAll('#lang button').forEach((b) => b.addEventListener('click', () => { lang = b.dataset.v; paintLang(); save(); }));
  setTimeout(() => $('try').focus(), 60);

  async function health() {   // real round-trip through service worker -> offscreen engine -> back
    $('dot').className = 'dot'; $('stat').textContent = 'Starting model…'; $('diag').classList.remove('on');
    const r = await call({ t: 'tlm:cands', word: 'namaste', lang: 'ne', n: 3 });
    if (r.cands && r.cands.length) {
      const t1 = performance.now(); await call({ t: 'tlm:cands', word: 'dhanyabad' + Math.floor(Math.random() * 9), lang: 'ne', n: 3 });
      $('dot').className = 'dot ok'; $('stat').textContent = 'Ready · ' + r.cands[0] + ' · ' + Math.max(1, Math.round(performance.now() - t1)) + ' ms';
    } else {
      $('dot').className = 'dot bad'; $('stat').textContent = 'Model not running';
      $('why').textContent = String(r.error || 'unknown error').slice(0, 160); $('diag').classList.add('on');
    }
  }
  $('retry').addEventListener('click', async () => { await call({ t: 'bg:restart' }); health(); });
  health();
})();
