import test from 'node:test';
import assert from 'node:assert/strict';
import {
  crc32,
  unzipEntries,
  readEntryBytes,
  zipEntries,
  convertDocx,
  buildDocxFromText,
  isPreetiFont,
  isLegacyFont,
  matchLegacyFont,
  formatFontSummary,
  stripHtmlTags,
  convertPreservingHtml,
  buildHtmlDocument,
  MAX_DOCX_BYTES,
} from '../docs/js/docx.js';
import { preetiToUnicode } from '../docs/js/preeti.js';

const enc = new TextEncoder();
const dec = new TextDecoder('utf-8');

test('crc32 matches standard IEEE 802.3 check value', () => {
  assert.equal(crc32(enc.encode('123456789')), 0xCBF43926);
  assert.equal(crc32(new Uint8Array(0)), 0x00000000);
});

test('zipEntries + unzipEntries round-trip preserves text and binary entries losslessly', async () => {
  const xmlText = '<w:document><w:body><w:p><w:r><w:t>Hello नेपाल</w:t></w:r></w:p></w:body></w:document>';
  const pngBytes = new Uint8Array([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4, 255, 0, 42]);

  const packed = await zipEntries([
    { name: 'word/document.xml', modified: true, uncompressed: enc.encode(xmlText), flags: 0 },
    { name: 'word/media/image1.png', modified: true, uncompressed: pngBytes, flags: 0 },
  ]);

  const entries = unzipEntries(packed);
  assert.equal(entries.length, 2);
  assert.equal(entries[0].name, 'word/document.xml');
  assert.equal(entries[1].name, 'word/media/image1.png');

  const decodedXml = dec.decode(await readEntryBytes(entries[0]));
  const decodedPng = await readEntryBytes(entries[1]);
  assert.equal(decodedXml, xmlText);
  assert.deepEqual(decodedPng, pngBytes);

  // Modify only the XML entry, repack, and confirm untouched PNG bytes stay byte-identical
  entries[0].uncompressed = enc.encode(xmlText.replace('Hello', 'Namaste'));
  entries[0].modified = true;
  const repacked = await zipEntries(entries);
  const entries2 = unzipEntries(repacked);
  assert.equal(dec.decode(await readEntryBytes(entries2[0])), xmlText.replace('Hello', 'Namaste'));
  assert.deepEqual(await readEntryBytes(entries2[1]), pngBytes);
});

test('unzipEntries rejects empty, truncated, OLE2 .doc, and encrypted ZIP files', async () => {
  assert.throws(() => unzipEntries(new Uint8Array(0)), /empty/i);
  assert.throws(() => unzipEntries(new Uint8Array([1, 2, 3, 4])), /truncated|invalid/i);

  // Legacy OLE2 .doc magic
  const ole2 = new Uint8Array([0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
  assert.throws(() => unzipEntries(ole2), /Legacy binary \.doc|encrypted/i);

  // Encrypted ZIP (bit 0 set in CD general purpose flag)
  const validZip = await zipEntries([
    { name: 'word/document.xml', modified: true, uncompressed: enc.encode('<w:document/>'), flags: 0 },
  ]);
  const dv = new DataView(validZip.buffer, validZip.byteOffset, validZip.byteLength);
  // Locate CD header 0x02014b50 and set bit 0 on flags (offset +8)
  for (let i = 0; i < validZip.length - 46; i++) {
    if (dv.getUint32(i, true) === 0x02014B50) {
      dv.setUint16(i + 8, dv.getUint16(i + 8, true) | 0x0001, true);
      break;
    }
  }
  assert.throws(() => unzipEntries(validZip), /Encrypted|password-protected/i);
});

test('convertDocx rejects oversized files (>25 MB)', async () => {
  const fakeBig = new Uint8Array(MAX_DOCX_BYTES + 1);
  await assert.rejects(() => convertDocx(fakeBig, 'preeti2uni'), /25 MB/);
});

test('isPreetiFont matches Preeti variants and rejects non-Preeti fonts', () => {
  assert.equal(isPreetiFont('Preeti'), true);
  assert.equal(isPreetiFont('PREETI'), true);
  assert.equal(isPreetiFont('Preeti Bold'), true);
  assert.equal(isPreetiFont('Preeti-Regular'), true);
  assert.equal(isPreetiFont('PreetiNormal'), true);
  assert.equal(isPreetiFont('Calibri'), false);
  assert.equal(isPreetiFont('Times New Roman'), false);
  assert.equal(isPreetiFont('Noto Sans Devanagari'), false);
  assert.equal(isPreetiFont(null), false);
});

test('stripHtmlTags removes HTML tags while preserving Preeti question mark (<)', () => {
  assert.equal(stripHtmlTags('<p>g]kfn</p><p>gd:t]</p>'), 'g]kfn\ngd:t]');
  assert.equal(stripHtmlTags('<div>Hello &amp; <b>world</b></div>'), 'Hello & world');
  assert.equal(stripHtmlTags('<script>alert(1)</script><p>ok</p>'), 'ok');
  // Preeti '?' is '<' — must NOT be stripped as an HTML tag
  assert.equal(stripHtmlTags('s] %<'), 's] %<');
  assert.equal(preetiToUnicode(stripHtmlTags('<p>s] %<</p>')), 'के छ?');
});

test('convertPreservingHtml converts text nodes while keeping HTML markup intact', () => {
  const html = '<p class="lead">g]kfn</p><br/><p>s] %<</p>';
  const converted = convertPreservingHtml(html, preetiToUnicode);
  assert.equal(converted, '<p class="lead">नेपाल</p><br/><p>के छ?</p>');
  // Plain text with Preeti '<' still converts normally
  assert.equal(convertPreservingHtml('s] %<', preetiToUnicode), 'के छ?');
});

test('buildHtmlDocument produces valid UTF-8 HTML5 output', () => {
  const doc1 = buildHtmlDocument('नेपाल\nनमस्ते', { dir: 'preeti2uni', preserveHtml: false });
  assert.match(doc1, /<!doctype html>/i);
  assert.match(doc1, /<meta charset="utf-8">/i);
  assert.match(doc1, /<p>नेपाल<br>नमस्ते<\/p>/);
  assert.match(doc1, /font-family:'Noto Sans Devanagari'/);

  const doc2 = buildHtmlDocument('<p>नेपाल</p>', { dir: 'preeti2uni', preserveHtml: true });
  assert.match(doc2, /<p>नेपाल<\/p>/);

  const docUni2Preeti = buildHtmlDocument('g]kfn', { dir: 'uni2preeti', preserveHtml: false });
  assert.match(docUni2Preeti, /font-family:'Preeti', monospace;/);

  const docRom2Preeti = buildHtmlDocument('g]kfn', { dir: 'rom2preeti', preserveHtml: false });
  assert.match(docRom2Preeti, /font-family:'Preeti', monospace;/);
});

test('buildDocxFromText applies custom Preeti font to styles and runs', async () => {
  const bytes = await buildDocxFromText('g]kfn', { font: 'Preeti' });
  const entries = unzipEntries(bytes);
  const byName = new Map(entries.map((e) => [e.name, e]));
  const stylesXml = dec.decode(await readEntryBytes(byName.get('word/styles.xml')));
  const docXml = dec.decode(await readEntryBytes(byName.get('word/document.xml')));
  assert.match(stylesXml, /w:ascii="Preeti"/);
  assert.match(docXml, /w:ascii="Preeti"/);
  assert.match(docXml, /<w:t>g\]kfn<\/w:t>/);
});

test('buildDocxFromText outputs a valid ZIP archive with OOXML parts and Devanagari paragraphs', async () => {
  const text = 'नमस्ते नेपाल!\r\n\r\n  दोस्रो हरफ  \nतेस्रो हरफ';
  const bytes = await buildDocxFromText(text);
  assert.ok(bytes instanceof Uint8Array);
  assert.ok(bytes.byteLength > 0);
  // ZIP local file header magic PK\x03\x04
  assert.equal(bytes[0], 0x50);
  assert.equal(bytes[1], 0x4B);
  assert.equal(bytes[2], 0x03);
  assert.equal(bytes[3], 0x04);

  const entries = unzipEntries(bytes);
  const byName = new Map(entries.map((e) => [e.name, e]));
  assert.ok(byName.has('[Content_Types].xml'));
  assert.ok(byName.has('_rels/.rels'));
  assert.ok(byName.has('word/_rels/document.xml.rels'));
  assert.ok(byName.has('word/styles.xml'));
  assert.ok(byName.has('word/document.xml'));

  const stylesXml = dec.decode(await readEntryBytes(byName.get('word/styles.xml')));
  assert.match(stylesXml, /Noto Sans Devanagari/);
  assert.match(stylesXml, /ne-NP/);

  const docXml = dec.decode(await readEntryBytes(byName.get('word/document.xml')));
  assert.match(docXml, /<w:t>नमस्ते नेपाल!<\/w:t>/);
  assert.match(docXml, /<w:p\/>/);
  assert.match(docXml, /<w:t xml:space="preserve">  दोस्रो हरफ  <\/w:t>/);
  assert.match(docXml, /<w:t>तेस्रो हरफ<\/w:t>/);
});

test('buildDocxFromText escapes XML special characters and strips invalid control chars', async () => {
  const text = 'A & B <tag> "quote" \'apos\'\u0000ok';
  const bytes = await buildDocxFromText(text);
  const entries = unzipEntries(bytes);
  const docEntry = entries.find((e) => e.name === 'word/document.xml');
  const docXml = dec.decode(await readEntryBytes(docEntry));
  assert.match(docXml, /A &amp; B &lt;tag&gt; &quot;quote&quot; &apos;apos&apos;ok/);
  assert.doesNotMatch(docXml, /\u0000/);
});

test('buildDocxFromText falls back to uncompressed ZIP storage when CompressionStream is absent', async () => {
  const orig = globalThis.CompressionStream;
  globalThis.CompressionStream = undefined;
  try {
    const bytes = await buildDocxFromText('नेपाल');
    const entries = unzipEntries(bytes);
    assert.ok(entries.length >= 4);
    for (const entry of entries) {
      assert.equal(entry.method, 0);
    }
    const docEntry = entries.find((e) => e.name === 'word/document.xml');
    const docXml = dec.decode(await readEntryBytes(docEntry));
    assert.match(docXml, /नेपाल/);
  } finally {
    globalThis.CompressionStream = orig;
  }
});

/* ---------- Minimal zero-dependency XML DOM shim for Node convertDocx tests ---------- */

const W_NS = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const XML_NS = 'http://www.w3.org/XML/1998/namespace';

function decodeXmlEntities(s) {
  return s
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&amp;/g, '&');
}

function encodeXmlEntities(s) {
  return String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

class MiniText {
  constructor(text) {
    this.nodeType = 3;
    this.textContent = text;
    this.parentNode = null;
  }
  cloneNode() { return new MiniText(this.textContent); }
}

class MiniElement {
  constructor(tagName, ns = null) {
    this.nodeType = 1;
    this.tagName = tagName;
    const colon = tagName.indexOf(':');
    this.prefix = colon >= 0 ? tagName.slice(0, colon) : null;
    this.localName = colon >= 0 ? tagName.slice(colon + 1) : tagName;
    this.namespaceURI = ns || (this.prefix === 'w' ? W_NS : null);
    this.attrs = new Map();
    this.childNodes = [];
    this.parentNode = null;
  }
  get firstChild() { return this.childNodes[0] || null; }
  get firstElementChild() { return this.childNodes.find((c) => c.nodeType === 1) || null; }
  get nextElementSibling() {
    if (!this.parentNode) return null;
    const sibs = this.parentNode.childNodes;
    const idx = sibs.indexOf(this);
    for (let i = idx + 1; i < sibs.length; i++) {
      if (sibs[i].nodeType === 1) return sibs[i];
    }
    return null;
  }
  get textContent() {
    return this.childNodes.map((c) => c.textContent || '').join('');
  }
  set textContent(val) {
    this.childNodes = [];
    if (val !== '' && val != null) this.appendChild(new MiniText(String(val)));
  }
  appendChild(node) {
    node.parentNode = this;
    this.childNodes.push(node);
    return node;
  }
  insertBefore(node, ref) {
    node.parentNode = this;
    if (!ref) {
      this.childNodes.push(node);
      return node;
    }
    const idx = this.childNodes.indexOf(ref);
    if (idx < 0) this.childNodes.push(node);
    else this.childNodes.splice(idx, 0, node);
    return node;
  }
  removeChild(node) {
    const idx = this.childNodes.indexOf(node);
    if (idx >= 0) {
      this.childNodes.splice(idx, 1);
      node.parentNode = null;
    }
    return node;
  }
  getAttribute(name) {
    return this.attrs.has(name) ? this.attrs.get(name) : null;
  }
  getAttributeNS(ns, local) {
    const prefix = ns === W_NS ? 'w:' : ns === XML_NS ? 'xml:' : '';
    if (prefix && this.attrs.has(prefix + local)) return this.attrs.get(prefix + local);
    return this.attrs.has(local) ? this.attrs.get(local) : null;
  }
  setAttribute(name, val) {
    this.attrs.set(name, String(val));
  }
  setAttributeNS(_ns, qname, val) {
    this.attrs.set(qname, String(val));
  }
  removeAttribute(name) {
    this.attrs.delete(name);
  }
  removeAttributeNS(ns, local) {
    const prefix = ns === W_NS ? 'w:' : ns === XML_NS ? 'xml:' : '';
    if (prefix) this.attrs.delete(prefix + local);
    this.attrs.delete(local);
  }
  getElementsByTagName(name) {
    const out = [];
    const walk = (el) => {
      for (const c of el.childNodes) {
        if (c.nodeType === 1) {
          if (c.tagName === name || name === '*') out.push(c);
          walk(c);
        }
      }
    };
    walk(this);
    return out;
  }
  getElementsByTagNameNS(ns, local) {
    const out = [];
    const walk = (el) => {
      for (const c of el.childNodes) {
        if (c.nodeType === 1) {
          if (c.localName === local && (!ns || c.namespaceURI === ns)) out.push(c);
          walk(c);
        }
      }
    };
    walk(this);
    return out;
  }
  cloneNode(deep = false) {
    const copy = new MiniElement(this.tagName, this.namespaceURI);
    for (const [k, v] of this.attrs.entries()) copy.attrs.set(k, v);
    if (deep) {
      for (const c of this.childNodes) copy.appendChild(c.cloneNode(true));
    }
    return copy;
  }
}

class MiniDocument extends MiniElement {
  constructor() { super('#document', null); this.nodeType = 9; }
  createElementNS(ns, qname) { return new MiniElement(qname, ns); }
}

class MiniDOMParser {
  parseFromString(xml) {
    const doc = new MiniDocument();
    const stack = [doc];
    const tokenRe = /<\?[\s\S]*?\?>|<!--[\s\S]*?-->|<\/([A-Za-z0-9_:-]+)\s*>|<([A-Za-z0-9_:-]+)((?:\s+[^<>]*?)?)\s*(\/?)>|([^<]+)/g;
    let m;
    while ((m = tokenRe.exec(xml)) !== null) {
      if (m[1]) {
        stack.pop();
      } else if (m[2]) {
        const el = new MiniElement(m[2]);
        const attrStr = m[3] || '';
        const attrRe = /([A-Za-z0-9_:-]+)\s*=\s*"([^"]*)"/g;
        let am;
        while ((am = attrRe.exec(attrStr)) !== null) {
          el.setAttribute(am[1], decodeXmlEntities(am[2]));
        }
        stack[stack.length - 1].appendChild(el);
        if (!m[4]) stack.push(el);
      } else if (m[5] !== undefined) {
        stack[stack.length - 1].appendChild(new MiniText(decodeXmlEntities(m[5])));
      }
    }
    return doc;
  }
}

class MiniXMLSerializer {
  serializeToString(node) {
    if (node.nodeType === 3) return encodeXmlEntities(node.textContent);
    if (node.nodeType === 9) {
      return '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        + node.childNodes.map((c) => this.serializeToString(c)).join('');
    }
    let attrs = '';
    for (const [k, v] of node.attrs.entries()) {
      attrs += ` ${k}="${encodeXmlEntities(v)}"`;
    }
    if (!node.childNodes.length) return `<${node.tagName}${attrs}/>`;
    const inner = node.childNodes.map((c) => this.serializeToString(c)).join('');
    return `<${node.tagName}${attrs}>${inner}</${node.tagName}>`;
  }
}

async function makeDocxFixture(bodyXml, stylesXml = null) {
  const docXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="${W_NS}"><w:body>${bodyXml}</w:body></w:document>`;
  const entries = [
    { name: 'word/document.xml', modified: true, uncompressed: enc.encode(docXml), flags: 0 },
  ];
  if (stylesXml) {
    entries.push({ name: 'word/styles.xml', modified: true, uncompressed: enc.encode(stylesXml), flags: 0 });
  }
  return zipEntries(entries);
}

test('convertDocx converts Preeti, Kantipur, PCS Nepali, Fontasy Himali, and Sagarmatha fixtures', async () => {
  const fixtures = [
    { font: 'Preeti', label: 'Preeti', input: 'g]kfn', expected: 'नेपाल' },
    { font: 'Kantipur', label: 'Kantipur', input: '¬ ¤/ k|m', expected: 'ॐ घर फ्र' },
    { font: 'PCS Nepali', label: 'PCS Nepali', input: '¢f/f ¶d', expected: 'द्वारा क्रम' },
    { font: 'Fontasy Himali', label: 'Fontasy Himali', input: 'Åf/f Ò', expected: 'द्वारा क्त' },
    { font: 'Sagarmatha', label: 'Sagarmatha', input: 'Åf/f ¬', expected: 'द्वारा ॐ' },
  ];

  for (const fx of fixtures) {
    const docxBytes = await buildDocxFromText(fx.input, { font: fx.font });
    const res = await convertDocx(docxBytes, 'preeti2uni', {
      DOMParser: MiniDOMParser,
      XMLSerializer: MiniXMLSerializer,
    });
    assert.equal(res.convertedRuns, 1, `convertedRuns for ${fx.font}`);
    assert.equal(res.outputText, fx.expected, `outputText for ${fx.font}`);
    assert.deepEqual(res.fontSummary.converted, { [fx.label]: 1 });
    assert.deepEqual(res.fontSummary.skipped, []);

    const outEntries = unzipEntries(res.bytes);
    const outDocXml = dec.decode(await readEntryBytes(outEntries.find((e) => e.name === 'word/document.xml')));
    assert.match(outDocXml, /Noto Sans Devanagari/, `font rewritten to Noto Sans Devanagari for ${fx.font}`);
    assert.ok(outDocXml.includes(fx.expected), `serialized XML contains ${fx.expected}`);
  }
});

test('convertDocx handles mixed-font .docx (Kantipur style + Preeti run + Calibri English)', async () => {
  const stylesXml = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="${W_NS}">
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:rPr><w:rFonts w:ascii="Kantipur" w:hAnsi="Kantipur"/></w:rPr>
  </w:style>
</w:styles>`;
  const bodyXml = `
    <w:p>
      <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
      <w:r><w:t>¬ ¤/</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:rPr><w:rFonts w:ascii="Preeti"/></w:rPr><w:t>g]kfn</w:t></w:r>
      <w:r><w:rPr><w:rFonts w:ascii="Calibri"/></w:rPr><w:t> Section 12</w:t></w:r>
    </w:p>`;
  const bytes = await makeDocxFixture(bodyXml, stylesXml);
  const res = await convertDocx(bytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
  });

  assert.equal(res.convertedRuns, 2);
  assert.equal(res.totalRuns, 3);
  assert.equal(res.untouchedRuns, 1);
  assert.equal(res.outputText, 'ॐ घर\nनेपाल Section 12');
  assert.deepEqual(res.fontSummary.converted, { Kantipur: 1, Preeti: 1 });
  assert.deepEqual(res.fontSummary.skipped, ['Calibri']);
  assert.deepEqual(res.fontSummary.unrecognizedSkipped, []);
  assert.equal(formatFontSummary(res.fontSummary), 'Kantipur, Preeti');
});

test('convertDocx reports zero converted blocks and skipped font names for unsupported fonts', async () => {
  const bodyXml = `
    <w:p><w:r><w:rPr><w:rFonts w:ascii="Ananda"/></w:rPr><w:t>g]kfn</w:t></w:r></w:p>
    <w:p><w:r><w:rPr><w:rFonts w:ascii="Surya"/></w:rPr><w:t>gd:t]</w:t></w:r></w:p>`;
  const bytes = await makeDocxFixture(bodyXml);
  const res = await convertDocx(bytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
  });

  assert.equal(res.convertedRuns, 0);
  assert.equal(res.totalRuns, 2);
  assert.equal(res.untouchedRuns, 2);
  assert.deepEqual(res.fontSummary.converted, {});
  assert.deepEqual(res.fontSummary.skipped, ['Ananda', 'Surya']);
  assert.deepEqual(res.fontSummary.unrecognizedSkipped, ['Ananda', 'Surya']);
  assert.equal(formatFontSummary(res.fontSummary), 'Skipped: Ananda, Surya');
});

test('isLegacyFont and matchLegacyFont re-exports match all supported legacy fonts', () => {
  assert.equal(isLegacyFont('Kantipur Bold'), true);
  assert.equal(isLegacyFont('PCS Nepali'), true);
  assert.equal(matchLegacyFont('Fontasy Himali')?.id, 'fontasy_himali');
  assert.equal(matchLegacyFont('Sagarmatha')?.id, 'sagarmatha');
  assert.equal(isLegacyFont('Ananda'), false);
});

test('convertDocx manual legacyFont override converts unregistered fonts (Ananda, Ganess)', async () => {
  const bodyXml = `
    <w:p><w:r><w:rPr><w:rFonts w:ascii="Ananda"/></w:rPr><w:t>g]kfn</w:t></w:r></w:p>
    <w:p><w:r><w:rPr><w:rFonts w:ascii="Ganess"/></w:rPr><w:t>gd:t]</w:t></w:r></w:p>`;
  const bytes = await makeDocxFixture(bodyXml);

  const res = await convertDocx(bytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
    legacyFont: 'preeti',
  });

  assert.equal(res.convertedRuns, 2);
  assert.equal(res.totalRuns, 2);
  assert.equal(res.untouchedRuns, 0);
  assert.equal(res.outputText, 'नेपाल\nनमस्ते');
  assert.deepEqual(res.fontSummary.converted, { Preeti: 2 });
  assert.deepEqual(res.fontSummary.convertedById, { preeti: 2 });
  assert.deepEqual(res.fontSummary.skipped, []);
  assert.deepEqual(res.fontSummary.unrecognizedSkipped, []);

  const outEntries = unzipEntries(res.bytes);
  const outDocXml = dec.decode(await readEntryBytes(outEntries.find((e) => e.name === 'word/document.xml')));
  assert.match(outDocXml, /Noto Sans Devanagari/);
  assert.doesNotMatch(outDocXml, /Ananda|Ganess/);
  assert.ok(outDocXml.includes('नेपाल'));
  assert.ok(outDocXml.includes('नमस्ते'));

  // Non-Preeti override (Kantipur) applies the selected layout converter
  const kantipurBody = `<w:p><w:r><w:rPr><w:rFonts w:ascii="Ganess"/></w:rPr><w:t>¬ ¤/</w:t></w:r></w:p>`;
  const kantipurBytes = await makeDocxFixture(kantipurBody);
  const kantipurRes = await convertDocx(kantipurBytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
    legacyFont: 'kantipur',
  });
  assert.equal(kantipurRes.convertedRuns, 1);
  assert.equal(kantipurRes.outputText, 'ॐ घर');
  assert.deepEqual(kantipurRes.fontSummary.converted, { Kantipur: 1 });
  assert.deepEqual(kantipurRes.fontSummary.convertedById, { kantipur: 1 });
});

test('convertDocx manual legacyFont override converts fallback font (Calibri) while Auto mode skips it', async () => {
  const bodyXml = `
    <w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri"/></w:rPr><w:t>g]kfn</w:t></w:r></w:p>`;
  const bytes = await makeDocxFixture(bodyXml);

  const autoRes = await convertDocx(bytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
    legacyFont: 'auto',
  });
  assert.equal(autoRes.convertedRuns, 0);
  assert.equal(autoRes.outputText, 'g]kfn');
  assert.deepEqual(autoRes.fontSummary.skipped, ['Calibri']);

  const overrideRes = await convertDocx(bytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
    legacyFont: 'preeti',
  });
  assert.equal(overrideRes.convertedRuns, 1);
  assert.equal(overrideRes.untouchedRuns, 0);
  assert.equal(overrideRes.outputText, 'नेपाल');
  assert.deepEqual(overrideRes.fontSummary.converted, { Preeti: 1 });
  assert.deepEqual(overrideRes.fontSummary.skipped, []);

  const outEntries = unzipEntries(overrideRes.bytes);
  const outDocXml = dec.decode(await readEntryBytes(outEntries.find((e) => e.name === 'word/document.xml')));
  assert.match(outDocXml, /Noto Sans Devanagari/);
  assert.doesNotMatch(outDocXml, /Calibri/);
});

test('convertDocx manual legacyFont override converts runs with missing font metadata', async () => {
  const bodyXml = `<w:p><w:r><w:t>g]kfn</w:t></w:r></w:p>`;
  const bytes = await makeDocxFixture(bodyXml);

  const autoRes = await convertDocx(bytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
  });
  assert.equal(autoRes.convertedRuns, 0);
  assert.equal(autoRes.outputText, 'g]kfn');

  const overrideRes = await convertDocx(bytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
    legacyFont: 'preeti',
  });
  assert.equal(overrideRes.convertedRuns, 1);
  assert.equal(overrideRes.untouchedRuns, 0);
  assert.equal(overrideRes.outputText, 'नेपाल');
  assert.deepEqual(overrideRes.fontSummary.converted, { Preeti: 1 });

  const outEntries = unzipEntries(overrideRes.bytes);
  const outDocXml = dec.decode(await readEntryBytes(outEntries.find((e) => e.name === 'word/document.xml')));
  assert.match(outDocXml, /Noto Sans Devanagari/);
  assert.ok(outDocXml.includes('नेपाल'));
});

test('convertDocx manual legacyFont override preserves existing Unicode Devanagari and whitespace-only runs', async () => {
  const bodyXml = `
    <w:p>
      <w:r><w:rPr><w:rFonts w:ascii="Mangal"/></w:rPr><w:t>नेपाल </w:t></w:r>
      <w:r><w:rPr><w:rFonts w:ascii="Ganess"/></w:rPr><w:t>   </w:t></w:r>
      <w:r><w:rPr><w:rFonts w:ascii="Ganess"/></w:rPr><w:t>gd:t]</w:t></w:r>
    </w:p>`;
  const bytes = await makeDocxFixture(bodyXml);

  const res = await convertDocx(bytes, 'preeti2uni', {
    DOMParser: MiniDOMParser,
    XMLSerializer: MiniXMLSerializer,
    legacyFont: 'preeti',
  });

  assert.equal(res.totalRuns, 3);
  assert.equal(res.convertedRuns, 1);
  assert.equal(res.untouchedRuns, 2);
  assert.equal(res.outputText, 'नेपाल    नमस्ते');
  assert.deepEqual(res.fontSummary.converted, { Preeti: 1 });
  assert.deepEqual(res.fontSummary.skipped, []);

  const outEntries = unzipEntries(res.bytes);
  const outDocXml = dec.decode(await readEntryBytes(outEntries.find((e) => e.name === 'word/document.xml')));
  assert.match(outDocXml, /w:ascii="Mangal"/);
  assert.match(outDocXml, /Noto Sans Devanagari/);
  assert.ok(outDocXml.includes('नेपाल '));
  assert.ok(outDocXml.includes('नमस्ते'));
});
