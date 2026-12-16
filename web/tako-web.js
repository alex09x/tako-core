// tako-core — Tako Web
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", {ignoreBOM: true});

function dimensions(cols, rows) {
  if (!Number.isInteger(cols) || cols < 2 || cols > 512 ||
      !Number.isInteger(rows) || rows < 1 || rows > 256)
    throw new RangeError("Expected 2–512 columns and 1–256 rows");
}

function keyBytes(e, app) {
  if (e.isComposing || e.keyCode === 229 || e.metaKey || e.getModifierState("AltGraph")) return;
  const key = e.key;
  if (e.ctrlKey && e.shiftKey && /^[cv]$/i.test(key)) return;
  const mod = 1 + Number(e.shiftKey) + 2 * e.altKey + 4 * e.ctrlKey;
  const cursor = {ArrowUp:"A", ArrowDown:"B", ArrowRight:"C", ArrowLeft:"D", Home:"H", End:"F"};
  const fn = {F1:"P", F2:"Q", F3:"R", F4:"S"};
  const tilde = {Insert:2, Delete:3, PageUp:5, PageDown:6, F5:15, F6:17, F7:18,
                 F8:19, F9:20, F10:21, F11:23, F12:24};
  if (Object.hasOwn(cursor, key) || Object.hasOwn(fn, key))
    return "\x1b" + (mod > 1 ? "[1;" + mod : app || fn[key] ? "O" : "[") + (cursor[key] || fn[key]);
  if (Object.hasOwn(tilde, key))
    return "\x1b[" + tilde[key] + (mod > 1 ? ";" + mod : "") + "~";
  const prefix = e.altKey ? "\x1b" : "";
  const special = {Enter:"\r", Tab:e.shiftKey ? "\x1b[Z" : "\t", Escape:"\x1b", Backspace:"\x7f"};
  if (Object.hasOwn(special, key)) return prefix + special[key];
  if (e.ctrlKey && /^[a-z@\[\\\]^_ ]$/i.test(key))
    return prefix + String.fromCharCode(key.toUpperCase().charCodeAt(0) & 31);
  if (e.altKey && [...key].length === 1) return prefix + key;
  // Printable keys arrive via input, including mobile and dead-key commits.
}

function paint(bytes, lines, cols, caret, input) {
  if (!bytes.length) return;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  let i = 0;
  function word() { i += 2; return view.getUint16(i - 2, true); }
  function color() { return "rgb(" + bytes[i++] + "," + bytes[i++] + "," + bytes[i++] + ")"; }
  const y = word(), x = word();
  caret.hidden = y >= lines.length;
  for (const el of [caret, input]) {
    el.style.top = (caret.hidden ? 0 : y * 1.3) + "em";
    el.style.left = Math.min(x, cols - 1) + "ch";
  }
  while (i < bytes.length) {
    const row = lines[word()], fragment = document.createDocumentFragment();
    let lastStyle, run, text = "", width = 0;
    function finish() {
      if (!run) return;
      run.style.width = width + "ch";
      run.textContent = text;
      fragment.append(run);
    }
    for (let col = 0; col < cols;) {
      const size = bytes[i++], attr = word();
      let fg = color(), bg = color();
      if (attr & 32) [fg, bg] = [bg, fg];
      const length = view.getUint32(i, true);
      i += 4;
      const style = fg + bg + attr;
      if (style !== lastStyle || size === 2) {
        finish();
        run = document.createElement("span");
        run.style.cssText = "display:inline-block;vertical-align:top;overflow:hidden;unicode-bidi:isolate";
        run.style.color = attr & 2 ? fg.replace("rgb(", "rgba(").replace(")", ",.6)") : fg;
        run.style.backgroundColor = bg;
        if (attr & 1) run.style.fontWeight = "bold";
        if (attr & 4) run.style.fontStyle = "italic";
        run.style.textDecoration = [attr & 8 && "underline", attr & 128 && "line-through",
          attr & 256 && "overline"].filter(Boolean).join(" ");
        lastStyle = size === 2 ? null : style;
        text = "";
        width = 0;
      }
      text += attr & 64 ? " ".repeat(size) : decoder.decode(bytes.subarray(i, i + length));
      i += length;
      col += size;
      width += size;
    }
    finish();
    row.replaceChildren(fragment);
  }
}

export async function createTerminal(element, options = {}) {
  let {cols = 80, rows = 24, readOnly = false, onInput, onReply, onResize,
       wasmURL = new URL("./tako-web.wasm", import.meta.url)} = options;
  dimensions(cols, rows);
  const response = await fetch(wasmURL);
  if (!response.ok) throw new Error("Tako Web WASM HTTP " + response.status);
  let wasm = (await WebAssembly.instantiate(await response.arrayBuffer())).instance.exports;
  const root = document.createElement("div");
  root.dir = "ltr";
  root.style.cssText = "position:relative;overflow:hidden;background:#0f131b;color:#e2e8f0;" +
    "font:14px/1.3 monospace;font-variant-ligatures:none;white-space:pre;cursor:text";
  const caret = document.createElement("div"), input = document.createElement("textarea");
  caret.style.cssText = "position:absolute;width:1ch;height:1.3em;background:currentColor;opacity:.45;pointer-events:none";
  input.style.cssText = "position:absolute;width:1ch;height:1.3em;padding:0;border:0;opacity:0;font:inherit";
  input.setAttribute("aria-label", "Terminal input");
  input.autocapitalize = "off";
  input.autocomplete = "off";
  input.spellcheck = false;
  input.readOnly = readOnly;
  root.append(caret, input);
  element.append(root);
  const {signal, abort} = (() => {
    const controller = new AbortController();
    return {signal: controller.signal, abort: () => controller.abort()};
  })();
  let lines = [], frame = 0, composing = false;
  function draw() {
    frame = 0;
    const ptr = wasm.render();
    paint(new Uint8Array(wasm.memory.buffer, ptr, wasm.result_len()), lines, cols, caret, input);
  }
  function schedule() { if (!frame) frame = requestAnimationFrame(draw); }
  function layout() {
    wasm.resize(cols, rows);
    root.style.width = cols + "ch";
    root.style.height = rows * 1.3 + "em";
    for (const line of lines) line.remove();
    lines = Array.from({length:rows}, () => {
      const line = document.createElement("div");
      line.style.height = "1.3em";
      root.append(line);
      return line;
    });
    schedule();
  }
  layout();
  function transfer(bytes, paste) {
    const ptr = wasm.reserve(bytes.length);
    new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
    const result = wasm.consume(paste);
    return new Uint8Array(wasm.memory.buffer, result, wasm.result_len()).slice();
  }
  function feed(bytes, replay = false) {
    if (signal.aborted) return;
    if (!(bytes instanceof Uint8Array)) throw new TypeError("Expected Uint8Array");
    schedule();
    for (let i = 0; i < bytes.length && !signal.aborted; i += 1024) {
      const reply = transfer(bytes.subarray(i, i + 1024), false);
      if (reply.length && !readOnly && !replay) onReply?.(reply);
    }
  }
  function send(text) {
    if (text && !readOnly && !signal.aborted) onInput?.(encoder.encode(text));
  }
  function paste(text) {
    if (!text || readOnly || signal.aborted) return;
    const bytes = encoder.encode(text);
    if (bytes.length > 4194304) throw new RangeError("Paste exceeds 4 MiB");
    const data = transfer(bytes, true);
    if (data.length) onInput?.(data);
  }
  function scrollBy(n) {
    if (signal.aborted || !Number.isFinite(n)) return;
    wasm.scroll(Math.max(-100000, Math.min(100000, Math.trunc(n))));
    schedule();
  }
  function focus() { if (!signal.aborted) input.focus({preventScroll:true}); }
  root.addEventListener("click", () => { if (window.getSelection()?.isCollapsed) focus(); }, {signal});
  root.addEventListener("wheel", e => {
    if (e.ctrlKey || !e.deltaY) return;
    e.preventDefault();
    scrollBy(Math.sign(e.deltaY) * Math.ceil(Math.abs(e.deltaY) /
      (e.deltaMode === 0 ? 18 : 1)));
  }, {signal, passive:false});
  input.addEventListener("keydown", e => {
    if (composing || readOnly) return;
    const sequence = keyBytes(e, wasm.application_cursor());
    if (sequence) { e.preventDefault(); send(sequence); }
  }, {signal});
  input.addEventListener("paste", e => {
    e.preventDefault();
    paste(e.clipboardData?.getData("text/plain"));
  }, {signal});
  input.addEventListener("compositionstart", () => { composing = true; }, {signal});
  input.addEventListener("compositionend", e => {
    composing = false;
    input.value = "";
    send(e.data);
  }, {signal});
  input.addEventListener("input", e => {
    if (composing || e.isComposing) return;
    const text = input.value;
    input.value = "";
    if (e.inputType !== "insertFromComposition") send(text);
  }, {signal});
  function detach() {
    if (signal.aborted) return;
    abort();
    cancelAnimationFrame(frame);
    draw();
    input.remove();
    caret.remove();
    wasm = onInput = onReply = onResize = null;
  }
  return {
    feed: bytes => feed(bytes), replay: bytes => feed(bytes, true),
    resize(c, r) {
      if (signal.aborted || (cols === c && rows === r)) return;
      dimensions(c, r);
      cols = c;
      rows = r;
      layout();
      if (!readOnly) onResize?.(c, r);
    },
    scrollBy, paste, focus, detach,
    dispose() { detach(); root.remove(); lines = []; }
  };
}
