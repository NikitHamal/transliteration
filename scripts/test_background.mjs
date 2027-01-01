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
  const installedListeners = [];
  const menuClickListeners = [];
  const calls = [];
  const menus = new Map();
  let offscreenOpen = Boolean(opts.initialOffscreenOpen);
  const storage = {
    enabled: opts.initialEnabled !== undefined ? opts.initialEnabled : true,
    ...(opts.initialChatKeep !== undefined ? { chatKeep: opts.initialChatKeep } : {}),
  };
  let badgeText = storage.enabled ? '' : 'off';
  let badgeColor = '#64748b';
  let actionTitle = 'Nepali keyboard';

  const scheduledTimers = [];
  let nextTimerId = 1;
  const fakeSetTimeout = opts.manualTimers
    ? (fn, ms) => {
        const id = nextTimerId++;
        scheduledTimers.push({ id, fn, ms, cleared: false });
        return id;
      }
    : setTimeout;
  const fakeClearTimeout = opts.manualTimers
    ? (id) => {
        const t = scheduledTimers.find((x) => x.id === id);
        if (t) t.cleared = true;
      }
    : clearTimeout;

  const defaultSendMessage = async (msg) => {
    if (!offscreenOpen) {
      throw new Error('Could not establish connection. Receiving end does not exist.');
    }
    if (msg.t === 'off:ping') return { ready: true };
    if (msg.t === 'off:setChatKeep') return { ok: true, chatKeep: Boolean(msg.enabled) };
    if (msg.t === 'off:cands') return { word: msg.word, cands: ['नमस्ते'] };
    if (msg.t === 'off:convert') return { out: 'नमस्ते' };
    if (msg.t === 'off:texttool') return { out: msg.text };
    return { error: 'unknown ' + msg.t };
  };

  let sendMessageHandler = opts.sendMessage || defaultSendMessage;
  let tabsSendMessageHandler = opts.tabsSendMessage || (async () => ({ ok: true }));
  let executeScriptHandler = opts.executeScript || (async () => []);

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
      onInstalled: { addListener: (fn) => installedListeners.push(fn) },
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
      setBadgeText: async ({ text }) => {
        calls.push({ api: 'action.setBadgeText', text });
        badgeText = text;
      },
      setBadgeBackgroundColor: async ({ color }) => {
        calls.push({ api: 'action.setBadgeBackgroundColor', color });
        badgeColor = color;
      },
      setTitle: async ({ title }) => {
        calls.push({ api: 'action.setTitle', title });
        actionTitle = title;
      },
    },
    commands: {
      onCommand: { addListener: () => {} },
    },
    contextMenus: {
      removeAll: async () => {
        calls.push({ api: 'contextMenus.removeAll' });
        menus.clear();
      },
      create: (spec) => {
        calls.push({ api: 'contextMenus.create', spec: structuredClone(spec) });
        if (menus.has(spec.id)) throw new Error(`Duplicate context menu id: ${spec.id}`);
        menus.set(spec.id, structuredClone(spec));
      },
      onClicked: { addListener: (fn) => menuClickListeners.push(fn) },
    },
    tabs: {
      query: async (q) => {
        calls.push({ api: 'tabs.query', query: q });
        return opts.queryTabs ? opts.queryTabs(q) : [];
      },
      sendMessage: async (tabId, msg, sendOpts) => {
        calls.push({ api: 'tabs.sendMessage', tabId, msg: structuredClone(msg), opts: sendOpts ? { ...sendOpts } : undefined });
        return tabsSendMessageHandler(tabId, msg, sendOpts);
      },
    },
    scripting: {
      executeScript: async (spec) => {
        calls.push({ api: 'scripting.executeScript', spec: structuredClone(spec) });
        return executeScriptHandler(spec);
      },
    },
  };

  const sandbox = {
    chrome,
    self: {},
    setTimeout: fakeSetTimeout,
    clearTimeout: fakeClearTimeout,
    Date,
    Promise,
    Error,
    String,
  };
  vm.runInNewContext(bgSource, sandbox, { filename: 'extension/background.js' });

  function dispatch(msg, sender = {}) {
    return new Promise((resolve) => {
      const done = (val) => resolve(val && typeof val === 'object' ? structuredClone(val) : val);
      for (const fn of messageListeners) {
        const keepOpen = fn(msg, sender, done);
        if (keepOpen) return;
      }
      resolve(undefined);
    });
  }

  async function flushMicrotasks() {
    await new Promise((r) => setImmediate(r));
  }

  return {
    calls,
    menus,
    self: sandbox.self,
    dispatch,
    triggerInstalled: async () => {
      for (const fn of installedListeners) fn({ reason: 'install' });
      await flushMicrotasks();
    },
    triggerMenuClick: async (info, tab) => {
      for (const fn of menuClickListeners) fn(info, tab);
      await flushMicrotasks();
    },
    getScheduledTimers: () => scheduledTimers.filter((t) => !t.cleared),
    runNextTimer: async () => {
      const idx = scheduledTimers.findIndex((t) => !t.cleared);
      if (idx === -1) return false;
      const t = scheduledTimers.splice(idx, 1)[0];
      t.fn();
      await flushMicrotasks();
      return true;
    },
    resetCalls: () => { calls.length = 0; },
    setOffscreenOpen: (v) => { offscreenOpen = v; },
    isOffscreenOpen: () => offscreenOpen,
    setSendMessageHandler: (fn) => { sendMessageHandler = fn || defaultSendMessage; },
    setTabsSendMessageHandler: (fn) => { tabsSendMessageHandler = fn || (async () => ({ ok: true })); },
    setExecuteScriptHandler: (fn) => { executeScriptHandler = fn || (async () => []); },
    getBadge: () => ({ badgeText, badgeColor, actionTitle }),
  };
}

test('warm tlm:cands forwards directly in 1 IPC call with zero getContexts or off:ping calls', async () => {
  const h = createHarness();

  // Cold start: getContexts -> createDocument -> off:ping -> off:setChatKeep -> off:cands
  const coldRes = await h.dispatch({ t: 'tlm:cands', word: 'namaste', lang: 'ne', n: 5 });
  assert.deepEqual(coldRes, { word: 'namaste', cands: ['नमस्ते'] });
  assert.deepEqual(
    h.calls.map((c) => (c.api === 'runtime.sendMessage' ? `${c.api}:${c.msg.t}` : c.api)),
    [
      'runtime.getContexts',
      'offscreen.createDocument',
      'runtime.sendMessage:off:ping',
      'runtime.sendMessage:off:setChatKeep',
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
      'runtime.sendMessage:off:setChatKeep',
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
    if (msg.t === 'off:setChatKeep') return { ok: true, chatKeep: Boolean(msg.enabled) };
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
      'runtime.sendMessage:off:setChatKeep',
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
      'runtime.sendMessage:off:setChatKeep',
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

test('onInstalled calls contextMenus.removeAll() before registering editable-only menus on supported URLs without duplicates on reload', async () => {
  const h = createHarness();
  await h.triggerInstalled();

  const menuCalls = h.calls.filter((c) => c.api.startsWith('contextMenus.'));
  assert.equal(menuCalls[0].api, 'contextMenus.removeAll', 'must clear menus before creating new ones');
  const created = menuCalls.slice(1);
  assert.equal(created.length, 5);
  assert.deepEqual(
    created.map((c) => c.spec.id),
    ['tlm-convert', 'tlm-write', 'tlm-tool-fix', 'tlm-tool-formal', 'tlm-tool-summary'],
  );
  for (const c of created) {
    assert.deepEqual(c.spec.contexts, ['editable'], `${c.spec.id} must be scoped to editable contexts only`);
    assert.deepEqual(
      c.spec.documentUrlPatterns,
      ['http://*/*', 'https://*/*', 'file:///*'],
      `${c.spec.id} must be scoped to supported documentUrlPatterns`,
    );
  }

  // Reloading extension triggers onInstalled again; removeAll prevents duplicate menu IDs
  h.resetCalls();
  await h.triggerInstalled();
  const reloadCalls = h.calls.filter((c) => c.api.startsWith('contextMenus.'));
  assert.equal(reloadCalls[0].api, 'contextMenus.removeAll');
  assert.equal(reloadCalls.length, 6);
  assert.equal(h.menus.size, 5);
});

test('context menu click injects engine/guard.js and content.js into target frame and retries once on missing-receiver error', async () => {
  let injected = false;
  const h = createHarness({
    manualTimers: true,
    tabsSendMessage: async () => {
      if (!injected) throw new Error('Could not establish connection. Receiving end does not exist.');
      return { ok: true };
    },
    executeScript: async () => {
      injected = true;
      return [];
    },
  });

  await h.triggerMenuClick({ menuItemId: 'tlm-tool-fix', frameId: 5 }, { id: 12 });

  const sendCalls = h.calls.filter((c) => c.api === 'tabs.sendMessage');
  const injectCalls = h.calls.filter((c) => c.api === 'scripting.executeScript');
  assert.equal(sendCalls.length, 2, 'should attempt send once and retry once after injection');
  assert.deepEqual(sendCalls[0], { api: 'tabs.sendMessage', tabId: 12, msg: { t: 'content:textTool', tool: 'fix' }, opts: { frameId: 5 } });
  assert.deepEqual(sendCalls[1], { api: 'tabs.sendMessage', tabId: 12, msg: { t: 'content:textTool', tool: 'fix' }, opts: { frameId: 5 } });
  assert.equal(injectCalls.length, 1);
  assert.deepEqual(injectCalls[0].spec, { target: { tabId: 12, frameIds: [5] }, files: ['engine/guard.js', 'engine/keyboard-data.js', 'engine/keyboard-controller.js', 'engine/compose-context.js', 'engine/tools.js', 'content.js'] });
  assert.equal(h.getBadge().badgeText, '', 'successful retry must not flash error badge');
  assert.equal(h.getScheduledTimers().length, 0);
});

test('uninjectable page flashes temporary error badge and tooltip, then restores prior enabled/off badge after 4 seconds', async () => {
  // Case 1: enabled === false ('off' badge must be restored)
  const h = createHarness({
    manualTimers: true,
    initialEnabled: false,
    tabsSendMessage: async () => {
      throw new Error('Could not establish connection. Receiving end does not exist.');
    },
    executeScript: async () => {
      throw new Error('Cannot access contents of url "chrome://settings"');
    },
  });

  await h.triggerMenuClick({ menuItemId: 'tlm-convert', frameId: 0 }, { id: 9 });

  assert.equal(h.getBadge().badgeText, '!');
  assert.equal(h.getBadge().badgeColor, '#b3261e');
  assert.match(h.getBadge().actionTitle, /Cannot run on this page/i);

  const timers = h.getScheduledTimers();
  assert.equal(timers.length, 1);
  assert.equal(timers[0].ms, 4000);

  await h.runNextTimer();
  assert.equal(h.getBadge().badgeText, 'off', 'must restore prior off badge');
  assert.equal(h.getBadge().badgeColor, '#64748b');
  assert.equal(h.getBadge().actionTitle, 'Nepali keyboard');

  // Case 2: enabled === true (empty badge must be restored)
  const h2 = createHarness({
    manualTimers: true,
    initialEnabled: true,
    tabsSendMessage: async () => {
      throw new Error('Unexpected tab error');
    },
  });

  await h2.triggerMenuClick({ menuItemId: 'tlm-tool-formal', frameId: 0 }, { id: 10 });
  assert.equal(h2.getBadge().badgeText, '!');
  assert.equal(h2.calls.filter((c) => c.api === 'scripting.executeScript').length, 0, 'non-missing-receiver errors should not inject');

  await h2.runNextTimer();
  assert.equal(h2.getBadge().badgeText, '', 'must restore prior enabled empty badge');
  assert.equal(h2.getBadge().badgeColor, '#64748b');
  assert.equal(h2.getBadge().actionTitle, 'Nepali keyboard');
});

test('bg:toast relays iframe toast requests to top frame (frameId 0) with injection retry and error badge fallback', async () => {
  // Normal relay from subframe (frameId 7) to top frame (frameId 0)
  const h = createHarness({ manualTimers: true });
  const res = await h.dispatch(
    { t: 'bg:toast', msg: 'Fix spelling & spacing: no changes were needed', bad: false },
    { tab: { id: 42 }, frameId: 7 },
  );
  assert.deepEqual(res, { ok: true });
  const sendCalls = h.calls.filter((c) => c.api === 'tabs.sendMessage');
  assert.equal(sendCalls.length, 1);
  assert.deepEqual(sendCalls[0], {
    api: 'tabs.sendMessage',
    tabId: 42,
    msg: { t: 'content:toast', msg: 'Fix spelling & spacing: no changes were needed', bad: false },
    opts: { frameId: 0 },
  });

  // Top frame missing content.js -> injects into frameIds: [0] and retries once
  let topInjected = false;
  const h2 = createHarness({
    manualTimers: true,
    tabsSendMessage: async () => {
      if (!topInjected) throw new Error('Receiving end does not exist.');
      return { ok: true };
    },
    executeScript: async () => {
      topInjected = true;
      return [];
    },
  });
  const res2 = await h2.dispatch(
    { t: 'bg:toast', msg: 'This field does not support Nepali writing tools', bad: true },
    { tab: { id: 55 }, frameId: 3 },
  );
  assert.deepEqual(res2, { ok: true });
  assert.deepEqual(
    h2.calls.filter((c) => c.api === 'scripting.executeScript')[0].spec,
    { target: { tabId: 55, frameIds: [0] }, files: ['engine/guard.js', 'engine/keyboard-data.js', 'engine/keyboard-controller.js', 'engine/compose-context.js', 'engine/tools.js', 'content.js'] },
  );

  // Top frame uninjectable -> flashes error badge with message
  const h3 = createHarness({
    manualTimers: true,
    tabsSendMessage: async () => { throw new Error('Receiving end does not exist.'); },
    executeScript: async () => { throw new Error('Cannot access frame'); },
  });
  const res3 = await h3.dispatch(
    { t: 'bg:toast', msg: 'Keyboard engine unavailable', bad: true },
    { tab: { id: 77 }, frameId: 2 },
  );
  assert.deepEqual(res3, { ok: false });
  assert.equal(h3.getBadge().badgeText, '!');
  assert.match(h3.getBadge().actionTitle, /Keyboard engine unavailable/);
});

test('injectAll injects engine/guard.js and content.js into all frames of open supported tabs', async () => {
  const h = createHarness({
    queryTabs: () => [{ id: 101 }, { id: 202 }],
  });

  await h.self.injectAll();

  const injectCalls = h.calls.filter((c) => c.api === 'scripting.executeScript');
  assert.equal(injectCalls.length, 2);
  assert.deepEqual(injectCalls[0].spec, { target: { tabId: 101, allFrames: true }, files: ['engine/guard.js', 'engine/keyboard-data.js', 'engine/keyboard-controller.js', 'engine/compose-context.js', 'engine/tools.js', 'content.js'] });
  assert.deepEqual(injectCalls[1].spec, { target: { tabId: 202, allFrames: true }, files: ['engine/guard.js', 'engine/keyboard-data.js', 'engine/keyboard-controller.js', 'engine/compose-context.js', 'engine/tools.js', 'content.js'] });
});

test('bg:vkbFocus forwards subframe frameId to top frame (frameId 0) and ignores invalid/top senders without error badge', async () => {
  const h = createHarness({ manualTimers: true });

  const res = await h.dispatch({ t: 'bg:vkbFocus' }, { tab: { id: 42 }, frameId: 7 });
  assert.deepEqual(res, { ok: true });
  const sendCalls = h.calls.filter((c) => c.api === 'tabs.sendMessage');
  assert.equal(sendCalls.length, 1);
  assert.deepEqual(sendCalls[0], {
    api: 'tabs.sendMessage',
    tabId: 42,
    msg: { t: 'content:vkbTargetFrame', frameId: 7 },
    opts: { frameId: 0 },
  });

  // Top frame sender (frameId 0) or missing tabId is rejected quietly
  h.resetCalls();
  assert.deepEqual(await h.dispatch({ t: 'bg:vkbFocus' }, { tab: { id: 42 }, frameId: 0 }), { ok: false });
  assert.deepEqual(await h.dispatch({ t: 'bg:vkbFocus' }, { frameId: 7 }), { ok: false });
  assert.equal(h.calls.filter((c) => c.api === 'tabs.sendMessage').length, 0);

  // Top frame unreachable does not flash error badge
  h.setTabsSendMessageHandler(async () => { throw new Error('Receiving end does not exist.'); });
  assert.deepEqual(await h.dispatch({ t: 'bg:vkbFocus' }, { tab: { id: 42 }, frameId: 9 }), { ok: false });
  assert.equal(h.getBadge().badgeText, '');
  assert.equal(h.getScheduledTimers().length, 0);
});

test('bg:vkbAction relays action to target subframe and returns stale without flashing error badge when frame is gone', async () => {
  const h = createHarness({
    manualTimers: true,
    tabsSendMessage: async (_tabId, msg, opts) => {
      if (opts && opts.frameId === 7 && msg.t === 'content:vkbAction') return { ok: true };
      throw new Error('Receiving end does not exist.');
    },
  });

  const okRes = await h.dispatch(
    { t: 'bg:vkbAction', frameId: 7, action: 'insert', text: 'क' },
    { tab: { id: 42 }, frameId: 0 },
  );
  assert.deepEqual(okRes, { ok: true });
  const sendCalls = h.calls.filter((c) => c.api === 'tabs.sendMessage');
  assert.equal(sendCalls.length, 1);
  assert.deepEqual(sendCalls[0], {
    api: 'tabs.sendMessage',
    tabId: 42,
    msg: { t: 'content:vkbAction', action: 'insert', text: 'क' },
    opts: { frameId: 7 },
  });

  // Detached/navigated subframe returns { ok: false, stale: true } without flashing error badge
  const staleRes = await h.dispatch(
    { t: 'bg:vkbAction', frameId: 99, action: 'backspace' },
    { tab: { id: 42 }, frameId: 0 },
  );
  assert.deepEqual(staleRes, { ok: false, stale: true });
  assert.equal(h.getBadge().badgeText, '');
  assert.equal(h.getScheduledTimers().length, 0);

  // Invalid frameId or missing action is rejected
  assert.deepEqual(await h.dispatch({ t: 'bg:vkbAction', frameId: 0, action: 'space' }, { tab: { id: 42 }, frameId: 0 }), { ok: false });
  assert.deepEqual(await h.dispatch({ t: 'bg:vkbAction', frameId: 7 }, { tab: { id: 42 }, frameId: 0 }), { ok: false });
});

test('ensureEngine syncs stored chatKeep to offscreen on cold start and after restart, and forwards tlm:setChatKeep', async () => {
  // Stored chatKeep: false must be pushed to offscreen right after off:ping
  const h = createHarness({ initialChatKeep: false });
  await h.dispatch({ t: 'tlm:cands', word: 'lol', lang: 'ne', n: 5 });

  const syncCalls = h.calls.filter((c) => c.api === 'runtime.sendMessage' && c.msg.t === 'off:setChatKeep');
  assert.equal(syncCalls.length, 1);
  assert.deepEqual(syncCalls[0].msg, { t: 'off:setChatKeep', enabled: false });

  // Direct tlm:setChatKeep forwards cleanly to off:setChatKeep
  h.resetCalls();
  const res = await h.dispatch({ t: 'tlm:setChatKeep', enabled: true });
  assert.deepEqual(res, { ok: true, chatKeep: true });
  assert.deepEqual(
    h.calls.map((c) => `${c.api}:${c.msg.t}:${c.msg.enabled}`),
    ['runtime.sendMessage:off:setChatKeep:true'],
  );

  // Restarting offscreen re-syncs stored chatKeep (still false in storage)
  await h.dispatch({ t: 'bg:restart' });
  h.resetCalls();
  await h.dispatch({ t: 'tlm:ping' });
  const postRestartSync = h.calls.filter((c) => c.api === 'runtime.sendMessage' && c.msg.t === 'off:setChatKeep');
  assert.equal(postRestartSync.length, 1);
  assert.deepEqual(postRestartSync[0].msg, { t: 'off:setChatKeep', enabled: false });

  // Missing chatKeep in storage defaults to true
  const hDefault = createHarness();
  await hDefault.dispatch({ t: 'tlm:ping' });
  const defaultSync = hDefault.calls.filter((c) => c.api === 'runtime.sendMessage' && c.msg.t === 'off:setChatKeep');
  assert.equal(defaultSync.length, 1);
  assert.deepEqual(defaultSync[0].msg, { t: 'off:setChatKeep', enabled: true });
});

test('tlm:convert preserves devanagariDigits boolean when forwarding to off:convert', async () => {
  const h = createHarness({ initialOffscreenOpen: true });
  await h.dispatch({ t: 'tlm:ping' });
  h.resetCalls();

  await h.dispatch({ t: 'tlm:convert', text: 'namaste 2082', lang: 'ne', devanagariDigits: false });
  await h.dispatch({ t: 'tlm:convert', text: 'namaste 2082', lang: 'ne', devanagariDigits: true });

  const convertCalls = h.calls.filter((c) => c.api === 'runtime.sendMessage' && c.msg.t === 'off:convert');
  assert.equal(convertCalls.length, 2);
  assert.deepEqual(convertCalls[0].msg, { t: 'off:convert', text: 'namaste 2082', lang: 'ne', devanagariDigits: false });
  assert.deepEqual(convertCalls[1].msg, { t: 'off:convert', text: 'namaste 2082', lang: 'ne', devanagariDigits: true });
});
