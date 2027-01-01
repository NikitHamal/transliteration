import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  rerankCandidates,
  serializeCtx1,
  Ctx1Table,
  NextWordPredictor,
  isValidNextWord,
} from '../docs/tlm.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');
const PARITY = JSON.parse(
  fs.readFileSync(path.join(ROOT, 'tests', 'contextual_parity_cases.json'), 'utf8'),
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

// 2. Deterministic rerankCandidates parity vectors.
for (const c of PARITY.rerank_cases) {
  const out = rerankCandidates(c.cands, c.left, c.right, { roman: c.roman });
  assert.equal(
    out[0][0],
    c.expected_top1,
    `rerankCandidates(${c.name}): got ${JSON.stringify(out)}`,
  );
}

// 3. CTX1 binary serialize/parse round-trip.
{
  const blob = serializeCtx1(
    { 'एयरपोर्ट': [['जान', 10.0], ['पुग्यो', 4.0]] },
    { 'भोलि\tएयरपोर्ट': [['जान', 15.0], ['जाँदै', 5.0]] },
    4,
  );
  assert.equal(String.fromCharCode(...blob.slice(0, 4)), 'CTX1');
  const tbl = new Ctx1Table(blob);
  const bi = tbl.lookupBigram('एयरपोर्ट');
  assert.ok(bi.length > 0 && bi[0][0] === 'जान');
  const tri = tbl.lookupTrigram('भोलि', 'एयरपोर्ट');
  assert.ok(tri.length > 0 && tri[0][0] === 'जान');

  const nwp = new NextWordPredictor({ ctxTable: tbl });
  const preds = nwp.predictNext(['भोलि', 'एयरपोर्ट'], 3);
  assert.equal(preds[0], 'जान');
}

// 4. Full Transliterator parity for imeTransliterate, predictNext, and empty-context no-op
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

  for (const w of ['jana', 'pani', 'bidyarthiharuko', 'tapaile', 'khana', 'ful', 'din']) {
    const base = await tlm.rankWord(w);
    const emptyCtx = await tlm.rankWordWithContext(w, { leftContext: [], rightContext: null });
    assert.deepEqual(
      emptyCtx.map(([word, sc]) => [word, Number(sc.toFixed(6))]),
      base.map(([word, sc]) => [word, Number(sc.toFixed(6))]),
      `empty context must be exact no-op for ${w}`,
    );
  }

  for (const c of PARITY.ime_cases) {
    const got = await tlm.imeTransliterate(c.input);
    assert.equal(
      got,
      c.expected,
      `imeTransliterate(${JSON.stringify(c.input)}): got ${JSON.stringify(got)}, expected ${JSON.stringify(c.expected)}`,
    );
  }

  for (const c of PARITY.predict_next_cases) {
    const preds = tlm.predictNext(c.left, 3);
    assert.equal(preds.length, 3, `expected 3 predictions for ${JSON.stringify(c.left)}, got ${JSON.stringify(preds)}`);
    assert.equal(new Set(preds).size, 3, `duplicate predictions for ${JSON.stringify(c.left)}: ${JSON.stringify(preds)}`);
    for (const p of preds) {
      assert.ok(isValidNextWord(p), `invalid next-word prediction ${JSON.stringify(p)}`);
    }
    for (const exp of c.expected) {
      assert.ok(
        preds.includes(exp),
        `expected ${JSON.stringify(exp)} in predictNext(${JSON.stringify(c.left)}), got ${JSON.stringify(preds)}`,
      );
    }
  }

  console.log(
    `JS contextual rerank & next-word parity OK (${PARITY.rerank_cases.length} rerank + ${PARITY.ime_cases.length} IME + ${PARITY.predict_next_cases.length} next-word cases).`,
  );
} else {
  console.log(
    `JS contextual rerank & CTX1 parity OK (${PARITY.rerank_cases.length} rerank + CTX1 round-trip; full model parity skipped — docs/model not present).`,
  );
}
