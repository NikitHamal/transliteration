// Zero-dependency client-side ZIP + OOXML (.docx) converter and HTML helpers.
import {
  unicodeToPreeti,
  matchLegacyFont,
  isLegacyFont,
  getLegacyFont,
} from './preeti.js';

export { matchLegacyFont, isLegacyFont };

export const MAX_DOCX_BYTES = 25 * 1024 * 1024; // 25 MB safety limit
export const DOCX_MIME = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';

const W_NS = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const XML_NS = 'http://www.w3.org/XML/1998/namespace';
const PREETI_FONT_RE = /^preeti(?:\b|[\s_-]|bold|italic|regular|normal)/i;
const DEVA_RE = /[\u0900-\u097F]/;
const LATIN_RE = /[A-Za-z]/;
const TARGET_XML_RE = /^word\/(document|header\d*|footer\d*|footnotes|endnotes)\.xml$/i;

const enc = new TextEncoder();
const dec = new TextDecoder('utf-8');

/* ---------- CRC-32 (IEEE 802.3) ---------- */

const CRC_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i++) {
  let c = i;
  for (let k = 0; k < 8; k++) c = (c & 1) ? (0xEDB88320 ^ (c >>> 1)) : (c >>> 1);
  CRC_TABLE[i] = c >>> 0;
}

export function crc32(bytes) {
  let c = 0xFFFFFFFF;
  for (let i = 0; i < bytes.length; i++) c = CRC_TABLE[(c ^ bytes[i]) & 0xFF] ^ (c >>> 8);
  return (c ^ 0xFFFFFFFF) >>> 0;
}

/* ---------- raw deflate / inflate via Web Streams ---------- */

async function streamTransform(bytes, stream) {
  const writer = stream.writable.getWriter();
  const writeP = writer.write(bytes).then(() => writer.close());
  const reader = stream.readable.getReader();
  const chunks = [];
  let total = 0;
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    chunks.push(value);
    total += value.byteLength;
  }
  await writeP;
  const out = new Uint8Array(total);
  let off = 0;
  for (const ch of chunks) { out.set(ch, off); off += ch.byteLength; }
  return out;
}

async function inflateRaw(bytes) {
  if (typeof DecompressionStream === 'undefined') {
    throw new Error('This browser does not support DecompressionStream for .docx files.');
  }
  return streamTransform(bytes, new DecompressionStream('deflate-raw'));
}

async function deflateRaw(bytes) {
  if (typeof CompressionStream === 'undefined') return null;
  return streamTransform(bytes, new CompressionStream('deflate-raw'));
}

/* ---------- ZIP reader & writer ---------- */

function hasOle2Magic(u8) {
  return u8.length >= 8
    && u8[0] === 0xD0 && u8[1] === 0xCF && u8[2] === 0x11 && u8[3] === 0xE0
    && u8[4] === 0xA1 && u8[5] === 0xB1 && u8[6] === 0x1A && u8[7] === 0xE1;
}

export function unzipEntries(buffer) {
  const u8 = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  if (u8.byteLength === 0) throw new Error('The uploaded file is empty.');
  if (hasOle2Magic(u8)) {
    throw new Error('Legacy binary .doc files (or encrypted Word documents) are not supported. Please save as an unencrypted .docx file.');
  }
  if (u8.byteLength < 22) throw new Error('Invalid or truncated .docx archive.');

  const dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);

  // Locate End of Central Directory (EOCD) signature 0x06054b50 from end
  const minPos = Math.max(0, u8.byteLength - 65557);
  let eocd = -1;
  for (let i = u8.byteLength - 22; i >= minPos; i--) {
    if (dv.getUint32(i, true) === 0x06054B50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error('Invalid .docx file: ZIP archive header not found.');

  const entryCount = dv.getUint16(eocd + 10, true);
  const cdSize = dv.getUint32(eocd + 12, true);
  const cdOffset = dv.getUint32(eocd + 16, true);
  if (cdOffset === 0xFFFFFFFF || cdSize === 0xFFFFFFFF || entryCount === 0xFFFF) {
    throw new Error('ZIP64 archives are not supported.');
  }
  if (cdOffset + cdSize > u8.byteLength) throw new Error('Malformed .docx archive: central directory out of bounds.');

  const entries = [];
  let p = cdOffset;
  for (let i = 0; i < entryCount; i++) {
    if (p + 46 > u8.byteLength || dv.getUint32(p, true) !== 0x02014B50) {
      throw new Error('Malformed .docx archive: corrupt central directory entry.');
    }
    const verMade = dv.getUint16(p + 4, true);
    const verNeed = dv.getUint16(p + 6, true);
    const flags = dv.getUint16(p + 8, true);
    const method = dv.getUint16(p + 10, true);
    const modTime = dv.getUint16(p + 12, true);
    const modDate = dv.getUint16(p + 14, true);
    const crc = dv.getUint32(p + 16, true);
    const compSize = dv.getUint32(p + 20, true);
    const uncompSize = dv.getUint32(p + 24, true);
    const nameLen = dv.getUint16(p + 28, true);
    const extraLen = dv.getUint16(p + 30, true);
    const commentLen = dv.getUint16(p + 32, true);
    const intAttr = dv.getUint16(p + 36, true);
    const extAttr = dv.getUint32(p + 38, true);
    const localOff = dv.getUint32(p + 42, true);

    if (flags & 0x0001) {
      throw new Error('Encrypted or password-protected .docx files are not supported.');
    }

    const nameBytes = u8.subarray(p + 46, p + 46 + nameLen);
    const name = dec.decode(nameBytes);
    p += 46 + nameLen + extraLen + commentLen;

    if (localOff + 30 > u8.byteLength || dv.getUint32(localOff, true) !== 0x04034B50) {
      throw new Error(`Malformed .docx archive: missing local header for ${name}.`);
    }
    const lNameLen = dv.getUint16(localOff + 26, true);
    const lExtraLen = dv.getUint16(localOff + 28, true);
    const dataStart = localOff + 30 + lNameLen + lExtraLen;
    if (dataStart + compSize > u8.byteLength) {
      throw new Error(`Malformed .docx archive: truncated data for ${name}.`);
    }

    entries.push({
      name,
      verMade,
      verNeed,
      flags: flags & ~0x0008, // clear streaming data-descriptor bit on repack
      method,
      modTime,
      modDate,
      crc,
      compSize,
      uncompSize,
      intAttr,
      extAttr,
      compressed: u8.subarray(dataStart, dataStart + compSize),
      uncompressed: null,
      modified: false,
    });
  }
  return entries;
}

export async function readEntryBytes(entry) {
  if (entry.uncompressed) return entry.uncompressed;
  if (entry.method === 0) {
    entry.uncompressed = entry.compressed;
    return entry.uncompressed;
  }
  if (entry.method === 8) {
    entry.uncompressed = await inflateRaw(entry.compressed);
    return entry.uncompressed;
  }
  throw new Error(`Unsupported ZIP compression method (${entry.method}) for ${entry.name}.`);
}

export async function zipEntries(entries) {
  const prepared = [];
  let localTotal = 0;
  let cdTotal = 0;

  for (const e of entries) {
    const nameBytes = enc.encode(e.name);
    let compBytes = e.compressed;
    let method = e.method;
    let crc = e.crc;
    let uncompSize = e.uncompSize;
    let flags = e.flags | 0x0800; // UTF-8 filename flag

    if (e.modified) {
      const raw = e.uncompressed || new Uint8Array(0);
      uncompSize = raw.byteLength;
      crc = crc32(raw);
      const deflated = raw.byteLength > 0 ? await deflateRaw(raw) : null;
      if (deflated && deflated.byteLength < raw.byteLength) {
        compBytes = deflated;
        method = 8;
      } else {
        compBytes = raw;
        method = 0;
      }
    }

    const offset = localTotal;
    localTotal += 30 + nameBytes.byteLength + compBytes.byteLength;
    cdTotal += 46 + nameBytes.byteLength;
    prepared.push({ e, nameBytes, compBytes, method, crc, uncompSize, flags, offset });
  }

  const out = new Uint8Array(localTotal + cdTotal + 22);
  const dv = new DataView(out.buffer);
  let p = 0;

  // Write Local File Headers + payloads
  for (const it of prepared) {
    dv.setUint32(p, 0x04034B50, true);
    dv.setUint16(p + 4, it.method === 8 ? 20 : 10, true);
    dv.setUint16(p + 6, it.flags, true);
    dv.setUint16(p + 8, it.method, true);
    dv.setUint16(p + 10, it.e.modTime || 0, true);
    dv.setUint16(p + 12, it.e.modDate || 0x5421, true);
    dv.setUint32(p + 14, it.crc, true);
    dv.setUint32(p + 18, it.compBytes.byteLength, true);
    dv.setUint32(p + 22, it.uncompSize, true);
    dv.setUint16(p + 26, it.nameBytes.byteLength, true);
    dv.setUint16(p + 28, 0, true);
    p += 30;
    out.set(it.nameBytes, p); p += it.nameBytes.byteLength;
    out.set(it.compBytes, p); p += it.compBytes.byteLength;
  }

  // Write Central Directory
  const cdStart = p;
  for (const it of prepared) {
    dv.setUint32(p, 0x02014B50, true);
    dv.setUint16(p + 4, it.e.verMade || 20, true);
    dv.setUint16(p + 6, it.method === 8 ? 20 : 10, true);
    dv.setUint16(p + 8, it.flags, true);
    dv.setUint16(p + 10, it.method, true);
    dv.setUint16(p + 12, it.e.modTime || 0, true);
    dv.setUint16(p + 14, it.e.modDate || 0x5421, true);
    dv.setUint32(p + 16, it.crc, true);
    dv.setUint32(p + 20, it.compBytes.byteLength, true);
    dv.setUint32(p + 24, it.uncompSize, true);
    dv.setUint16(p + 28, it.nameBytes.byteLength, true);
    dv.setUint16(p + 30, 0, true);
    dv.setUint16(p + 32, 0, true);
    dv.setUint16(p + 34, 0, true);
    dv.setUint16(p + 36, it.e.intAttr || 0, true);
    dv.setUint32(p + 38, it.e.extAttr || 0, true);
    dv.setUint32(p + 42, it.offset, true);
    p += 46;
    out.set(it.nameBytes, p); p += it.nameBytes.byteLength;
  }

  // Write End of Central Directory
  dv.setUint32(p, 0x06054B50, true);
  dv.setUint16(p + 4, 0, true);
  dv.setUint16(p + 6, 0, true);
  dv.setUint16(p + 8, prepared.length, true);
  dv.setUint16(p + 10, prepared.length, true);
  dv.setUint32(p + 12, cdTotal, true);
  dv.setUint32(p + 16, cdStart, true);
  dv.setUint16(p + 20, 0, true);

  return out;
}

/* ---------- OOXML helpers ---------- */

export function isPreetiFont(name) {
  return typeof name === 'string' && PREETI_FONT_RE.test(name.trim());
}

const COMMON_NON_LEGACY_FONT_RE = /^(?:calibri(?:\s+light)?|cambria(?:\s+math)?|arial(?:\s+(?:narrow|black|unicode\s+ms))?|times\s+new\s+roman|segoe\s+ui|georgia|verdana|tahoma|trebuchet\s+ms|courier\s+new|consolas|garamond|helvetica(?:\s+neue)?|aptos(?:\s+(?:display|narrow|mono|serif))?|symbol|wingdings\d?|webdings|noto\s+sans(?:\s+devanagari)?|noto\s+serif(?:\s+devanagari)?|mangal|kokila|utsaah|aparajita|kalimati|nirmala\s+ui|devanagari\s+mt|kohinoor\s+devanagari|mukta|poppins|inter|roboto|open\s+sans|lato|figtree|jetbrains\s+mono)$/i;

export function isCommonNonLegacyFont(name) {
  return typeof name === 'string' && COMMON_NON_LEGACY_FONT_RE.test(name.trim());
}

export function formatFontSummary(fontSummary) {
  if (!fontSummary) return '';
  const convertedNames = Object.keys(fontSummary.converted || {});
  if (convertedNames.length) {
    return convertedNames.join(', ');
  }
  const skipped = fontSummary.skipped || [];
  if (skipped.length) {
    return `Skipped: ${skipped.join(', ')}`;
  }
  return '';
}

function directChild(el, localName) {
  if (!el) return null;
  for (let c = el.firstElementChild; c; c = c.nextElementSibling) {
    if (c.localName === localName) return c;
  }
  return null;
}

function getWAttr(el, localName) {
  if (!el) return null;
  return el.getAttributeNS(W_NS, localName)
    ?? el.getAttribute('w:' + localName)
    ?? el.getAttribute(localName);
}

function fontFromRPr(rPr) {
  const rf = directChild(rPr, 'rFonts');
  if (!rf) return null;
  return getWAttr(rf, 'ascii')
    || getWAttr(rf, 'hAnsi')
    || getWAttr(rf, 'cs')
    || getWAttr(rf, 'eastAsia')
    || null;
}

function parseStylesXml(xmlDoc) {
  const styles = new Map();
  let defaultParaStyle = null;
  let docDefaultFont = null;

  if (!xmlDoc) return { styles, defaultParaStyle, docDefaultFont };

  const docDefaults = xmlDoc.getElementsByTagNameNS(W_NS, 'docDefaults')[0];
  if (docDefaults) {
    const rPrDef = directChild(docDefaults, 'rPrDefault');
    const rPr = directChild(rPrDef, 'rPr');
    docDefaultFont = fontFromRPr(rPr);
  }

  const styleEls = xmlDoc.getElementsByTagNameNS(W_NS, 'style');
  for (let i = 0; i < styleEls.length; i++) {
    const st = styleEls[i];
    const id = getWAttr(st, 'styleId');
    if (!id) continue;
    const type = getWAttr(st, 'type');
    const isDef = getWAttr(st, 'default');
    if (type === 'paragraph' && (isDef === '1' || isDef === 'true')) {
      defaultParaStyle = id;
    }
    const basedOnEl = directChild(st, 'basedOn');
    const basedOn = getWAttr(basedOnEl, 'val');
    const rPr = directChild(st, 'rPr');
    const font = fontFromRPr(rPr);
    styles.set(id, { basedOn, font });
  }

  return { styles, defaultParaStyle, docDefaultFont };
}

function resolveStyleFont(styleId, styleInfo) {
  const seen = new Set();
  let cur = styleId;
  while (cur && !seen.has(cur)) {
    seen.add(cur);
    const st = styleInfo.styles.get(cur);
    if (!st) break;
    if (st.font) return st.font;
    cur = st.basedOn;
  }
  return null;
}

function resolveRunFont(runEl, paraEl, styleInfo) {
  const rPr = directChild(runEl, 'rPr');
  if (rPr) {
    const direct = fontFromRPr(rPr);
    if (direct) return direct;
    const rStyle = getWAttr(directChild(rPr, 'rStyle'), 'val');
    if (rStyle) {
      const f = resolveStyleFont(rStyle, styleInfo);
      if (f) return f;
    }
  }
  if (paraEl) {
    const pPr = directChild(paraEl, 'pPr');
    if (pPr) {
      const pRPr = directChild(pPr, 'rPr');
      const pFont = fontFromRPr(pRPr);
      if (pFont) return pFont;
      const pStyle = getWAttr(directChild(pPr, 'pStyle'), 'val');
      if (pStyle) {
        const f = resolveStyleFont(pStyle, styleInfo);
        if (f) return f;
      }
    }
  }
  if (styleInfo.defaultParaStyle) {
    const f = resolveStyleFont(styleInfo.defaultParaStyle, styleInfo);
    if (f) return f;
  }
  return styleInfo.docDefaultFont;
}

function setRunFont(doc, runEl, fontName) {
  let rPr = directChild(runEl, 'rPr');
  if (!rPr) {
    rPr = doc.createElementNS(W_NS, 'w:rPr');
    runEl.insertBefore(rPr, runEl.firstChild);
  }
  let rf = directChild(rPr, 'rFonts');
  if (!rf) {
    rf = doc.createElementNS(W_NS, 'w:rFonts');
    rPr.insertBefore(rf, rPr.firstChild);
  }
  for (const attr of ['asciiTheme', 'hAnsiTheme', 'cstheme', 'eastAsiaTheme']) {
    rf.removeAttributeNS(W_NS, attr);
    rf.removeAttribute('w:' + attr);
  }
  rf.setAttributeNS(W_NS, 'w:ascii', fontName);
  rf.setAttributeNS(W_NS, 'w:hAnsi', fontName);
  rf.setAttributeNS(W_NS, 'w:cs', fontName);
  rf.setAttributeNS(W_NS, 'w:eastAsia', fontName);
}

function setTextPreservingSpace(tEl, value) {
  tEl.textContent = value;
  if (/^\s|\s$/.test(value)) {
    tEl.setAttributeNS(XML_NS, 'xml:space', 'preserve');
  }
}

function findParentParagraph(node) {
  let cur = node.parentNode;
  while (cur) {
    if (cur.nodeType === 1 && cur.localName === 'p') return cur;
    cur = cur.parentNode;
  }
  return null;
}

function splitMixedDevaSegments(text) {
  // Split into alternating Devanagari-bearing segments vs pure Latin/ASCII segments
  // so English words inside a mixed run keep their original font.
  const out = [];
  const re = /([\u0900-\u097F]+(?:[\s\u0900-\u097F0-9.,?!()।॥:;'"-]*[\u0900-\u097F])?)/g;
  let last = 0;
  let m;
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) out.push({ text: text.slice(last, m.index), deva: false });
    out.push({ text: m[0], deva: true });
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push({ text: text.slice(last), deva: false });
  return out;
}

function extractParagraphText(xmlDoc) {
  const paras = xmlDoc.getElementsByTagNameNS(W_NS, 'p');
  const lines = [];
  for (let i = 0; i < paras.length; i++) {
    const p = paras[i];
    const ts = p.getElementsByTagNameNS(W_NS, 't');
    let line = '';
    for (let j = 0; j < ts.length; j++) line += ts[j].textContent || '';
    if (line || lines.length) lines.push(line);
  }
  while (lines.length && !lines[lines.length - 1]) lines.pop();
  return lines.join('\n');
}

function parseXml(xmlText, DOMParserCtor, partName) {
  const parser = new DOMParserCtor();
  const doc = parser.parseFromString(xmlText, 'application/xml');
  const err = doc.getElementsByTagName('parsererror')[0];
  if (err) throw new Error(`Malformed XML in ${partName}.`);
  return doc;
}

/**
 * Convert a .docx ArrayBuffer/Uint8Array client-side.
 * @param {ArrayBuffer|Uint8Array} buffer
 * @param {'preeti2uni'|'uni2preeti'} direction
 * @param {{ DOMParser?: typeof DOMParser, XMLSerializer?: typeof XMLSerializer, unicodeFont?: string, legacyFont?: string }} [opts]
 */
export async function convertDocx(buffer, direction = 'preeti2uni', opts = {}) {
  const u8 = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  if (u8.byteLength > MAX_DOCX_BYTES) {
    throw new Error(`File exceeds the 25 MB browser limit (${(u8.byteLength / (1024 * 1024)).toFixed(1)} MB).`);
  }
  if (direction !== 'preeti2uni' && direction !== 'uni2preeti') {
    throw new Error('Select Legacy → अ or अ → Preeti to convert .docx files.');
  }

  const DOMParserCtor = opts.DOMParser || globalThis.DOMParser;
  const XMLSerializerCtor = opts.XMLSerializer || globalThis.XMLSerializer;
  if (!DOMParserCtor || !XMLSerializerCtor) {
    throw new Error('XML parser is unavailable in this environment.');
  }
  const unicodeFont = opts.unicodeFont || 'Noto Sans Devanagari';
  const overrideLegacy = opts.legacyFont && opts.legacyFont !== 'auto'
    ? getLegacyFont(opts.legacyFont)
    : null;

  const entries = unzipEntries(u8);
  const byName = new Map(entries.map((e) => [e.name, e]));
  if (!byName.has('word/document.xml')) {
    throw new Error('Invalid .docx file: word/document.xml was not found.');
  }

  // Parse styles.xml for inherited font resolution
  let styleInfo = { styles: new Map(), defaultParaStyle: null, docDefaultFont: null };
  const stylesEntry = byName.get('word/styles.xml');
  if (stylesEntry) {
    const stylesXml = dec.decode(await readEntryBytes(stylesEntry));
    const stylesDoc = parseXml(stylesXml, DOMParserCtor, 'word/styles.xml');
    styleInfo = parseStylesXml(stylesDoc);
  }

  const serializer = new XMLSerializerCtor();
  let convertedRuns = 0;
  let totalRuns = 0;
  let partsModified = 0;
  let sourceText = '';
  let outputText = '';
  const convertedFontCounts = {};
  const convertedFontIds = {};
  const skippedFontCounts = {};
  const skippedFontOrder = [];

  for (const entry of entries) {
    if (!TARGET_XML_RE.test(entry.name)) continue;

    const xmlText = dec.decode(await readEntryBytes(entry));
    const xmlDoc = parseXml(xmlText, DOMParserCtor, entry.name);
    const isMain = entry.name.toLowerCase() === 'word/document.xml';
    if (isMain) sourceText = extractParagraphText(xmlDoc);

    // Snapshot runs into an array since uni2preeti may split mixed runs
    const runs = Array.from(xmlDoc.getElementsByTagNameNS(W_NS, 'r'));
    let partChanged = false;

    for (const runEl of runs) {
      const tEls = Array.from(runEl.getElementsByTagNameNS(W_NS, 't'));
      if (!tEls.length) continue;
      totalRuns++;

      if (direction === 'preeti2uni') {
        const paraEl = findParentParagraph(runEl);
        const font = resolveRunFont(runEl, paraEl, styleInfo);
        const matched = matchLegacyFont(font);
        const converter = overrideLegacy || matched;
        if (!matched) {
          const combined = tEls.map((t) => t.textContent || '').join('');
          const hasNonWhitespace = /\S/.test(combined);
          if (!overrideLegacy) {
            const trimmedFont = typeof font === 'string' ? font.trim() : '';
            if (trimmedFont && hasNonWhitespace) {
              if (!skippedFontCounts[trimmedFont]) skippedFontOrder.push(trimmedFont);
              skippedFontCounts[trimmedFont] = (skippedFontCounts[trimmedFont] || 0) + 1;
            }
            continue;
          }
          if (!hasNonWhitespace || DEVA_RE.test(combined)) {
            continue;
          }
        }

        let runHasText = false;
        for (const tEl of tEls) {
          const orig = tEl.textContent || '';
          if (!orig) continue;
          runHasText = true;
          setTextPreservingSpace(tEl, converter.toUnicode(orig));
        }
        if (runHasText) {
          setRunFont(xmlDoc, runEl, unicodeFont);
          convertedRuns++;
          convertedFontCounts[converter.label] = (convertedFontCounts[converter.label] || 0) + 1;
          convertedFontIds[converter.id] = (convertedFontIds[converter.id] || 0) + 1;
          partChanged = true;
        }
      } else {
        // uni2preeti: convert only Devanagari runs; split if mixed with Latin letters
        const combined = tEls.map((t) => t.textContent || '').join('');
        if (!DEVA_RE.test(combined)) continue;

        if (!LATIN_RE.test(combined) || tEls.length > 1) {
          for (const tEl of tEls) {
            const orig = tEl.textContent || '';
            if (DEVA_RE.test(orig)) setTextPreservingSpace(tEl, unicodeToPreeti(orig));
          }
          setRunFont(xmlDoc, runEl, 'Preeti');
          convertedRuns++;
          partChanged = true;
        } else {
          // Single <w:t> containing both Latin and Devanagari: split into sibling <w:r> elements
          const segments = splitMixedDevaSegments(combined);
          const parent = runEl.parentNode;
          const rPr = directChild(runEl, 'rPr');
          for (const seg of segments) {
            const newRun = xmlDoc.createElementNS(W_NS, 'w:r');
            if (rPr) newRun.appendChild(rPr.cloneNode(true));
            const newT = xmlDoc.createElementNS(W_NS, 'w:t');
            if (seg.deva) {
              setTextPreservingSpace(newT, unicodeToPreeti(seg.text));
              setRunFont(xmlDoc, newRun, 'Preeti');
            } else {
              setTextPreservingSpace(newT, seg.text);
            }
            newRun.appendChild(newT);
            parent.insertBefore(newRun, runEl);
          }
          parent.removeChild(runEl);
          convertedRuns++;
          partChanged = true;
        }
      }
    }

    if (isMain) outputText = extractParagraphText(xmlDoc);

    if (partChanged) {
      const serialized = serializer.serializeToString(xmlDoc);
      entry.uncompressed = enc.encode(serialized);
      entry.modified = true;
      partsModified++;
    }
  }

  const zipBytes = await zipEntries(entries);
  const blob = typeof Blob !== 'undefined' ? new Blob([zipBytes], { type: DOCX_MIME }) : null;
  const unrecognizedSkipped = skippedFontOrder.filter((f) => !isCommonNonLegacyFont(f));

  return {
    blob,
    bytes: zipBytes,
    convertedRuns,
    totalRuns,
    untouchedRuns: Math.max(0, totalRuns - convertedRuns),
    partsModified,
    sourceText,
    outputText,
    fontSummary: {
      converted: convertedFontCounts,
      convertedById: convertedFontIds,
      skipped: skippedFontOrder,
      skippedCounts: skippedFontCounts,
      unrecognizedSkipped,
    },
  };
}

function escapeXml(text) {
  return String(text)
    .replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F]/g, '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&apos;');
}

/**
 * Build a minimal valid .docx archive from plain text.
 * @param {string} text
 * @param {{ font?: string }} [opts]
 * @returns {Promise<Uint8Array>}
 */
export async function buildDocxFromText(text, { font = 'Noto Sans Devanagari' } = {}) {
  const safeFont = escapeXml(font || 'Noto Sans Devanagari');
  const lines = String(text ?? '').replace(/\r\n?/g, '\n').split('\n');

  const paragraphs = lines.map((line) => {
    if (!line) return '    <w:p/>';
    const escaped = escapeXml(line);
    const spaceAttr = /^\s|\s$| {2}/.test(line) ? ' xml:space="preserve"' : '';
    return `    <w:p><w:r><w:rPr><w:rFonts w:ascii="${safeFont}" w:hAnsi="${safeFont}" w:cs="${safeFont}" w:eastAsia="${safeFont}"/></w:rPr><w:t${spaceAttr}>${escaped}</w:t></w:r></w:p>`;
  }).join('\n');

  const contentTypesXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>
`;

  const relsXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>
`;

  const docRelsXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>
`;

  const stylesXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="${W_NS}">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="${safeFont}" w:hAnsi="${safeFont}" w:cs="${safeFont}" w:eastAsia="${safeFont}"/>
        <w:sz w:val="24"/>
        <w:szCs w:val="24"/>
        <w:lang w:val="ne-NP" w:bidi="ne-NP"/>
      </w:rPr>
    </w:rPrDefault>
    <w:pPrDefault>
      <w:pPr>
        <w:spacing w:after="120" w:line="276" w:lineRule="auto"/>
      </w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
    <w:rPr>
      <w:rFonts w:ascii="${safeFont}" w:hAnsi="${safeFont}" w:cs="${safeFont}" w:eastAsia="${safeFont}"/>
    </w:rPr>
  </w:style>
</w:styles>
`;

  const documentXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="${W_NS}">
  <w:body>
${paragraphs}
    <w:sectPr/>
  </w:body>
</w:document>
`;

  const entry = (name, xml) => ({
    name,
    modified: true,
    uncompressed: enc.encode(xml),
    flags: 0,
  });

  return zipEntries([
    entry('[Content_Types].xml', contentTypesXml),
    entry('_rels/.rels', relsXml),
    entry('word/_rels/document.xml.rels', docRelsXml),
    entry('word/styles.xml', stylesXml),
    entry('word/document.xml', documentXml),
  ]);
}

/* ---------- HTML stripping & export helpers ---------- */

// Matches real HTML tags (e.g. <p>, </div>, <br/>, <a href="...">) without matching Preeti '?' ('<')
const HTML_TAG_RE = /<\/?[a-zA-Z][a-zA-Z0-9-]*(?:\s[^<>]*)?\/?>/g;
const HTML_BLOCK_RE = /<\/?(?:p|div|br|li|tr|h[1-6]|blockquote|section|article|header|footer|hr)\b[^<>]*\/?>/gi;

const HTML_ENTITIES = {
  '&amp;': '&',
  '&lt;': '<',
  '&gt;': '>',
  '&quot;': '"',
  '&#39;': "'",
  '&apos;': "'",
  '&nbsp;': ' ',
};

export function hasHtmlTags(text) {
  if (!text) return false;
  HTML_TAG_RE.lastIndex = 0;
  return HTML_TAG_RE.test(text);
}

export function stripHtmlTags(text) {
  if (!text) return '';
  return text
    .replace(/<(script|style)\b[^>]*>[\s\S]*?<\/\1>/gi, '')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(HTML_BLOCK_RE, (tag) => (/^<\s*\/|^<\s*br\b|^<\s*hr\b/i.test(tag) ? '\n' : ''))
    .replace(HTML_TAG_RE, '')
    .replace(/&(amp|lt|gt|quot|#39|apos|nbsp);/gi, (m) => HTML_ENTITIES[m.toLowerCase()] ?? m)
    .replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(Number(n)))
    .replace(/&#x([0-9a-f]+);/gi, (_, n) => String.fromCodePoint(parseInt(n, 16)))
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

export function convertPreservingHtml(text, convertFn) {
  if (!text || !hasHtmlTags(text)) return convertFn(text);
  let out = '';
  let last = 0;
  HTML_TAG_RE.lastIndex = 0;
  let m;
  while ((m = HTML_TAG_RE.exec(text)) !== null) {
    if (m.index > last) out += convertFn(text.slice(last, m.index));
    out += m[0];
    last = m.index + m[0].length;
  }
  if (last < text.length) out += convertFn(text.slice(last));
  return out;
}

function escapeHtml(text) {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

export function buildHtmlDocument(text, { dir = 'fwd', preserveHtml = false } = {}) {
  const isPreeti = dir === 'uni2preeti' || dir === 'rom2preeti';
  const fontFamily = isPreeti
    ? "'Preeti', monospace"
    : "'Noto Sans Devanagari', system-ui, -apple-system, sans-serif";
  const body = preserveHtml && hasHtmlTags(text)
    ? text
    : text.split(/\n{2,}/).map((para) => `<p>${escapeHtml(para).replace(/\n/g, '<br>')}</p>`).join('\n');

  return `<!doctype html>
<html lang="${dir === 'rev' ? 'en' : 'ne'}">
<head>
<meta charset="utf-8">
<title>Converted Document</title>
<style>body{font-family:${fontFamily};line-height:1.8;max-width:72ch;margin:2rem auto;padding:0 1rem;}</style>
</head>
<body>
${body}
</body>
</html>
`;
}
