// Shared model catalog: quality presets, legacy checkpoints, and diagnostics benchmark metadata.
export const DEFAULT_ENGINE = 'v8_compact';

export const MODEL_CATALOG = [
  {
    id: 'v8_pro',
    name: 'TransliterationLM v8 Pro',
    shortLabel: 'v8 Pro',
    tier: 'Catalog',
    selectable: false,
    legacy: false,
    supportsContext: true,
    size: '—',
    publicFull: '—',
    frequent: '—',
    entities: '—',
    humanNe: '—',
    longSent: '—',
  },
  {
    id: 'v8_compact',
    name: 'TransliterationLM v8 Compact (5×3)',
    shortLabel: 'v8 Compact',
    presetLabel: 'Best accuracy',
    label: 'v8 Compact · 6.4 MB',
    icon: 'spark',
    tier: 'Best accuracy',
    selectable: true,
    legacy: false,
    supportsContext: true,
    size: '6.37 MB',
    publicFull: '—',
    frequent: '—',
    entities: '—',
    humanNe: '—',
    longSent: '—',
  },
  {
    id: 'v7_ultra_tiny',
    name: 'TransliterationLM v7 Ultra Tiny (5×2)',
    shortLabel: 'v7 Ultra Tiny',
    presetLabel: 'Fast & light',
    label: 'v7 Ultra Tiny · 3.1 MB',
    icon: 'zap',
    tier: 'Fast & light',
    selectable: true,
    legacy: false,
    supportsContext: true,
    size: '3.12 MB',
    publicFull: '—',
    frequent: '—',
    entities: '—',
    humanNe: '—',
    longSent: '—',
  },
  {
    id: 'v6_pro',
    name: 'TransliterationLM v6 Pro (6×2)',
    shortLabel: 'v6 Pro',
    label: 'v6 Pro · 6.1 MB',
    icon: 'spark',
    tier: 'Legacy',
    selectable: true,
    legacy: true,
    supportsContext: true,
    size: '6.13 MB',
    publicFull: '69.35% / 87.68%',
    frequent: '84.50%',
    entities: '53.80%',
    humanNe: '—',
    longSent: '20.00% / 1.71%',
  },
  {
    id: 'v5_pro',
    name: 'TransliterationLM v5 Pro (6×2)',
    shortLabel: 'v5 Pro',
    label: 'v5 Pro · 6.1 MB',
    icon: 'spark',
    tier: 'Legacy',
    selectable: true,
    legacy: true,
    supportsContext: true,
    size: '6.13 MB',
    publicFull: '68.79% / 87.78%',
    frequent: '84.15%',
    entities: '53.00%',
    humanNe: '68.44% / 84.17%',
    longSent: '14.17% / 2.14%',
  },
  {
    id: 'v5_tiny',
    name: 'TransliterationLM v5 Tiny (5×2)',
    shortLabel: 'v5 Tiny',
    label: 'v5 Tiny · 3.2 MB',
    icon: 'zap',
    tier: 'Legacy',
    selectable: true,
    legacy: true,
    supportsContext: true,
    size: '3.17 MB',
    publicFull: '68.45% / 86.97%',
    frequent: '83.85%',
    entities: '52.60%',
    humanNe: '68.15% / 83.95%',
    longSent: '14.17% / 2.03%',
  },
  {
    id: 'full',
    name: 'TransliterationLM v4 Full (3-model)',
    shortLabel: 'v4 Full',
    label: 'v4 Full · 22 MB',
    icon: 'spark',
    tier: 'Legacy',
    selectable: true,
    legacy: true,
    supportsContext: true,
    size: '22.0 MB',
    publicFull: '67.18% / 86.09%',
    frequent: '83.40%',
    entities: '50.50%',
    humanNe: '66.82% / 82.21%',
    longSent: '17.50% / 1.80%',
  },
  {
    id: 'tiny',
    name: 'TransliterationLM v4 Tiny (a4kd)',
    shortLabel: 'v4 Tiny',
    label: 'v4 Tiny · 2.9 MB',
    icon: 'zap',
    tier: 'Legacy',
    selectable: true,
    legacy: true,
    supportsContext: false,
    contextDisabledNote: 'v4 Tiny does not use context scoring',
    size: '2.93 MB',
    publicFull: '63.64% / 83.16%',
    frequent: '81.25%',
    entities: '45.45%',
    humanNe: '64.30% / 81.05%',
    longSent: '6.67% / 2.62%',
  },
];

const BY_ID = new Map(MODEL_CATALOG.map((m) => [m.id, m]));

export const SELECTABLE_MODELS = MODEL_CATALOG.filter((m) => m.selectable);
export const QUALITY_PRESETS = SELECTABLE_MODELS.filter((m) => !m.legacy);
export const LEGACY_MODELS = SELECTABLE_MODELS.filter((m) => m.legacy);

export function getModel(id) {
  return BY_ID.get(id) || null;
}

export function resolveEngine(id) {
  const m = BY_ID.get(id);
  return m && m.selectable ? m.id : DEFAULT_ENGINE;
}

export function supportsContext(id) {
  const m = BY_ID.get(resolveEngine(id));
  return m ? m.supportsContext !== false : true;
}

export function getEngineStatusTip(id) {
  const m = BY_ID.get(resolveEngine(id));
  if (!m) return 'Best accuracy';
  return m.presetLabel || m.shortLabel;
}

export function getEngineToastLabel(id) {
  const m = BY_ID.get(resolveEngine(id));
  if (!m) return 'Best accuracy';
  return m.presetLabel || m.label || m.shortLabel;
}
