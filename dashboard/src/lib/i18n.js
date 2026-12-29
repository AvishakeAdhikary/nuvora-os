// The pages are written in English. This swaps their texts for another language as they appear on screen.
// lang/<language>.json holds English text -> translation; {0} stands for a changing part.
// Anything inside `translate="no"`, code or fixed-width text is left alone: names, paths and logs are not ours to change.
export const languages = { en: "English", de: "Deutsch", "pt-BR": "Português (Brasil)", es: "Español", ru: "Русский", uk: "Українська", ar: "العربية", ko: "한국어", "zh-CN": "简体中文", "zh-TW": "繁體中文" };
const files = import.meta.glob("../lang/*.json");
const skip = "code, pre, textarea, svg, .mono, .xterm, [translate=no]", attrs = ["title", "placeholder", "aria-label", "alt"];
let dict = null, patterns = [], current = "en";
const cache = new Map(), texts = new WeakMap(), marks = new WeakMap();
export const locale = () => (current === "en" ? [] : current);

export function pick(choice) {
  if (languages[choice]) return choice;
  for (const l of navigator.languages || []) {
    if (languages[l]) return l;
    if (/^zh\b/i.test(l)) return /hant|hk|mo/i.test(l) ? "zh-TW" : "zh-CN";
    const near = Object.keys(languages).find((k) => k.split("-")[0] === l.split("-")[0]);
    if (near) return near;
  }
  return "en";
}
function compile([from, to]) {
  const parts = from.split(/\{\d+\}/), order = [...from.matchAll(/\{(\d+)\}/g)].map((m) => +m[1]), words = parts.join("");
  // "{0} of {1}" would match half of all sentences, so such a text has to hold a number.
  const loose = /^(of )?\{0\}/.test(from) && /^[a-z ]{0,6}$/i.test(words);
  return { re: new RegExp("^" + parts.map((p) => p.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("([^]*?)") + "$"), to, order, loose, size: words.length };
}
function find(s) {
  if (dict[s] != null) return dict[s];
  if (s.length > 400) return s;
  for (const p of patterns) {
    const m = p.re.exec(s);
    if (!m || (p.loose && !/\d/.test(m[1]))) continue;
    return p.to.replace(/\{(\d+)\}/g, (_, n) => t(m[p.order.indexOf(+n) + 1]));
  }
  return s;
}
export function t(s) {
  if (!dict || !/[a-z]/i.test(s)) return s;
  const [, before, text, after] = /^(\s*)([^]*?)(\s*)$/.exec(s), key = text.replace(/\s+/g, " ");
  let r = cache.get(key);
  if (r == null) { r = find(key); if (cache.size > 4000) cache.clear(); cache.set(key, r); }
  return r === key ? s : before + r + after;
}
function text(n) {
  const kept = texts.get(n), now = n.nodeValue;
  if (kept && kept.shown === now && kept.lang === current) return;
  const from = kept && kept.shown === now ? kept.from : now;
  if (from !== "not available" && n.parentElement?.closest(skip)) return;
  const shown = t(from);
  if (shown !== from || kept) texts.set(n, { from, shown, lang: current });
  if (shown !== now) n.nodeValue = shown;
}
function mark(e) {
  if (e.closest("[translate=no]")) return;
  for (const a of attrs) {
    const now = e.getAttribute(a);
    if (!now) continue;
    const all = marks.get(e) || {}, kept = all[a];
    if (kept && kept.shown === now && kept.lang === current) continue;
    const from = kept && kept.shown === now ? kept.from : now, shown = t(from);
    if (shown !== from || kept) { all[a] = { from, shown, lang: current }; marks.set(e, all); }
    if (shown !== now) e.setAttribute(a, shown);
  }
}
function tree(n) {
  if (n.nodeType === 3) return text(n);
  if (n.nodeType !== 1) return;
  mark(n);
  const w = document.createTreeWalker(n, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT);
  while (w.nextNode()) w.currentNode.nodeType === 3 ? text(w.currentNode) : mark(w.currentNode);
}
const eye = new MutationObserver((list) => {
  for (const m of list) {
    if (m.type === "childList") m.addedNodes.forEach(tree);
    else if (m.type === "characterData") text(m.target);
    else mark(m.target);
  }
});
let wanted = "";
export async function setLanguage(choice) {
  const l = pick(choice);
  if (l === wanted) return;
  wanted = l;
  const d = l === "en" ? null : (await files[`../lang/${l}.json`]()).default;
  if (wanted !== l) return;
  dict = d; current = l; cache.clear();
  patterns = d ? Object.entries(d).filter(([k]) => k.includes("{0}")).map(compile).sort((a, b) => b.size - a.size) : [];
  document.documentElement.lang = l;
  document.documentElement.dir = l === "ar" ? "rtl" : "ltr";
  tree(document.head.querySelector("title")); tree(document.body);
  if (d) eye.observe(document.documentElement, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: attrs });
  else eye.disconnect();
}
