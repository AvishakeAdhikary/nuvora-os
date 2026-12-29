// The preview: answers the dashboard's requests with sample data, so that it can be tried without a server.
// `npm run demo` in this folder, or preview.cmd in the folder above. Nothing here is part of NuvoraOS itself.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "../..");
const now = () => Math.floor(Date.now() / 1000), MB = 1 << 20, GB = 1024 ** 3;

/** The parts of an app.toml that the dashboard shows. Enough TOML for our own files, not for others. */
function manifest(id) {
  const app = { id, path: "", tcp: [], udp: [], notice: "", accept: "", settings: [], services: [], disk_mb: 0, local: false };
  let at = app, block = false;
  for (const line of fs.readFileSync(path.join(root, "applications", id, "app.toml"), "utf8").split(/\r?\n/)) {
    if (block) { block = !line.includes("'''"); continue; }
    const head = line.match(/^\[+([a-z.]+)\]+$/)?.[1];
    if (head) {
      if (head === "setting") app.settings.push((at = { default: "", choices: [], secret: false, required: false, note: "", advanced: false, device: false, blocked: {} }));
      else if (head === "setting.blocked") at = app.settings.at(-1).blocked;
      else if (head === "service") app.services.push((at = {}));
      else at = {};
      continue;
    }
    const m = line.match(/^([a-z_0-9]+) = (.*)$/);
    if (!m) continue;
    if ((m[2].match(/'''/g) || []).length === 1) { block = true; continue; }
    if (m[1] === "login") { app.has_login = true; continue; }
    try { at[m[1]] = JSON.parse(m[2]); } catch { /* a table or literal string, which the pages do not need */ }
  }
  return app;
}
const list = fs.readdirSync(path.join(root, "applications")).filter((d) => fs.existsSync(path.join(root, "applications", d, "app.toml"))).map(manifest);
list.push({ id: "own-recipes", name: "Recipes", category: "Your own", summary: "A cookbook for the family.", method: "container", licence: "", website: "", port: 8090, path: "", tcp: [], udp: [], ram_mb: [0, 0], disk_mb: 0, version: "3f1c09ab77de", settings: [], services: [{ name: "web" }, { name: "store" }] });
const recipes = { app: { id: "own-recipes", name: "Recipes", summary: "A cookbook for the family.", port: 8090, ports: [{ host: 8090, to: 80, udp: false }], registry_user: "", registry_password: "", parts: [
  { name: "web", image: "ghcr.io/example/recipes:2.1", command: [], args: [], workdir: "", user: "", memory_mb: 256, env: { DB_HOST: "store", DB_PASSWORD: "" }, folders: [{ name: "Recipes", path: "/photos", media: true }], after: ["store"] },
  { name: "store", image: "docker.io/library/postgres:17-alpine", command: [], args: [], workdir: "", user: "", memory_mb: 0, env: { POSTGRES_PASSWORD: "" }, folders: [{ name: "db", path: "/var/lib/postgresql/data", media: false }], after: [] }] }, hidden: ["web.DB_PASSWORD", "store.POSTGRES_PASSWORD"] };
const here = { "own-recipes": 141, caddy: 34, samba: 41, jellyfin: 412, homeassistant: 690, voice: 910, llama: 780, "npu-vision": 88, searxng: 168, adguard: 96, n8n: 310, vaultwarden: 58, syncthing: 74 };
const version = JSON.parse(fs.readFileSync(path.join(root, "dashboard/package.json"), "utf8")).version;
const inst = Object.fromEntries(Object.keys(here).map((id) => [id, { version: list.find((a) => a.id === id)?.version, enabled: true, previous: null, auto_update: false, outdated: false, gate: ["syncthing", "adguard"].includes(id) ? 2 : 0, settings: {} }]));
inst.voice.settings = { language: "en", voice: "kristin", wake_words: "Hey Nuvora, Shuno Bondhu" };
const imported = { app: { ...recipes.app, id: "", name: "Recipes" }, notes: ["--privileged was left out: containers get no rights on this machine", "Port 80 is reserved for this system, so 8080 was chosen"] };
const off = new Set(["n8n"]);
const unit = (a, s) => ({ unit: `nuvora-app-${a.id}-${s.name}.service`, description: `${a.name} (${s.name})`, state: off.has(a.id) ? "inactive" : "active", detail: off.has(a.id) ? "dead" : "running", memory: off.has(a.id) ? null : Math.round((here[a.id] || 60) * MB / (a.services.length || 1)), restarts: 0, result: "success", since: 93000, boot: "static", cpu_seconds: 41 });
const app = (a) => {
  const i = inst[a.id], services = i ? a.services.filter((s) => s.name).map((s) => unit(a, s)) : [];
  return { ...a, has_login: !!a.has_login, has_data: a.method !== "system", services, installed: i || null, state: !i ? "available" : off.has(a.id) ? "stopped" : "running", memory: services.reduce((n, s) => n + (s.memory || 0), 0) };
};

const wave = (t, base, swing, step = 60) => Math.max(0, base + Math.sin(t / step) * swing + Math.sin(t / (step / 7.3)) * swing * 0.4);
const point = (t) => ({ time: t, cpu: wave(t, 17, 9), memory: wave(t, 46, 1.5, 300), npu: Math.max(0, wave(t, 6, 14, 25) - 6), rx: wave(t, 260e3, 210e3, 40), tx: wave(t, 90e3, 80e3, 50), read: wave(t, 700e3, 900e3, 35), write: wave(t, 240e3, 200e3, 30), temperature: wave(t, 52, 3, 200) });
const chip = (name, driver, mhz, max, governors, speeds, load) => ({ driver, present: true, mhz, max_mhz: max, load, governor: governors[0], governors, speeds });
const gpu = () => chip("gpu", "panfrost", 200, 800, ["simple_ondemand", "performance", "powersave", "userspace"], [200, 300, 400, 600, 700, 800], Math.round(wave(now(), 3, 4)));
const npu = () => chip("npu", "RKNPU", 600, 900, ["rknpu_ondemand", "performance", "powersave", "userspace"], [200, 297, 400, 600, 700, 800, 900], null);
function live() {
  const t = now(), p = point(t), total = 7.71 * GB, used = total * p.memory / 100;
  const core = [0, 1, 2, 3].map((i) => Math.min(100, wave(t + i * 17, p.cpu, 8, 20)));
  return {
    point: p, cores: core, hostname: "nuvora", version, board: "Radxa ZERO 3E", kernel: "6.1.84-10-rk2410-nocsf", slot: "a", uptime: 372840 + (t % 86400), reboot_needed: false,
    cpu: { model: "Cortex-A55", cores: 4, governor: state.tuning.governor || "schedutil", governors: ["conservative", "ondemand", "userspace", "powersave", "performance", "schedutil"], min_mhz: 408, max_mhz: 1608, speeds: [408, 600, 816, 1104, 1416, 1608], mhz: core.map((c) => (c > 25 ? 1608 : c > 16 ? 1104 : 816)), load: [0.82, 0.74, 0.69] },
    memory: { total, available: total - used, free: total * 0.2, cached: total * 0.31, buffers: 40 * MB, pressure: 0.1, swap_total: 3.85 * GB, swap_free: 3.62 * GB, cma_total: 256 * MB, cma_free: 201 * MB, zram: { disk: 3.85 * GB, stored: 235 * MB, compressed: 71 * MB, algorithm: "zstd" } },
    space: { data: { total: 113 * GB, available: 71 * GB, files_total: 7e6, files_free: 6.6e6 }, system: { total: 3.9 * GB, available: 2.1 * GB, files_total: 262144, files_free: 190000 } },
    temperatures: [{ name: "Processor", celsius: p.temperature, trips: [["passive", 85], ["critical", 115]] }, { name: "GPU", celsius: p.temperature - 1.8, trips: [["critical", 115]] }], throttling: [],
    pressure: { cpu: 0.8, io: 0.4 }, gpu: gpu(), npu: { load: Math.round(p.npu), engine: npu() }, disks: [{ name: "mmcblk1", busy: 3, read: p.read, write: p.write }], network: [{ name: "end0", up: true, speed_mbps: 1000, rx: p.rx, tx: p.tx }],
  };
}

/** The stored reference pictures of the display, one after the other, in the display's own format. */
function picture() {
  const name = ["address", "load", "storage", "apps"][Math.floor(Date.now() / 6000) % 4], rows = fs.readFileSync(path.join(root, `core/panel/pictures/${name}.txt`), "utf8").split("\n").map((r) => [...r]), b = Buffer.alloc(1024);
  for (let y = 0; y < 64; y++) for (let x = 0; x < 128; x++) if (("█" + (y % 2 ? "▄" : "▀")).includes(rows[y >> 1]?.[x] || " ")) b[(y >> 3) * 128 + x] |= 1 << (y & 7);
  return b.toString("hex");
}
const state = { jobs: {}, off: [], remotes: [{ remote: { dir: "nas", kind: "smb", host: "nas.local", port: 0, folder: "Films", user: "owner", domain: "", host_key: "", read_only: false, encrypt: true, library: true }, state: { on: true, error: null, space: { total: 3600 * GB, available: 1240 * GB } } }, { remote: { dir: "workshop", kind: "sftp", host: "192.168.1.31", port: 0, folder: "", user: "owner", domain: "", host_key: "x", read_only: true, encrypt: true, library: false }, state: { on: false, error: "the server does not answer", space: null } }],
  places: { immich: "films" }, memory: { on: true, place: "drive:films", size_mb: 2048 }, panel: { on: true, pages: [], seconds: 6, brightness: 60, night_from: 0, night_to: 0, chip: "auto", flip: false },
  tuning: { governor: "", reboot_at: "", reboot_days: "", log_in_memory: false, cpu_min_mhz: 0, cpu_max_mhz: 0, gpu_governor: "", gpu_max_mhz: 0, npu_governor: "", npu_max_mhz: 0, kernel: {} },
  ui: { theme: "dark", nav: "full", lang: "", widgets: ["alerts", "gauges", "graphs", "apps", "server"] },
  agent: { on: true, provider: "Claude", prompt: "", steps: 8, max_tokens: 1000, seconds: 90, temperature: null, turns: 10, home: true, home_all: false, web: true, search: { kind: "", url: "", key: "", key_set: false }, fallback: true, off: [], server: true, server_act: false, notes: true, servers: [],
    commands: [{ phrases: ["good night", "শুভ রাত্রি"], kind: "service", text: "scene.turn_on", data: { entity_id: "scene.night" }, reply: "Sleep well." }, { phrases: ["restart {app}"], kind: "app", text: "restart {app}", data: null, reply: "" }] },
  notes: ["The bedroom lamp is called Moon."],
  providers: [{ name: "Claude", url: "https://api.anthropic.com/v1", model: "claude-sonnet-5-6", api: "anthropic", key_set: true }],
  own: { "Hey Nuvora": true }, tweaks: {}, jobs: [],
  files: { "config/caddy/extra.conf": "# Extra lines for the web server\nlog_level = info\napi_token = ‹hidden 1›\nworkers = 2\n" },
};
const kernel = [["vm.swappiness", 0, 200, 100], ["vm.page-cluster", 0, 5, 0], ["vm.vfs_cache_pressure", 1, 1000, 100], ["vm.dirty_ratio", 1, 90, 20], ["vm.dirty_background_ratio", 1, 80, 10], ["vm.dirty_expire_centisecs", 100, 60000, 3000], ["vm.dirty_writeback_centisecs", 100, 60000, 500], ["vm.min_free_kbytes", 4096, 262144, 22528], ["net.core.somaxconn", 128, 65535, 4096], ["net.core.rmem_max", 65536, 67108864, 212992], ["net.core.wmem_max", 65536, 67108864, 212992], ["net.ipv4.tcp_fastopen", 0, 3, 1], ["net.ipv4.tcp_keepalive_time", 60, 86400, 7200], ["fs.inotify.max_user_watches", 8192, 4194304, 262144]];
const last = { engine: [2.6, 0.61], engine_indic: [2.9, 0.88], engine_voice: [3.1, 0.92], engine_wake: null, video: null };
function devices() {
  return {
    chip: [{ id: "npu", present: true, load: live().npu.load }, { id: "gpu", present: true, load: gpu().load }, { id: "video", present: true, load: null }, { id: "cpu", present: true, load: Math.round(live().point.cpu) }],
    jobs: list.flatMap((a) => a.settings.filter((s) => s.device).map((s) => {
      const choice = inst[a.id]?.settings[s.key] || s.default, best = a.id === "llama" ? "cpu" : s.choices.includes("npu") ? "npu" : "video";
      return { app: a.id, app_name: a.name, running: !!inst[a.id] && !off.has(a.id), installed: !!inst[a.id], key: s.key, label: s.label, note: s.note, choices: s.choices, blocked: s.blocked, choice, on: inst[a.id] ? (choice === "auto" ? best : choice) : null, why: null, last: a.id === "voice" && last[s.key] ? { sound_s: last[s.key][0], took_s: last[s.key][1] } : null };
    })),
  };
}
let id = 0;
const events = new Set();
const tell = (kind, v) => { for (const r of events) r.write(`event: ${kind}\ndata: ${JSON.stringify(v)}\n\n`); };
/** Work that takes a moment, with progress like the real thing. */
function job(title, subject, done) {
  const j = { id: ++id, title, subject, state: "running", message: "Preview: nothing really happens", percent: 0, started: now(), result: null };
  state.jobs.unshift(j); tell("job", j);
  const t = setInterval(() => { j.percent += 20; if (j.percent >= 100) { clearInterval(t); Object.assign(j, { percent: 100, state: "done", message: "" }); done?.(); } tell("job", j); }, 500);
  return { job: j.id };
}
const AREAS = ["apps", "files", "storage", "backups", "network", "sites", "home", "ai", "system", "logs", "updates", "users", "terminal"], every = { owner: true, areas: Object.fromEntries(AREAS.map((a) => [a, 2])), apps: {} };
const user = { user: "owner", role: "admin", rights: every, must_change: false, setup: false, hostname: "nuvora", locale: null };
const logs = (n) => Array.from({ length: n }, (_, i) => ({ time: Date.now() - (n - i) * 41000, level: i % 13 === 4 ? 4 : 6, from: ["nuvorad.service", "nuvora-app-jellyfin-server.service", "nuvora-app-voice-speech.service", "nuvora-helper.service"][i % 4], text: ["Dashboard is ready", "Playback started: direct play, H.264 1080p", "recognised 2.6 s of speech in 0.61 s", "audio: 1 microphone, 2 outputs"][i % 4] }));
const smart = { attributes: null, hours: 2140, kind: "disk", message: null, model: "Sample SSD 1 TB", passed: true, serial: null, temperature: 34 };
const drive = (name, over) => ({ name, path: "/dev/" + name, type: "disk", size: 0, model: null, label: null, fstype: null, mountpoints: [null], partlabel: null, partuuid: null, rm: false, ro: false, space: null, system: false, tran: null, children: null, ...over });

const GET = {
  me: () => user, ui: () => state.ui, vault: () => ({ bound: true, locked: false }), overview: live, jobs: () => state.jobs,
  alerts: () => [{ level: "info", page: "backups", title: "No backup schedule is set." }],
  history: (q) => { const t = now(), [n, s] = q.get("range") === "day" ? [288, 300] : [300, 2]; return Array.from({ length: n }, (_, i) => point(t - (n - i) * s)); },
  hardware: () => ({ ...live(), interfaces: [], gpu: { engine: gpu(), nodes: ["card0", "card1", "renderD128"] }, npu: { driver: "RKNPU driver: v0.9.8", engine: npu(), load: live().npu.load, runtime: true }, tests: null,
    video: { mpp: true, rga: true, rga_load: null, sessions: null, blocks: ["Video decoder (RKVDEC2)", "Video encoder (RKVENC2)", "Video decoder (VDPU)", "JPEG and VP8 encoder (VEPU2)", "JPEG decoder", "2D graphics (RGA2)", "Deinterlacer (IEP2)"].map((b) => [b, true]) } }),
  services: () => [...list.filter((a) => inst[a.id]).flatMap((a) => app(a).services), ...["nuvorad", "nuvora-helper", "ssh", "nftables", "systemd-networkd", "systemd-resolved", "systemd-timesyncd"].map((u, i) => ({ unit: u + ".service", description: u, state: "active", detail: "running", memory: (9 + i * 4) * MB, restarts: 0, result: "success", since: 93000, boot: "enabled", cpu_seconds: 12 }))],
  storage: () => ({ samba: true, nfs: false, shares: [{ name: "Media", path: "/data/media", writable: true, smb: true, nfs: "" }], drives: [
    drive("mmcblk1", { size: 128 * GB, model: "microSD card", system: true, tran: "mmc", children: [drive("mmcblk1p5", { type: "part", size: 118 * GB, fstype: "ext4", label: "data", mountpoints: ["/data"], at: "/data", space: live().space.data, system: true })] }),
    drive("sda", { size: 931 * GB, model: smart.model, tran: "usb", rm: true, pttype: "gpt", gap: 231 * GB, children: [drive("sda1", { type: "part", size: 700 * GB, fstype: "ext4", label: "films", uuid: "films", partuuid: "p1", mountpoints: ["/media/films"], at: "/media/films", kept: true, behind: 231 * GB, memory_max_mb: 16384, holds: Object.keys(state.places), space: { total: 689 * GB, available: 402 * GB } })] })],
    places: state.places, apps: Object.keys(inst), missing: [], library: "/data/media", card_unused: 0, memory: { saved: state.memory, now: state.memory.on ? { size: state.memory.size_mb * MB, used: 212 * MB } : null, smallest_mb: 128, card_max_mb: 4096 } }),
  panel: () => ({ saved: state.panel, running: state.panel.on, frame: state.panel.on ? picture() : null, error: null }),
  "storage/smart/sda": () => smart, "storage/remote": () => state.remotes,
  settings: () => ({ https: { fingerprint: Array(32).fill("5E").join(":"), plain_programs: false }, hostname: "nuvora", timezone: "Asia/Dhaka", timezones: Intl.supportedValuesOf("timeZone"), locale: null, governor: "schedutil", governors: live().cpu.governors, notify: { kind: "", url_set: false }, ssh_keys: [], tuning: state.tuning,
    tunable: { cpu: live().cpu, gpu: gpu(), npu: npu(), kernel: kernel.map(([name, min, max, n]) => ({ name, min, max, now: state.tuning.kernel[name] ?? n })) } }),
  updates: () => ({ version, commit: "preview", repo: "AvishakeAdhikary/nuvora-os", slot: "a", slots: { good: "a" }, failed_slot: null, other_available: true, token: false, waiting: null }),
  apps: () => list.map(app), "own/own-recipes": () => recipes,
  "ai/places": () => ({ servers: ["attic"], providers: state.providers, jobs: ["engine", "engine_indic", "engine_voice", "engine_wake", "vision"].map((job) => ({ job, here: true, home: true, missing: false, kinds: job === "engine_wake" ? ["server"] : job === "vision" ? ["server", "provider"] : ["server", "provider", "wyoming"], place: state.jobs[job] || { kind: "", to: "", model: "", voice: "", fallback: false }, last: state.jobs[job]?.kind ? { ok: true, at: now() - 420 } : null })) }),
  backups: () => ({ dest: "", error: null, schedule: null, autoupdate: null, last: null, files: [{ app: "vaultwarden", file: "vaultwarden.tar.zst", size: 2.4 * MB, time: now() - 86400 }, { app: "homeassistant", file: "homeassistant.tar.zst", size: 96 * MB, time: now() - 90000 }] }),
  cameras: () => ({ installed: false, cameras: [] }), "camera-watch": () => ({ events: [], ready: true, watch: {} }),
  homeassistant: () => ({ homeassistant: true, voice: true, error: null, status: { healthy: true, supervisor: "2026.12.4", unhealthy: [], apps: [{ name: "File editor", slug: "editor", version: "5.8.0", state: "started" }] } }),
  ai: () => ({ servers: ["attic"], npu: { installed: true, ready: true }, providers: state.providers, local: { installed: true, ready: true, model: "qwen2.5-0.5b-instruct-q4_k_m.gguf", models: [{ file: "qwen2.5-0.5b-instruct-q4_k_m.gguf", size: 491400032 }], suggested: [{ file: "qwen2.5-0.5b-instruct-q4_k_m.gguf", mb: 490, name: "Qwen2.5 0.5B Instruct", note: "Fastest. Good for short summaries.", url: "" }, { file: "qwen2.5-1.5b-instruct-q4_k_m.gguf", mb: 1120, name: "Qwen2.5 1.5B Instruct", note: "Better answers at about a third of the speed.", url: "" }] } }),
  agent: () => ({ settings: state.agent, notes: state.notes, search_ready: true, homeassistant: true, search_app: true }),
  "agent/tools": () => ({ problems: [], home: { installed: true, allowed: true, ok: true, tools: 18, resources: 1, prompts: 1, error: null }, tools: [["home_status", "The state of lights, sensors and everything else in Home Assistant"], ["web_search", "Search the web"], ["web_read", "Read a page"], ["server_status", "Readings and app states of this server"], ["note_save", "Remember something for later"]].map(([name, description]) => ({ name, description, on: !state.off.includes(name), from: name === "home_status" ? "Home Assistant" : "NuvoraOS" })) }),
  "agent/runs": () => [{ time: now() - 640, from: "voice", question: "Will it rain tomorrow in Kolkata?", answer: "No rain is expected tomorrow. It will be 24 degrees and sunny.", ok: true, ms: 4100, steps: [{ tool: "web_search", args: "{\"query\":\"weather Kolkata tomorrow\"}", result: "Sample result", ok: true, ms: 800 }] }],
  devices, "voice/wake": () => ({ installed: true, running: true, words: (inst.voice?.settings.wake_words || "").split(",").map((w) => w.trim()).filter(Boolean).map((word) => ({ word, own: !!state.own[word] })), settings: { wake: "okay_nabu", wake_words: "", wake_level: "normal", ...inst.voice?.settings }, listening: true, last: { word: "Hey Nuvora", at: now() - 512, accepted: true }, error: null }),
  mine: () => ({ access: { login: "owner", keys: [], shell: true, files: 2, drive: false, samba: true }, second: { code: true, backup: 9, required: false, passkeys: [{ id: 1, name: "iPhone", host: "nuvora.local", created: now() - 9e5, seen: now() - 7200 }] }, tokens: [{ id: 1, name: "backup script", scope: "read", created: now() - 9e6, seen: now() - 3600, expires: now() + 5e6 }, { id: 2, name: "old phone", scope: "ai", created: now() - 9e6, seen: null, expires: now() - 5000 }], sessions: [{ id: "a", user: "owner", address: "192.168.1.20", agent: "Sample browser", created: now() - 9000, seen: now(), current: true }] }),
  accounts: () => ({ areas: AREAS, users: [{ id: 1, name: "owner", groups: [1], owner: true, second: true, yours: true, disabled: false, must_change: false }, { id: 2, name: "mira", groups: [3, 5], yours: true, disabled: false, must_change: false }, { id: 3, name: "guest", groups: [4], yours: true, disabled: true, must_change: false }],
    groups: [{ id: 1, name: "Owner", kind: "owner", rights: every, yours: true }, { id: 2, name: "Manager", kind: "manager", yours: true, rights: { areas: { ...every.areas, users: 0, terminal: 0, logs: 1 }, apps: {} } }, { id: 3, name: "Member", kind: "member", yours: true, rights: { areas: { apps: 1, files: 2, home: 2, ai: 1 }, apps: {} } }, { id: 4, name: "Viewer", kind: "viewer", yours: true, rights: { areas: { apps: 1, system: 1 }, apps: {} } }, { id: 5, name: "Film night", kind: "", yours: true, rights: { areas: {}, apps: { jellyfin: 2 } } }],
    tokens: [{ id: 1, name: "backup script", scope: "read", user: "owner" }], sessions: [{ id: "a", user: "owner", address: "192.168.1.20", agent: "Sample browser", created: now() - 9000, seen: now(), current: true }] }),
  "audit/check": () => ({ altered_at: null }),
  audit: () => [{ action: "POST /login", address: "192.168.1.20", status: 200, time: now() - 9000, who: "owner" }],
  audio: () => ({ on: true, wanted: true, users: ["voice", "homeassistant"], adapters: [{ name: "hci0", mac: "00:00:5E:00:53:01", label: "USB Bluetooth" }], speakers: [{ mac: "00:00:5E:00:53:10", name: "Kitchen speaker", paired: true, connected: true, battery: 78, signal: null, adapter: "hci0" }],
    outputs: [{ name: "kitchen", label: "Kitchen speaker", bluetooth: true, default: true, muted: false, volume: 62, state: "idle" }, { name: "usb", label: "USB speaker", bluetooth: false, default: false, muted: false, volume: 80, state: "idle" }], inputs: [{ name: "mic", label: "USB microphone", bluetooth: false, default: true, muted: false, volume: 90, state: "running" }] }),
  cluster: () => [], ddns: () => ({ name: "", provider: "", status: null, token_set: false, zone: "" }), wol: () => [], deployments: () => ({ memory_max_mb: 7782, deployments: [], runtimes: ["static", "node", "python", "go", "php", "bun", "deno"] }), documents: () => [], routines: () => [], "sites/requests": () => [],
  sites: () => ({ caddy: true, email: "", sites: [] }), mail: () => ({ installed: false }), "mail/dns": () => ({ address: [], port25: true, records: [], reverse: "", reverse_ok: true }), "mail-account": () => ({ host: "", port: 0, user: "", password_set: false }),
  files: (q) => (q.get("path") ? { path: q.get("path"), space: live().space.data, entries: [["Movies", 1], ["Music", 1], ["Photos", 1], ["Shared", 1], ["Shopping list.txt", 0]].map(([name, dir]) => ({ name, dir: !!dir, link: false, size: dir ? 4096 : 312, time: now() - 50000 })) } : { roots: [{ name: "mine", label: "My files", private: true }, { name: "library", label: "Media library", space: live().space.data }] }),
  inbox: () => [{ id: 2, kind: "routine", title: "Morning briefing", body: "Processor 14%, memory 46%, 51 °C. No alerts.", read: true, time: now() - 22000 }, { id: 1, kind: "test", title: "NuvoraOS test", body: "Notifications work.", read: true, time: now() - 90000 }],
  logs: () => logs(80), terminal: () => ({ enabled: false }),
  network: () => ({ addresses: [{ ifname: "end0", address: "00:00:5e:00:53:20", operstate: "UP", mtu: 1500, flags: ["UP"], addr_info: [{ family: "inet", local: "192.168.1.50", prefixlen: 24, scope: "global", dynamic: true }] }], interfaces: [{ name: "end0", mac: "00:00:5e:00:53:20", up: true, speed_mbps: 1000, rx_bytes: 9.1 * GB, tx_bytes: 21.4 * GB, rx_errors: 0, tx_errors: 0, wireless: false }], dns: ["192.168.1.1"], routes: [{ dst: "default", gateway: "192.168.1.1", dev: "end0", flags: [], protocol: "dhcp", metric: 1024 }], neighbours: [], listening: [{ address: "0.0.0.0", port: 22, proto: "tcp" }, { address: "0.0.0.0", port: 80, proto: "tcp" }], firewall: { rules: [], forwards: [] }, pending: false, saved: { address: null, gateway: null, dns: [] } }),
};
function change(method, p, b, q) {
  const [a, x, y] = p.split("/");
  if (p === "ui") return Object.assign(state.ui, b), {};
  if (p === "logout") return (user.user = null), {};
  if (p === "login") return (user.user = b.name || "owner"), {};
  if (p === "agent") return Object.assign(state.agent, b), {};
  if (p === "ai/places") return (state.jobs[b.job] = b.place), {};
  if (p === "ai/places/test") return { ms: 640, heard: b.job.startsWith("engine") && b.job !== "engine_voice" && b.job !== "engine_wake" ? "Turn on the light." : null };
  if (p === "own/import") return imported;
  if (p === "own") return { id: "own-recipes", job: job(b.id ? "Change Recipes" : "Install Recipes", "own-recipes").job };
  if (a === "own" && y === "check") return { newer: false };
  if (p === "agent/tools") return (state.off = state.off.filter((n) => n !== b.name).concat(b.on ? [] : [b.name])), {};
  if (p === "agent/notes") return (state.notes = b), {};
  if (p === "agent/try") { const c = state.agent.commands.find((c) => c.phrases.some((f) => f.split(" ")[0].toLowerCase() === (b.text || "").split(" ")[0].toLowerCase())); return c ? { kind: c.kind, text: c.text, slots: {} } : { kind: "model" }; }
  if (p === "ai/providers") return (state.providers = b.map((v) => ({ ...v, key: "", key_set: !!v.key || !!state.providers.find((o) => o.name === v.name)?.key_set }))), {};
  if (p === "ai/providers/models") return ["claude-haiku-5-5", "claude-opus-5-6", "claude-sonnet-5-6"];
  if (p === "panel") return (state.panel = b), { restart: false };
  if (p === "storage/remote-identity") return { host_key: "ssh-ed25519 sample", fingerprint: "SHA256:samplesamplesamplesamplesamplesamplesample", own_key: "ssh-ed25519 AAAAsample nuvoraos" };
  if (p === "storage/remote") return state.remotes = [...state.remotes.filter((r) => r.remote.dir !== b.remote.dir), { remote: b.remote, state: { on: true, error: null, space: { total: 900 * GB, available: 500 * GB } } }], {};
  if (a === "storage" && x === "remote" && method === "DELETE") return state.remotes = state.remotes.filter((r) => r.remote.dir !== y), {};
  if (p === "storage/memory") return (state.memory = b.memory), {};
  if (p === "storage/move") { if (b.device) state.places[b.what] = "films"; else delete state.places[b.what]; return job("Move " + b.what, b.what); }
  if (p === "devices") return ((inst[b.app] ||= { settings: {} }).settings[b.key] = b.value), {};
  if (p === "voice/wake/teach") return (state.own[b.word] = true), { heard: true };
  if (p === "voice/wake/forget") return delete state.own[b.word], {};
  if (p === "settings") { if (b.tuning) state.tuning = b.tuning; return {}; }
  if (p === "hardware/test") return job("Test the hardware", "hardware");
  if (a === "apps" && y === "advanced") return (state.tweaks[`${x}/${b.service}`] = b.tweak), {};
  if (a === "apps" && y === "file") return (state.files[b.path] = b.text), {};
  if (a === "apps" && y === "settings") { const i = inst[x]; if (i) { Object.assign(i.settings, b.settings); i.auto_update = b.auto_update ?? i.auto_update; } return {}; }
  if (a === "apps" && y === "login") return { username: "admin", password: "sample-password" };
  if (a === "apps" && y) {
    const m = list.find((v) => v.id === x), title = `${y[0].toUpperCase()}${y.slice(1)} ${m?.name}`;
    return job(title, x, () => { if (y === "install") inst[x] = { version: m.version, enabled: true, previous: null, auto_update: false, outdated: false, settings: b.settings || {} }; if (y === "remove") delete inst[x]; if (y === "stop" || y === "disable") off.add(x); if (y === "start" || y === "enable" || y === "restart") off.delete(x); });
  }
  if (a === "power") return { error: 1 };
  return {};
}
async function chat(res, b) {
  res.writeHead(200, { "content-type": "text/event-stream" });
  const say = (v) => res.write(`data: ${JSON.stringify(v)}\n\n`), wait = (ms) => new Promise((r) => setTimeout(r, ms));
  if (b.tools) { await wait(900); say({ tool: { tool: "web_search", args: "{\"query\":\"sample\"}", result: "3 sample results", ok: true, ms: 900 } }); }
  for (const w of "This is a sample answer. The preview has no language model, so it says the same thing every time.".split(/(?<= )/)) { say({ choices: [{ delta: { content: w } }] }); await wait(45); }
  res.end("data: [DONE]\n\n");
}
const RIBBON = `<div style="position:fixed;z-index:99;inset-inline-start:50%;translate:-50% 0;bottom:.6rem;padding:.35rem .8rem;border-radius:99px;font:600 .72rem system-ui;background:#f5c542;color:#1a1400;pointer-events:none;white-space:nowrap" translate="no">Preview with sample data. No server behind it.</div>`;

export default function demo() {
  return {
    name: "nuvora-demo",
    transformIndexHtml: (h) => h.replace("</body>", RIBBON + "</body>"),
    configureServer(s) {
      setInterval(() => tell("live", live()), 2000).unref();
      s.middlewares.use(async (req, res, next) => {
        if (!req.url.startsWith("/api/")) return next();
        const u = new URL(req.url, "http://x"), p = decodeURIComponent(u.pathname.slice(5));
        const send = (code, v) => { res.writeHead(code, { "content-type": "application/json" }); res.end(JSON.stringify(v)); };
        if (p === "events") {
          res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store" });
          res.write(`event: live\ndata: ${JSON.stringify(live())}\n\n`);
          events.add(res); req.on("close", () => events.delete(res));
          return;
        }
        const parts = []; for await (const c of req) parts.push(c);
        let b = {}; try { b = JSON.parse(Buffer.concat(parts).toString() || "{}"); } catch { /* a file */ }
        if (req.method === "GET") {
          const [a, x, y] = p.split("/"), m = a === "apps" && list.find((v) => v.id === x);
          if (m && y === "advanced") return send(200, { max: { memory_mb: 7782, cpu_percent: 400, cores: 4, swap_mb: 3891 }, services: m.services.filter((v) => v.name).map((v) => ({ name: v.name, memory_mb: v.memory_mb || 0, tweak: { memory_mb: 0, cpu_percent: 0, cpu_weight: 0, io_weight: 0, nice: 0, cores: "", env: {}, ...state.tweaks[`${x}/${v.name}`] } })) });
          if (m && y === "files") return send(200, Object.keys(state.files));
          if (m && y === "file") return send(200, { text: state.files[u.searchParams.get("path")] || "", hidden: 1, mark: "x" });
          if (m && y === "databases") return send(200, []);
          return GET[p] ? send(200, GET[p](u.searchParams)) : send(404, { error: "The preview has no sample data for this." });
        }
        if (p === "ai/chat") return chat(res, b);
        if (p.startsWith("power/")) return send(400, { error: "This is only the preview. There is nothing to switch off." });
        send(200, change(req.method, p, b, u.searchParams));
      });
    },
  };
}
