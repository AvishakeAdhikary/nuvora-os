// Turns the logo into the character animation of the text console: node scripts/bake-console.mjs [--show]
// Result: core/console/src/frames.txt, which is compiled into nuvora-console. Nothing is drawn on the device.
// Every character is two points above each other. scripts/logo.mjs only uses M, L, H, V, C and Z.
import fs from "node:fs";
const root = new URL("..", import.meta.url), svg = fs.readFileSync(new URL("branding/logo-dark.svg", root), "utf8");
const attr = (t, n) => new RegExp(` ${n}="([^"]*)"`).exec(t)?.[1];
function path(d) {
  const out = []; let at = [0, 0], cmd = "M", first;
  const t = d.match(/[A-Z]|-?[\d.]+/g); let i = 0;
  const num = () => +t[i++];
  while (i < t.length) {
    if (/[A-Z]/.test(t[i])) { cmd = t[i++]; if (cmd === "Z") out.at(-1).push(out.at(-1)[0]); continue; }
    if (cmd === "M") { at = [num(), num()]; out.push([at]); continue; }
    if (cmd === "L") at = [num(), num()]; else if (cmd === "H") at = [num(), at[1]]; else if (cmd === "V") at = [at[0], num()];
    else { const a = at, b = [num(), num()], c = [num(), num()], e = [num(), num()]; for (let k = 1; k < 12; k++) { const s = k / 12, u = 1 - s; out.at(-1).push([0, 1].map((j) => u ** 3 * a[j] + 3 * u * u * s * b[j] + 3 * u * s * s * c[j] + s ** 3 * e[j])); } at = e; }
    out.at(-1).push(at);
  }
  return out;
}
const shapes = svg.split("<path").slice(1).map((t) => ({ lines: path(attr(t, "d")), width: +(attr(t, "stroke-width") || 0) }));
const [stroke, star, name, os] = shapes;
const W = 78, MARK = 28, NAME = 14, GAP = 2, H = MARK + GAP + NAME, clamp = (v) => Math.max(0, Math.min(1, v)), ease = (v) => ((v = clamp(v)), v * v * (3 - 2 * v));
const near = (lines, x, y) => { let best = 1e9; for (const l of lines) for (let i = 1; i < l.length; i++) { const [a, b] = [l[i - 1], l[i]], d = [b[0] - a[0], b[1] - a[1]], n = d[0] ** 2 + d[1] ** 2 || 1e-6, t = clamp(((x - a[0]) * d[0] + (y - a[1]) * d[1]) / n); best = Math.min(best, Math.hypot(x - a[0] - d[0] * t, y - a[1] - d[1] * t)); } return best; };
const inside = (l, x, y) => { let c = false; for (let i = 1; i < l.length; i++) { const [a, b] = [l[i - 1], l[i]]; if (a[1] > y !== b[1] > y && x < ((b[0] - a[0]) * (y - a[1])) / (b[1] - a[1]) + a[0]) c = !c; } return c; };
function part(l, share) { let left = l.slice(1).reduce((s, p, i) => s + Math.hypot(p[0] - l[i][0], p[1] - l[i][1]), 0) * clamp(share); const out = [l[0]]; for (let i = 1; i < l.length; i++) { const n = Math.hypot(l[i][0] - l[i - 1][0], l[i][1] - l[i - 1][1]); if (left < n) { const k = left / n; out.push([0, 1].map((j) => l[i - 1][j] + (l[i][j] - l[i - 1][j]) * k)); break; } left -= n; out.push(l[i]); } return out; }
// Colours: w white, r red, d dark red, g grey.
function frame({ draw = 1, pop = 1, turn = 0, ring = -1, word = 1, dim = false }) {
  const px = Array.from({ length: H }, () => Array(W).fill(" "));
  const k = 64 / MARK, left = (W - MARK * 1.15) / 2; // units per point of the mark
  const line = [part(stroke.lines[0], draw)];
  for (let y = 0; y < MARK; y++) for (let x = 0; x < W; x++) {
    let hit = 0, red = 0, halo = 0;
    for (let s = 0; s < 9; s++) {
      const u = (x - left + ((s % 3) + 0.5) / 3) * k, v = (y + (Math.floor(s / 3) + 0.5) / 3) * k;
      if (draw > 0 && near(line, u, v) < stroke.width / 2) hit++;
      if (pop > 0) { const [a, b] = [(u - 50) / pop, (v - 12) / pop], [c, d] = [Math.cos(turn), Math.sin(turn)]; if (inside(star.lines[0], 50 + a * c + b * d, 12 - a * d + b * c)) red++; }
      if (ring >= 0 && Math.abs(Math.hypot(u - 50, v - 12) - (4 + 17 * ring)) < 0.9) halo++;
    }
    if (hit >= 4) px[y][x] = "w"; else if (red >= 3) px[y][x] = dim ? "d" : "r"; else if (halo >= 3 && ring < 0.85) px[y][x] = "d";
  }
  const from = 85, to = 342, n = (to - from) / (W - 4), top = 17;
  for (let y = 0; y < NAME; y++) for (let x = 0; x < W - 4; x++) {
    if (word <= 0 || x / (W - 4) > word) continue;
    let a = 0, b = 0;
    for (let s = 0; s < 9; s++) { const u = from + (x + ((s % 3) + 0.5) / 3) * n, v = top + (y + (Math.floor(s / 3) + 0.5) / 3) * n; if (near(name.lines, u, v) < 2.7) a++; if (near(os.lines, u, v) < 2.7) b++; }
    if (a >= 4) px[MARK + GAP + y][x + 2] = x / (W - 4) > word - 0.06 ? "g" : "w"; else if (b >= 4) px[MARK + GAP + y][x + 2] = "r";
  }
  const glyph = [], color = [];
  for (let y = 0; y < H; y += 2) {
    let g = "", c = "";
    for (let x = 0; x < W; x++) { const a = px[y][x], b = px[y + 1][x]; const [ch, co] = a === " " && b === " " ? [" ", " "] : b === " " ? ["▀", a] : a === " " ? ["▄", b] : a === b ? ["█", a] : ["▀", a === "w" ? "W" : b === "w" ? "R" : a]; g += ch; c += co; }
    glyph.push(g.trimEnd()); color.push(c.trimEnd());
  }
  return [...glyph, ...color].join("\n");
}
const RATE = 15, frames = [], intro = Math.round(1.9 * RATE), loop = Math.round(2.4 * RATE);
for (let i = 0; i < intro; i++) { const t = i / RATE, s = clamp((t - 0.75) / 0.45), u = s - 1, r = (t - 0.95) / 0.6; frames.push(frame({ draw: ease((t - 0.03) / 0.85), pop: t < 0.75 ? 0 : 1 + u * u * (2.7 * u + 1.7), turn: (1 - ease(s)) * -2, ring: r >= 0 && r < 1 ? r : -1, word: ease((t - 1.05) / 0.75) })); }
for (let i = 0; i < loop; i++) { const b = 0.5 - 0.5 * Math.cos((i / loop) * 2 * Math.PI); frames.push(frame({ pop: 1 - 0.22 * b, dim: b > 0.7 })); }
fs.writeFileSync(new URL("core/console/src/frames.txt", root), `${W} ${H / 2} ${RATE} ${intro} ${loop}\n` + frames.join("\n") + "\n");
if (process.argv.includes("--show")) for (const i of [6, 13, 17, 22, intro]) console.log(frames[i].split("\n").slice(0, H / 2).join("\n") + "\n" + "-".repeat(W));
