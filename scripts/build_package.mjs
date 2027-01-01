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
cp(path.join(root, 'docs/js/gguf-session.js'), path.join(pkg, 'src/gguf-session.js'));
cp(path.join(root, 'docs/texttools.js'), path.join(pkg, 'src/texttools.js'));
cp(path.join(root, 'docs/wasm/tlm_wasm.js'), path.join(pkg, 'wasm/tlm_wasm.js'));
cp(path.join(root, 'docs/wasm/tlm_wasm.wasm'), path.join(pkg, 'wasm/tlm_wasm.wasm'));
cp(path.join(root, 'docs/texttools.json'), path.join(pkg, 'model/texttools.json'));
const mdir = path.join(root, 'docs/model');
let bytes = 0;
for (const f of walk(mdir)) {
  if (f.endsWith('.byk4')) continue;
  const rel = path.relative(mdir, f);
  cp(f, path.join(pkg, 'model', rel));
  bytes += fs.statSync(f).size;
}
console.log(`package: engine + model synced (${(bytes / 1e6).toFixed(1)} MB)`);

// 2) chrome extension (engine + GGUF WASM + model)
const ext = path.join(root, 'extension');
cp(path.join(root, 'docs/tlm.js'), path.join(ext, 'engine/tlm.js'));
cp(path.join(root, 'docs/js/gguf-session.js'), path.join(ext, 'engine/gguf-session.js'));
cp(path.join(pkg, 'src/index.js'), path.join(ext, 'engine/index.js'));
cp(path.join(root, 'docs/texttools.js'), path.join(ext, 'engine/texttools.js'));
cp(path.join(root, 'docs/wasm/tlm_wasm.js'), path.join(ext, 'wasm/tlm_wasm.js'));
cp(path.join(root, 'docs/wasm/tlm_wasm.wasm'), path.join(ext, 'wasm/tlm_wasm.wasm'));
const guardSrc = fs.readFileSync(path.join(root, 'docs/js/guard.js'), 'utf8').replace(/^export\s+/gm, '');
const guardClassic = `// Generated from docs/js/guard.js by scripts/build_package.mjs — do not edit directly.\n(() => {\n${guardSrc.trimEnd()}\nglobalThis.__tlmGuard = { SCHEME_RE, spanBefore, isGuardedSpan, isSchemePrefix, isWwwPrefix, isNumericSlashSpan, shouldSkipNumeralConversion };\n})();\n`;
fs.mkdirSync(path.join(ext, 'engine'), { recursive: true });
fs.writeFileSync(path.join(ext, 'engine/guard.js'), guardClassic);
const kbdSrc = fs.readFileSync(path.join(root, 'docs/js/keyboard-data.js'), 'utf8').replace(/^export\s+/gm, '');
const kbdClassic = `// Generated from docs/js/keyboard-data.js by scripts/build_package.mjs — do not edit directly.\n(() => {\n${kbdSrc.trimEnd()}\nglobalThis.__tlmKeyboardData = { VKB_TABS, MATRA_STRIP, TRADITIONAL_LAYOUT, PHONETIC_LAYOUT, SYMBOLS_LAYOUT };\n})();\n`;
fs.writeFileSync(path.join(ext, 'engine/keyboard-data.js'), kbdClassic);
const kbdCtrlSrc = fs.readFileSync(path.join(root, 'docs/js/keyboard-controller.js'), 'utf8').replace(/^export\s+/gm, '');
const kbdCtrlClassic = `// Generated from docs/js/keyboard-controller.js by scripts/build_package.mjs — do not edit directly.\n(() => {\n${kbdCtrlSrc.trimEnd()}\nglobalThis.__tlmKeyboardController = { createKeyboardController, keyAriaLabel, keyTitle };\n})();\n`;
fs.writeFileSync(path.join(ext, 'engine/keyboard-controller.js'), kbdCtrlClassic);
const ctxSrc = fs.readFileSync(path.join(root, 'docs/js/compose-context.js'), 'utf8').replace(/^export\s+/gm, '');
const ctxClassic = `// Generated from docs/js/compose-context.js by scripts/build_package.mjs — do not edit directly.\n(() => {\n${ctxSrc.trimEnd()}\nglobalThis.__tlmComposeContext = { DEVA_RE, JOIN_DEFAULT, JOIN_SET, contextWordsBefore, analyzedCandidates, mergeContextCandidates, shouldAutoJoin };\n})();\n`;
fs.writeFileSync(path.join(ext, 'engine/compose-context.js'), ctxClassic);
const toolsSrc = fs.readFileSync(path.join(root, 'docs/js/tools.js'), 'utf8').replace(/^export\s+/gm, '');
const toolsClassic = `// Generated from docs/js/tools.js by scripts/build_package.mjs — do not edit directly.\n(() => {\n${toolsSrc.trimEnd()}\nglobalThis.__tlmTools = { WORD_RE, DEVA, romanizeWord, romanize };\n})();\n`;
fs.writeFileSync(path.join(ext, 'engine/tools.js'), toolsClassic);
cp(path.join(root, 'docs/js/cheatsheet-data.js'), path.join(ext, 'engine/cheatsheet-data.js'));
cp(path.join(root, 'docs/js/dictionary.js'), path.join(ext, 'engine/dictionary.js'));
cp(path.join(root, 'docs/texttools.json'), path.join(ext, 'model/texttools.json'));
const keepLite = process.argv.includes('--lite-ext');
const hasGguf = fs.existsSync(path.join(mdir, 'standard/model.q8_0.gguf')) && fs.existsSync(path.join(mdir, 'ctx.q8_0.gguf'));
// the standard/pro profile reads the seq2seq model from standard/, plus lexicons, frequency table, and context scorer from the model root
const LITE = new Set([
  'lex_ne.tsv', 'lex_hi.tsv', 'direct_ne.tsv', 'freq_ne.bin',
  hasGguf ? 'ctx.q8_0.gguf' : 'ctx.int8.onnx', 'ctx_vocab.txt',
  ...(hasGguf ? ['model.q8_0.gguf', 'vocab.json', 'config.json'] : ['encoder.int8.onnx', 'decoder.int8.onnx', 'vocab.json', 'config.json']).map((n) => 'standard/' + n),
]);
for (const f of walk(mdir)) {
  if (f.endsWith('.byk4')) continue;
  const rel = path.relative(mdir, f);
  const relPosix = rel.split(path.sep).join('/');
  if (keepLite && !LITE.has(relPosix)) continue;
  cp(f, path.join(ext, 'model', rel));
}
console.log('extension: engine + GGUF wasm + model synced');
