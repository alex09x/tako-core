# Tako Web

Extract the release archive and serve its contents over HTTP. For a local demo, run
`python3 -m http.server 8000 --bind 127.0.0.1` in that directory and open
[example.html](http://127.0.0.1:8000/example.html). The example echoes keystrokes locally.

Keep `tako-web.js` and `tako-web.wasm` together. The ES module loads its sibling
by URL. You can override `wasmURL` in the options. Neither file needs npm or a CDN.

## Connect a PTY

This example assumes an authenticated bridge that carries raw PTY bytes in
binary WebSocket messages and accepts a JSON resize message. Adapt the callbacks
to your transport. Queue incoming bytes until the component is ready.

```js
import {createTerminal} from "./tako-web.js";

export async function attach(element, socket, history) {
  socket.binaryType = "arraybuffer";
  const pending = [];
  socket.onmessage = e => pending.push(new Uint8Array(e.data));
  const send = bytes => socket.send(bytes);
  const term = await createTerminal(element, {
    cols: 80, rows: 24, onInput: send, onReply: send,
    onResize: (cols, rows) => socket.send(JSON.stringify({cols, rows}))
  });
  for (const bytes of history) term.replay(bytes);
  for (const bytes of pending) term.feed(bytes);
  socket.onmessage = e => term.feed(new Uint8Array(e.data));
  socket.onclose = () => term.detach();
  term.focus();
  return term;
}
```

Pass a fresh instance the ordered history or a terminal replay snapshot, then
feed only new bytes. Both methods accept a Uint8Array, including partial UTF-8
and escape sequences. Replay discards device replies. Assign reply ownership
to one client only. Omit `onReply` when the bridge already answers queries.
Use `readOnly: true` for spectators to suppress all three callbacks. The server
must enforce access and writer ownership.

Call `resize(cols, rows)` with 2–512 columns and 1–256 rows. The host chooses
the size. Use `scrollBy(-5)` for older lines and positive values to return.
`paste(text)` uses the engine's paste filter and bracketed mode, up to 4 MiB
of UTF-8. `detach()` stops processing and leaves the last frame visible.
`dispose()` also removes it. The host owns the connection and closes it.

The renderer updates text rows on animation frames. It supports ANSI colors,
wide characters and common text styles. It does not display terminal images
or implement mouse reporting or the extended Kitty keyboard protocol.

## Build from the repository root

Install the pinned Rust toolchain and run `rustup target add wasm32-unknown-unknown`,
then `sh web/build.sh`. [Mitts](https://mittsbuild.com) builds the browser cdylib. The script stages
the files in `target/tako-web` and writes a versioned tarball under `target`.
For the browser test, install Python Playwright and Chromium, then run
`python3 web/test_browser.py`. Only the test runner uses Playwright.
