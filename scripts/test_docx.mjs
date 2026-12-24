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

  const doc2 = buildHtmlDocument('<p>नेपाल</p>', { dir: 'preeti2uni', preserveHtml: true });
  assert.match(doc2, /<p>नेपाल<\/p>/);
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
