// Head-to-head parity & speed benchmark: GGUF v3 WASM SIMD128 vs ORT Web WASM SIMD
// Runs full Transliterator (encode, teacher-forced score, beam search, ctx, sentence pipeline)
// on real Nepali sentences & words from tests/chat_parity_cases.json and eval/parity_cases.json.

import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { performance } from 'node:perf_hooks';
import { pathToFileURL } from 'node:url';
import path from 'node:path';

import { Transliterator } from '../docs/tlm.js';
import * as gguf from '../docs/js/gguf-session.js';
import { loadModelProfile } from '../docs/js/model-loader.js';

const HF_ROOT = '/tmp/tlm_hf';
const GGUF_ROOT = '/tmp/tlm_gguf';
const ORT_DIR = '/working_dir/c_c62ba9204f5a8834/transliterationlm/extension/vendor/';

async function loadOrt() {
  const m = await import(pathToFileURL(path.join(ORT_DIR, 'ort.wasm.min.mjs')).href);
  const ort = m.default && m.default.InferenceSession ? m.default : m;
  ort.env.wasm.wasmPaths = pathToFileURL(ORT_DIR).href;
  ort.env.wasm.numThreads = 1;
  return ort;
}

function makeLocalLoader(subDir, useGguf) {
  return async (name) => {
    let fp;
    if (subDir && (name === 'model.q8_0.gguf' || name === 'encoder.int8.onnx' || name === 'decoder.int8.onnx' || name === 'vocab.json')) {
      fp = path.join(name.endsWith('.gguf') ? GGUF_ROOT : HF_ROOT, subDir, name);
    } else if (name === 'config.json' && subDir) {
      const baseCfg = JSON.parse(await readFile(path.join(HF_ROOT, 'config.json'), 'utf8'));
      const subCfg = JSON.parse(await readFile(path.join(HF_ROOT, subDir, 'config.json'), 'utf8'));
      const merged = { ...baseCfg, ...subCfg };
      delete merged.ensemble;
      delete merged.rerank;
      merged.ctx = !!baseCfg.ctx;
      if (baseCfg.lm_file) merged.lm_file = baseCfg.lm_file;
      return JSON.stringify(merged);
    } else if (name.endsWith('.gguf')) {
      fp = path.join(GGUF_ROOT, name);
    } else {
      fp = path.join(HF_ROOT, name);
    }
    const buf = await readFile(fp);
    return (name.endsWith('.onnx') || name.endsWith('.gguf'))
      ? new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength)
      : buf.toString('utf8');
  };
}

const SENTENCES = [
  'namaste tapai lai kasto chha?',
  'ma kathmandu ma baschhu ra nepal mero desh ho.',
  'aaja bihana dekhi pani pariraheko chha.',
  'hami bholi pokhara janchhau.',
  'dhanyabad sathi, timro sahayog ko lagi.',
  'yo kitab dherai ramro chha, maile padheko chhu.',
  'tapaiko naam ke ho? mero naam nikit ho.',
  'haina, maile tyo kam gareko chhaina.',
  'khana khanu bhayo ki bhayena?',
  'ekdam ramro lagyo, pheri bhetaula.',
];

const BEAM_WORDS = [
  'namaste', 'kathmandu', 'dhanyabad', 'lagirahechha',
  'biratnagar', 'pokhara', 'sambidhan', 'pradhanmantri',
  'bichar', 'chhaina',
];

async function benchProfile(label, subDir, ort) {
  console.log(`\n==================== ${label} ====================`);
  const tLoadOrt0 = performance.now();
  const tOrt = await Transliterator.create({
    ort,
    loader: makeLocalLoader(subDir, false),
    useCtx: true,
  });
  const loadOrtMs = performance.now() - tLoadOrt0;

  const tLoadGguf0 = performance.now();
  const tGguf = await Transliterator.create({
    gguf,
    loader: makeLocalLoader(subDir, true),
    useCtx: true,
  });
  const loadGgufMs = performance.now() - tLoadGguf0;

  assert.equal(tGguf.backend, 'gguf');
  assert.equal(tOrt.backend, 'onnx');

  // 1. Warmup
  await tOrt.transliterate(SENTENCES[0]);
  await tGguf.transliterate(SENTENCES[0]);
  tOrt.cache.clear(); tOrt.members.forEach((m) => m._sc && m._sc.clear());
  tGguf.cache.clear(); tGguf.members.forEach((m) => m._sc && m._sc.clear());

  // 2. Full sentence transliteration parity + speed (uncached)
  const ortOuts = [];
  const tSentOrt0 = performance.now();
  for (const s of SENTENCES) ortOuts.push(await tOrt.transliterate(s));
  const sentOrtMs = performance.now() - tSentOrt0;

  const ggufOuts = [];
  const tSentGguf0 = performance.now();
  for (const s of SENTENCES) ggufOuts.push(await tGguf.transliterate(s));
  const sentGgufMs = performance.now() - tSentGguf0;

  let exactSent = 0;
  let diffs = [];
  for (let i = 0; i < SENTENCES.length; i++) {
    if (ortOuts[i] === ggufOuts[i]) exactSent++;
    else diffs.push({ src: SENTENCES[i], ort: ortOuts[i], gguf: ggufOuts[i] });
  }

  // 3. Raw neural beam search parity + speed (K=5, uncached)
  const beamOrtOuts = [];
  const tBeamOrt0 = performance.now();
  for (const w of BEAM_WORDS) beamOrtOuts.push(await tOrt.topkWord(w, 'ne', 5));
  const beamOrtMs = performance.now() - tBeamOrt0;

  const beamGgufOuts = [];
  const tBeamGguf0 = performance.now();
  for (const w of BEAM_WORDS) beamGgufOuts.push(await tGguf.topkWord(w, 'ne', 5));
  const beamGgufMs = performance.now() - tBeamGguf0;

  let exactBeamTop1 = 0;
  let maxScoreDiff = 0;
  for (let i = 0; i < BEAM_WORDS.length; i++) {
    if (beamOrtOuts[i][0]?.[0] === beamGgufOuts[i][0]?.[0]) exactBeamTop1++;
    if (beamOrtOuts[i][0] && beamGgufOuts[i][0]) {
      maxScoreDiff = Math.max(maxScoreDiff, Math.abs(beamOrtOuts[i][0][1] - beamGgufOuts[i][0][1]));
    }
  }

  // 4. CtxScorer parity + speed
  const ctxWin = [3, 45, 120, 88, 12, 2, 77, 90, 15, 0, 0];
  const ctxCand = [10, 20, 30, 40, 50];
  const tCtxOrt0 = performance.now();
  let refCtx;
  for (let i = 0; i < 20; i++) refCtx = await tOrt.cx.score(ctxWin, ctxCand);
  const ctxOrtMs = (performance.now() - tCtxOrt0) / 20;

  const tCtxGguf0 = performance.now();
  let gotCtx;
  for (let i = 0; i < 20; i++) gotCtx = await tGguf.cx.score(ctxWin, ctxCand);
  const ctxGgufMs = (performance.now() - tCtxGguf0) / 20;

  let ctxMaxDiff = 0;
  for (let i = 0; i < ctxCand.length; i++) ctxMaxDiff = Math.max(ctxMaxDiff, Math.abs(refCtx[i] - gotCtx[i]));

  console.log(`Load time:        ORT=${loadOrtMs.toFixed(1)}ms | GGUF=${loadGgufMs.toFixed(1)}ms (${(loadOrtMs / loadGgufMs).toFixed(2)}x)`);
  console.log(`10 Sentences:     ORT=${sentOrtMs.toFixed(1)}ms | GGUF=${sentGgufMs.toFixed(1)}ms (${(sentOrtMs / sentGgufMs).toFixed(2)}x) | exact=${exactSent}/${SENTENCES.length}`);
  console.log(`10 Beam(K=5):     ORT=${beamOrtMs.toFixed(1)}ms | GGUF=${beamGgufMs.toFixed(1)}ms (${(beamOrtMs / beamGgufMs).toFixed(2)}x) | top1=${exactBeamTop1}/${BEAM_WORDS.length} | max|dScore|=${maxScoreDiff.toFixed(4)}`);
  console.log(`CtxScorer (avg):  ORT=${ctxOrtMs.toFixed(2)}ms | GGUF=${ctxGgufMs.toFixed(2)}ms (${(ctxOrtMs / ctxGgufMs).toFixed(2)}x) | max|dLogit|=${ctxMaxDiff.toFixed(5)}`);
  if (diffs.length) {
    console.log('Sentence diffs:', diffs);
  }

  assert.equal(exactSent, SENTENCES.length, `${label}: sentence parity mismatch`);
  assert.equal(exactBeamTop1, BEAM_WORDS.length, `${label}: beam top-1 mismatch`);
  assert.ok(ctxMaxDiff < 1e-3, `${label}: ctx max diff too large: ${ctxMaxDiff}`);

  // Clean up WASM handles
  tGguf.members.forEach((m) => m.dispose && m.dispose());
  if (tGguf.cx && tGguf.cx.dispose) tGguf.cx.dispose();
}

async function main() {
  const ort = await loadOrt();
  await benchProfile('v8_compact (Default)', 'v8_compact', ort);
  await benchProfile('v7_ultra_tiny (Fast & light)', 'v7_ultra_tiny', ort);
  await benchProfile('v6_pro (Legacy)', 'v6_pro', ort);
  console.log('\nALL GGUF WASM SIMD128 PARITY & SPEED TESTS PASSED!');
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
