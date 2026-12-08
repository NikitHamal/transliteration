// M3 Expressive shape morphing. Radial profiles are interpolated every frame and drawn as one SVG path.
const N = 90;
const TAU = Math.PI * 2;
const sq = (t) => 0.8 / Math.pow(Math.pow(Math.abs(Math.cos(t)), 4) + Math.pow(Math.abs(Math.sin(t)), 4), 0.25);
export const PROFILES = {
  circle: () => 0.94,
  cookie: (t) => 0.86 + 0.08 * Math.cos(9 * t),
  sunny: (t) => 0.82 + 0.13 * Math.cos(8 * t),
  clover: (t) => 0.78 + 0.17 * Math.cos(4 * t),
  squircle: (t) => sq(t),
  pentagon: (t) => 0.84 + 0.12 * Math.cos(5 * t + Math.PI),
  flower: (t) => 0.8 + 0.15 * Math.cos(6 * t),
};
const sample = (fn) => Array.from({ length: N }, (_, i) => fn((i / N) * TAU));
const cache = {};
const prof = (name) => (cache[name] ||= sample(PROFILES[name]));

export function pathOf(r, rot = 0, c = 12, size = 12) {
  let d = '';
  for (let i = 0; i < N; i++) {
    const t = (i / N) * TAU + rot;
    d += (i ? 'L' : 'M') + (c + Math.cos(t) * r[i] * size).toFixed(2) + ' ' + (c + Math.sin(t) * r[i] * size).toFixed(2);
  }
  return d + 'Z';
}
const ease = (x) => 1 - Math.pow(1 - x, 3) * (1 - 0.15 * Math.sin(x * Math.PI));

// Expressive loading indicator: cycles through shapes while rotating.
export function morphLoader(host, { seq = ['cookie', 'pentagon', 'sunny', 'squircle', 'flower', 'clover'], hold = 520, move = 520 } = {}) {
  const NS = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24'); svg.setAttribute('class', 'morph'); svg.setAttribute('aria-hidden', 'true');
  const p = document.createElementNS(NS, 'path'); p.setAttribute('fill', 'currentColor'); svg.append(p); host.prepend(svg);
  let i = 0, t0 = performance.now(), raf = 0, on = true;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const frame = (now) => {
    if (!on) return;
    const el = Math.max(0, now - t0), cycle = hold + move, k = Math.floor(el / cycle), ph = el - k * cycle;
    const a = prof(seq[(i + k) % seq.length]), b = prof(seq[(i + k + 1) % seq.length]);
    const m = ph < hold ? 0 : ease((ph - hold) / move);
    const r = a.map((v, j) => v + (b[j] - v) * m);
    p.setAttribute('d', pathOf(r, (el / 1800) * TAU * 0.5));
    raf = reduce ? 0 : requestAnimationFrame(frame);
  };
  raf = requestAnimationFrame(frame);
  return { stop() { on = false; cancelAnimationFrame(raf); svg.remove(); } };
}
