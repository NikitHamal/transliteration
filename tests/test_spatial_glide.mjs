import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  DEFAULT_LAYOUT,
  QwertyLayout,
  GlideIndex,
  devaToRoman,
  spatialKeyHypotheses,
} from '../docs/tlm.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');
const PARITY = JSON.parse(
  fs.readFileSync(path.join(ROOT, 'tests', 'spatial_glide_parity.json'), 'utf8'),
);

// 1. Verify synced build copies of tlm.js (when present) are byte-for-byte identical to docs/tlm.js.
{
  const refPath = path.join(ROOT, 'docs', 'tlm.js');
  const ref = fs.readFileSync(refPath);
  const syncedCopies = [
    path.join(ROOT, 'extension', 'engine', 'tlm.js'),
    path.join(ROOT, 'packages', 'tlm-nepali', 'src', 'tlm.js'),
  ];
  for (const p of syncedCopies) {
    if (fs.existsSync(p)) {
      const buf = fs.readFileSync(p);
      assert.ok(ref.equals(buf), `tlm.js copy out of sync: ${p}`);
    }
  }
}

// 2. Nearest key parity vectors.
for (const c of PARITY.nearest_key_cases) {
  const got = DEFAULT_LAYOUT.nearestKeys(c.x, c.y, { normalized: c.normalized, maxKeys: 3 });
  assert.equal(got.length, c.expected.length, `nearestKeys len mismatch for ${c.name}`);
  for (let i = 0; i < got.length; i++) {
    assert.equal(got[i][0], c.expected[i][0], `char mismatch for ${c.name}`);
    assert.ok(Math.abs(got[i][1] - c.expected[i][1]) < 1e-5, `lp mismatch for ${c.name}`);
    assert.ok(Math.abs(got[i][2] - c.expected[i][2]) < 1e-5, `dist mismatch for ${c.name}`);
  }
}

// 3. Beam hypotheses parity vectors.
for (const c of PARITY.beam_hypothesis_cases) {
  const hyps = spatialKeyHypotheses(c.taps, { maxHypotheses: 6 });
  assert.equal(hyps[0][0], c.expected_s0);
  assert.equal(hyps[0][1], 0.0);
  for (let i = 0; i < c.expected_top6.length; i++) {
    assert.equal(hyps[i][0], c.expected_top6[i][0], `beam mismatch for ${c.name}`);
    assert.ok(Math.abs(hyps[i][1] - c.expected_top6[i][1]) < 1e-5);
  }
}

// 4. devaToRoman parity vectors.
for (const c of PARITY.deva_to_roman_cases) {
  assert.equal(devaToRoman(c.word), c.expected, `devaToRoman(${c.word})`);
}

// 5. Standalone GlideIndex smoke check (runs even without docs/model/).
{
  const miniLex = {
    freq: new Map([
      ['नमस्ते', 50000],
      ['नेपाल', 80000],
      ['काठमाडौँ', 60000],
      ['धन्यवाद', 40000],
      ['भोलि', 45000],
    ]),
  };
  const miniDirect = new Map([
    ['namaste', ['नमस्ते']],
    ['nepal', ['नेपाल']],
    ['kathmandu', ['काठमाडौँ']],
    ['dhanyabad', ['धन्यवाद']],
    ['bholi', ['भोलि']],
  ]);
  const idx = new GlideIndex(miniLex, miniDirect);
  for (const c of PARITY.glide_decode_cases) {
    if (!['gl_namaste', 'gl_nepal', 'gl_kathmandu', 'gl_dhanyabad'].includes(c.id)) continue;
    const got = idx.decodePath(c.path, { normalized: Boolean(c.normalized), limit: 3 });
    assert.ok(
      got.length > 0 && c.targets.includes(got[0][0]),
      `standalone GlideIndex failed ${c.id}: got ${JSON.stringify(got)}`,
    );
  }
}

// 6. Full Transliterator parity for clean tap guardrail, fat-finger spatialDecode, and glideDecode
//    (runs whenever local model assets are present in docs/model/).
const modelDir = path.join(ROOT, 'docs', 'model');
const pkgIdx = path.join(ROOT, 'packages', 'tlm-nepali', 'src', 'index.js');
const pkgTlm = path.join(ROOT, 'packages', 'tlm-nepali', 'src', 'tlm.js');
if (fs.existsSync(path.join(modelDir, 'lex_ne.tsv')) && fs.existsSync(pkgTlm)) {
  const { createTransliterator } = await import(pkgIdx);
  const tlm = await createTransliterator({
    profile: 'standard',
    base: modelDir,
  });

  // Clean tap zero-regression guardrail
  for (const c of PARITY.clean_tap_cases) {
    const lctx = c.left_context || [];
    const rctx = c.right_context ?? null;
    const base = !tlm.isWord(c.roman)
      ? [[c.roman, 0.0]]
      : (await tlm.rankWordWithContext(c.roman, { leftContext: lctx, rightContext: rctx, topn: 5 })).map(([w, s]) => [w, s]);
    const got = await tlm.spatialDecode(c.taps, { leftContext: lctx, rightContext: rctx, limit: 5 });
    assert.deepEqual(
      got.map(([w, s]) => [w, Number(s.toFixed(6))]),
      base.map(([w, s]) => [w, Number(s.toFixed(6))]),
      `clean tap regression on ${c.id}`,
    );
    assert.equal(got[0][0], c.expected_top1, `clean top1 mismatch on ${c.id}`);
  }

  // Fat-finger spatialDecode parity vectors
  for (const c of PARITY.spatial_decode_cases) {
    const got = await tlm.spatialSuggest(c.taps, {
      leftContext: c.left_context || [],
      rightContext: c.right_context ?? null,
      limit: 3,
    });
    assert.ok(
      got.length > 0 && c.targets.includes(got[0]),
      `spatialSuggest failed ${c.id}: got ${JSON.stringify(got)}, expected one of ${JSON.stringify(c.targets)}`,
    );
  }

  // Glide decode parity vectors
  for (const c of PARITY.glide_decode_cases) {
    const got = await tlm.glideSuggest(c.path, {
      leftContext: c.left_context || [],
      rightContext: c.right_context ?? null,
      limit: 3,
      normalized: Boolean(c.normalized),
    });
    assert.ok(
      got.length > 0 && c.targets.includes(got[0]),
      `glideSuggest failed ${c.id}: got ${JSON.stringify(got)}, expected one of ${JSON.stringify(c.targets)}`,
    );
  }

  // Edge cases + custom pixel layout
  assert.deepEqual(await tlm.spatialDecode([]), []);
  assert.deepEqual(await tlm.glideDecode([]), []);
  const pxLayout = new QwertyLayout({ width: 1000, height: 300 });
  const pxTaps = [...'nepal'].map((ch) => pxLayout.keyCenter(ch));
  assert.equal((await tlm.spatialSuggest(pxTaps, { layout: pxLayout, limit: 3 }))[0], 'नेपाल');

  console.log(
    `JS spatial & glide parity OK (${PARITY.nearest_key_cases.length} nearest + ${PARITY.beam_hypothesis_cases.length} beam + ${PARITY.deva_to_roman_cases.length} devaToRoman + ${PARITY.clean_tap_cases.length} clean + ${PARITY.spatial_decode_cases.length} spatial + ${PARITY.glide_decode_cases.length} glide cases).`,
  );
} else {
  console.log(
    `JS spatial & glide parity OK (${PARITY.nearest_key_cases.length} nearest + ${PARITY.beam_hypothesis_cases.length} beam + ${PARITY.deva_to_roman_cases.length} devaToRoman + standalone GlideIndex; full model parity skipped — docs/model not present).`,
  );
}
