# tako-core — Tako Web
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT

"""Exercise the packaged ES module and WASM together in a real browser."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread

from playwright.sync_api import sync_playwright


def check(page):
    page.wait_for_selector("textarea")
    page.keyboard.type("abc")
    page.keyboard.press("Enter")
    page.wait_for_function("document.querySelector('main').textContent.includes('abc')")
    page.evaluate(r"""async () => {
      const {createTerminal} = await import("./tako-web.js");
      const bytes = s => new TextEncoder().encode(s);
      const tick = () => new Promise(resolve => requestAnimationFrame(resolve));
      const assert = (condition, msg) => { if (!condition) throw Error(msg); };
      const host = document.createElement("section");
      document.body.append(host);
      const calls = [];
      const log = b => calls.push(new TextDecoder().decode(b));
      const opts = {cols:20, rows:3, onInput:log, onReply:log,
                    onResize:(c,r) => calls.push([c,r].join("x"))};
      const t = await createTerminal(host, opts);
      const history = bytes("\x1b[31m界e\u0301\x1b[m\r\nok\x1b[6n");
      for (const b of history) t.replay(Uint8Array.of(b));
      await tick();
      assert(calls.length === 0 && host.textContent.normalize().includes("界é"), "replay");
      const first = host.querySelector("span");
      assert(first.style.color !== first.style.backgroundColor, "color");
      t.feed(bytes("!\x1b[6n\x1b[?2004h\x1b[?1h"));
      await tick();
      assert(first.isConnected && host.textContent.includes("ok!"), "row damage");
      assert(calls.shift() === "\x1b[2;4R", "cursor reply");
      const input = host.querySelector("textarea");
      input.dispatchEvent(new KeyboardEvent("keydown", {key:"ArrowUp"}));
      input.dispatchEvent(new KeyboardEvent("keydown", {key:"c",ctrlKey:true}));
      input.dispatchEvent(new CompositionEvent("compositionstart"));
      input.value = "仮";
      input.dispatchEvent(new InputEvent("input", {isComposing:true}));
      input.dispatchEvent(new CompositionEvent("compositionend", {data:"字"}));
      const data = new DataTransfer();
      data.setData("text/plain", "a\nb");
      input.dispatchEvent(new ClipboardEvent("paste", {clipboardData:data}));
      assert(calls.join("") === "\x1bOA\x03字\x1b[200~a\rb\x1b[201~", "input " + calls);
      calls.length = 0;
      t.feed(bytes("\r\nthree\r\nfour"));
      await tick();
      assert(!host.textContent.includes("界"), "live");
      t.scrollBy(-1);
      await tick();
      assert(host.textContent.includes("界"), "history");
      t.scrollBy(1);
      t.resize(32, 5);
      t.feed(bytes("\x1b[18t"));
      assert(calls.join("") === "32x5\x1b[8;5;32t", "resize " + calls);
      t.detach();
      const frozen = host.textContent;
      t.feed(bytes("lost")); t.paste("no"); t.resize(8,2);
      assert(host.textContent === frozen && calls.length === 2, "detach");
      t.dispose();
      assert(!host.childNodes.length, "dispose");
      const viewer = await createTerminal(host, {...opts, readOnly:true});
      viewer.replay(history);
      viewer.feed(bytes("!\x1b[6n"));
      viewer.paste("no"); viewer.resize(30,4);
      await tick();
      assert(host.textContent.includes("ok!") && calls.length === 2, "spectator");
      viewer.dispose();
    }""")


with ThreadingHTTPServer(("127.0.0.1", 0), partial(
        SimpleHTTPRequestHandler, directory="target/tako-web")) as server, sync_playwright() as p:
    Thread(target=server.serve_forever, daemon=True).start()
    browser = p.chromium.launch()
    page = browser.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto(f"http://127.0.0.1:{server.server_port}/example.html")
    check(page)
    assert not errors, errors
    browser.close()
    server.shutdown()
    print("Tako Web browser checks passed")
