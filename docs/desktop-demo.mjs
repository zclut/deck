// Record the README's GIF and screenshots of the desktop app: its real page
// in a headless Chrome, with the made-up backend of desktop-mock.js.
//
//     (cd desktop && npm install) && node docs/desktop-demo.mjs docs
//
// Needs Node 22+, Google Chrome (or $CHROME) and ffmpeg.

import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const out = resolve(process.argv[2] ?? here);
const CHROME = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const PORT = 1431, DEBUG = 9431, W = 1280, H = 800;
const tmp = mkdtempSync(join(tmpdir(), "deck-demo-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(what, f) {
  for (let i = 0; i < 100; i++) {
    const v = await f().catch(() => null);
    if (v) return v;
    await sleep(100);
  }
  throw new Error(`timeout: ${what}`);
}

const vite = spawn(process.execPath, ["node_modules/vite/bin/vite.js", "--port", String(PORT), "--host", "127.0.0.1"], { cwd: join(here, "../desktop"), stdio: "ignore" });
const chrome = spawn(CHROME, ["--headless=new", `--remote-debugging-port=${DEBUG}`, `--user-data-dir=${join(tmp, "profile")}`, "--no-first-run", "--hide-scrollbars", "about:blank"], { stdio: "ignore" });

try {
  await until("vite", async () => (await fetch(`http://127.0.0.1:${PORT}/`)).ok);
  const page = await until("chrome", async () => (await (await fetch(`http://127.0.0.1:${DEBUG}/json`)).json()).find((t) => t.type === "page"));
  const sock = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((r) => (sock.onopen = r));
  let seq = 0;
  const waiting = new Map();
  sock.onmessage = (m) => {
    const d = JSON.parse(m.data);
    if (d.method === "Runtime.exceptionThrown") console.error("page:", d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text);
    if (!d.id) return;
    const { ok, fail } = waiting.get(d.id);
    waiting.delete(d.id);
    d.error ? fail(new Error(d.error.message)) : ok(d.result);
  };
  const cdp = (method, params = {}) => new Promise((ok, fail) => {
    waiting.set(++seq, { ok, fail });
    sock.send(JSON.stringify({ id: seq, method, params }));
  });
  const js = async (expression) => {
    const r = await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? expression);
    return r.result.value;
  };

  await cdp("Runtime.enable");
  await cdp("Page.enable");
  const size = (scale) => cdp("Emulation.setDeviceMetricsOverride", { width: W, height: H, deviceScaleFactor: scale, mobile: false });
  await size(1);
  await cdp("Page.addScriptToEvaluateOnNewDocument", { source: readFileSync(join(here, "desktop-mock.js"), "utf8") });
  await cdp("Page.navigate", { url: `http://127.0.0.1:${PORT}/` });
  await until("page", () => js(`!!document.querySelector("#tabs > *") && !!document.querySelector(".xterm-rows")`));
  // The window's traffic lights (macOS draws them) and a pointer.
  await js(`{
    const s = document.createElement("style");
    s.textContent = \`.demo-dots{position:fixed;left:14px;top:13px;display:flex;gap:8px;z-index:9998}.demo-dots i{width:12px;height:12px;border-radius:50%}
      #demo-ptr{position:fixed;left:0;top:0;z-index:9999;pointer-events:none}*,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important}\`;
    document.head.append(s);
    const d = document.createElement("div");
    d.className = "demo-dots";
    d.innerHTML = '<i style="background:#ff5f56"></i><i style="background:#ffbd2e"></i><i style="background:#27c93f"></i>';
    const p = document.createElement("div");
    p.id = "demo-ptr";
    p.innerHTML = '<svg width="20" height="24" viewBox="0 0 20 24"><path d="M2 2v17l4.5-4 3 7 3-1.3-3-6.7H16z" fill="#111" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>';
    document.body.append(d, p);
  }`);

  const frames = [];
  let at = [700, 500];
  const png = async () => Buffer.from((await cdp("Page.captureScreenshot", { format: "png" })).data, "base64");
  const snap = async (ms) => {
    const file = join(tmp, `${String(frames.length).padStart(4, "0")}.png`);
    writeFileSync(file, await png());
    frames.push({ file, ms });
  };
  const pointer = ([x, y]) => js(`document.getElementById("demo-ptr").style.transform = "translate(${x}px,${y}px)"`);
  await pointer(at);
  /// Move to the innermost of `css` with `text` (or that title) and click it.
  const click = async (css, text = "", ms = 900, settle = 350) => {
    const to = await until(`${css} ${text}`, () => js(`{
      const size = (e) => e.textContent.length;
      const e = [...document.querySelectorAll(${JSON.stringify(css)})]
        .filter((e) => e.offsetParent && (e.textContent + " " + (e.title ?? "")).includes(${JSON.stringify(text)}))
        .sort((a, b) => size(a) - size(b))[0];
      const r = e?.getBoundingClientRect();
      r && [Math.round(r.x + Math.min(r.width / 2, 90)), Math.round(r.y + r.height / 2)];
    }`));
    const from = at;
    for (let i = 1; i <= 6; i++) {
      const k = 1 - (1 - i / 6) ** 3;
      at = from.map((v, j) => Math.round(v + (to[j] - v) * k));
      await pointer(at);
      await cdp("Input.dispatchMouseEvent", { type: "mouseMoved", x: at[0], y: at[1] });
      await snap(50);
    }
    for (const type of ["mousePressed", "mouseReleased"]) await cdp("Input.dispatchMouseEvent", { type, x: at[0], y: at[1], button: "left", clickCount: 1 });
    await sleep(settle);
    await snap(ms);
  };
  const type = async (text, each = 70) => {
    for (const c of text) {
      await cdp("Input.insertText", { text: c });
      await sleep(30);
      await snap(each);
    }
  };
  const still = async (name) => {
    await size(2);
    await js(`document.getElementById("demo-ptr").hidden = true`);
    await sleep(500);
    writeFileSync(join(out, `${name}.png`), await png());
    await size(1);
    await js(`document.getElementById("demo-ptr").hidden = false`);
    await sleep(300);
  };

  const steps = (await import("./desktop-steps.mjs")).default;
  await sleep(600);
  await steps({ click, type, snap, still, js, sleep });

  const list = join(tmp, "frames.txt");
  const lines = frames.map((f) => `file '${f.file}'\nduration ${f.ms / 1000}`);
  writeFileSync(list, `${lines.join("\n")}\nfile '${frames.at(-1).file}'\n`);
  execFileSync("ffmpeg", ["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i", list, "-fps_mode", "vfr", "-vf",
    "split[a][b];[a]palettegen=max_colors=200:stats_mode=full[p];[b][p]paletteuse=dither=none:diff_mode=rectangle", join(out, "desktop.gif")]);
  console.log("wrote desktop.gif", frames.length, "frames");
  await cdp("Browser.close").catch(() => {});
} finally {
  vite.kill();
  chrome.kill();
  await sleep(500);
  rmSync(tmp, { recursive: true, force: true, maxRetries: 5 });
}
