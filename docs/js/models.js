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

// Opt-in Byakaran v0.1 neural Nepali grammar & spelling correction (downloaded on demand from Hugging Face).
export const BYAKARAN_MODEL = {
  id: 'byakaran-v0.1',
  name: 'Byakaran v0.1',
  version: 'v0.1',
  baseUrl: 'https://huggingface.co/NikitHamal/transliteration-lm/resolve/main/byakaran-v0.1/',
  modelFile: 'byakaran_v0.1_q4_b128_embq8.byk4',
  tokenizerFile: 'tokenizer.json',
  manifestFile: 'manifest.json',
  modelSha256: '1a1e99f51dd9dd9082eb9fe731a9ebdf2e1998e059a24885b192815cb502c39b',
  tokenizerSha256: 'c07180056992c20d81be7fcc8485a347dced4497bd808d83211e1389a5f94703',
  sizeBytes: 26812288,
  tokenizerSizeBytes: 2551655,
  size: '28.0 MB',
  defaultPreset: 'balanced',
};

export const BYAKARAN_PRESETS = [
  { id: 'balanced', label: 'Balanced', description: 'Best mix of recall and precision (default)' },
  { id: 'high_prec_90', label: 'High precision', description: 'Fewer edits, ~90% precision target' },
  { id: 'strict_95', label: 'Strict', description: 'Conservative edits, ~95% precision target' },
  { id: 'ultra_safe_97', label: 'Ultra safe', description: 'Very conservative edits, ~97% precision target' },
  { id: 'max_safe_98', label: 'Max safe', description: 'Strictest gate, ~98% precision target' },
];

const BYAKARAN_PRESET_IDS = new Set(BYAKARAN_PRESETS.map((p) => p.id));

export function resolveByakaranPreset(id) {
  return BYAKARAN_PRESET_IDS.has(id) ? id : BYAKARAN_MODEL.defaultPreset;
}
