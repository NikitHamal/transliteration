// Client-side Web Speech API voice typing controller for Write mode.

export const UNSUPPORTED_VOICE_MSG = 'Voice typing requires a supported browser (Chrome, Edge, or Safari)';

export function getSpeechRecognition(win = globalThis) {
  if (!win) return null;
  return win.SpeechRecognition || win.webkitSpeechRecognition || null;
}

export function isVoiceSupported(win = globalThis) {
  return typeof getSpeechRecognition(win) === 'function';
}

export function voiceLangForTyping(typing) {
  return typing === 'en' ? 'en-US' : 'ne-NP';
}

export function voiceLabelForTyping(typing) {
  return typing === 'en' ? 'English' : 'नेपाली';
}

export function voiceErrorMessage(code) {
  switch (code) {
    case 'not-allowed':
    case 'service-not-allowed':
      return 'Microphone access denied — allow microphone permission in browser settings';
    case 'audio-capture':
      return 'No microphone found — connect a microphone and try again';
    case 'no-speech':
      return 'No speech detected — try speaking again';
    case 'network':
      return 'Voice typing network error — check your connection and try again';
    case 'language-not-supported':
      return 'Selected voice language is not supported by this browser';
    case 'unsupported':
      return UNSUPPORTED_VOICE_MSG;
    case 'aborted':
      return null;
    default:
      return 'Voice typing stopped unexpectedly — please try again';
  }
}

export function createVoiceController({
  win = globalThis,
  getLang = () => 'ne-NP',
  onStateChange = () => {},
  onInterim = () => {},
  onFinal = () => {},
  onError = () => {},
} = {}) {
  let rec = null;
  let active = false;
  let currentLang = '';
  let restartTimer = 0;

  const clearRestartTimer = () => {
    if (restartTimer) {
      clearTimeout(restartTimer);
      restartTimer = 0;
    }
  };

  const detach = (instance) => {
    if (!instance) return;
    instance.onresult = null;
    instance.onerror = null;
    instance.onend = null;
  };

  const stopInternal = ({ emitState = true } = {}) => {
    clearRestartTimer();
    const prev = rec;
    rec = null;
    const wasActive = active;
    active = false;
    currentLang = '';
    if (prev) {
      detach(prev);
      try { prev.stop(); } catch { /* ignore */ }
    }
    onInterim('');
    if (emitState && wasActive) onStateChange(false);
    return wasActive;
  };

  const beginSession = () => {
    const SR = getSpeechRecognition(win);
    if (typeof SR !== 'function') {
      onError('unsupported', voiceErrorMessage('unsupported'));
      return false;
    }
    clearRestartTimer();
    const instance = new SR();
    const lang = getLang();
    instance.continuous = true;
    instance.interimResults = true;
    instance.lang = lang;

    rec = instance;
    active = true;
    currentLang = lang;

    instance.onresult = (e) => {
      if (rec !== instance || !active) return;
      const results = e?.results;
      if (!results) return;
      const startIdx = typeof e.resultIndex === 'number' ? e.resultIndex : 0;
      const finals = [];
      const interims = [];
      for (let i = startIdx; i < results.length; i++) {
        const res = results[i];
        const transcript = res?.[0]?.transcript;
        if (!transcript) continue;
        if (res.isFinal) finals.push(transcript);
        else interims.push(transcript);
      }
      onInterim(interims.join(' ').replace(/\s+/g, ' ').trim());
      const finalText = finals.join(' ').replace(/\s+/g, ' ').trim();
      if (finalText) onFinal(finalText);
    };

    instance.onerror = (e) => {
      if (rec !== instance) return;
      const code = e?.error || 'unknown';
      const msg = voiceErrorMessage(code);
      stopInternal({ emitState: true });
      if (msg) onError(code, msg);
    };

    instance.onend = () => {
      if (rec !== instance) return;
      stopInternal({ emitState: true });
    };

    try {
      instance.start();
      onStateChange(true);
      return true;
    } catch {
      stopInternal({ emitState: false });
      onStateChange(false);
      onError('start-failed', voiceErrorMessage('start-failed'));
      return false;
    }
  };

  const start = () => {
    if (active) return true;
    return beginSession();
  };

  const stop = () => stopInternal({ emitState: true });

  const toggle = () => (active ? (stop(), false) : start());

  const restartIfListening = () => {
    if (!active) return false;
    const nextLang = getLang();
    if (nextLang === currentLang) return true;
    clearRestartTimer();
    const prev = rec;
    rec = null;
    onInterim('');
    if (prev) {
      let restarted = false;
      const finishRestart = () => {
        if (restarted || !active) return;
        restarted = true;
        clearRestartTimer();
        detach(prev);
        beginSession();
      };
      prev.onresult = null;
      prev.onerror = null;
      prev.onend = finishRestart;
      try {
        if (typeof prev.abort === 'function') prev.abort();
        else prev.stop();
      } catch {
        finishRestart();
        return active;
      }
      restartTimer = setTimeout(finishRestart, 250);
      return true;
    }
    return beginSession();
  };

  return {
    isSupported: () => isVoiceSupported(win),
    isListening: () => active,
    getLang: () => currentLang || getLang(),
    start,
    stop,
    toggle,
    restartIfListening,
  };
}
