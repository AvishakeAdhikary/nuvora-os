// Draws every version of the logo from one set of shapes: node scripts/logo.mjs
// Only absolute M, L, V, C and Z are used, because the console animation (scripts/bake-console.mjs) reads branding/logo-dark.svg.
import fs from "node:fs";
const root = new URL("../", import.meta.url), n = (v) => +v.toFixed(2);
const write = (f, s) => fs.writeFileSync(new URL(f, root), s + "\n");
// An N in one stroke. Where its right stem would end there is a star, the nova.
const stem = "M14 53V13L50 53V32";
const star = "M50 1C51 8.6 53.4 11 61 12C53.4 13 51 15.4 50 23C49 15.4 46.6 13 39 12C46.6 11 49 8.6 50 1Z";
// Letters on a grid: 14 high without ascender, capitals 19. Curves are quarter ellipses.
const K = 0.5523;
const quarter = (x, y, X, Y, flat) => (flat ? `C${[x + (X - x) * K, y, X, Y - (Y - y) * K, X, Y]}` : `C${[x, y + (Y - y) * K, X - (X - x) * K, Y, X, Y]}`);
const ring = (w, a, b) => { const m = (a + b) / 2, h = w / 2; return `M0,${m}${quarter(0, m, h, a)}${quarter(h, a, w, m, 1)}${quarter(w, m, h, b)}${quarter(h, b, 0, m, 1)}Z`; };
const letters = [
  [11, "M0,14L0,0", `M0,5.6${quarter(0, 5.6, 5.5, 0)}${quarter(5.5, 0, 11, 5.6, 1)}L11,14`],
  [11, `M0,0L0,8.4${quarter(0, 8.4, 5.5, 14)}${quarter(5.5, 14, 11, 8.4, 1)}L11,0`],
  [12, "M0,0L6,14L12,0"],
  [13, ring(13, 0, 14)],
  [6.5, "M0,14L0,0", `M0,5.6${quarter(0, 5.6, 5.6, 0)}L6.5,0`],
  [12.5, ring(12.5, 0, 14), "M12.5,0L12.5,14"],
  [14.5, ring(14.5, -5, 14)],
  [11.5, "M11,-1.6C10,-3.9 8.2,-5 5.8,-5C2.7,-5 0.6,-3.2 0.6,-0.5C0.6,2.2 2.6,3.5 5.9,4.3C9.4,5.1 11.5,6.6 11.5,9.4C11.5,12.3 9.2,14 5.9,14C3,14 0.9,12.7 0,10.2"],
];
const S = 1.72, GAP = 7.4;
let x = 88;
const word = letters.map(([w, ...d], i) => { if (i === 6) x += 4.5; const at = x; x += (w + GAP) * S; return { os: i > 5, d: d.map((p) => p.replace(/(-?[\d.]+),(-?[\d.]+)/g, (_, a, b) => `${n(at + a * S)} ${n(28.9 + b * S)}`)).join("") }; });
const W = Math.ceil(x - GAP * S + 5);
const mark = (ink, red) => `<path d="${stem}" fill="none" stroke="${ink}" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/><path d="${star}" fill="${red}"/>`;
const text = (ink, red) => [[ink, false], [red, true]].map(([c, os]) => `<path d="${word.filter((l) => l.os === os).map((l) => l.d).join("")}" fill="none" stroke="${c}" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>`).join("");
const svg = (w, body, more = "") => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} 64" role="img" aria-label="NuvoraOS">${more}${body}</svg>`;
for (const [theme, ink, red] of [["dark", "#f4f0f0", "#fb2c36"], ["light", "#1c1414", "#d4131f"]]) {
  write(`branding/mark-${theme}.svg`, svg(64, mark(ink, red)));
  write(`branding/logo-${theme}.svg`, svg(W, mark(ink, red) + text(ink, red)));
}
// The tab icon follows the browser's own theme.
write("dashboard/public/icon.svg", `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><style>.t{fill:#0d0a0a}.n{stroke:#f4f0f0}.s{fill:#fb2c36}@media(prefers-color-scheme:light){.t{fill:#fff}.n{stroke:#1c1414}.s{fill:#d4131f}}</style><rect class="t" width="64" height="64" rx="14"/><g transform="translate(8.5 8.5) scale(.73)"><path class="n" d="${stem}" fill="none" stroke-width="8" stroke-linecap="round" stroke-linejoin="round"/><path class="s" d="${star}"/></g></svg>`);
