import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  UNSUPPORTED_VOICE_MSG,
  getSpeechRecognition,
  isVoiceSupported,
  voiceLangForTyping,
  voiceLabelForTyping,
  voiceErrorMessage,
  createVoiceController,
} from '../docs/js/voice.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function makeMockSpeechRecognition() {
  const instances = [];
  class MockSR {
    constructor() {
      this.continuous = false;
      this.interimResults = false;
      this.lang = '';
      this.started = false;
      this.stopped = false;
      this.aborted = false;
      this.onresult = null;
      this.onerror = null;
      this.onend = null;
      instances.push(this);
    }
    start() { this.started = true; }
    stop() { this.stopped = true; this.onend?.(); }
    abort() { this.aborted = true; this.onend?.(); }
  }
  return { MockSR, instances };
}

test('feature detection, language mapping, and error messages', () => {
  assert.equal(isVoiceSupported({}), false);
  assert.equal(getSpeechRecognition({}), null);

  const { MockSR } = makeMockSpeechRecognition();
  assert.equal(isVoiceSupported({ SpeechRecognition: MockSR }), true);
  assert.equal(isVoiceSupported({ webkitSpeechRecognition: MockSR }), true);
  assert.equal(getSpeechRecognition({ webkitSpeechRecognition: MockSR }), MockSR);

  assert.equal(voiceLangForTyping('ne'), 'ne-NP');
  assert.equal(voiceLangForTyping('en'), 'en-US');
  assert.equal(voiceLabelForTyping('ne'), 'नेपाली');
  assert.equal(voiceLabelForTyping('en'), 'English');

  assert.match(voiceErrorMessage('not-allowed'), /permission/i);
  assert.match(voiceErrorMessage('service-not-allowed'), /permission/i);
  assert.match(voiceErrorMessage('audio-capture'), /microphone/i);
  assert.match(voiceErrorMessage('no-speech'), /speech/i);
  assert.match(voiceErrorMessage('network'), /network|connection/i);
  assert.equal(voiceErrorMessage('aborted'), null);
  assert.equal(voiceErrorMessage('unsupported'), UNSUPPORTED_VOICE_MSG);
});

test('createVoiceController streams interim and final results and cleans up on stop', () => {
  const { MockSR, instances } = makeMockSpeechRecognition();
  const states = [];
  const interims = [];
  const finals = [];
  const errors = [];

  let typing = 'ne';
  const ctrl = createVoiceController({
    win: { webkitSpeechRecognition: MockSR },
    getLang: () => voiceLangForTyping(typing),
    onStateChange: (s) => states.push(s),
    onInterim: (t) => interims.push(t),
    onFinal: (t) => finals.push(t),
    onError: (code, msg) => errors.push({ code, msg }),
  });

  assert.equal(ctrl.isSupported(), true);
  assert.equal(ctrl.isListening(), false);

  assert.equal(ctrl.toggle(), true);
  assert.equal(ctrl.isListening(), true);
  assert.deepEqual(states, [true]);
  assert.equal(instances.length, 1);

  const rec = instances[0];
  assert.equal(rec.continuous, true);
  assert.equal(rec.interimResults, true);
  assert.equal(rec.lang, 'ne-NP');
  assert.equal(rec.started, true);

  // Interim hypothesis
  rec.onresult({
    resultIndex: 0,
    results: [Object.assign([{ transcript: 'म भोलि' }], { isFinal: false })],
  });
  assert.deepEqual(interims, ['म भोलि']);
  assert.deepEqual(finals, []);

  // Finalized phrase + new interim
  rec.onresult({
    resultIndex: 0,
    results: [
      Object.assign([{ transcript: 'म भोलि विद्यालय जान्छु' }], { isFinal: true }),
      Object.assign([{ transcript: 'र साथीहरू' }], { isFinal: false }),
    ],
  });
  assert.deepEqual(finals, ['म भोलि विद्यालय जान्छु']);
  assert.equal(interims.at(-1), 'र साथीहरू');

  // Toggle off stops cleanly
  assert.equal(ctrl.toggle(), false);
  assert.equal(ctrl.isListening(), false);
  assert.equal(rec.stopped, true);
  assert.equal(interims.at(-1), '');
  assert.deepEqual(states, [true, false]);
  assert.deepEqual(errors, []);
});

test('createVoiceController restarts with updated language when typing mode changes', () => {
  const { MockSR, instances } = makeMockSpeechRecognition();
  let typing = 'ne';
  const ctrl = createVoiceController({
    win: { SpeechRecognition: MockSR },
    getLang: () => voiceLangForTyping(typing),
  });

  ctrl.start();
  assert.equal(instances.length, 1);
  assert.equal(instances[0].lang, 'ne-NP');

  typing = 'en';
  assert.equal(ctrl.restartIfListening(), true);
  assert.equal(instances[0].aborted, true);
  assert.equal(instances.length, 2);
  assert.equal(instances[1].lang, 'en-US');
  assert.equal(instances[1].started, true);
  assert.equal(ctrl.isListening(), true);

  ctrl.stop();
  assert.equal(ctrl.isListening(), false);
});

test('createVoiceController handles permission denial and unsupported browsers cleanly', () => {
  const unsupportedErrors = [];
  const unsupportedCtrl = createVoiceController({
    win: {},
    onError: (code, msg) => unsupportedErrors.push({ code, msg }),
  });
  assert.equal(unsupportedCtrl.isSupported(), false);
  assert.equal(unsupportedCtrl.start(), false);
  assert.equal(unsupportedCtrl.isListening(), false);
  assert.equal(unsupportedErrors.length, 1);
  assert.equal(unsupportedErrors[0].code, 'unsupported');

  const { MockSR, instances } = makeMockSpeechRecognition();
  const states = [];
  const errors = [];
  const ctrl = createVoiceController({
    win: { SpeechRecognition: MockSR },
    onStateChange: (s) => states.push(s),
    onError: (code, msg) => errors.push({ code, msg }),
  });

  ctrl.start();
  instances[0].onerror({ error: 'not-allowed' });
  assert.equal(ctrl.isListening(), false);
  assert.deepEqual(states, [true, false]);
  assert.equal(errors.length, 1);
  assert.equal(errors[0].code, 'not-allowed');
  assert.match(errors[0].msg, /permission/i);
});

test('web entry points wire #ime-mic, #voice-bar, Ctrl+K command, styles, and sw.js', () => {
  const html = fs.readFileSync(path.join(ROOT, 'docs/index.html'), 'utf8');
  assert.match(html, /id="i-mic"/);
  assert.match(html, /id="ime-mic"/);
  assert.match(html, /id="voice-bar"/);
  assert.match(html, /id="voice-stop"/);
  assert.ok(html.indexOf('id="ime-mic"') < html.indexOf('id="ime-vkb"'));
  assert.ok(html.indexOf('id="voice-bar"') < html.indexOf('class="foot"'));

  const writeJs = fs.readFileSync(path.join(ROOT, 'docs/js/write.js'), 'utf8');
  assert.match(writeJs, /from '\.\/voice\.js'/);
  assert.match(writeJs, /C\('voice', 'Voice typing', 'mic'/);
  assert.match(writeJs, /flushPendingForVkb\(\)/);

  const sw = fs.readFileSync(path.join(ROOT, 'docs/sw.js'), 'utf8');
  assert.match(sw, /'js\/voice\.js'/);

  const css = fs.readFileSync(path.join(ROOT, 'docs/style.css'), 'utf8');
  assert.match(css, /\.voice-bar\s*\{/);
  assert.match(css, /#ime-mic\[aria-pressed="true"\]/);
});
