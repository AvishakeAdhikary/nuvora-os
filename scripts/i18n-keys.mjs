// Lists the English texts of the dashboard, one JSON string per line: node scripts/i18n-keys.mjs
// scripts/i18n-check.mjs compares them with dashboard/src/lang/*.json.
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const req = createRequire(path.join(root, "dashboard/package.json"));
const { parse } = req("@vue/compiler-dom");
const { parse: js } = req("@babel/parser");
const keys = new Set(), attrs = /^(title|label|placeholder|aria-label|note|alt|text|sub|name)$/;
// Names, examples and code that stay as they are in every language.
const same = new Set(("docker run -p 8080:80 nginx:alpine|ghcr.io/name/app:1.2|/config|alloy|Immich|NotAllowedError|AbortError|https|http|ios|android|windows|mac|linux|Windows|Mac|Android|Linux|Limit|Remotes|Oled|VCC|SDA|SCL|GND|SSD1306|SH1106|nas.local|Films/New|films|Mark|Brave Search|Tavily|{\"entity_id\": \"light.kitchen\"}|Okay Nabu|Hey Jarvis|Hey Home Assistant|Okay Computer|Hey Mycroft|Alexa|Hey Nuvora, শোনো বন্ধু|OpenAI|Anthropic|Telegram|Discord|English|HD Webcam|wss|good|bad|light|dark|Panel|Meter|Line|Modal|AI|SQL|SELECT …|JSON|zip|git|Git|jpg|div|RouterLink|GPU|NPU|NuvoraOS|Kernel|Caddy|Samba|NFS|SMB|TCP|UDP|DuckDNS|Cloudflare|Whois|Home Assistant|Stalwart Mail|Avishake Adhikary|CC BY 4.0|design-language|Design:|own|delete|Ctrl K|{0} MHz|{0} ms|{0} Mbit/s|{0} {1} MB.|example.com|imap.example.com|mail.example.com|photos.example.com|aa:bb:cc:dd:ee:ff|ssh-ed25519 AAAA…|/api|/data/media/Shared|ext4|yes|{0}, 993, TLS|{0}, 465, TLS").split("|"));
const add = (s) => { s = s.replace(/\s+/g, " ").trim(); if (same.has(s) || /^(https?|rtsp):|monospace$/.test(s)) return; if (/[a-z]{2}/i.test(s.replace(/\{\d+\}/g, ""))) keys.add(s); };
const human = (s) => (/^[A-Z][a-z]/.test(s) || /[a-z] [a-z]/i.test(s)) && !/[{}<>=;]|^\/|\.vue$|^(GET|POST|PUT|DELETE|Escape|Enter|Arrow|Control|Content)|^[a-z-]+ [a-z-]+$/.test(s);
const template = (n) => { let i = 0; return n.quasis.map((q, k) => q.value.cooked + (k < n.expressions.length ? `{${i++}}` : "")).join(""); };
function code(src) {
  let t; try { t = js(src, { sourceType: "module", plugins: [] }); } catch { try { t = js(`(${src})`, { sourceType: "module" }); } catch { return; } }
  (function walk(n, up) {
    if (!n || typeof n !== "object") return;
    if (Array.isArray(n)) return n.forEach((x) => walk(x, up));
    if (n.type === "ImportDeclaration") return;
    if (n.type === "StringLiteral" && !(up?.type === "BinaryExpression" && /==/.test(up.operator)) && !(up?.type === "ObjectProperty" && (up.key === n || up.key.name === "words"))) { if (human(n.value) || (up?.type === "ConditionalExpression" && /^[a-z]+( [a-z]+)*$/.test(n.value) && n.value.length > 2)) add(n.value); }
    if (n.type === "TemplateLiteral") { const s = template(n); if (human(s.replace(/\{\d+\}/g, "x")) ) add(s); }
    for (const k in n) if (k !== "loc" && k !== "tokens" && k !== "comments") walk(n[k], n.type ? n : up);
  })(t.program, null);
}
function tree(n) {
  let run = "", i = 0;
  const end = () => { if (run) add(run); run = ""; i = 0; };
  for (const c of n.children || []) {
    if (c.type === 2) run += c.content;
    else if (c.type === 5) { run += `{${i++}}`; code(c.content.content); }
    else if (c.type === 1) { end(); for (const p of c.props) { if (p.type === 6 && attrs.test(p.name) && p.value) { if (p.name !== "name") add(p.value.content); } else if (p.type === 7 && p.exp && p.name !== "for" && !/^(class|style|key|d|points)$/.test(p.arg?.content || "")) code(p.exp.content); } if (!/^(code|pre|svg)$/.test(c.tag)) tree(c); }
  }
  end();
}
const walk = (d) => fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(path.join(d, e.name)) : [path.join(d, e.name)]));
for (const f of walk(path.join(root, "dashboard/src"))) {
  const s = fs.readFileSync(f, "utf8");
  if (f.endsWith(".vue")) { const t = s.match(/<template>([\s\S]*)<\/template>/), k = s.match(/<script setup>([\s\S]*?)<\/script>/); if (k) code(k[1]); if (t) tree(parse(t[1])); }
  else if (f.endsWith(".js") && !f.endsWith("i18n.js")) code(s);
}
for (const d of fs.readdirSync(path.join(root, "applications"))) {
  const f = path.join(root, "applications", d, "app.toml");
  if (!fs.existsSync(f)) continue;
  for (const m of fs.readFileSync(f, "utf8").matchAll(/^\s*(?:category|notice|summary|note|label|help|hint|description|warning|npu|gpu|cpu|video)\s*=\s*"((?:[^"\\]|\\.)*)"/gm)) add(JSON.parse(`"${m[1]}"`));
}
// Texts that come from the server.
for (const s of ["Interrupted by a restart", "NuvoraOS started again while this was running: {0}. Check whether it is done, and start it again if not.", "{0} free", "of {0}", "Models", "Providers", "unknown", "running", "stopped", "starting", "stopping", "available", "problem", "warning", "note", "Connect the media apps", "Connect the voice assistant", "Install system update", "Download and install system update", "Set up the mail server", "Speak", "Test the hardware", "Back up {0}", "Deploy {0}", "Install {0}", "Remove {0}", "Restore {0}", "Update {0}", "Download {0}", "Move {0} to {1}", "Move the media library", "Move {0}", "Change {0}", "{0} was left out: it does not apply here", "{0} was left out: containers get no rights on this machine", "{0} was left out: it is not a number", "{0} was left out: there is no Docker here, and access to it would mean control over everything", "Port {0} is open to your whole network, not only to {1}", "Port {0} is reserved for this system, so {1} was chosen", "The time zone is set by this system", "{0} is not used. The app gets a folder of its own for {1}, or choose the media library", "{0} looks like a file. Only folders can be connected", "{0} can also be written to", "{0} has no value yet. Fill it in below", "Every port has to be listed: add those that you need", "The app gets a network of its own. List every port that it needs", "{0} is called {1} here. Other containers have to use this name", "{0}: the finished image is used, nothing is built", "{0}: add the variables of its env_file below", "The containers share one network. Two of them cannot listen on the same port inside", "The drive {0} is not connected. It holds: {1}.", "Disk memory is switched on, but its drive is not connected.", "The remote drive {0} is not connected: {1}.", "the server does not answer", "there is no server with this name in your network", "the server cannot be reached, or this service is off there", "the server has another identity than before. If you did not set it up again, somebody may be pretending to be it", "the server refuses. Check the user name, the password and who may use this folder", "the server has no such folder", "the server does not support what was asked for. Older devices cannot encrypt SMB", "Routine {0}", "{0}: done", "{0} ago", "{0} d {1} h", "{0} min", "{0} jobs", "The stored passwords belong to another board. Enter the recovery key.", "{0} is at {1} °C. The board slows down from 75 °C.", "{0} is {1}% full.", "Only {0} MB of memory is available.", "{0} has failed.", "An update is ready. Restart to use it.", "The last update did not start, so slot {0} was left and the previous version restored.", "No backup schedule is set.", "The log of changes was altered from outside.", "New browser signed in as {0}", "Somebody knows the password of {0}", "Many wrong passwords for {0}", "This machine has no NPU that is ready for use.", "The model for the NPU is not installed.", "The NPU did not finish the test.", "The NPU failed the test.", "The NPU failed the test: {0}", "The model is being tested on the GPU.", "No driver for the GPU was found.", "The model failed its test on the GPU.", "This machine has no video engine that is ready for use."]) add(s);
export const all = [...keys];
if (process.argv[1] === fileURLToPath(import.meta.url)) console.log(all.map((k) => JSON.stringify(k)).join("\n"));
