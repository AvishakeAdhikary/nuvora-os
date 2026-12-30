// Use the dashboard like a person would, in a real browser, against a running NuvoraOS.
//   npm i playwright-core; BASE=http://nuvora.local OWNER=name PASSWORD=… node flows.mjs
// BROWSER is a Playwright channel such as msedge or chrome. Cleans up after itself.
import { chromium } from "playwright-core";
import fs from "node:fs";
import os from "node:os";
import crypto from "node:crypto";
const { BASE = "http://localhost:8880", OWNER = "owner", PASSWORD = "test password", BROWSER = "msedge" } = process.env;
const b = await chromium.launch({ channel: BROWSER, headless: true });
// The certificate is checked by api.py. Every window closes at the end of its flow: one address may only hold 64 connections.
const all = new Set(), room = async (o = {}) => { const c = await b.newContext({ ignoreHTTPSErrors: true, ...o }); all.add(c); return c; };
const empty = async () => { for (const c of all) await c.close(); all.clear(); };
let failed = 0;
const errors = [];
const ok = (n, good, why = "") => { console.log((good ? "PASS  " : "FAIL  ") + n + (good ? "" : "  " + String(why).slice(0, 400))); if (!good) failed++; };
const step = async (n, f) => { try { const r = await f(); ok(n, r !== false, r); } catch (e) { ok(n, false, e.message.split("\n").slice(0, 3).join(" ")); } };
const watch = (p, who) => { p.setDefaultTimeout(15000); p.on("pageerror", (e) => errors.push(who + ": " + e.message)); p.on("request", (r) => { const u = new URL(r.url()); if (/^http/.test(u.protocol) && u.origin !== new URL(BASE).origin && u.port !== "8384") errors.push("outside request: " + u.origin); }); return p; };
const login = async (ctx, name, pw) => { const p = watch(await ctx.newPage(), name); await p.goto(BASE); await p.getByLabel("User name").fill(name); await p.getByLabel("Password").fill(pw); await p.getByRole("button", { name: "Sign in", exact: true }).click(); return p; };
const owner = await room();
const page = await login(owner, OWNER, PASSWORD);
await step("sign in", () => page.getByRole("heading", { name: "Overview" }).waitFor());

// Headless tabs all count as visible, so each flow gets a window of its own.
const kept = await owner.storageState();
const tab = async (path) => { const p = watch(await (await room({ storageState: kept })).newPage(), path); await p.goto(BASE + path); return p; };
const file = os.tmpdir() + "/flow test.txt"; fs.writeFileSync(file, "written by the flow test");

const files = async () => {
  const p = await tab("/files?path=library/Shared");
  await step("files: upload", async () => { await p.locator("input[type=file]").setInputFiles(file); await p.getByRole("button", { name: "flow test.txt" }).waitFor(); });
  await step("files: preview", async () => { await p.getByRole("button", { name: "flow test.txt" }).click(); await p.getByText("written by the flow test").waitFor(); await p.keyboard.press("Escape"); });
  await step("files: rename", async () => { await p.getByLabel("Select flow test.txt").check({ force: true }); await p.getByRole("button", { name: "Move or rename" }).click(); await p.locator("dialog[open] form input[type=text]:not([aria-label])").fill("library/Shared/renamed.txt"); await p.keyboard.press("Enter"); await p.getByRole("button", { name: "renamed.txt" }).waitFor(); });
  await step("files: delete asks first", async () => { await p.getByLabel("Select renamed.txt").check({ force: true }); await p.getByRole("button", { name: "Delete" }).first().click(); await p.locator("dialog[open]").waitFor(); await p.locator("dialog[open]").getByRole("button", { name: /delete/i }).click(); await p.getByRole("button", { name: "renamed.txt" }).waitFor({ state: "detached" }); });
};
const terminal = async () => {
  const p = await tab("/terminal"), open = p.getByRole("button", { name: "Open", exact: true });
  await step("terminal: turn on", async () => { await open.or(p.getByRole("button", { name: "Turn on" })).first().waitFor(); if (!(await open.isVisible())) await p.getByRole("button", { name: "Turn on" }).click(); await open.waitFor(); });
  await step("terminal: runs a command as admin", async () => { await open.click(); await p.locator(".xterm").waitFor(); await p.waitForTimeout(1500); await p.keyboard.type("id -un; echo from-$((40+2))\n"); await p.getByText("from-42").first().waitFor(); await p.getByRole("button", { name: "Close" }).click(); });
  await step("terminal: turn off", async () => { await p.getByRole("button", { name: "Turn off" }).click(); await p.getByText("The terminal is off").waitFor(); });
};
const share = async () => {
  const p = await tab("/share");
  await step("direct share: file reaches a browser without an account", async () => {
    await p.getByRole("button", { name: "Start a share" }).click();
    const link = (await p.locator("code.out").textContent()).trim();
    const g = watch(await (await room()).newPage(), "guest"); await g.goto(link);
    await p.getByText("Connected", { exact: true }).waitFor(); await g.getByText("Connected", { exact: true }).waitFor();
    await p.locator("input[type=file]").setInputFiles(file);
    const [d] = await Promise.all([g.waitForEvent("download"), g.getByRole("link", { name: "Save" }).click()]);
    return fs.readFileSync(await d.path(), "utf8") === "written by the flow test";
  });
};
const chat = async () => {
  const p = await tab("/ai");
  if (!(await p.evaluate(async () => { const a = await (await fetch("/api/ai")).json(); return a.local?.ready || a.providers?.length; }))) return console.log("INFO  ai: there is no language model on this system");
  await step("ai: chat answers", async () => {
    const send = p.getByRole("button", { name: "Send" }); await p.getByLabel("Message").fill("Say hello.");
    if (!(await p.getByLabel("Message").isVisible())) return false;
    await send.click({ timeout: 8000 }); await p.locator(".talk .assistant pre").filter({ hasText: /[a-z]{2}/i }).waitFor({ timeout: 45000 });
  });
};
const people = async () => {
  const p = await tab("/users"), first = "from the owner 1", pw = "my own password 1";
  const row = (n) => p.locator("li").filter({ has: p.locator("strong", { hasText: new RegExp(`^${n}$`) }) }).first();
  const status = (v, list) => v.evaluate((l) => Promise.all(l.map(([method, u]) => fetch(u, { method, headers: { "Content-Type": "application/json" }, body: method === "GET" ? undefined : "{}" }).then((r) => r.status))), list);
  // What an earlier run left behind when it was stopped.
  await p.evaluate(async () => { const a = await (await fetch("/api/accounts")).json(); for (const u of a.users.filter((u) => /^flow/.test(u.name))) await fetch("/api/accounts/" + u.id, { method: "DELETE" }); for (const g of a.groups.filter((g) => g.name === "flow group" || g.name.startsWith("strict flow"))) await fetch("/api/groups/" + g.id, { method: "DELETE" }); });
  await p.reload();
  const menu = (v) => v.locator("nav[aria-label=Pages] a").allTextContents();
  await step("users: add a group", async () => {
    await p.getByRole("button", { name: "Add a group" }).click(); const d = p.locator("dialog[open]");
    await d.getByLabel("Name", { exact: true }).fill("flow group"); await d.getByLabel("Files").selectOption({ label: "open" }); await d.getByLabel("Logs").selectOption({ label: "see" });
    await d.getByRole("button", { name: "Save" }).click(); await row("flow group").waitFor();
  });
  await step("users: add an account", async () => {
    await p.getByRole("button", { name: "Add an account" }).click(); const d = p.locator("dialog[open]");
    await d.getByLabel("User name").fill("flowuser"); await d.getByLabel("First password").fill(first);
    await d.getByLabel("Member").uncheck({ force: true }); await d.getByLabel("flow group").check({ force: true });
    await d.getByRole("button", { name: "Save" }).click(); await row("flowuser").waitFor();
  });
  const v = await login(await room(), "flowuser", first);
  await step("users: nothing opens before an own password is chosen", async () => {
    await v.getByLabel("The password you just used").waitFor();
    const r = await status(v, [["GET", "/api/overview"], ["GET", "/api/files"]]); if (r.some((s) => s !== 403)) throw new Error(r.join());
    await v.getByLabel("The password you just used").fill(first); await v.getByLabel("New password").fill(pw); await v.getByLabel("Password again").fill(pw);
    await v.getByRole("button", { name: "Save" }).click(); await v.getByRole("heading", { name: "Overview" }).waitFor();
  });
  await step("users: the menu shows what the group allows", async () => { const m = (await menu(v)).map((x) => x.trim()).join(); return m === "Overview,System health,Files,Direct share,Logs,Your account" || Promise.reject(new Error(m)); });
  await step("users: a page without permission says so", async () => { const q = watch(await v.context().newPage(), "flowuser"); await q.goto(BASE + "/storage"); await q.getByText("Your account cannot open this page").waitFor(); await q.close(); });
  await step("users: the server refuses the rest", async () => {
    const r = await status(v, [["POST", "/api/apps/caddy/restart"], ["GET", "/api/storage"], ["POST", "/api/power/reboot"], ["GET", "/api/accounts"], ["POST", "/api/files/folder"], ["GET", "/api/files"], ["GET", "/api/logs"]]);
    return (r.slice(0, 4).every((s) => s === 403) && r[5] === 200 && r[6] === 200) || Promise.reject(new Error(r.join()));
  });
  await step("users: a changed group counts at once", async () => {
    await row("flow group").getByRole("button", { name: "Change" }).click(); const d = p.locator("dialog[open]"); await d.getByLabel("Logs").selectOption({ label: "nothing" });
    await d.getByRole("button", { name: "Save" }).click(); await d.waitFor({ state: "detached" });
    const r = await status(v, [["GET", "/api/logs"], ["GET", "/api/files"]]); return r.join() === "403,200" || Promise.reject(new Error(r.join()));
  });
  await step("users: a removed account is out at once", async () => {
    await row("flowuser").getByRole("button", { name: "Remove" }).click(); await p.getByLabel("Delete them for good").check({ force: true }); await p.locator("dialog[open]").getByRole("button").last().click(); await row("flowuser").waitFor({ state: "detached" });
    await row("flow group").getByRole("button", { name: "Remove" }).click(); await p.locator("dialog[open]").getByRole("button").last().click(); await row("flow group").waitFor({ state: "detached" });
    return (await status(v, [["GET", "/api/overview"]]))[0] === 401;
  });
};
const doors = async () => {
  const p = await tab("/apps/syncthing");
  // Syncthing may not be installed on the machine that is tested.
  if (!(await p.evaluate(async () => (await (await fetch("/api/apps")).json()).find((a) => a.id === "syncthing").installed))) return console.log("INFO  app page: Syncthing is not installed");
  await step("app page: its sign-in can be changed", async () => {
    const s = p.getByLabel("Sign-in to the dashboard"), was = await s.inputValue();
    await s.selectOption("see"); await p.locator(".toasts").getByText("Saved").first().waitFor(); await p.reload();
    if ((await s.inputValue()) !== "see") return false; await s.selectOption(was);
  });
  await step("app page: whoever comes from there signs in first and goes on to the app", async () => {
    const v = watch(await (await room()).newPage(), "guest of an app"), on = v.waitForRequest((r) => new URL(r.url()).port === "8384");
    await v.route((u) => u.port === "8384", (r) => r.fulfill({ body: "the app" }));
    await v.goto(BASE + "/open/syncthing"); await v.getByLabel("User name").fill(OWNER); await v.getByLabel("Password").fill(PASSWORD); await v.getByRole("button", { name: "Sign in", exact: true }).click();
    return (await on).url().startsWith("https://") || Promise.reject(new Error((await on).url()));
  });
  await step("app page: an unknown app leads nowhere", async () => { const q = await tab("/open/evil.example"); await q.getByText("Your account cannot open this app").waitFor(); });
  await step("users: the log says that it is complete", async () => { const q = await tab("/users"); await q.getByText("The log is complete").waitFor(); });
};
const palette = async () => {
  const p = await tab("/");
  await step("keyboard: find a page with Ctrl+K", async () => { await p.getByRole("heading", { name: "Overview" }).waitFor(); await p.keyboard.press("Control+k"); await p.keyboard.type("backups"); await p.keyboard.press("Enter"); await p.getByRole("heading", { name: "Backups", level: 1 }).waitFor(); });
  await step("a tab in the background gives its connection back", async () => {
    const hide = (v) => p.evaluate((v) => { Object.defineProperty(document, "visibilityState", { value: v, configurable: true }); document.dispatchEvent(new Event("visibilitychange")); }, v);
    let streams = 0; p.on("request", (r) => r.url().endsWith("/api/events") && streams++);
    let ended = 0; p.on("requestfailed", (r) => r.url().endsWith("/api/events") && ended++);
    await hide("hidden"); await p.waitForTimeout(500); await hide("visible"); await p.waitForTimeout(800);
    return (ended === 1 && streams === 1) || Promise.reject(new Error(`${ended} ended, ${streams} opened`));
  });
};
const look = async () => {
  const p = await tab("/settings"), html = p.locator("html");
  await step("appearance: another theme and layout, kept after a reload", async () => {
    await p.getByLabel("Colours").selectOption("light"); await p.locator("select").filter({ has: p.locator('option[value="rail"]') }).selectOption("rail");
    await p.locator("form").filter({ hasText: "Colours" }).getByRole("button", { name: "Save" }).click(); await p.locator(".toasts").getByText("Saved").first().waitFor();
    await p.reload(); await p.getByRole("heading", { name: "Settings" }).waitFor();
    return (await html.getAttribute("data-theme")) === "light" && (await html.getAttribute("data-nav")) === "rail";
  });
  await step("languages: every page changes and changes back", async () => {
    for (const [l, word, dir] of [["es", "Ajustes", "ltr"], ["ru", "Настройки", "ltr"], ["ar", "الإعدادات", "rtl"], ["zh-TW", "設定", "ltr"], ["pt-BR", "Configurações", "ltr"], ["de", "Einstellungen", "ltr"], ["uk", "Налаштування", "ltr"], ["ko", "설정", "ltr"], ["zh-CN", "设置", "ltr"], ["en", "Settings", "ltr"]]) {
      await p.locator("select").filter({ has: p.locator('option[value="zh-TW"]') }).selectOption(l);
      await p.getByRole("heading", { name: word, level: 1, exact: true }).waitFor();
      if ((await html.getAttribute("dir")) !== dir) return Promise.reject(new Error(`${l} is not ${dir}`));
    }
  });
  await p.evaluate(() => fetch("/api/ui", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ theme: "dark", nav: "full", lang: "", widgets: ["alerts", "gauges", "graphs", "apps", "server"] }) }));
};
const arrange = async () => {
  const p = await tab("/");
  await step("overview: hide a part and bring it back", async () => {
    await p.getByRole("button", { name: "Arrange" }).click(); await p.locator(".widget").filter({ has: p.locator("strong", { hasText: "Graphs" }) }).getByRole("button", { name: "Hide" }).click();
    await p.getByRole("button", { name: /Show Graphs|^Graphs$/ }).click();
  });
};
const controls = async () => {
  const p = await tab("/performance");
  await step("performance: every tab opens", async () => {
    await p.getByRole("heading", { name: "Jobs" }).waitFor(); await p.getByRole("tab", { name: "Speeds" }).click(); await p.getByText("Governor").first().waitFor();
    await p.getByRole("tab", { name: "Kernel" }).click(); await p.getByText("vm.swappiness").waitFor();
  });
  await p.goto(BASE + "/ai"); await p.getByRole("tab", { name: "Agent" }).click();
  const on = p.getByLabel(/The agent answers|own assistant answers/);
  await step("agent: turn on, save a command, try it, turn off", async () => {
    await on.waitFor(); const was = await on.isChecked(); if (!was) { await on.click({ force: true }); await p.getByText("The agent answers").waitFor({ timeout: 90000 }); }
    const own = p.locator("section").filter({ has: p.getByRole("heading", { name: "Your commands" }) }), last = own.locator("fieldset").last();
    await own.getByRole("button", { name: "Add a command" }).click(); await last.getByLabel("When I say").fill("flow test {word}"); await last.getByLabel("What to do").fill("Heard {word}");
    await own.getByRole("button", { name: "Save" }).click(); await p.locator(".toasts").getByText("Saved").first().waitFor();
    await own.getByLabel("Sentence to try").fill("flow test banana"); await own.getByRole("button", { name: "Try", exact: true }).click(); await own.getByText("Heard banana").waitFor();
    await last.getByRole("button", { name: "Remove" }).click(); await own.getByRole("button", { name: "Save" }).click();
    if (!was) { await p.waitForTimeout(500); await on.click({ force: true }); await p.getByText("Home Assistant's own assistant answers").waitFor({ timeout: 90000 }); }
  });
};
const setup = async () => {
  const p = watch(await (await room()).newPage(), "setup");
  await step("a wrong password is refused", async () => { await p.goto(BASE); await p.getByLabel("User name").fill(OWNER); await p.getByLabel("Password").fill("nope"); await p.getByRole("button", { name: "Sign in", exact: true }).click(); await p.getByRole("alert").waitFor(); });
};
// A phone's authenticator app (RFC 6238)
const totp = (secret, later = 0) => {
  const bits = [...secret.replace(/ /g, "")].map((c) => "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(c).toString(2).padStart(5, "0")).join(""), t = Buffer.alloc(8);
  t.writeBigInt64BE(BigInt(Math.floor(Date.now() / 30000) + later));
  const h = crypto.createHmac("sha1", Buffer.from(bits.match(/.{8}/g).map((b) => parseInt(b, 2)))).update(t).digest();
  return String((h.readUInt32BE(h[19] & 15) & 0x7fffffff) % 1e6).padStart(6, "0");
};
const second = async () => {
  const p = await tab("/users"), pw = "first password 1", me = "flowsecond" + (Date.now() % 1e6), row = (n) => p.locator("li").filter({ hasText: n }).first();
  const made = await p.evaluate(async ({ password, me }) => {
    const ask = (m, u, b) => fetch("/api/" + u, { method: m, headers: { "content-type": "application/json" }, body: JSON.stringify(b) }).then((r) => r.json());
    const g = await ask("POST", "groups", { name: "strict " + me, rights: { areas: { users: 1 }, apps: {} }, second: true });
    return { g: g.id, u: (await ask("POST", "accounts", { name: me, password, groups: [g.id] })).id };
  }, { password: pw, me });
  const c = await room(), v = watch(await c.newPage(), "flowsecond"), d = v.locator("dialog[open]");
  const cdp = await c.newCDPSession(v); await cdp.send("WebAuthn.enable");
  await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
  const enter = async () => { await v.getByLabel("User name").fill(me); await v.getByLabel("Password").fill(pw); await v.getByRole("button", { name: "Sign in", exact: true }).click(); };
  const inside = () => v.getByRole("heading", { name: "Overview" }).waitFor(), out = () => v.getByRole("button", { name: "Sign out" }).first().click();
  let secret, saved;
  await step("second step: a strict group asks for it first", async () => { await v.goto(BASE); await enter(); await v.getByText("Your group asks for more than a password").waitFor(); });
  await step("second step: a passkey is enough", async () => { await v.getByRole("button", { name: "Add a passkey" }).click(); await inside(); });
  await step("second step: sign in with the passkey alone", async () => { await out(); await v.getByRole("button", { name: "Sign in with a passkey" }).click(); await inside(); });
  await step("second step: the password alone is refused", async () => { await out(); await enter(); await v.getByText("Sign in with your passkey").waitFor(); await v.getByRole("button", { name: "Sign in with a passkey" }).click(); await inside(); });
  // Signed out and in again at once: what the old session still gets as an answer must not end the new one.
  await step("second step: a late answer to the old session does not sign anybody out", async () => {
    let late; await v.route("**/api/alerts", (r) => (late ? r.continue() : (late = r))); await v.reload(); await inside(); for (let i = 0; i < 50 && !late; i++) await v.waitForTimeout(100);
    await out(); await v.getByRole("button", { name: "Sign in with a passkey" }).click(); await inside(); await v.getByRole("button", { name: "Sign out" }).first().waitFor();
    await late.fulfill({ status: 401, json: { error: "sign in first" } }); await v.waitForTimeout(700); await v.unroute("**/api/alerts"); return v.getByRole("button", { name: "Sign out" }).first().isVisible();
  });
  await step("second step: codes from an app", async () => {
    await v.goto(BASE + "/account"); await v.getByRole("button", { name: "Use codes from an app" }).click(); await d.locator(".qr svg").waitFor(); secret = await d.locator("code").textContent();
    await d.getByRole("textbox", { name: "Code" }).fill(totp(secret)); await d.getByRole("button", { name: "Switch on" }).click(); saved = (await d.locator("pre").textContent()).trim().split("\n"); await d.getByRole("button", { name: "I have saved them" }).click(); await v.getByText("10 backup codes left").waitFor();
  });
  await step("second step: sign in with password and code", async () => {
    await out(); await enter(); await v.getByLabel("Code").fill("000000"); await v.getByRole("button", { name: "Sign in", exact: true }).click(); await v.getByText("This code is not right").waitFor();
    await v.getByLabel("Code").fill(totp(secret, 1)); await v.getByRole("button", { name: "Sign in", exact: true }).click(); await v.getByRole("heading", { name: me }).waitFor();
  });
  await step("second step: a backup code works", async () => { await out(); await enter(); await v.getByLabel("Code").fill(saved[2]); await v.getByRole("button", { name: "Sign in", exact: true }).click(); await v.getByText("9 backup codes left").waitFor(); });
  await step("second step: an old check is asked for again", async () => {
    // The page is told that the check is old, as the server does after 15 minutes.
    let first = true; await v.route("**/api/tokens", (r) => { if (!first) return r.continue(); first = false; return r.fulfill({ status: 403, json: { error: "x", confirm: true } }); });
    await v.getByLabel("Name").fill("flow token"); await v.getByRole("button", { name: /Make|Create/ }).click();
    await v.getByText("Is it still you?").waitFor(); await v.getByRole("button", { name: "Use a passkey" }).click(); await v.getByText("Your new token").waitFor();
  });
  await step("second step: the owner sees it, and cleans up", async () => { await p.reload(); await row(me).getByText("second step").waitFor(); return p.evaluate(async ({ g, u }) => (await fetch("/api/accounts/" + u, { method: "DELETE" })).ok && (await fetch("/api/groups/" + g, { method: "DELETE" })).ok, made); });
};
await Promise.all([files(), second(), terminal(), share()]); await empty();
await Promise.all([chat(), people(), setup(), controls()]);
// An app of the owner's own, from a docker command to a running page, and a job of the AI on another machine.
const own = async () => {
  const p = await tab("/apps/new"), id = "own-flow-test";
  const app = () => p.evaluate(async (i) => (await (await fetch("/api/apps")).json()).find((a) => a.id === i), id);
  await step("own app: a docker command fills in the form", async () => {
    await p.getByLabel(/docker run command/).fill("docker run -d --name flow-test --privileged -p 18095:80 -e GREETING=hello nginx:1.30-alpine");
    await p.getByRole("button", { name: "Read", exact: true }).click(); await p.getByText("Different from the original").waitFor();
    const v = [await p.getByLabel("On this server").inputValue(), await p.getByLabel("In the container", { exact: true }).inputValue(), await p.getByLabel("Image", { exact: true }).inputValue()];
    return (v[0] === "18095" && v[1] === "80" && v[2].endsWith("nginx:1.30-alpine") && (await p.locator(".notes").textContent()).includes("--privileged")) || Promise.reject(new Error(v.join(" ")));
  });
  await step("own app: install it", async () => {
    await p.getByRole("button", { name: "Install", exact: true }).click(); await p.waitForURL("**/apps/" + id);
    for (let n = 0; n < 120; n++) { const a = await app(); if (a?.installed && a.state === "running") return; await p.waitForTimeout(1500); }
    throw new Error(JSON.stringify(await app()));
  });
  await step("own app: change it", async () => {
    await p.goto(BASE + "/apps/" + id); await p.getByRole("link", { name: "Change" }).click(); await p.getByRole("heading", { name: "Change your app" }).waitFor();
    return (await p.getByLabel(/Variables/).inputValue()) === "GREETING=hello";
  });
  await step("own app: remove it", async () => {
    // The server refuses as long as the install job still makes its last check.
    const go = () => p.evaluate(async (i) => { const r = await fetch("/api/apps/" + i + "/remove", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ delete_data: true, confirm: "delete" }) }); return r.ok || (await r.text()); }, id);
    let r; for (let n = 0; n < 40 && (r = await go()) !== true; n++) await p.waitForTimeout(1000);
    if (r !== true) throw new Error(r);
    for (let n = 0; n < 40; n++) { if (!(await app())?.installed) return; await p.waitForTimeout(1000); }
    return false;
  });
};
const places = async () => {
  const p = await tab("/ai?tab=Where+it+runs");
  const job = p.locator("li.job").filter({ has: p.getByText("Voices", { exact: true }) });
  await step("ai places: a server that does not answer is said so, and this one again", async () => {
    await job.getByLabel("Place").selectOption("wyoming"); await job.getByLabel("Address and port").fill("127.0.0.1:9");
    await job.getByRole("button", { name: "Save" }).click(); await job.getByRole("button", { name: "Test" }).click(); await job.locator(".note.bad").waitFor({ timeout: 40000 });
    await job.getByLabel("Place").selectOption(""); await job.getByRole("button", { name: "Save" }).click(); await job.locator(".pill").filter({ hasText: /on this server|not installed/ }).waitFor();
  });
};
const filter = async () => {
  const p = await tab("/apps");
  await step("apps: show only what is installed or running", async () => {
    await p.locator(".card").first().waitFor();
    const real = await p.evaluate(() => fetch("/api/apps").then((r) => r.json())), pick = p.getByLabel("Which applications");
    for (const [v, n] of [["installed", real.filter((a) => a.installed).length], ["running", real.filter((a) => a.installed && a.state !== "stopped").length], ["", real.length]]) {
      await pick.selectOption(v); await p.waitForTimeout(300);
      const seen = await p.locator(".card").count(); if (seen !== n) return Promise.reject(new Error(`${v || "all"}: ${seen} shown, ${n} expected`));
    }
  });
};
for (const f of [own, places, doors, palette, filter, arrange, look]) { await empty(); await f(); }
ok("no script errors and nothing loaded from outside", !errors.length, [...new Set(errors)].join(" | "));
await b.close();
console.log(failed ? `${failed} failed` : "all passed"); process.exit(failed ? 1 : 0);
