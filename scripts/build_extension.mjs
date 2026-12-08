// Build the Chrome/Edge/Brave MV3 extension into dist/tlm-keyboard-extension.zip (lite profile, ~8 MB zipped).
// Usage: ORT_DIR=/path/with/node_modules node scripts/build_extension.mjs     (needs `npm i onnxruntime-web@1.20.1` in ORT_DIR or here)
import fs from 'node:fs';
import path from 'node:path';
import { execSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'), ext = path.join(root, 'extension');
const cp = (a, b) => { fs.mkdirSync(path.dirname(b), { recursive: true }); fs.copyFileSync(a, b); };

fs.rmSync(path.join(ext, 'model'), { recursive: true, force: true });
execSync('node scripts/build_package.mjs --lite-ext', { cwd: root, stdio: 'inherit' });

const dist = [process.env.ORT_DIR, root, path.join(root, 'web')].filter(Boolean).map((d) => path.join(d, 'node_modules/onnxruntime-web/dist')).find((d) => fs.existsSync(d));
if (!dist) throw new Error('onnxruntime-web not found: npm i onnxruntime-web@1.20.1 (set ORT_DIR to the folder containing node_modules)');
for (const f of ['ort.wasm.min.mjs', 'ort-wasm-simd-threaded.mjs', 'ort-wasm-simd-threaded.wasm']) cp(path.join(dist, f), path.join(ext, 'vendor', f));
for (const f of ['icon-192.png', 'icon-512.png']) cp(path.join(root, 'docs', f), path.join(ext, 'icons', f));

fs.mkdirSync(path.join(root, 'dist'), { recursive: true });
const out = path.join(root, 'dist/tlm-keyboard-extension.zip'); fs.rmSync(out, { force: true });
execSync(`zip -qr ${out} manifest.json background.js content.js offscreen.html offscreen.js popup.html popup.js engine model vendor icons fonts`, { cwd: ext });
console.log(`built ${out} (${(fs.statSync(out).size / 1e6).toFixed(1)} MB)`);
