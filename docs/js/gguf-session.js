// Zero-dependency GGUF v3 WASM SIMD128 runtime adapter for TransliterationLM.
// Drop-in replacement for Seq2Seq and CtxScorer in docs/tlm.js, eliminating the
// 11.28 MB onnxruntime-web dependency while delivering KV-cached decoding.

import createTlmWasm from '../wasm/tlm_wasm.js';

let _wasmPromise = null;

export async function initTlmWasm(wasmOpts = {}) {
  if (!_wasmPromise) {
    _wasmPromise = (async () => {
      const opts = { ...wasmOpts };
      const isNode = typeof process !== 'undefined' && Boolean(process.versions && process.versions.node);
      if (isNode && !opts.wasmBinary) {
        const fsMod = await import('node:fs/promises');
        const urlMod = await import('node:url');
        const wasmPath = urlMod.fileURLToPath(new URL('../wasm/tlm_wasm.wasm', import.meta.url));
        const buf = await fsMod.readFile(wasmPath);
        opts.wasmBinary = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
      }
      return createTlmWasm(opts);
    })().catch((e) => {
      _wasmPromise = null;
      throw e;
    });
  }
  return _wasmPromise;
}

const _encRegistry = typeof FinalizationRegistry !== 'undefined'
  ? new FinalizationRegistry(({ wasm, ptr }) => {
      try { wasm._tlm_s2s_free_enc(ptr); } catch { /* ignore */ }
    })
  : null;

const _modelRegistry = typeof FinalizationRegistry !== 'undefined'
  ? new FinalizationRegistry(({ wasm, fn, ptr, scratch }) => {
      try { if (scratch && scratch.ptr) wasm._free(scratch.ptr); } catch { /* ignore */ }
      try { wasm[fn](ptr); } catch { /* ignore */ }
    })
  : null;

function ensureScratch(wasm, box, minBytes) {
  if (box.cap >= minBytes && box.ptr) return box.ptr;
  if (box.ptr) wasm._free(box.ptr);
  const cap = Math.max(minBytes, box.cap * 2, 4096);
  const ptr = wasm._malloc(cap);
  if (!ptr) {
    box.ptr = 0;
    box.cap = 0;
    throw new Error('WASM OOM allocating scratch buffer');
  }
  box.ptr = ptr;
  box.cap = cap;
  return ptr;
}

/**
 * GGUF v3 Seq2Seq member — drop-in replacement for Seq2Seq in docs/tlm.js.
 * Uses KV-cached prefix-sorted teacher-forced scoring and KV-cached beam search.
 */
export class GgufSeq2Seq {
  constructor(wasm, handle, vocab, cfg) {
    this.wasm = wasm;
    this._ptr = handle;
    this._scratch = { ptr: 0, cap: 0 };
    this.s2i = new Map(vocab.src.map((c, i) => [c, i]));
    this.tgt = vocab.tgt;
    this.t2i = new Map(vocab.tgt.map((c, i) => [c, i]));
    this.maxSrc = cfg.max_src;
    this.D = cfg.d;
    this.rev = !!cfg.rev;
    this.lower = vocab.src.length < 50;
    this._sc = new Map();
    if (_modelRegistry) {
      _modelRegistry.register(this, { wasm, fn: '_tlm_s2s_free', ptr: handle, scratch: this._scratch }, this);
    }
  }

  static async create(ggufBytes, vocab, cfg, wasmOpts) {
    const wasm = await initTlmWasm(wasmOpts);
    const u8 = ggufBytes instanceof Uint8Array ? ggufBytes : new Uint8Array(ggufBytes);
    const ptr = wasm._malloc(u8.byteLength);
    if (!ptr) throw new Error('WASM OOM allocating GGUF buffer');
    let handle = 0;
    try {
      wasm.HEAPU8.set(u8, ptr);
      handle = wasm._tlm_s2s_create(ptr, u8.byteLength);
    } finally {
      wasm._free(ptr);
    }
    if (!handle) {
      const msg = wasm.UTF8ToString(wasm._tlm_last_error());
      throw new Error(`GGUF Seq2Seq load failed: ${msg}`);
    }
    return new GgufSeq2Seq(wasm, handle, vocab, cfg);
  }

  dispose() {
    if (this._ptr) {
      if (_modelRegistry) _modelRegistry.unregister(this);
      if (this._scratch.ptr) {
        this.wasm._free(this._scratch.ptr);
        this._scratch.ptr = 0;
        this._scratch.cap = 0;
      }
      this.wasm._tlm_s2s_free(this._ptr);
      this._ptr = 0;
    }
  }

  _ids(word, lang) {
    if (this.lower) word = word.toLowerCase();
    const ids = [this.s2i.get(`<${lang}>`)];
    for (const c of word) if (this.s2i.has(c)) ids.push(this.s2i.get(c));
    ids.length = Math.min(ids.length, this.maxSrc);
    return ids;
  }

  async encode(word, lang) {
    const wasm = this.wasm;
    const ids = this._ids(word, lang);
    const S = ids.length;
    const srcPtr = ensureScratch(wasm, this._scratch, S * 4);
    const base = srcPtr >> 2;
    for (let i = 0; i < S; i++) wasm.HEAP32[base + i] = ids[i];
    const encPtr = wasm._tlm_s2s_encode(this._ptr, srcPtr, S);
    if (!encPtr) throw new Error('GGUF Seq2Seq encode failed');
    const encObj = {
      ids,
      S,
      word,
      lang,
      _ptr: encPtr,
      dispose() {
        if (this._ptr) {
          if (_encRegistry) _encRegistry.unregister(this);
          wasm._tlm_s2s_free_enc(this._ptr);
          this._ptr = 0;
        }
      },
    };
    if (_encRegistry) _encRegistry.register(encObj, { wasm, ptr: encPtr }, encObj);
    return encObj;
  }

  async score(e, cands) {
    const pre = `${e.lang}\u0001${e.word}\u0001`;
    const miss = [];
    const scores = new Map();
    for (const c of cands) {
      if (scores.has(c)) continue;
      const value = this._sc.get(pre + c);
      scores.set(c, value);
      if (value === undefined) miss.push(c);
    }
    if (miss.length) {
      const r = await this._scoreRaw(e, miss);
      if (this._sc.size + miss.length > 800000) this._sc.clear();
      miss.forEach((c, j) => {
        scores.set(c, r[j]);
        if (this._sc.size < 800000) this._sc.set(pre + c, r[j]);
      });
    }
    return cands.map((c) => scores.get(c) ?? -1e9);
  }

  async _scoreRaw(e, cands) {
    const list = this.rev ? cands.map((c) => [...c].reverse().join('')) : cands;
    const N = list.length;
    const out = new Array(N).fill(-1e9);
    const ok = [];
    const seqs = [];
    let totalIds = 0;
    for (let i = 0; i < N; i++) {
      const chars = [...list[i]];
      if (chars.length <= 32 && chars.every((c) => this.t2i.has(c))) {
        ok.push(i);
        const seq = [1, ...chars.map((c) => this.t2i.get(c)), 2];
        seqs.push(seq);
        totalIds += seq.length;
      }
    }
    const M = ok.length;
    if (!M) return out;

    const wasm = this.wasm;
    const needBytes = (totalIds + (M + 1) + M) * 4;
    const basePtr = ensureScratch(wasm, this._scratch, needBytes);
    const idsPtr = basePtr;
    const offPtr = idsPtr + totalIds * 4;
    const outPtr = offPtr + (M + 1) * 4;

    let cur = 0;
    const idsBase = idsPtr >> 2;
    const offBase = offPtr >> 2;
    for (let i = 0; i < M; i++) {
      wasm.HEAP32[offBase + i] = cur;
      const seq = seqs[i];
      for (let j = 0; j < seq.length; j++) wasm.HEAP32[idsBase + cur++] = seq[j];
    }
    wasm.HEAP32[offBase + M] = cur;
    const rc = wasm._tlm_s2s_score(this._ptr, e._ptr, idsPtr, offPtr, M, outPtr);
    if (rc !== M) throw new Error(`GGUF Seq2Seq score failed: ${rc}`);
    const outBase = outPtr >> 2;
    for (let i = 0; i < M; i++) out[ok[i]] = wasm.HEAPF32[outBase + i];
    return out;
  }

  async beam(e, K = 5) {
    const wasm = this.wasm;
    const maxSteps = 34;
    const maxLen = maxSteps + 2;
    const needBytes = (K + K + K * maxLen) * 4;
    const basePtr = ensureScratch(wasm, this._scratch, needBytes);
    const scPtr = basePtr;
    const lenPtr = scPtr + K * 4;
    const idsPtr = lenPtr + K * 4;
    const n = wasm._tlm_s2s_beam(this._ptr, e._ptr, K, maxSteps, maxLen, scPtr, lenPtr, idsPtr);
    const out = [];
    const scBase = scPtr >> 2;
    const lenBase = lenPtr >> 2;
    const idsBase = idsPtr >> 2;
    for (let i = 0; i < n; i++) {
      const len = wasm.HEAP32[lenBase + i];
      let w = '';
      for (let j = 0; j < len; j++) {
        const t = wasm.HEAP32[idsBase + i * maxLen + j];
        w += this.tgt[t] || '';
      }
      if (this.rev) w = [...w].reverse().join('');
      if (w) out.push([w, wasm.HEAPF32[scBase + i]]);
    }
    return out;
  }
}

/**
 * GGUF v3 CtxScorer — drop-in replacement for CtxScorer in docs/tlm.js.
 */
export class GgufCtxScorer {
  constructor(wasm, handle, vocabLines) {
    this.wasm = wasm;
    this._ptr = handle;
    this._scratch = { ptr: 0, cap: 0 };
    this.cache = new Map();
    this.vocab = new Map(vocabLines.map((w, i) => [w, i]));
    if (_modelRegistry) {
      _modelRegistry.register(this, { wasm, fn: '_tlm_ctx_free', ptr: handle, scratch: this._scratch }, this);
    }
  }

  static async create(ggufBytes, vocabLines, wasmOpts) {
    const wasm = await initTlmWasm(wasmOpts);
    const u8 = ggufBytes instanceof Uint8Array ? ggufBytes : new Uint8Array(ggufBytes);
    const ptr = wasm._malloc(u8.byteLength);
    if (!ptr) throw new Error('WASM OOM allocating ctx GGUF buffer');
    let handle = 0;
    try {
      wasm.HEAPU8.set(u8, ptr);
      handle = wasm._tlm_ctx_create(ptr, u8.byteLength);
    } finally {
      wasm._free(ptr);
    }
    if (!handle) {
      const msg = wasm.UTF8ToString(wasm._tlm_last_error());
      throw new Error(`GGUF CtxScorer load failed: ${msg}`);
    }
    return new GgufCtxScorer(wasm, handle, vocabLines);
  }

  dispose() {
    this.cache.clear();
    if (this._ptr) {
      if (_modelRegistry) _modelRegistry.unregister(this);
      if (this._scratch.ptr) {
        this.wasm._free(this._scratch.ptr);
        this._scratch.ptr = 0;
        this._scratch.cap = 0;
      }
      this.wasm._tlm_ctx_free(this._ptr);
      this._ptr = 0;
    }
  }

  async score(win, cand) {
    const k = cand.length;
    if (!k) return new Float32Array(0);
    // Edits can change either the context window or the ordered candidate IDs.
    const key = `${win.join(',')}|${cand.join(',')}`;
    const hit = this.cache.get(key);
    if (hit !== undefined) {
      this.cache.delete(key);
      this.cache.set(key, hit);
      return hit.slice();
    }
    const wasm = this.wasm;
    const basePtr = ensureScratch(wasm, this._scratch, (11 + k + k) * 4);
    const winPtr = basePtr;
    const candPtr = winPtr + 11 * 4;
    const outPtr = candPtr + k * 4;
    const wb = winPtr >> 2;
    for (let i = 0; i < 11; i++) wasm.HEAP32[wb + i] = win[i];
    const cb = candPtr >> 2;
    for (let i = 0; i < k; i++) wasm.HEAP32[cb + i] = cand[i];
    const rc = wasm._tlm_ctx_score(this._ptr, winPtr, candPtr, k, outPtr);
    if (rc !== k) throw new Error(`GGUF CtxScorer score failed: ${rc}`);
    const ob = outPtr >> 2;
    const out = new Float32Array(k);
    for (let i = 0; i < k; i++) out[i] = wasm.HEAPF32[ob + i];
    this.cache.set(key, out.slice());
    if (this.cache.size > 4096) this.cache.delete(this.cache.keys().next().value);
    return out;
  }
}
