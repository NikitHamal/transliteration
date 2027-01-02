// Standalone Byakaran v0.1 Try-It page controller.
// Loads byakaran-v0.1/ on demand from Hugging Face via the existing WASM runtime.
import { ByakaranSession } from './byakaran-session.js';
import { BYAKARAN_MODEL, BYAKARAN_PRESETS, resolveByakaranPreset } from './models.js';

export const BYAKARAN_SAMPLES = [
  {
    text: 'कहाँ जना लाग्नुभएको हो?',
    tag: 'Homograph · जना → जान',
  },
  {
    text: 'त्यहाँ पाँच जान मानिसहरू आएका थिए।',
    tag: 'Homograph · जान → जना',
  },
  {
    text: 'आज धेरै पनि परिरहेको छ।',
    tag: 'Homograph · पनि → पानी',
  },
  {
    text: 'म पानी बजार जान्छु।',
    tag: 'Homograph · पानी → पनि',
  },
  {
    text: 'परीक्षाको परिमाण राम्रो आयो ।',
    tag: 'Confusable · परिमाण → परिणाम',
  },
  {
    text: 'सरकार ले नया नीति लागु गरेको छन ।',
    tag: 'Grammar · spacing & verb',
  },
];

/**
 * Compute a word-level LCS diff between original and corrected Nepali strings.
 * Returns an array of `{ type: 'same' | 'del' | 'ins', text: string }`.
 */
export function computeWordDiff(original, corrected) {
  const a = String(original ?? '').trim() ? String(original).trim().split(/\s+/) : [];
  const b = String(corrected ?? '').trim() ? String(corrected).trim().split(/\s+/) : [];
  const n = a.length;
  const m = b.length;
  const dp = Array.from({ length: n + 1 }, () => new Int32Array(m + 1));

  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      if (a[i] === b[j]) {
        dp[i][j] = dp[i + 1][j + 1] + 1;
      } else {
        dp[i][j] = dp[i + 1][j] >= dp[i][j + 1] ? dp[i + 1][j] : dp[i][j + 1];
      }
    }
  }

  const ops = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      ops.push({ type: 'same', text: a[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      ops.push({ type: 'del', text: a[i] });
      i++;
    } else {
      ops.push({ type: 'ins', text: b[j] });
      j++;
    }
  }
  while (i < n) ops.push({ type: 'del', text: a[i++] });
  while (j < m) ops.push({ type: 'ins', text: b[j++] });
  return ops;
}

function formatMb(bytes) {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function initPage() {
  const inputEl = document.getElementById('byk-input');
  if (!inputEl) return;

  const presetsEl = document.getElementById('byk-presets');
  const presetDescEl = document.getElementById('byk-preset-desc');
  const sampleGridEl = document.getElementById('byk-sample-grid');
  const checkBtn = document.getElementById('byk-check-btn');
  const clearBtn = document.getElementById('byk-clear-btn');
  const loadBtn = document.getElementById('byk-load-btn');
  const dotEl = document.getElementById('byk-dot');
  const loadTitleEl = document.getElementById('byk-load-title');
  const loadSubEl = document.getElementById('byk-load-sub');
  const progressTrackEl = document.getElementById('byk-progress-track');
  const progressFillEl = document.getElementById('byk-progress-fill');
  const resultCardEl = document.getElementById('byk-result-card');
  const diffEl = document.getElementById('byk-diff');
  const outputEl = document.getElementById('byk-output');
  const statusPillEl = document.getElementById('byk-status-pill');
  const latencyPillEl = document.getElementById('byk-latency-pill');
  const scorePillEl = document.getElementById('byk-score-pill');
  const copyBtn = document.getElementById('byk-copy-btn');
  const applyBtn = document.getElementById('byk-apply-btn');
  const copyNoteEl = document.getElementById('byk-copy-note');
  const themeBtn = document.getElementById('byk-theme');
  const themeIcEl = document.getElementById('byk-theme-ic');
  const shortcutEl = document.getElementById('byk-shortcut');

  const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent || '');
  if (shortcutEl && isMac) shortcutEl.textContent = '⌘ Enter';

  let activePreset = resolveByakaranPreset(BYAKARAN_MODEL.defaultPreset);
  let session = null;
  let loadingPromise = null;
  let lastCorrected = '';

  function syncThemeIcon() {
    const dark = document.documentElement.dataset.theme === 'dark';
    if (themeIcEl) {
      themeIcEl.innerHTML = `<use href="#${dark ? 'i-sun' : 'i-moon'}"/>`;
    }
  }
  syncThemeIcon();

  if (themeBtn) {
    themeBtn.addEventListener('click', () => {
      const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
      document.documentElement.dataset.theme = next;
      try {
        const saved = JSON.parse(localStorage.getItem('tlm.v2.settings') || '{}');
        saved.theme = next;
        localStorage.setItem('tlm.v2.settings', JSON.stringify(saved));
      } catch { /* ignore storage failures */ }
      syncThemeIcon();
    });
  }

  function renderPresets() {
    presetsEl.textContent = '';
    for (const preset of BYAKARAN_PRESETS) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'byk-preset-btn';
      btn.dataset.preset = preset.id;
      btn.textContent = preset.label;
      btn.setAttribute('aria-pressed', String(preset.id === activePreset));
      btn.addEventListener('click', () => {
        activePreset = preset.id;
        renderPresets();
        if (session && inputEl.value.trim()) {
          runCheck();
        }
      });
      presetsEl.appendChild(btn);
    }
    const meta = BYAKARAN_PRESETS.find((p) => p.id === activePreset);
    if (presetDescEl) presetDescEl.textContent = meta ? meta.description : '';
  }

  function renderSamples() {
    sampleGridEl.textContent = '';
    for (const sample of BYAKARAN_SAMPLES) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'byk-sample-btn';

      const textSpan = document.createElement('span');
      textSpan.className = 'byk-sample-text';
      textSpan.lang = 'ne';
      textSpan.textContent = sample.text;

      const tagSpan = document.createElement('span');
      tagSpan.className = 'byk-sample-tag';
      tagSpan.textContent = sample.tag;

      btn.append(textSpan, tagSpan);
      btn.addEventListener('click', () => {
        inputEl.value = sample.text;
        inputEl.focus();
        runCheck();
      });
      sampleGridEl.appendChild(btn);
    }
  }

  function setLoadState(state, title, subtitle, progress = null) {
    dotEl.dataset.state = state;
    loadTitleEl.textContent = title;
    loadSubEl.textContent = subtitle;
    if (state === 'loading') {
      loadBtn.disabled = true;
      progressTrackEl.hidden = false;
      if (progress && progress.bytesTotal > 0) {
        const pct = Math.max(2, Math.min(100, Math.round((progress.bytesLoaded / progress.bytesTotal) * 100)));
        progressFillEl.classList.remove('indeterminate');
        progressFillEl.style.width = `${pct}%`;
      } else {
        progressFillEl.classList.add('indeterminate');
        progressFillEl.style.width = '';
      }
    } else if (state === 'ready') {
      loadBtn.hidden = true;
      progressTrackEl.hidden = true;
    } else if (state === 'error') {
      loadBtn.hidden = false;
      loadBtn.disabled = false;
      loadBtn.querySelector('span').textContent = 'Retry Load';
      progressTrackEl.hidden = true;
    } else {
      loadBtn.hidden = false;
      loadBtn.disabled = false;
      progressTrackEl.hidden = true;
    }
  }

  async function ensureSession() {
    if (session) return session;
    if (loadingPromise) return loadingPromise;

    const t0 = performance.now();
    setLoadState('loading', 'Downloading Byakaran v0.1…', `Fetching model from Hugging Face (${BYAKARAN_MODEL.size})…`);

    loadingPromise = ByakaranSession.load({
      onProgress: (ev) => {
        if (ev.stage === 'Downloading' && ev.bytesTotal > 0) {
          const pct = Math.round((ev.bytesLoaded / ev.bytesTotal) * 100);
          setLoadState(
            'loading',
            `Downloading Byakaran v0.1 (${pct}%)…`,
            `${formatMb(ev.bytesLoaded)} / ${formatMb(ev.bytesTotal)} — cached locally for offline use`,
            ev,
          );
        } else if (ev.stage === 'Starting') {
          setLoadState('loading', 'Initializing WebAssembly runtime…', 'Loading weights into memory…');
        } else {
          setLoadState('loading', 'Loading Byakaran v0.1…', 'Checking browser cache…');
        }
      },
    }).then((loaded) => {
      session = loaded;
      const loadSec = ((performance.now() - t0) / 1000).toFixed(1);
      setLoadState(
        'ready',
        'Byakaran v0.1 ready',
        `Loaded locally in ${loadSec}s · Runs 100% on-device in WebAssembly`,
      );
      return session;
    }).catch((err) => {
      loadingPromise = null;
      const msg = String((err && err.message) || err || 'Download failed');
      setLoadState('error', 'Could not load Byakaran v0.1', msg);
      throw err;
    });

    return loadingPromise;
  }

  function renderDiff(original, corrected) {
    diffEl.textContent = '';
    const ops = computeWordDiff(original, corrected);
    if (!ops.length) return;
    ops.forEach((op, idx) => {
      if (idx > 0) diffEl.appendChild(document.createTextNode(' '));
      if (op.type === 'same') {
        diffEl.appendChild(document.createTextNode(op.text));
      } else {
        const span = document.createElement('span');
        span.className = op.type === 'del' ? 'byk-diff-del' : 'byk-diff-ins';
        span.textContent = op.text;
        diffEl.appendChild(span);
      }
    });
  }

  async function runCheck() {
    const text = inputEl.value.trim();
    if (!text) {
      resultCardEl.hidden = true;
      return;
    }

    checkBtn.disabled = true;
    copyNoteEl.textContent = '';
    try {
      const activeSession = await ensureSession();
      if (!activeSession) return;

      const t0 = performance.now();
      const res = activeSession.correctText(text, {
        preset: activePreset,
        maxPasses: 1,
        applyGuard: true,
        verifyWordDiffs: true,
      });
      const latencyMs = performance.now() - t0;

      const corrected = typeof res?.text === 'string' ? res.text : text;
      const changed = corrected !== text;
      lastCorrected = corrected;

      renderDiff(text, corrected);
      outputEl.textContent = corrected;

      statusPillEl.textContent = changed ? 'Corrections suggested' : 'Looks good · no changes';
      statusPillEl.className = `byk-pill ${changed ? 'changed' : 'ok'}`;
      latencyPillEl.textContent = `${latencyMs.toFixed(0)} ms`;

      if (typeof res?.sent_err_prob === 'number') {
        scorePillEl.hidden = false;
        scorePillEl.textContent = `err ${(res.sent_err_prob * 100).toFixed(1)}%`;
      } else {
        scorePillEl.hidden = true;
      }

      resultCardEl.hidden = false;
    } catch {
      // Error state is already shown in the model loader card.
    } finally {
      checkBtn.disabled = false;
    }
  }

  loadBtn.addEventListener('click', () => {
    ensureSession().catch(() => {});
  });

  checkBtn.addEventListener('click', () => {
    runCheck();
  });

  clearBtn.addEventListener('click', () => {
    inputEl.value = '';
    resultCardEl.hidden = true;
    lastCorrected = '';
    copyNoteEl.textContent = '';
    inputEl.focus();
  });

  inputEl.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
      e.preventDefault();
      runCheck();
    }
  });

  copyBtn.addEventListener('click', async () => {
    if (!lastCorrected) return;
    try {
      await navigator.clipboard.writeText(lastCorrected);
      copyNoteEl.textContent = 'Copied to clipboard';
    } catch {
      copyNoteEl.textContent = 'Copy unavailable';
    }
  });

  applyBtn.addEventListener('click', () => {
    if (!lastCorrected) return;
    inputEl.value = lastCorrected;
    copyNoteEl.textContent = 'Applied to input';
    inputEl.focus();
  });

  renderPresets();
  renderSamples();
}

if (typeof document !== 'undefined') {
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', initPage);
  } else {
    initPage();
  }
}
