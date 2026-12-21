// Shared runtime state: the loaded model, readiness callbacks and the command registry (palette).
export const core = { T: null, ready: false, loadMs: 0, commands: [] };
const waiting = new Set();
export function setModel(T, loadMs = 0) { core.T = T; core.ready = !!T; core.loadMs = loadMs; if (T) { waiting.forEach((f) => f()); waiting.clear(); } }
export function whenReady(f) { if (core.ready) f(); else waiting.add(f); }
export function registerCommand(c) { core.commands.push(c); }
export const MOD = /Mac|iPhone|iPad/.test(navigator.platform || '') ? 'Cmd' : 'Ctrl';
export const $ = (id) => document.getElementById(id);
