#!/usr/bin/env node
// Verifies parity between scripts/models-manifest.json, docs/app.js, and fetched model/data files.
// Usage: node scripts/check-model-parity.mjs [--mode=web|extension|desktop|all] [--check-built]
//                                            [--root=<dir>] [--model-dir=<dir>] [--desktop-data-dir=<dir>]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

function parseArgs(argv) {
  const opts = {
    mode: 'all',
    checkBuilt: false,
    root: path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'),
    modelDir: null,
    desktopDataDir: null,
    manifestPath: null,
  };
  for (const arg of argv) {
    if (arg.startsWith('--mode=')) opts.mode = arg.slice('--mode='.length);
    else if (arg === '--check-built') opts.checkBuilt = true;
    else if (arg.startsWith('--root=')) opts.root = path.resolve(arg.slice('--root='.length));
    else if (arg.startsWith('--model-dir=')) opts.modelDir = path.resolve(arg.slice('--model-dir='.length));
    else if (arg.startsWith('--desktop-data-dir=')) opts.desktopDataDir = path.resolve(arg.slice('--desktop-data-dir='.length));
    else if (arg.startsWith('--manifest=')) opts.manifestPath = path.resolve(arg.slice('--manifest='.length));
    else throw new Error(`Unknown argument: ${arg}`);
  }
  opts.modelDir ||= path.join(opts.root, 'docs/model');
  opts.desktopDataDir ||= path.join(opts.root, 'desktop/data');
  opts.manifestPath ||= path.join(opts.root, 'scripts/models-manifest.json');
  return opts;
}

function checkFileNonEmpty(baseDir, relPath, errors, label) {
  const full = path.join(baseDir, relPath);
  if (!fs.existsSync(full)) {
    errors.push(`[${label}] missing file: ${relPath}`);
    return false;
  }
  const st = fs.statSync(full);
  if (!st.isFile() || st.size === 0) {
    errors.push(`[${label}] empty or non-file: ${relPath}`);
    return false;
  }
  return true;
}

function extractAppProfiles(appJsText) {
  const normalized = appJsText.replace(/\r\n/g, '\n');
  const labelsMatch = normalized.match(/const\s+ENGINE_LABELS\s*=\s*\{([\s\S]*?)\};/);
  if (!labelsMatch) {
    throw new Error('Could not find ENGINE_LABELS in docs/app.js');
  }
  const profiles = [];
  for (const line of labelsMatch[1].split('\n')) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('//')) continue;
    const m = trimmed.match(/^([A-Za-z0-9_]+)\s*:/);
    if (m) profiles.push(m[1]);
  }
  const defaultMatch = normalized.match(/async\s+function\s+loadModel\s*\(\s*engine\s*=\s*S\.engine\s*\|\|\s*['"]([A-Za-z0-9_]+)['"]/);
  const defaultProfile = defaultMatch ? defaultMatch[1] : null;
  return { profiles, defaultProfile };
}

function checkWeb(opts, manifest, errors) {
  const appPath = path.join(opts.root, 'docs/app.js');
  if (!fs.existsSync(appPath)) {
    errors.push(`[web] missing docs/app.js at ${appPath}`);
    return;
  }
  const { profiles, defaultProfile } = extractAppProfiles(fs.readFileSync(appPath, 'utf8'));
  const webProfiles = manifest.web_profiles || {};

  if (!profiles.length) {
    errors.push('[web] no engine profiles parsed from docs/app.js ENGINE_LABELS');
  }
  if (defaultProfile && manifest.default_web_profile && defaultProfile !== manifest.default_web_profile) {
    errors.push(`[web] docs/app.js default profile (${defaultProfile}) does not match manifest default_web_profile (${manifest.default_web_profile})`);
  }
  if (defaultProfile && !webProfiles[defaultProfile]) {
    errors.push(`[web] default profile "${defaultProfile}" from docs/app.js is missing from manifest.web_profiles`);
  }

  for (const profile of profiles) {
    if (!Object.prototype.hasOwnProperty.call(webProfiles, profile)) {
      errors.push(`[web] profile "${profile}" declared in docs/app.js is missing from manifest.web_profiles`);
    }
  }

  const checkedFiles = new Set();
  for (const [profile, files] of Object.entries(webProfiles)) {
    if (!Array.isArray(files) || files.length === 0) {
      errors.push(`[web] manifest.web_profiles.${profile} has no files`);
      continue;
    }
    for (const rel of files) {
      const key = `${profile}:${rel}`;
      if (checkedFiles.has(key)) continue;
      checkedFiles.add(key);
      checkFileNonEmpty(opts.modelDir, rel, errors, `web:${profile}`);
    }

    // Validate config.json references (lm_file, ctx) for profiles that declare a sub-config or root config.
    const cfgRel = files.find((f) => f.endsWith('/config.json')) || (files.includes('config.json') ? 'config.json' : null);
    if (cfgRel) {
      const cfgFull = path.join(opts.modelDir, cfgRel);
      if (fs.existsSync(cfgFull)) {
        try {
          const cfg = JSON.parse(fs.readFileSync(cfgFull, 'utf8'));
          if (cfg.lm_file) checkFileNonEmpty(opts.modelDir, cfg.lm_file, errors, `web:${profile}:lm_file`);
          if (cfg.ctx === true) {
            checkFileNonEmpty(opts.modelDir, 'ctx.int8.onnx', errors, `web:${profile}:ctx`);
            checkFileNonEmpty(opts.modelDir, 'ctx_vocab.txt', errors, `web:${profile}:ctx`);
          }
        } catch (err) {
          errors.push(`[web:${profile}] invalid JSON in ${cfgRel}: ${err.message}`);
        }
      }
    }
  }
}

function checkExtension(opts, manifest, errors) {
  const extFiles = manifest.extension_files || [];
  if (!extFiles.length) {
    errors.push('[extension] manifest.extension_files is empty');
    return;
  }
  for (const rel of extFiles) {
    checkFileNonEmpty(opts.modelDir, rel, errors, 'extension:source');
  }
  if (opts.checkBuilt) {
    const extModelDir = path.join(opts.root, 'extension/model');
    for (const rel of [...extFiles, 'texttools.json']) {
      checkFileNonEmpty(extModelDir, rel, errors, 'extension:built');
    }
    const pkgModelDir = path.join(opts.root, 'packages/tlm-nepali/model');
    for (const rel of [...extFiles, 'texttools.json']) {
      checkFileNonEmpty(pkgModelDir, rel, errors, 'package:built');
    }
  }
}

function checkDesktop(opts, manifest, errors) {
  const desktopFiles = manifest.desktop_files || [];
  if (!desktopFiles.length) {
    errors.push('[desktop] manifest.desktop_files is empty');
    return;
  }
  for (const rel of desktopFiles) {
    checkFileNonEmpty(opts.desktopDataDir, rel, errors, 'desktop');
  }
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (!['web', 'extension', 'desktop', 'all'].includes(opts.mode)) {
    throw new Error(`Invalid --mode=${opts.mode} (expected web, extension, desktop, or all)`);
  }
  if (!fs.existsSync(opts.manifestPath)) {
    throw new Error(`Missing model manifest: ${opts.manifestPath}`);
  }
  const manifest = JSON.parse(fs.readFileSync(opts.manifestPath, 'utf8'));
  if (!manifest.models_tag || !manifest.desktop_data_tag) {
    throw new Error('Manifest must specify both models_tag and desktop_data_tag');
  }

  const errors = [];
  if (opts.mode === 'web' || opts.mode === 'all') checkWeb(opts, manifest, errors);
  if (opts.mode === 'extension' || opts.mode === 'all') checkExtension(opts, manifest, errors);
  if (opts.mode === 'desktop' || opts.mode === 'all') checkDesktop(opts, manifest, errors);

  if (errors.length > 0) {
    console.error(`Model parity check FAILED (${opts.mode}) with ${errors.length} issue(s):`);
    for (const e of errors) console.error(`  - ${e}`);
    process.exit(1);
  }
  console.log(`Model parity check PASSED (${opts.mode}; models_tag=${manifest.models_tag}, desktop_data_tag=${manifest.desktop_data_tag})`);
}

main();
