import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const bgSource = fs.readFileSync(path.join(root, 'extension/background.js'), 'utf8');

function createHarness(opts = {}) {
  const messageListeners = [];
  const calls = [];
  let offscreenOpen = Boolean(opts.initialOffscreenOpen);
  const storage = { enabled: true };
  let badgeText = '';
  let badgeColor = '';

  const defaultSendMessage = async (msg) => {
    if (!offscreenOpen) {
      throw new Error('Could not establish connection. Receiving end does not exist.');
    }
    if (msg.t === 'off:ping') return { ready: true };
    if (msg.t === 'off:cands') return { word: msg.word, cands: ['नमस्ते'] };
    if (msg.t === 'off:convert') return { out: 'नमस्ते' };
    if (msg.t === 'off:texttool') return { out: msg.text };
    return { error: 'unknown ' + msg.t };
  };

  let sendMessageHandler = opts.sendMessage || defaultSendMessage;

  const chrome = {
    runtime: {
      getContexts: async (query) => {
        calls.push({ api: 'runtime.getContexts', query });
        return offscreenOpen ? [{ contextType: 'OFFSCREEN_DOCUMENT' }] : [];
      },
      sendMessage: async (msg) => {
        calls.push({ api: 'runtime.sendMessage', msg: { ...msg } });
        return sendMessageHandler(msg, { offscreenOpen });
      },
      onMessage: { addListener: (fn) => messageListeners.push(fn) },
      onInstalled: { addListener: () => {} },
      onStartup: { addListener: () => {} },
    },
    offscreen: {
      createDocument: async (spec) => {
        calls.push({ api: 'offscreen.createDocument', spec });
        if (opts.createDelayMs) await new Promise((r) => setTimeout(r, opts.createDelayMs));
        offscreenOpen = true;
      },
      closeDocument: async () => {
        calls.push({ api: 'offscreen.closeDocument' });
        offscreenOpen = false;
      },
    },
    storage: {
      local: {
        get: async () => ({ ...storage }),
        set: async (patch) => Object.assign(storage, patch),
      },
    },
    action: {
      setBadgeText: async ({ text }) => { badgeText = text; },
      setBadgeBackgroundColor: async ({ color }) => { badgeColor = color; },
    },
    commands: {
      onCommand: { addListener: () => {} },
    },
    contextMenus: {
      create: () => {},
      onClicked: { addListener: () => {} },
    },
    tabs: {
      query: async () => [],
      sendMessage: async () => {},
    },
    scripting: {
      executeScript: async () => {},
    },
  };

  const sandbox = {
    chrome,
    self: {},
    setTimeout,
    clearTimeout,
    Date,
    Promise,
    Error,
    String,
  };
  vm.runInNewContext(bgSource, sandbox, { filename: 'extension/background.js' });

  function dispatch(msg) {
    return new Promise((resolve) => {
      const done = (val) => resolve(val && typeof val === 'object' ? structuredClone(val) : val);
      for (const fn of messageListeners) {
        const keepOpen = fn(msg, {}, done);
        if (keepOpen) return;
      }
      resolve(undefined);
    });
  }

  return {
    calls,
    dispatch,
    resetCalls: () => { calls.length = 0; },
    setOffscreenOpen: (v) => { offscreenOpen = v; },
    isOffscreenOpen: () => offscreenOpen,
    setSendMessageHandler: (fn) => { sendMessageHandler = fn || defaultSendMessage; },
    getBadge: () => ({ badgeText, badgeColor }),
  };
}

test('warm tlm:cands forwards directly in 1 IPC call with zero getContexts or off:ping calls', async () => {
  const h = createHarness();

  // Cold start: getContexts -> createDocument -> off:ping -> off:cands
  const coldRes = await h.dispatch({ t: 'tlm:cands', word: 'namaste', lang: 'ne', n: 5 });
  assert.deepEqual(coldRes, { word: 'namaste', cands: ['नमस्ते'] });
  assert.deepEqual(
    h.calls.map((c) => (c.api === 'runtime.sendMessage' ? `${c.api}:${c.msg.t}` : c.api)),
    [
      'runtime.getContexts',
      'offscreen.createDocument',
      'runtime.sendMessage:off:ping',
      'runtime.sendMessage:off:cands',
    ],
  );

  // Warm request: must drop from 3 IPC calls (getContexts + off:ping + off:cands) to 1 call (off:cands)
  h.resetCalls();
  const warmRes = await h.dispatch({ t: 'tlm:cands', word: 'nepal', lang: 'ne', n: 5 });
  assert.deepEqual(warmRes, { word: 'nepal', cands: ['नमस्ते'] });

  const getContextCalls = h.calls.filter((c) => c.api === 'runtime.getContexts');
  const sendCalls = h.calls.filter((c) => c.api === 'runtime.sendMessage');
  const pingCalls = sendCalls.filter((c) => c.msg.t === 'off:ping');

  assert.equal(getContextCalls.length, 0, 'warm request should not call getContexts');
  assert.equal(pingCalls.length, 0, 'warm request should not send off:ping');
  assert.equal(sendCalls.length, 1, 'warm request should invoke sendMessage exactly once');
  assert.deepEqual(sendCalls[0].msg, { t: 'off:cands', word: 'nepal', lang: 'ne', n: 5 });
  assert.equal(h.calls.length, 1, 'warm request should make exactly 1 IPC call total');
});

test('concurrent cold-start requests share a single ensureEngine() readiness check', async () => {
  const h = createHarness({ createDelayMs: 15 });

  const [r1, r2, r3] = await Promise.all([
    h.dispatch({ t: 'tlm:cands', word: 'a', lang: 'ne', n: 5 }),
    h.dispatch({ t: 'tlm:cands', word: 'b', lang: 'ne', n: 5 }),
    h.dispatch({ t: 'tlm:cands', word: 'c', lang: 'ne', n: 5 }),
  ]);

  assert.equal(r1.word, 'a');
  assert.equal(r2.word, 'b');
  assert.equal(r3.word, 'c');

  assert.equal(h.calls.filter((c) => c.api === 'runtime.getContexts').length, 1);
  assert.equal(h.calls.filter((c) => c.api === 'offscreen.createDocument').length, 1);
  assert.equal(h.calls.filter((c) => c.api === 'runtime.sendMessage' && c.msg.t === 'off:ping').length, 1);
  assert.equal(h.calls.filter((c) => c.api === 'runtime.sendMessage' && c.msg.t === 'off:cands').length, 3);
});

test('missing-receiver rejection clears engineReady, runs ensureEngine(), and succeeds on a single retry', async () => {
  const h = createHarness();

  // Warm the engine first
  await h.dispatch({ t: 'tlm:cands', word: 'namaste', lang: 'ne', n: 5 });
  h.resetCalls();

  // Simulate Chrome terminating the idle offscreen document while service worker stays alive
  h.setOffscreenOpen(false);

  const res = await h.dispatch({ t: 'tlm:cands', word: 'nepal', lang: 'ne', n: 5 });
  assert.deepEqual(res, { word: 'nepal', cands: ['नमस्ते'] });
  assert.equal(h.isOffscreenOpen(), true);

  assert.deepEqual(
    h.calls.map((c) => (c.api === 'runtime.sendMessage' ? `${c.api}:${c.msg.t}` : c.api)),
    [
      'runtime.sendMessage:off:cands', // optimistic attempt throws missing receiver
      'runtime.getContexts',
      'offscreen.createDocument',
      'runtime.sendMessage:off:ping',
      'runtime.sendMessage:off:cands', // single retry succeeds
    ],
  );

  // Engine is warm again after recovery
  h.resetCalls();
  const nextRes = await h.dispatch({ t: 'tlm:cands', word: 'ghar', lang: 'ne', n: 5 });
  assert.deepEqual(nextRes, { word: 'ghar', cands: ['नमस्ते'] });
  assert.equal(h.calls.length, 1);
});

test('undefined response on optimistic send clears engineReady, runs ensureEngine(), and succeeds on a single retry', async () => {
  const h = createHarness();
  await h.dispatch({ t: 'tlm:cands', word: 'namaste', lang: 'ne', n: 5 });
  h.resetCalls();

  let firstAttempt = true;
  h.setSendMessageHandler(async (msg) => {
    if (msg.t === 'off:cands' && firstAttempt) {
      firstAttempt = false;
      h.setOffscreenOpen(false);
      return undefined;
    }
    if (msg.t === 'off:ping') return { ready: true };
    if (msg.t === 'off:cands') return { word: msg.word, cands: ['नेपाल'] };
    return { error: 'unexpected' };
  });

  const res = await h.dispatch({ t: 'tlm:cands', word: 'nepal', lang: 'ne', n: 5 });
  assert.deepEqual(res, { word: 'nepal', cands: ['नेपाल'] });
  assert.deepEqual(
    h.calls.map((c) => (c.api === 'runtime.sendMessage' ? `${c.api}:${c.msg.t}` : c.api)),
    [
      'runtime.sendMessage:off:cands',
      'runtime.getContexts',
      'offscreen.createDocument',
      'runtime.sendMessage:off:ping',
      'runtime.sendMessage:off:cands',
    ],
  );
});

test('bg:restart clears engineReady before closing offscreen so next request runs ensureEngine()', async () => {
  const h = createHarness();
  await h.dispatch({ t: 'tlm:cands', word: 'namaste', lang: 'ne', n: 5 });
  h.resetCalls();

  const restartRes = await h.dispatch({ t: 'bg:restart' });
  assert.deepEqual(restartRes, { ok: true });
  assert.equal(h.isOffscreenOpen(), false);
  assert.deepEqual(h.calls.map((c) => c.api), ['offscreen.closeDocument']);

  h.resetCalls();
  const res = await h.dispatch({ t: 'tlm:cands', word: 'nepal', lang: 'ne', n: 5 });
  assert.deepEqual(res, { word: 'nepal', cands: ['नमस्ते'] });
  assert.deepEqual(
    h.calls.map((c) => (c.api === 'runtime.sendMessage' ? `${c.api}:${c.msg.t}` : c.api)),
    [
      'runtime.getContexts',
      'offscreen.createDocument',
      'runtime.sendMessage:off:ping',
      'runtime.sendMessage:off:cands',
    ],
  );
});

test('engine: error on optimistic send closes offscreen and returns error without retrying', async () => {
  const h = createHarness();
  await h.dispatch({ t: 'tlm:cands', word: 'namaste', lang: 'ne', n: 5 });
  h.resetCalls();

  h.setSendMessageHandler(async (msg) => {
    if (msg.t === 'off:cands') return { error: 'engine: wasm init failed' };
    return { ready: true };
  });

  const res = await h.dispatch({ t: 'tlm:cands', word: 'nepal', lang: 'ne', n: 5 });
  assert.deepEqual(res, { error: 'engine: wasm init failed' });
  assert.equal(h.isOffscreenOpen(), false);

  assert.deepEqual(
    h.calls.map((c) => (c.api === 'runtime.sendMessage' ? `${c.api}:${c.msg.t}` : c.api)),
    [
      'runtime.sendMessage:off:cands',
      'offscreen.closeDocument',
    ],
  );

  // Subsequent request must run ensureEngine() because engineReady was cleared
  h.resetCalls();
  h.setSendMessageHandler(null);
  const recovered = await h.dispatch({ t: 'tlm:cands', word: 'nepal', lang: 'ne', n: 5 });
  assert.deepEqual(recovered, { word: 'nepal', cands: ['नमस्ते'] });
  assert.equal(h.calls.filter((c) => c.api === 'runtime.getContexts').length, 1);
  assert.equal(h.calls.filter((c) => c.api === 'runtime.sendMessage' && c.msg.t === 'off:ping').length, 1);
});

test('optimistic fallback only retries once when the retry also fails', async () => {
  const h = createHarness();
  await h.dispatch({ t: 'tlm:cands', word: 'namaste', lang: 'ne', n: 5 });
  h.resetCalls();

  h.setSendMessageHandler(async (msg) => {
    if (msg.t === 'off:ping') return { ready: true };
    throw new Error('Could not establish connection. Receiving end does not exist.');
  });

  const res = await h.dispatch({ t: 'tlm:cands', word: 'nepal', lang: 'ne', n: 5 });
  assert.equal(res.error, 'Could not establish connection. Receiving end does not exist.');

  const candsCalls = h.calls.filter((c) => c.api === 'runtime.sendMessage' && c.msg.t === 'off:cands');
  assert.equal(candsCalls.length, 2, 'should make 1 optimistic attempt + 1 retry only');
});

test('warm forwarding preserves payloads for tlm:ping, tlm:convert, and tlm:texttool', async () => {
  const h = createHarness();
  await h.dispatch({ t: 'tlm:ping' });
  h.resetCalls();

  assert.deepEqual(await h.dispatch({ t: 'tlm:ping' }), { ready: true });
  assert.deepEqual(await h.dispatch({ t: 'tlm:convert', text: 'namaste', lang: 'ne' }), { out: 'नमस्ते' });
  assert.deepEqual(await h.dispatch({ t: 'tlm:texttool', tool: 'fix', text: 'नमस्ते' }), { out: 'नमस्ते' });

  assert.deepEqual(
    h.calls.map((c) => `${c.api}:${c.msg.t}`),
    [
      'runtime.sendMessage:off:ping',
      'runtime.sendMessage:off:convert',
      'runtime.sendMessage:off:texttool',
    ],
  );
});
