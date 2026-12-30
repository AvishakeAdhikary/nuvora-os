// The music and the sounds of the trailer, calculated from sine waves, saw waves and noise. No recordings, nothing by others.
import { S, LENGTH } from "./scenes.mjs";
const R = 48000, N = LENGTH * R, L = new Float32Array(N), Q = new Float32Array(N), wetL = new Float32Array(N), wetR = new Float32Array(N), TAU = 2 * Math.PI, hz = (m) => 440 * 2 ** ((m - 69) / 12);
let seed = 7; const noise = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 2147483648 - 1);
/** Adds f(second, index) at a time, with a place between left and right and a share for the room. */
function add(at, secs, pan, wet, f) { const a = Math.round(at * R), n = Math.min(Math.round(secs * R), N - a), l = Math.cos(((pan + 1) * Math.PI) / 4), r = Math.sin(((pan + 1) * Math.PI) / 4); for (let i = 0; i < n; i++) { const v = f(i / R); if (a + i < 0) continue; L[a + i] += v * l; Q[a + i] += v * r; wetL[a + i] += v * l * wet; wetR[a + i] += v * r * wet; } }
const low = (hzAt) => { let y = 0; return (x, t) => (y += (1 - Math.exp((-TAU * hzAt(t)) / R)) * (x - y)); };
const saw = (p) => 2 * (p - Math.floor(p + 0.5));
const fade = (t, T, i, o) => Math.min(1, t / i, Math.max(0, (T - t) / o));
const kick = (at, v = 0.75) => add(at, 0.38, 0, 0.03, (t) => v * Math.exp(-t * 9) * Math.sin(TAU * (46 * t + (105 / 28) * (1 - Math.exp(-t * 28)))));
const clap = (at, v = 0.2) => { const f = low(() => 5200), h = low(() => 900); add(at, 0.3, 0.05, 0.5, (t) => { const x = f(noise(), t); return v * (x - h(x, t)) * (Math.exp(-t * 20) + (t < 0.03 ? 0.6 * Math.abs(Math.sin(t * 330)) : 0)); }); };
const hat = (at, v = 0.05, pan = 0.25) => { const h = low(() => 7000); add(at, 0.07, pan, 0.1, (t) => { const x = noise(); return v * (x - h(x, t)) * Math.exp(-t * 70); }); };
const pluck = (at, m, v = 0.1, pan = 0) => { const f = hz(m), y = low((t) => 500 + 4200 * Math.exp(-t * 11)); add(at, 0.7, pan, 0.7, (t) => v * y(saw(f * t) * 0.6 + saw(f * 1.004 * t) * 0.4, t) * Math.exp(-t * 6)); };
const bass = (at, m, secs, v = 0.26) => { const f = hz(m), y = low((t) => 170 + 500 * Math.exp(-t * 9)); add(at, secs, 0, 0, (t) => v * (y(saw(f * t), t) * 0.8 + Math.sin(TAU * f * t) * 0.6) * fade(t, secs, 0.006, 0.05)); };
const pad = (at, secs, ms, v = 0.035, bright = 900) => ms.forEach((m, k) => [-0.7, 0.7].forEach((pan, j) => { const f = hz(m) * (1 + (j ? 1 : -1) * 0.0022), y = low((t) => bright * (0.75 + 0.25 * Math.sin(t * 0.7 + k))); add(at, secs + 0.6, pan, 0.6, (t) => v * y(saw(f * t + k * 0.31) + saw(f * 1.006 * t + 0.4), t) * fade(t, secs + 0.6, 0.5, 0.6)); }));
const lead = (at, m, secs, v = 0.09) => { const f = hz(m); add(at, secs + 0.5, 0, 0.9, (t) => v * (Math.sin(TAU * f * t + 0.012 * f * 0.02 * Math.sin(TAU * 5 * t)) + 0.35 * Math.sin(TAU * 2 * f * t) + 0.12 * Math.sin(TAU * 3 * f * t)) * fade(t, secs + 0.5, 0.03, 0.5)); };
const boom = (at, v = 0.8) => { add(at, 2.6, 0, 0.5, (t) => v * Math.exp(-t * 1.9) * Math.sin(TAU * (34 * t + (60 / 9) * (1 - Math.exp(-t * 9))))); const y = low((t) => 200 + 3800 * Math.exp(-t * 4)); add(at, 2, 0, 0.8, (t) => v * 0.35 * y(noise(), t) * Math.exp(-t * 3)); };
const whoosh = (at, v = 0.13, secs = 0.7) => { const y = low((t) => 300 + 5200 * Math.sin((Math.PI * t) / secs) ** 2), h = low(() => 260); add(at - secs / 2, secs, 0, 0.5, (t) => { const x = y(noise(), t); return v * (x - h(x, t)) * Math.sin((Math.PI * t) / secs) ** 2; }); };
const rise = (at, secs, v = 0.12) => { const y = low((t) => 300 + 6500 * (t / secs) ** 2); add(at - secs, secs, 0, 0.4, (t) => v * (y(noise(), t) * 0.7 + 0.25 * Math.sin(TAU * (180 * t + (240 / secs) * t * t))) * (t / secs) ** 2); };
const click = (at, m = 84, v = 0.06, pan = 0) => add(at, 0.12, pan, 0.5, (t) => v * Math.sin(TAU * hz(m) * t) * Math.exp(-t * 45));

export function sound() {
  // A minor: Am, F, C, G; every chord lasts one bar of 2 s.
  const CH = [[57, 60, 64, 71], [53, 57, 60, 67], [48, 55, 64, 67], [55, 59, 62, 69]], ROOT = [33, 29, 36, 31], TUNE = [[76, 1], [74, 0.5], [72, 0.5], [69, 1], [72, 1], [67, 1.5], [64, 0.5], [71, 1], [67, 1]];
  // How much plays in which scene: pad, bass, drums, arpeggio, tune
  const M = { intro: [1, 0, 0, 0, 0], away: [1, 0.5, 0, 0.5, 0], board: [1, 1, 0.6, 0.6, 0], layers: [1, 1, 1, 1, 0], setup: [0.8, 0.8, 0.6, 0.8, 0], dash: [1, 1, 1, 1, 1], apps: [1, 1, 1, 1, 0], voice: [1.2, 0, 0, 0.35, 0.7], sync: [1, 1, 1.2, 1, 1], ai: [1, 1, 0.8, 1, 0], storage: [1, 1, 1, 0.8, 0], gates: [1.1, 1, 0.7, 0.4, 0], update: [1, 0.9, 0.8, 0.8, 0], panel: [1, 0.5, 0.4, 1, 0.6], machines: [1.1, 1, 1.2, 1, 1], end: [1, 0, 0, 0.4, 0.6] };
  for (const s of Object.values(S)) { const [p, b, d, a, u] = M[s.id];
    for (let bar = 0; bar < s.T / 2; bar++) { const at = s.from + bar * 2, i = Math.round(at / 2) % 4, c = CH[i], last = s.id === "end" && bar >= 2; if (s.id === "intro" && bar < 1) continue;
      if (last) { if (bar === 2) pad(at, s.T - 4.7, CH[0], 0.036, 800); continue; }
      pad(at, 2, c, 0.032 * p, s.id === "voice" ? 600 : 950); if (b) for (let q = 0; q < 8; q++) if (b === 1 || q % 2 === 0) bass(at + q * 0.25, ROOT[i] + (q === 7 ? 12 : 0), 0.21, 0.2 * b);
      if (d) for (let q = 0; q < 4; q++) { kick(at + q * 0.5, 0.55 * Math.min(1, d + 0.2)); if (d >= 0.8 && q % 2) clap(at + q * 0.5, 0.17 * d); hat(at + q * 0.5 + 0.25, 0.05 * d); if (d >= 1) { hat(at + q * 0.5 + 0.125, 0.022, -0.3); hat(at + q * 0.5 + 0.375, 0.026, -0.3); } }
      if (a) for (let q = 0; q < 16; q++) if (a > 0.45 || q % 2 === 0) pluck(at + q * 0.125, [c[0], c[2], c[1], c[3]][q % 4] + 12 + (q % 8 > 5 ? 12 : 0), 0.055 * a, q % 2 ? 0.5 : -0.5); }
    if (u) for (let k = 0; k + 8 <= s.T || k === 0; k += 8) { let q = s.from + k; for (const [m, l] of TUNE) { if (q + l <= s.from + s.T) lead(q, m, l * 0.9, 0.055 * u); q += l; } }
    if (s.from) whoosh(s.from); if (["board", "layers", "dash", "sync", "machines"].includes(s.id)) { rise(s.from, 2); boom(s.from, 0.5); } }
  // What one sees is also heard.
  const at = (id, u) => S[id].from + u; rise(at("intro", 2), 2, 0.16); boom(at("intro", 2), 0.9); rise(at("away", 8), 2.4, 0.1); boom(at("away", 11), 0.4); rise(at("end", 2), 1.8, 0.16); boom(at("end", 2), 0.9);
  for (let i = 0; i < 4; i++) { click(at("board", 5 + i * 2.4), 81 + i * 2, 0.07); boom(at("layers", 1.3 + i), 0.14); } for (let i = 0; i < 38; i++) click(at("apps", 0.7 + i * 0.045), 72 + [0, 3, 7, 10, 12][i % 5] + Math.floor(i / 10) * 5, 0.028, (i % 8) / 4 - 0.9); for (let i = 0; i < 28; i++) click(at("apps", 14 + i * 0.075), 60 + (i % 3), 0.03); click(at("apps", 17.05), 88, 0.09); boom(at("apps", 17.05), 0.3);
  for (let i = 0; i < 5; i++) click(at("voice", 9.4 + i * 0.5), 76 + [0, 3, 7, 10, 12][i], 0.08, i / 2 - 1); [[2, 9], [4.4, 1], [6.2, 9], [7.8, 3], [9.2, 2], [10.4, 9], [11, 0]].forEach(([s, stop]) => { for (let i = 0; i < 5; i++) { const q = s + (360 + i * 270) / 760; if (i < stop) click(at("gates", q), 76 + i * 2, 0.045, i / 2 - 1); else if (i === stop) boom(at("gates", q), 0.32); } });
  boom(at("update", 7), 0.55); whoosh(at("update", 8.2), 0.12); [76, 79, 84].forEach((m, i) => click(at("update", 13 + i * 0.12), m, 0.1)); for (let i = 0; i < 3; i++) whoosh(at("panel", i * 2.6 + 0.2), 0.05, 0.5);
  // The room: eight echoes that feed themselves, four for each side.
  for (const [w, o, D] of [[wetL, L, [1687, 1931, 2293, 2647]], [wetR, Q, [1789, 2039, 2203, 2731]]]) for (const n of D) { const buf = new Float32Array(n); let y = 0; for (let i = 0; i < N; i++) { const v = buf[i % n]; y += 0.35 * (v - y); buf[i % n] = w[i] + y * 0.84; o[i] += v * 0.11; } }
  let top = 0; for (const c of [L, Q]) { let x = 0; for (let i = 0; i < N; i++) { x += 0.0025 * (c[i] - x); c[i] = Math.tanh((c[i] - x) * 1.15); const t = i / R; c[i] *= Math.min(1, t / 0.05, (LENGTH - t) / 2.5); top = Math.max(top, Math.abs(c[i])); } }
  const b = Buffer.alloc(44 + N * 4); b.write("RIFF"); b.writeUInt32LE(36 + N * 4, 4); b.write("WAVEfmt ", 8); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(2, 22); b.writeUInt32LE(R, 24); b.writeUInt32LE(R * 4, 28); b.writeUInt16LE(4, 32); b.writeUInt16LE(16, 34); b.write("data", 36); b.writeUInt32LE(N * 4, 40);
  for (let i = 0; i < N; i++) { b.writeInt16LE(Math.round((L[i] / top) * 29000), 44 + i * 4); b.writeInt16LE(Math.round((Q[i] / top) * 29000), 46 + i * 4); } return b;
}
