// Sync the shipped engine + model bundle into packages/tlm-nepali and extension/ (single source of truth: docs/).
// Usage: node scripts/build_package.mjs [--lite-ext]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const cp = (a, b) => { fs.mkdirSync(path.dirname(b), { recursive: true }); fs.copyFileSync(a, b); };
const walk = (d, o = []) => { for (const f of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, f.name); f.isDirectory() ? walk(p, o) : o.push(p); } return o; };

// 0) web, android & artifacts parity (single source of truth: docs/; guarded for public repo builds)
if (fs.existsSync(path.join(root, 'web'))) {
  cp(path.join(root, 'docs/tlm.js'), path.join(root, 'web/tlm.js'));
}
if (fs.existsSync(path.join(root, 'artifacts'))) {
  cp(path.join(root, 'docs/model/v6_pro/config.json'), path.join(root, 'artifacts/v6_pro/config.json'));
  cp(path.join(root, 'docs/model/direct_ne.tsv'), path.join(root, 'artifacts/direct_ne.tsv'));
  cp(path.join(root, 'docs/model/lex_ne.tsv'), path.join(root, 'artifacts/lex_ne.tsv'));
}
if (fs.existsSync(path.join(root, 'android/keyboard/app/src/main/assets/tlm'))) {
  cp(path.join(root, 'docs/model/direct_ne.tsv'), path.join(root, 'android/keyboard/app/src/main/assets/tlm/direct_ne.tsv'));
  cp(path.join(root, 'docs/model/lex_ne.tsv'), path.join(root, 'android/keyboard/app/src/main/assets/tlm/lex_ne.tsv'));
}

// 1) npm package
const pkg = path.join(root, 'packages/tlm-nepali');
cp(path.join(root, 'docs/tlm.js'), path.join(pkg, 'src/tlm.js'));
cp(path.join(root, 'docs/texttools.js'), path.join(pkg, 'src/texttools.js'));
cp(path.join(root, 'docs/texttools.json'), path.join(pkg, 'model/texttools.json'));
const mdir = path.join(root, 'docs/model');
let bytes = 0;
for (const f of walk(mdir)) { const rel = path.relative(mdir, f); cp(f, path.join(pkg, 'model', rel)); bytes += fs.statSync(f).size; }
console.log(`package: engine + model synced (${(bytes / 1e6).toFixed(1)} MB)`);

// 2) chrome extension (engine + model; ORT is vendored by extension/build_vendor.mjs)
const ext = path.join(root, 'extension');
cp(path.join(root, 'docs/tlm.js'), path.join(ext, 'engine/tlm.js'));
cp(path.join(pkg, 'src/index.js'), path.join(ext, 'engine/index.js'));
cp(path.join(root, 'docs/texttools.js'), path.join(ext, 'engine/texttools.js'));
cp(path.join(root, 'docs/texttools.json'), path.join(ext, 'model/texttools.json'));
const keepLite = process.argv.includes('--lite-ext');
// the pro profile reads the v6 Pro seq2seq from v6_pro/, the lexicons and the sentence-context scorer from the model root
const LITE = new Set(['lex_ne.tsv', 'lex_hi.tsv', 'direct_ne.tsv', 'ctx.int8.onnx', 'ctx_vocab.txt', 'subword_lm.tsv', ...['encoder.int8.onnx', 'decoder.int8.onnx', 'vocab.json', 'config.json'].map((n) => 'v6_pro/' + n)]);
for (const f of walk(mdir)) {
  const rel = path.relative(mdir, f);
  const relPosix = rel.split(path.sep).join('/');
  if (keepLite && !LITE.has(relPosix) && !relPosix.startsWith('subword_ctx/')) continue;
  cp(f, path.join(ext, 'model', rel));
}
console.log('extension: engine + model synced');
