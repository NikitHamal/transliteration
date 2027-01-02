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
    publicFull: '73.41% / 90.59%',
    frequent: '86.95%',
    entities: '59.65%',
    humanNe: '87.6%',
    longSent: '17.5% / 1.76%',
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

// Opt-in Byakaran v0.1 neural Nepali grammar & spelling correction (downloaded on demand from Hugging Face).
export const BYAKARAN_MODEL = {
  id: 'byakaran-v0.1',
  name: 'Byakaran v0.1',
  version: 'v0.1',
  baseUrl: 'https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/byakaran-v0.1/',
  modelFile: 'byakaran_v0.1_q4_b128_embq8.byk4',
  tokenizerFile: 'tokenizer.json',
  manifestFile: 'manifest.json',
  modelSha256: '491c73e0c003b132d031dd778210bef9ced7ddbca03c30638ecd825eeef6ab3c',
  tokenizerSha256: 'c07180056992c20d81be7fcc8485a347dced4497bd808d83211e1389a5f94703',
  sizeBytes: 44315456,
  tokenizerSizeBytes: 2551655,
  size: '44.7 MB',
  defaultPreset: 'balanced',
};

export const BYAKARAN_PRESETS = [
  { id: 'balanced', label: 'Balanced', description: 'Best mix of recall and precision (default)' },
  { id: 'high_prec_95', label: 'High Precision', description: 'Conservative edits, ~95% precision target' },
  { id: 'ultra_safe_97', label: 'Ultra Safe', description: 'Very conservative edits, ~97% precision target' },
  { id: 'max_recall', label: 'Max Recall', description: 'Catches more subtle errors, higher recall' },
];

const BYAKARAN_PRESET_IDS = new Set(BYAKARAN_PRESETS.map((p) => p.id));
const BYAKARAN_LEGACY_PRESETS = {
  high_prec_90: 'high_prec_95',
  strict_95: 'high_prec_95',
  max_safe_98: 'ultra_safe_97',
};

export function resolveByakaranPreset(id) {
  const mapped = BYAKARAN_LEGACY_PRESETS[id] || id;
  return BYAKARAN_PRESET_IDS.has(mapped) ? mapped : BYAKARAN_MODEL.defaultPreset;
}
