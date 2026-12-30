// Makes the trailer. Everything in it is drawn by stage.js; the dashboard, the text screen and the small display are the real ones, with sample data.
//   npm --prefix dashboard run build
//   python3 tests/console/run.py PROGRAM --name alex --record console.json
//   NODE_PATH=<folder with playwright-core> node scripts/trailer/make.mjs console.json OUT_FOLDER [--still SECOND…]
// Every frame is drawn by itself: all clocks move on by 1/60 second, then a picture is taken. So these are real 60 frames
// per second, however slow the computer is. Needs ffmpeg and Microsoft Edge or Chrome.
import fs from "node:fs"; import http from "node:http"; import path from "node:path"; import { spawn, spawnSync } from "node:child_process"; import { createRequire } from "node:module"; import { fileURLToPath, pathToFileURL } from "node:url";
import { S, LENGTH } from "./scenes.mjs"; import { sound } from "./sound.mjs";
const here = path.dirname(fileURLToPath(import.meta.url)), root = path.join(here, "../.."), [file, out, ...rest] = process.argv.slice(2), FPS = 60, N = LENGTH * FPS;
fs.mkdirSync(out, { recursive: true });
const run = (cmd, args) => { const r = spawnSync(cmd, args, { stdio: "inherit" }); if (r.status) throw new Error(`${cmd} failed`); };

// Without a part, this process shares the film out and puts the pieces together.
if (!rest.length) {
  const cuts = [0, S.setup.from, S.apps.from, S.storage.from, LENGTH].map((s) => s * FPS), t0 = performance.now(), parts = cuts.slice(1).map((to, i) => [cuts[i], to]);
  await Promise.all(parts.map(([a, b], i) => new Promise((ok, no) => spawn(process.execPath, [fileURLToPath(import.meta.url), file, out, "--part", a, b, i], { stdio: "inherit" }).on("close", (c) => (c ? no(new Error(`part ${i} failed`)) : ok())))));
  fs.writeFileSync(path.join(out, "sound.wav"), sound()); fs.writeFileSync(path.join(out, "parts.txt"), parts.map((_, i) => `file 'part${i}.mkv'\n`).join(""));
  run("ffmpeg", ["-v", "error", "-y", "-f", "concat", "-i", path.join(out, "parts.txt"), "-i", path.join(out, "sound.wav"), "-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", "pcm_s16le", path.join(out, "raw.mkv")]);
  parts.forEach((_, i) => fs.rmSync(path.join(out, `part${i}.mkv`))); fs.rmSync(path.join(out, "parts.txt")); console.log(`${N} frames in ${((performance.now() - t0) / 1000).toFixed(0)} s`); process.exit(0);
}
const stills = rest[0] === "--still" ? rest.slice(1).map((s) => Math.round(s * FPS)) : null, [from, to] = stills ? [Math.min(...stills), Math.max(...stills) + 1] : rest.slice(1, 3).map(Number), want = stills && new Set(stills);

// The clock of the sample server, moved by hand.
const clock = { now: Date.UTC(2026, 11, 30, 9, 30), list: new Set() }, RealDate = Date;
class FakeDate extends RealDate { constructor(...a) { a.length ? super(...a) : super(clock.now); } static now() { return clock.now; } }
const later = (f, ms, every) => { const t = { f, at: clock.now + ms, every: every && ms, unref: () => t }; clock.list.add(t); return t; };
globalThis.__clock = { Date: FakeDate, setTimeout: (f, ms) => later(f, ms), setInterval: (f, ms) => later(f, ms, true), clearInterval: (t) => clock.list.delete(t), clearTimeout: (t) => clock.list.delete(t) };
const tick = (ms) => { clock.now += ms; for (const t of [...clock.list]) if (clock.list.has(t) && t.at <= clock.now) { if (t.every) t.at += t.every; else clock.list.delete(t); t.f(); } };
const copy = path.join(root, `dashboard/demo/.trailer-${process.pid}.mjs`); fs.writeFileSync(copy, "const { Date, setTimeout, setInterval, clearInterval } = globalThis.__clock;\n" + fs.readFileSync(path.join(root, "dashboard/demo/server.js"), "utf8"));
let api; try { (await import(pathToFileURL(copy))).default().configureServer({ middlewares: { use: (f) => (api = f) } }); } finally { fs.rmSync(copy); }

const dist = path.join(root, "dashboard/dist"), kinds = { ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".html": "text/html", ".json": "application/json", ".woff2": "font/woff2" };
const svg = fs.readFileSync(path.join(root, "branding/logo-dark.svg"), "utf8").replace(/ width="\d+"| height="\d+"/g, ""), rec = JSON.parse(fs.readFileSync(file, "utf8"));
// An example address instead of the one of this computer; the line keeps its length.
for (const [, rows] of rec.frames) for (const row of rows) for (const part of row) part[0] = part[0].replace(/\b(\d{1,3}(?:\.\d{1,3}){3})\b(.*?)( {2,}|$)/, (_, ip, rest, gap) => ("192.168.1.50" + rest).padEnd((ip + rest + gap).length));
const apps = fs.readdirSync(path.join(root, "applications"), { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => fs.readFileSync(path.join(root, "applications", d.name, fs.readdirSync(path.join(root, "applications", d.name)).find((f) => f.endsWith(".toml"))), "utf8").match(/^name\s*=\s*"([^"]+)"/m)[1]);
const pics = Object.fromEntries(["address", "load", "storage"].map((n) => [n, fs.readFileSync(path.join(root, `core/panel/pictures/${n}.txt`), "utf8").split("\n").slice(0, 32).map((l) => l.padEnd(128))]));
const bar = (s) => `<div class=bar><b></b><b></b><b></b><span>${s}</span></div>`;
const stage = `<!doctype html><meta charset=utf-8><style>
@font-face{font-family:J;src:url(/__font/jetbrains-mono) format("woff2");font-weight:100 800}@font-face{font-family:I;src:url(/__font/inter) format("woff2");font-weight:100 900}
*{box-sizing:border-box}body{margin:0;width:1920px;height:1080px;overflow:hidden;background:#0a0707;position:relative}canvas{position:absolute;left:0;top:0}
.win{position:absolute;visibility:hidden;border-radius:18px;overflow:hidden;border:1px solid #ffffff30;background:#0a0707;box-shadow:0 40px 120px #000c,0 0 90px #fb2c3630;will-change:transform}
.bar{height:44px;display:flex;align-items:center;gap:9px;padding:0 18px;background:#171010;border-bottom:1px solid #ffffff18;font:500 15px J;color:#968b8b}.bar b{width:12px;height:12px;border-radius:50%;background:#ffffff24}.bar span{margin-left:auto}
#wt{left:690px;top:120px;width:1160px;height:830px}#wd{left:380px;top:130px;width:1160px;height:820px}iframe{border:0;width:1160px;height:776px;display:block}
#term{font:400 21.6px/32.2px J;white-space:pre;padding:0 62px;overflow:hidden;height:786px;display:flex;flex-direction:column;justify-content:center;background:#000}#term b{display:inline-block;height:32.2px;vertical-align:top;font:400 21.6px/32.2px Consolas,"DejaVu Sans Mono",monospace;width:12.96px;transform:scale(1.12,1.32)}#term div{height:32.2px;flex:none}
.logo{position:absolute;left:460px;width:1000px;opacity:0}.logo svg{width:100%;overflow:visible;display:block}
</style><canvas id=c width=1920 height=1080></canvas><div class=win id=wt>${bar("text screen")}<div id=term></div></div><div class=win id=wd>${bar("https://nuvora.local &nbsp;·&nbsp; preview with sample data")}<iframe id=f src="about:blank"></iframe></div>
<div class=logo id=l1 style="top:447px">${svg}</div><div class=logo id=l2 style="top:337px">${svg}</div><canvas id=o width=1920 height=1080></canvas><script>window.__d=${JSON.stringify({ S, rec, pics, apps }).replace(/</g, "\\u003c")}</script><script src="/__stage.js"></script>`;
const fonts = { inter: "inter/files/inter-latin-wght-normal.woff2", "jetbrains-mono": "jetbrains-mono/files/jetbrains-mono-latin-wght-normal.woff2" };
const web = http.createServer((q, r) => api(q, r, () => {
  const u = q.url.split("?")[0]; if (u === "/__stage") { r.setHeader("content-type", "text/html"); return r.end(stage); } let f = u === "/__stage.js" ? path.join(here, "stage.js") : u.startsWith("/__font/") ? path.join(root, "dashboard/node_modules/@fontsource-variable", fonts[u.slice(8)]) : path.join(dist, u);
  if (!fs.existsSync(f) || fs.statSync(f).isDirectory()) f = path.join(dist, "index.html"); r.setHeader("content-type", kinds[path.extname(f)] || "application/octet-stream"); r.end(fs.readFileSync(f));
}));
await new Promise((r) => web.listen(0, "127.0.0.1", r)); const base = `http://127.0.0.1:${web.address().port}`;
const { chromium } = createRequire(path.resolve(process.env.NODE_PATH || root, "x.js"))("playwright-core"), b = await chromium.launch({ channel: process.env.BROWSER_CHANNEL || "msedge", headless: true, args: ["--force-color-profile=srgb", "--hide-scrollbars"] });
const p = await (await b.newContext({ viewport: { width: 1920, height: 1080 }, colorScheme: "dark", locale: "en-GB", timezoneId: "UTC" })).newPage(); p.on("pageerror", (e) => { console.log("page:", e.message); process.exitCode = 1; });
await p.clock.install({ time: clock.now }); await p.goto(base + "/__stage"); clock.now += 1000; await p.clock.pauseAt(clock.now);
await p.evaluate(async () => { for (const f of ["700 20px J", "500 20px J", "400 20px I", "500 20px I", '700 20px "Nirmala UI"']) await document.fonts.load(f); });
const cdp = await p.context().newCDPSession(p), dash = () => p.frames().find((f) => f !== p.mainFrame()), D = S.dash, live = from < (D.from + D.T) * FPS && to > D.from * FPS;
if (live) { await p.evaluate((u) => { document.getElementById("f").src = u; }, base + "/"); await new Promise((r) => setTimeout(r, 1500)); for (let i = 0; i < 40; i++) { tick(100); await p.clock.runFor(100); for (const f of p.frames()) await f.evaluate(follow, 100).catch(() => {}); } }
/** What happens in the dashboard: second of its scene, page to open or distance to scroll. */
const jobs = [[9, "/home"], [10.6, 320, 2], [13.2, "/storage"], [14.6, 420, 2.6]]; let scroll = null;
async function act(u) {
  while (jobs.length && u >= jobs[0][0]) { const [at, what, secs] = jobs.shift(); if (typeof what === "string") { scroll = null; await dash().locator(`nav a[href="${what}"]`).first().evaluate((e) => e.click()); await dash().evaluate(() => scrollTo(0, 0)); } else scroll = { at, by: what, secs }; }
  if (scroll) { const x = Math.min(1, (u - scroll.at) / scroll.secs), k = x * x * (3 - 2 * x); await dash().evaluate((y) => scrollTo(0, y), scroll.by * k); }
}
function follow(ms) {
  const k = (window.__a ||= new Map()); window.__n = (window.__n || 0) + ms;
  for (const a of document.getAnimations()) { if (!k.has(a)) { a.pause(); k.set(a, window.__n - ms); } const x = window.__n - k.get(a), end = a.effect?.getComputedTiming().endTime ?? 0; if (x >= end) { a.finish(); k.delete(a); } else a.currentTime = x; }
}
const enc = stills ? null : spawn("ffmpeg", ["-v", "error", "-y", "-f", "image2pipe", "-c:v", "png", "-framerate", String(FPS), "-i", "-", "-c:v", "libx264", "-preset", "ultrafast", "-qp", "8", "-pix_fmt", "yuv444p", path.join(out, `part${rest[3]}.mkv`)], { stdio: ["pipe", "inherit", "inherit"] });
for (let i = live ? Math.min(from, D.from * FPS) : from; i < to; i++) {
  const t = i / FPS, u = t - D.from; if (live && u >= 0 && u < D.T) { const ms = Math.round(((i + 1) * 1000) / FPS) - Math.round((i * 1000) / FPS); await act(u); tick(ms); await p.clock.runFor(ms); await dash().evaluate(follow, ms).catch(() => {}); }
  if (i < from || (stills && !want.has(i))) continue; await p.evaluate((t) => draw(t), t);
  const { data } = await cdp.send("Page.captureScreenshot", { format: "png", optimizeForSpeed: true }), png = Buffer.from(data, "base64");
  if (stills) fs.writeFileSync(path.join(out, `still-${t.toFixed(1).padStart(5, "0")}.png`), png); else if (!enc.stdin.write(png)) await new Promise((r) => enc.stdin.once("drain", r));
}
if (enc) { enc.stdin.end(); await new Promise((r) => enc.on("close", r)); }
await b.close(); web.close(); web.closeAllConnections(); process.exit();
