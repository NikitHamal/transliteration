// Shared model catalog: active quality presets and diagnostics benchmark metadata.
export const DEFAULT_ENGINE = 'v8_compact';

export const MODEL_CATALOG = [
  {
    id: 'v8_compact',
    name: 'TransliterationLM v8 Compact (5×3)',
    shortLabel: 'v8 Compact',
    presetLabel: 'Best accuracy',
    label: 'v8 Compact · 6.6 MB',
    icon: 'spark',
    tier: 'Best accuracy',
    selectable: true,
    legacy: false,
    supportsContext: true,
    size: '6.60 MB',
    publicFull: '70.45% / 89.95%',
    frequent: '85.40%',
    entities: '54.90%',
    humanNe: '—',
    longSent: '7.11% CER',
  },
  {
    id: 'v7_ultra_tiny',
    name: 'TransliterationLM v7 Ultra Tiny (5×2)',
    shortLabel: 'v7 Tiny',
    presetLabel: 'Fast & light',
    label: 'v7 Tiny · 3.3 MB',
    icon: 'zap',
    tier: 'Fast & light',
    selectable: true,
    legacy: false,
    supportsContext: true,
    size: '3.30 MB',
    publicFull: '68.50% / 87.85%',
    frequent: '84.10%',
    entities: '52.80%',
    humanNe: '—',
    longSent: '7.56% CER',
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
