// Shared model catalog: active quality presets and diagnostics benchmark metadata.
export const DEFAULT_ENGINE = 'standard';

export const MODEL_CATALOG = [
  {
    id: 'standard',
    name: 'Standard',
    shortLabel: 'Standard',
    presetLabel: 'Best accuracy',
    label: 'Standard · 6.5 MB',
    icon: 'spark',
    tier: 'Best accuracy',
    selectable: true,
    supportsContext: true,
    size: '6.50 MB',
    publicFull: '70.45% / 89.95%',
    frequent: '85.40%',
    entities: '54.90%',
    humanNe: '87.6%',
    longSent: '6.6% WER',
  },
  {
    id: 'lite',
    name: 'Lite',
    shortLabel: 'Lite',
    presetLabel: 'Fast & light',
    label: 'Lite · 3.2 MB',
    icon: 'zap',
    tier: 'Fast & light',
    selectable: true,
    supportsContext: true,
    size: '3.20 MB',
    publicFull: '68.50% / 87.85%',
    frequent: '84.10%',
    entities: '52.80%',
    humanNe: '87.6%',
    longSent: '6.6% WER',
  },
];

const BY_ID = new Map(MODEL_CATALOG.map((m) => [m.id, m]));
const LEGACY_ALIASES = {
  v11: 'standard',
  v11_tiny: 'lite',
};

export const QUALITY_PRESETS = MODEL_CATALOG.filter((m) => m.selectable);

export function getModel(id) {
  return BY_ID.get(LEGACY_ALIASES[id] || id) || null;
}

export function resolveEngine(id) {
  const mapped = LEGACY_ALIASES[id] || id;
  const m = BY_ID.get(mapped);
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
