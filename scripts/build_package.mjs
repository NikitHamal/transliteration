// Sync the shipped engine + model bundle into packages/tlm-nepali and extension/ (single source of truth: docs/).
// Usage: node scripts/build_package.mjs [--lite-ext]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const cp = (a, b) => { fs.mkdirSync(path.dirname(b), { recursive: true }); fs.copyFileSync(a, b); };
const walk = (d, o = []) => { for (const f of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, f.name); f.isDirectory() ? walk(p, o) : o.push(p); } return o; };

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
const guardSrc = fs.readFileSync(path.join(root, 'docs/js/guard.js'), 'utf8').replace(/^export\s+/gm, '');
const guardClassic = `// Generated from docs/js/guard.js by scripts/build_package.mjs — do not edit directly.\n(() => {\n${guardSrc.trimEnd()}\nglobalThis.__tlmGuard = { SCHEME_RE, spanBefore, isGuardedSpan, isSchemePrefix, isWwwPrefix };\n})();\n`;
fs.mkdirSync(path.join(ext, 'engine'), { recursive: true });
fs.writeFileSync(path.join(ext, 'engine/guard.js'), guardClassic);
const kbdSrc = fs.readFileSync(path.join(root, 'docs/js/keyboard-data.js'), 'utf8').replace(/^export\s+/gm, '');
const kbdClassic = `// Generated from docs/js/keyboard-data.js by scripts/build_package.mjs — do not edit directly.\n(() => {\n${kbdSrc.trimEnd()}\nglobalThis.__tlmKeyboardData = { VKB_TABS, MATRA_STRIP, TRADITIONAL_LAYOUT, PHONETIC_LAYOUT, SYMBOLS_LAYOUT };\n})();\n`;
fs.writeFileSync(path.join(ext, 'engine/keyboard-data.js'), kbdClassic);
const ctxSrc = fs.readFileSync(path.join(root, 'docs/js/compose-context.js'), 'utf8').replace(/^export\s+/gm, '');
const ctxClassic = `// Generated from docs/js/compose-context.js by scripts/build_package.mjs — do not edit directly.\n(() => {\n${ctxSrc.trimEnd()}\nglobalThis.__tlmComposeContext = { DEVA_RE, JOIN_DEFAULT, JOIN_SET, contextWordsBefore, analyzedCandidates, mergeContextCandidates, shouldAutoJoin };\n})();\n`;
fs.writeFileSync(path.join(ext, 'engine/compose-context.js'), ctxClassic);
cp(path.join(root, 'docs/js/cheatsheet-data.js'), path.join(ext, 'engine/cheatsheet-data.js'));
cp(path.join(root, 'docs/texttools.json'), path.join(ext, 'model/texttools.json'));
const keepLite = process.argv.includes('--lite-ext');
// the pro profile reads the v8 Compact seq2seq from v8_compact/, the lexicons and the sentence-context scorer from the model root
const LITE = new Set(['lex_ne.tsv', 'lex_hi.tsv', 'direct_ne.tsv', 'ctx.int8.onnx', 'ctx_vocab.txt', ...['encoder.int8.onnx', 'decoder.int8.onnx', 'vocab.json', 'config.json'].map((n) => 'v8_compact/' + n)]);
for (const f of walk(mdir)) {
  const rel = path.relative(mdir, f);
  if (keepLite && !LITE.has(rel)) continue;
  cp(f, path.join(ext, 'model', rel));
}
console.log('extension: engine + model synced');
