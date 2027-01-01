// Build the Chrome/Edge/Brave MV3 extension into dist/tlm-keyboard-extension.zip (GGUF WASM SIMD128 + pro profile).
// Usage: node scripts/build_extension.mjs
import fs from 'node:fs';
import path from 'node:path';
import { execSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'), ext = path.join(root, 'extension');
const cp = (a, b) => { fs.mkdirSync(path.dirname(b), { recursive: true }); fs.copyFileSync(a, b); };

fs.rmSync(path.join(ext, 'model'), { recursive: true, force: true });
execSync('node scripts/build_package.mjs --lite-ext', { cwd: root, stdio: 'inherit' });

const zipEntries = ['manifest.json', 'background.js', 'content.js', 'offscreen.html', 'offscreen.js', 'popup.html', 'popup.js', 'options.html', 'options.js', 'engine', 'model', 'wasm', 'icons', 'fonts'];
for (const f of ['icon-192.png', 'icon-512.png']) cp(path.join(root, 'docs', f), path.join(ext, 'icons', f));

fs.mkdirSync(path.join(root, 'dist'), { recursive: true });
const out = path.join(root, 'dist/tlm-keyboard-extension.zip'); fs.rmSync(out, { force: true });
execSync(`zip -qr ${out} ${zipEntries.join(' ')}`, { cwd: ext });
console.log(`built ${out} (${(fs.statSync(out).size / 1e6).toFixed(1)} MB)`);
