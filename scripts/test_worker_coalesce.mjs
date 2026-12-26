import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { performance } from 'node:perf_hooks';
import { createJobQueue } from '../docs/js/worker.js';

function deferred() {
  let resolve, reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

test('coalesces 10 rapid analyze jobs on ime-ctx while one job is active', async () => {
  const executed = [];
  const messages = [];
  const gates = new Map();

  const { enqueue, queue } = createJobQueue({
    postMessage: (m) => messages.push(m),
    runJob: async (job) => {
      executed.push(job.id);
      const gate = gates.get(job.id);
      if (gate) await gate.promise;
      messages.push({ type: 'res', id: job.id, result: [{ word: true, src: job.text, out: job.text }] });
    },
  });

  // Job 1 starts immediately and stays active while 10 rapid jobs arrive.
  const activeGate = deferred();
  gates.set(1, activeGate);
  enqueue({ id: 1, op: 'analyze', text: 'म a', channel: 'ime-ctx' });
  assert.deepEqual(executed, [1]);

  // Enqueue 10 rapid jobs (ids 2..11) on 'ime-ctx'.
  for (let id = 2; id <= 11; id++) {
    enqueue({ id, op: 'analyze', text: `म tok${id}`, channel: 'ime-ctx' });
  }

  // Intermediate jobs 2..10 must already be canceled and evicted from queue.
  const canceledIds = messages.filter((m) => m.canceled).map((m) => m.id);
  assert.deepEqual(canceledIds, [2, 3, 4, 5, 6, 7, 8, 9, 10]);
  assert.equal(queue.length, 1);
  assert.equal(queue[0].id, 11);

  // Release active job 1 and let queue drain.
  activeGate.resolve();
  await new Promise((r) => setTimeout(r, 10));

  // Only active job 1 and latest queued job 11 should have executed.
  assert.deepEqual(executed, [1, 11]);
  const completedIds = messages.filter((m) => !m.canceled).map((m) => m.id);
  assert.deepEqual(completedIds, [1, 11]);
});

test('keeps ime, ime-ctx, and convert channels isolated', async () => {
  const executed = [];
  const messages = [];
  const activeGate = deferred();

  const { enqueue } = createJobQueue({
    postMessage: (m) => messages.push(m),
    runJob: async (job) => {
      executed.push(`${job.channel || 'none'}:${job.id}`);
      if (job.id === 1) await activeGate.promise;
      messages.push({ type: 'res', id: job.id, result: [] });
    },
  });

  enqueue({ id: 1, op: 'candidates', word: 'n', channel: 'ime' });
  enqueue({ id: 2, op: 'analyze', text: 'म ne', channel: 'ime-ctx' });
  enqueue({ id: 3, op: 'candidates', word: 'ne', channel: 'ime' });
  enqueue({ id: 4, op: 'analyze', text: 'yo', channel: 'convert' });
  enqueue({ id: 5, op: 'candidates', word: 'nep', channel: 'ime' });
  enqueue({ id: 6, op: 'analyze', text: 'म nep', channel: 'ime-ctx' });

  // Job 3 (ime) was superseded by 5 (ime); job 2 (ime-ctx) was superseded by 6 (ime-ctx); job 4 (convert) stays.
  const canceledIds = messages.filter((m) => m.canceled).map((m) => m.id);
  assert.deepEqual(canceledIds, [3, 2]);

  activeGate.resolve();
  await new Promise((r) => setTimeout(r, 10));

  assert.deepEqual(executed, ['ime:1', 'convert:4', 'ime:5', 'ime-ctx:6']);
});

test('runs uncoalesced analyze calls sequentially in FIFO order without canceling', async () => {
  const executed = [];
  const messages = [];
  const activeGate = deferred();

  const { enqueue } = createJobQueue({
    postMessage: (m) => messages.push(m),
    runJob: async (job) => {
      executed.push(job.id);
      if (job.id === 1) await activeGate.promise;
      messages.push({ type: 'res', id: job.id, result: [{ out: job.text }] });
    },
  });

  for (let id = 1; id <= 5; id++) {
    enqueue({ id, op: 'analyze', text: `sentence ${id}` });
  }

  assert.equal(messages.filter((m) => m.canceled).length, 0);

  activeGate.resolve();
  await new Promise((r) => setTimeout(r, 10));

  assert.deepEqual(executed, [1, 2, 3, 4, 5]);
  assert.equal(messages.filter((m) => m.canceled).length, 0);
  assert.deepEqual(messages.map((m) => m.id), [1, 2, 3, 4, 5]);
});

test('write.js uses _ch: ime-ctx for ctxCands and keeps toNepali and app.js analyze uncoalesced', async () => {
  const writeSrc = await readFile(new URL('../docs/js/write.js', import.meta.url), 'utf8');
  const appSrc = await readFile(new URL('../docs/app.js', import.meta.url), 'utf8');

  assert.match(writeSrc, /T\.analyze\(words\.join\(' '\) \+ ' ' \+ t\.tok,\s*\{\s*lang,\s*mode:\s*'byakaran',\s*_ch:\s*'ime-ctx'\s*\}\)/);
  assert.match(writeSrc, /const toNepali = async \(s\) =>[\s\S]*?await core\.T\.analyze\(s, \{ lang: S\.lang, mode: 'byakaran' \}\)/);
  assert.match(appSrc, /analyze:\s*\(text,\s*opts = \{\}\) => callWorker\(\{ op: 'analyze', text, opts, channel: opts\._ch \}\)\.then\(\(r\) => r \|\| \[\]\)/);
});

test('10-keystroke Nepali burst runs fewer analyze jobs and reduces commit wait time', async () => {
  async function runBurst({ coalesceCtx }) {
    let seq = 0;
    let analyzeRuns = 0;
    let canceledCount = 0;
    const rpcPending = new Map();

    const { enqueue, queue } = createJobQueue({
      postMessage: (m) => {
        if (m.canceled) canceledCount++;
        const p = rpcPending.get(m.id);
        if (!p) return;
        rpcPending.delete(m.id);
        p.resolve(m.canceled ? null : m.result);
      },
      runJob: async (job) => {
        if (job.op === 'analyze') {
          analyzeRuns++;
          await new Promise((r) => setTimeout(r, 20));
          const p = rpcPending.get(job.id);
          if (p) {
            rpcPending.delete(job.id);
            p.resolve([{ word: true, src: job.tok, out: 'विद्यार्थी', alts: ['विद्यार्थी'] }]);
          }
        }
      },
    });

    const callWorker = (msg) => {
      const id = ++seq;
      return new Promise((resolve) => {
        rpcPending.set(id, { resolve });
        enqueue({ ...msg, id });
      });
    };

    const word = 'vidyarthih'; // 10-keystroke Nepali burst
    let rseq = 0;
    let pending = Promise.resolve();
    const allRefreshes = [];

    for (let i = 1; i <= word.length; i++) {
      const tok = word.slice(0, i);
      const my = ++rseq;
      const run = (async () => {
        const segs = (await callWorker({
          op: 'analyze',
          text: 'नेपालमा ' + tok,
          tok,
          channel: coalesceCtx ? 'ime-ctx' : undefined,
        })) || [];
        if (!segs.length || my !== rseq) return null;
        return segs[segs.length - 1].out;
      })();
      pending = run;
      allRefreshes.push(run);
    }

    // Spacebar commit awaits the latest refresh promise (`pending`)
    const t0 = performance.now();
    const committed = await pending;
    const commitWaitMs = performance.now() - t0;
    await Promise.all(allRefreshes);
    assert.equal(queue.length, 0);
    return { analyzeRuns, canceledCount, commitWaitMs, committed };
  }

  const before = await runBurst({ coalesceCtx: false });
  const after = await runBurst({ coalesceCtx: true });

  assert.equal(before.analyzeRuns, 10);
  assert.equal(before.canceledCount, 0);
  assert.equal(after.analyzeRuns, 2);
  assert.equal(after.canceledCount, 8);
  assert.equal(after.committed, 'विद्यार्थी');
  assert.ok(
    after.commitWaitMs < before.commitWaitMs,
    `expected lower commit wait (${after.commitWaitMs.toFixed(1)}ms < ${before.commitWaitMs.toFixed(1)}ms)`,
  );
});

test('chatKeep defaults to true in store.js and propagates across app.js, worker.js, and model-loader.js', async () => {
  const [storeSrc, appSrc, workerSrc, loaderSrc] = await Promise.all([
    readFile(new URL('../docs/js/store.js', import.meta.url), 'utf8'),
    readFile(new URL('../docs/app.js', import.meta.url), 'utf8'),
    readFile(new URL('../docs/js/worker.js', import.meta.url), 'utf8'),
    readFile(new URL('../docs/js/model-loader.js', import.meta.url), 'utf8'),
  ]);

  // store.js defaults chatKeep: true
  assert.match(storeSrc, /const defaults\s*=\s*\{[^}]*\bchatKeep:\s*true\b/);

  // app.js exposes switchRow, passes chatKeep on init and loadModelProfile, proxies setChatKeep, and subscribes via onChange
  assert.match(appSrc, /switchRow\(\s*['"]Keep English chat slang['"],\s*S\.chatKeep,\s*\(v\)\s*=>\s*set\(\{\s*chatKeep:\s*v\s*\}\)/);
  assert.match(appSrc, /setChatKeep:\s*\(enabled\)\s*=>\s*callWorker\(\{\s*op:\s*'setChatKeep',\s*enabled:\s*Boolean\(enabled\)\s*\}\)/);
  assert.match(appSrc, /const initMsg\s*=\s*\{\s*op:\s*'init'[^}]*\bchatKeep:\s*initChatKeep\b/);
  assert.match(appSrc, /loadModelProfile\(\{[\s\S]*?\bchatKeep:\s*initChatKeep\b/);
  assert.match(appSrc, /if\s*\('chatKeep' in p\)[\s\S]*?core\.T\?\.setChatKeep\?\.\(S\.chatKeep\)/);

  // worker.js forwards chatKeep on init and handles setChatKeep op
  assert.match(workerSrc, /loadProfile\(job\.baseUrl,\s*job\.profile,\s*myGen,\s*job\.chatKeep !== false\)/);
  assert.match(workerSrc, /else if \(job\.op === 'setChatKeep'\)\s*\{\s*engine\.setChatKeep\(Boolean\(job\.enabled\)\);/);

  // model-loader.js accepts chatKeep = true and passes it to Transliterator.create
  assert.match(loaderSrc, /chatKeep = true,/);
  assert.match(loaderSrc, /Transliterator\.create\(\{[^}]*\bchatKeep\b[^}]*\}\)/);
});

