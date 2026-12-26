// Shared runtime state: the loaded model, status notifications, recovery actions, and the command registry (palette).
export const core = {
  T: null,
  ready: false,
  status: 'loading',
  restarting: false,
  engine: 'v8_compact',
  error: null,
  loadMs: 0,
  commands: [],
};
const waiting = new Set();
const statusSubs = new Set();
const actions = { retry: null, openSettings: null };

function emitStatus() {
  for (const f of statusSubs) {
    try { f(core); } catch (e) { console.error(e); }
  }
}

export function setLoading(engine, { clearModel = false, restarting = false } = {}) {
  core.status = 'loading';
  core.restarting = Boolean(restarting);
  if (clearModel) {
    core.T = null;
    core.ready = false;
  }
  if (engine) core.engine = engine;
  core.error = null;
  emitStatus();
}
export function setModel(T, loadMs = 0, engine) {
  core.T = T;
  core.ready = true;
  core.status = 'ready';
  core.restarting = false;
  core.error = null;
  core.loadMs = loadMs;
  if (engine) core.engine = engine;
  waiting.forEach((f) => f());
  waiting.clear();
  emitStatus();
}
export function setError(error) {
  core.T = null;
  core.ready = false;
  core.status = 'error';
  core.restarting = false;
  core.error = error;
  emitStatus();
}
export function onStatus(f) {
  statusSubs.add(f);
  return () => statusSubs.delete(f);
}
export function setEngineActions(a) { Object.assign(actions, a); }
export function retryModel() { actions.retry?.(); }
export function openEngineSettings() { actions.openSettings?.(); }
export function whenReady(f) { if (core.ready) f(); else waiting.add(f); }
export function registerCommand(c) { core.commands.push(c); }
export const MOD = /Mac|iPhone|iPad/.test(navigator.platform || '') ? 'Cmd' : 'Ctrl';
export const $ = (id) => document.getElementById(id);
