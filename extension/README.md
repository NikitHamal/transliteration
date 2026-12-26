# Nepali Roman Keyboard, browser extension

Type Romanized Nepali in any text field and get Devanagari as you type. The v6 Pro model and its sentence-context scorer run inside the extension, so nothing leaves your machine. Works in Chrome, Edge and Brave (Manifest V3).

## What it does

- A small candidate bar follows the caret. Space, Enter or punctuation commits the highlighted word, `1`-`5` picks another candidate, `←`/`→` and `↑`/`↓` move through candidates, `Backspace` right after a commit reverts the word back to Roman, `Esc` keeps what you typed, and `.` becomes `।`.
- `Alt+Shift+K` turns the keyboard on or off from the browser shortcut (rebind it in your browser's extension shortcuts, e.g. `chrome://extensions/shortcuts`).
- Right click a selection and choose *Convert selection to Devanagari* to convert whole sentences with the grammar rules applied.
- The popup has the language (Nepali or Hinglish), a per-site switch and a switch for the candidate bar.
- Password, email, URL and number fields, and code editors (Monaco, CodeMirror, Ace), are left alone.

Text goes in through `execCommand('insertText')`, so the page sees ordinary input events and undo keeps working. Rich editors that keep their own model (WhatsApp Web, ProseMirror, Slate) take that path as well. Draft.js (X, Facebook) gets a synthetic paste, which it always applies cleanly. Canvas editors such as Google Docs, Sheets, Slides, and Drawings are not supported directly — on Google Workspace editors, the popup shows a notice with an auto-saved multi-line scratchpad, a Copy button and Clear button, and a link to the Web Writer.

## Install

Download `tlm-keyboard-extension.zip` from the releases page and unzip it, then open `chrome://extensions`, turn on Developer mode, press *Load unpacked* and choose the unzipped folder. Open the popup: it should say *Ready*. If it shows an error, press *Restart engine*.

After you update the extension, reload the tabs that were already open. Old tabs keep the previous content script.

## Build

```sh
npm i --prefix /tmp/ort onnxruntime-web@1.20.1
ORT_DIR=/tmp/ort node scripts/build_extension.mjs   # writes dist/tlm-keyboard-extension.zip
```

The build copies the engine and the model files into `extension/` and vendors the ONNX Runtime WebAssembly files, because Manifest V3 does not allow remote code.

## How it is put together

`content.js` runs in every frame and handles keys and the candidate bar. It asks `background.js` (the service worker), which forwards the request to `offscreen.js`. That page hosts ONNX Runtime Web (WebAssembly, one thread, no cross-origin isolation needed) and the engine. Candidates are cached per word, and the model is warmed up at startup.
