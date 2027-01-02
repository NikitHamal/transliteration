// On-demand Byakaran v0.1 WASM session wrapper with graceful fallback to rule-based TextTools.fix.
import {
  BYAKARAN_BASE_URL,
  BYAKARAN_MODEL_FILE,
  BYAKARAN_TOKENIZER_FILE,
  BYAKARAN_VERSION,
  loadByakaranAssets,
  taggedError,
} from './model-loader.js';
import { BYAKARAN_PRESETS, resolveByakaranPreset } from './models.js';

let _wasmPromise = null;

export async function initByakaranWasm({ loadWasmFn } = {}) {
  if (typeof loadWasmFn === 'function') {
    return loadWasmFn();
  }
  if (!_wasmPromise) {
    _wasmPromise = (async () => {
      const mod = await import('../wasm/tlm_byakaran.js');
      if (typeof mod.default === 'function') {
        await mod.default();
      }
      if (typeof mod.WasmByakaran !== 'function') {
        throw taggedError('wasm', 'Byakaran runtime unavailable', 'WasmByakaran export missing');
      }
      return mod;
    })().catch((e) => {
      _wasmPromise = null;
      if (e && e.code) throw e;
      const raw = String((e && e.message) || e);
      throw taggedError('wasm', 'Byakaran runtime unavailable', `Failed to load Byakaran v0.1 WASM module: ${raw}`);
    });
  }
  return _wasmPromise;
}

export class ByakaranSession {
  constructor(wasmInstance, { version = BYAKARAN_VERSION } = {}) {
    this._inst = wasmInstance;
    this.version = version;
    this._presets = null;
  }

  static async load({
    baseUrl = BYAKARAN_BASE_URL,
    modelFile = BYAKARAN_MODEL_FILE,
    tokenizerFile = BYAKARAN_TOKENIZER_FILE,
    fetchImpl = fetch,
    cacheStorage,
    isCanceled = () => false,
    onProgress,
    wasmModule,
    loadWasmFn,
  } = {}) {
    const [wasm, assets] = await Promise.all([
      wasmModule ? Promise.resolve(wasmModule) : initByakaranWasm({ loadWasmFn }),
      loadByakaranAssets({
        baseUrl,
        modelFile,
        tokenizerFile,
        fetchImpl,
        cacheStorage,
        isCanceled,
        onProgress,
      }),
    ]);
    if (isCanceled() || !assets) return null;

    const u8 = assets.modelBytes instanceof Uint8Array
      ? assets.modelBytes
      : new Uint8Array(assets.modelBytes);
    const inst = new wasm.WasmByakaran(u8);
    try {
      inst.load_tokenizer_json(assets.tokenizerJson);
    } catch (e) {
      if (typeof inst.free === 'function') {
        try { inst.free(); } catch { /* ignore */ }
      }
      throw e;
    }
    return new ByakaranSession(inst, { version: assets.version || BYAKARAN_VERSION });
  }

  formatVersion() {
    if (!this._inst || typeof this._inst.format_version !== 'function') {
      return 1;
    }
    return Number(this._inst.format_version()) || 1;
  }

  presets() {
    if (!this._presets) {
      try {
        const parsed = JSON.parse(this._inst.presets_json());
        if (Array.isArray(parsed) && parsed.length) {
          this._presets = parsed;
        }
      } catch { /* fall back to catalog presets */ }
      if (!this._presets) {
        this._presets = BYAKARAN_PRESETS.map((p) => p.id);
      }
    }
    return this._presets.slice();
  }

  _adaptPreset(preset) {
    const resolved = resolveByakaranPreset(preset);
    const available = this.presets();
    if (available.includes(resolved)) return resolved;
    if (resolved === 'high_prec_95') {
      if (available.includes('strict_95')) return 'strict_95';
      if (available.includes('high_prec_90')) return 'high_prec_90';
    }
    if (resolved === 'max_recall' && available.includes('balanced')) {
      return 'balanced';
    }
    if (resolved === 'ultra_safe_97' && available.includes('max_safe_98')) {
      return 'max_safe_98';
    }
    return available.includes('balanced') ? 'balanced' : (available[0] || resolved);
  }

  correctText(text, {
    preset = 'balanced',
    maxPasses = 1,
    applyGuard = true,
    verifyWordDiffs = true,
    minSpanErrProb = undefined,
    minEditMargin = undefined,
    maxSpanCopyProb = undefined,
    sentThreshold = undefined,
    spanMargin = undefined,
  } = {}) {
    if (!this._inst) {
      throw new Error('Byakaran session has been disposed');
    }
    const resolvedPreset = this._adaptPreset(preset);
    const passes = Math.max(1, Math.min(2, Number(maxPasses) || 1));
    const raw = this._inst.correct_text_json(
      String(text ?? ''),
      resolvedPreset,
      passes,
      Boolean(applyGuard),
      Boolean(verifyWordDiffs),
      minSpanErrProb,
      minEditMargin,
      maxSpanCopyProb,
      sentThreshold,
      spanMargin,
    );
    return JSON.parse(raw);
  }

  dispose() {
    if (this._inst && typeof this._inst.free === 'function') {
      try { this._inst.free(); } catch { /* ignore */ }
    }
    this._inst = null;
  }
}

/**
 * Correct Nepali Devanagari text with Byakaran v0.1 when loaded, gracefully falling back
 * to rule-based TextTools.fix when the neural model is not yet loaded, unavailable, or offline.
 */
export async function correctWithFallback({
  text,
  session = null,
  fallbackFix,
  preset = 'balanced',
  maxPasses = 1,
  applyGuard = true,
  verifyWordDiffs = true,
  minSpanErrProb,
  minEditMargin,
  maxSpanCopyProb,
  sentThreshold,
  spanMargin,
} = {}) {
  const input = String(text ?? '');
  if (!input.trim()) {
    return { text: input, engine: session ? 'byakaran-v0.1' : 'rules', changed: false, detail: null };
  }
  if (session) {
    try {
      const res = session.correctText(input, {
        preset,
        maxPasses,
        applyGuard,
        verifyWordDiffs,
        minSpanErrProb,
        minEditMargin,
        maxSpanCopyProb,
        sentThreshold,
        spanMargin,
      });
      const out = typeof res?.text === 'string' ? res.text : input;
      return {
        text: out,
        engine: 'byakaran-v0.1',
        changed: out !== input,
        detail: res,
      };
    } catch {
      // Fall through to rule-based TextTools.fix on runtime failure.
    }
  }
  if (typeof fallbackFix === 'function') {
    const out = await fallbackFix(input);
    const str = typeof out === 'string' ? out : input;
    return {
      text: str,
      engine: 'rules',
      changed: str !== input,
      detail: null,
    };
  }
  return { text: input, engine: 'rules', changed: false, detail: null };
}
