// Use the dashboard like a person would, in a real browser, against a running NuvoraOS.
//   npm i playwright-core; BASE=http://nuvora.local OWNER=name PASSWORD=… node flows.mjs
// BROWSER is a Playwright channel such as msedge or chrome. Cleans up after itself.
import { chromium } from "playwright-core";
import fs from "node:fs";
import os from "node:os";
const { BASE = "http://localhost:8880", OWNER = "owner", PASSWORD = "test password", BROWSER = "msedge" } = process.env;
const b = await chromium.launch({ channel: BROWSER, headless: true });
let failed = 0;
const errors = [];
const ok = (n, good, why = "") => { console.log((good ? "PASS  " : "FAIL  ") + n + (good ? "" : "  " + String(why).slice(0, 400))); if (!good) failed++; };
const step = async (n, f) => { try { const r = await f(); ok(n, r !== false, r); } catch (e) { ok(n, false, e.message.split("\n").slice(0, 3).join(" ")); } };
const watch = (p, who) => { p.setDefaultTimeout(15000); p.on("pageerror", (e) => errors.push(who + ": " + e.message)); p.on("request", (r) => { const u = new URL(r.url()); if (/^http/.test(u.protocol) && u.origin !== new URL(BASE).origin) errors.push("outside request: " + u.origin); }); return p; };
const login = async (ctx, name, pw) => { const p = watch(await ctx.newPage(), name); await p.goto(BASE); await p.getByLabel("User name").fill(name); await p.getByLabel("Password").fill(pw); await p.getByRole("button", { name: "Sign in" }).click(); return p; };
const owner = await b.newContext();
const page = await login(owner, OWNER, PASSWORD);
await step("sign in", () => page.getByRole("heading", { name: "Overview" }).waitFor());

// Headless tabs all count as visible, so each flow gets a window of its own.
const kept = await owner.storageState();
const tab = async (path) => { const p = watch(await (await b.newContext({ storageState: kept })).newPage(), path); await p.goto(BASE + path); return p; };
const file = os.tmpdir() + "/flow test.txt"; fs.writeFileSync(file, "written by the flow test");

const files = async () => {
  const p = await tab("/files?path=library/Shared");
  await step("files: upload", async () => { await p.locator("input[type=file]").setInputFiles(file); await p.getByRole("button", { name: "flow test.txt" }).waitFor(); });
  await step("files: preview", async () => { await p.getByRole("button", { name: "flow test.txt" }).click(); await p.getByText("written by the flow test").waitFor(); await p.keyboard.press("Escape"); });
  await step("files: rename", async () => { await p.getByLabel("Select flow test.txt").check({ force: true }); await p.getByRole("button", { name: "Move or rename" }).click(); await p.locator("dialog[open] form input[type=text]:not([aria-label])").fill("library/Shared/renamed.txt"); await p.keyboard.press("Enter"); await p.getByRole("button", { name: "renamed.txt" }).waitFor(); });
  await step("files: delete asks first", async () => { await p.getByLabel("Select renamed.txt").check({ force: true }); await p.getByRole("button", { name: "Delete" }).first().click(); await p.locator("dialog[open]").waitFor(); await p.locator("dialog[open]").getByRole("button", { name: /delete/i }).click(); await p.getByRole("button", { name: "renamed.txt" }).waitFor({ state: "detached" }); });
};
const terminal = async () => {
  const p = await tab("/terminal"), pw = p.getByLabel("Your dashboard password");
  await step("terminal: turn on", async () => { await pw.waitFor(); if (await p.getByRole("button", { name: "Turn on" }).isVisible()) { await pw.fill(PASSWORD); await p.getByRole("button", { name: "Turn on" }).click(); } await p.getByRole("button", { name: "Open", exact: true }).waitFor(); });
  await step("terminal: wrong password refused", async () => { await pw.fill("wrong"); await p.getByRole("button", { name: "Open", exact: true }).click(); await p.locator(".toasts .bad").first().waitFor(); });
  await step("terminal: runs a command as admin", async () => { await pw.fill(PASSWORD); await p.getByRole("button", { name: "Open", exact: true }).click(); await p.locator(".xterm").waitFor(); await p.waitForTimeout(1500); await p.keyboard.type("echo $((6*7))-$(whoami)\n"); await p.locator(".xterm-rows").getByText("42-admin").waitFor(); await p.getByRole("button", { name: "Close" }).click(); });
  await step("terminal: turn off", async () => { await pw.fill(PASSWORD); await p.getByRole("button", { name: "Turn off" }).click(); await p.getByText("The terminal is off").waitFor(); });
};
const share = async () => {
  const p = await tab("/share");
  await step("direct share: file reaches a browser without an account", async () => {
    await p.getByRole("button", { name: "Start a share" }).click();
    const link = (await p.locator("code.out").textContent()).trim();
    const g = watch(await (await b.newContext()).newPage(), "guest"); await g.goto(link);
    await p.getByText("Connected", { exact: true }).waitFor(); await g.getByText("Connected", { exact: true }).waitFor();
    await p.locator("input[type=file]").setInputFiles(file);
    const [d] = await Promise.all([g.waitForEvent("download"), g.getByRole("link", { name: "Save" }).click()]);
    return fs.readFileSync(await d.path(), "utf8") === "written by the flow test";
  });
};
const chat = async () => {
  const p = await tab("/ai");
  await step("ai: chat answers", async () => {
    const send = p.getByRole("button", { name: "Send" }); await p.getByLabel("Message").fill("Say hello.");
    if (!(await p.getByLabel("Message").isVisible())) return false;
    await send.click({ timeout: 8000 }); await p.locator(".talk .assistant pre").filter({ hasText: /[a-z]{2}/i }).waitFor({ timeout: 45000 });
  });
};
const viewer = async () => {
  const p = await tab("/security"), pw = "viewer password 1";
  await step("viewer: create account", async () => { await p.getByLabel("New read-only account").fill("flowviewer"); await p.locator("form").filter({ hasText: "New read-only account" }).getByLabel("Password").fill(pw); await p.getByRole("button", { name: "Add", exact: true }).click(); await p.getByText("flowviewer").first().waitFor(); });
  const ctx = await b.newContext(), v = await login(ctx, "flowviewer", pw);
  await step("viewer: sees the overview", () => v.getByRole("heading", { name: "Overview" }).waitFor());
  await step("viewer: no terminal, files or settings in the menu", async () => (await v.locator("nav[aria-label=Pages] a").filter({ hasText: /Terminal|Files|Settings|Security/ }).count()) === 0);
  await step("viewer: cannot change anything through the API", async () => { const r = await v.evaluate(() => Promise.all([["POST", "/api/apps/caddy/restart"], ["GET", "/api/files"], ["POST", "/api/power/reboot"], ["GET", "/api/accounts"]].map(([method, u]) => fetch(u, { method }).then((r) => r.status)))); return r.every((s) => s === 403) || JSON.stringify(r) === "" || Promise.reject(new Error(r.join())); });
  await step("viewer: remove account ends the session", async () => { await p.locator("li").filter({ hasText: "flowviewer" }).getByRole("button", { name: "Remove" }).first().click(); await p.locator("dialog[open]").getByRole("button").last().click(); await p.waitForTimeout(1500); return (await v.evaluate(() => fetch("/api/overview").then((r) => r.status))) === 401; });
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
    for (const [l, word, dir] of [["es", "Ajustes", "ltr"], ["ru", "Настройки", "ltr"], ["ar", "الإعدادات", "rtl"], ["zh-TW", "設定", "ltr"], ["pt-BR", "Configurações", "ltr"], ["en", "Settings", "ltr"]]) {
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
  const p = watch(await (await b.newContext()).newPage(), "setup");
  await step("a wrong password is refused", async () => { await p.goto(BASE); await p.getByLabel("User name").fill(OWNER); await p.getByLabel("Password").fill("nope"); await p.getByRole("button", { name: "Sign in" }).click(); await p.getByRole("alert").waitFor(); });
};
await Promise.all([files(), terminal(), share(), chat(), viewer(), setup(), controls()]);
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
await palette(); await filter(); await arrange(); await look();
ok("no script errors and nothing loaded from outside", !errors.length, [...new Set(errors)].join(" | "));
await b.close();
console.log(failed ? `${failed} failed` : "all passed"); process.exit(failed ? 1 : 0);
