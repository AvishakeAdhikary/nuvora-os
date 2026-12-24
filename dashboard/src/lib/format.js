import { locale } from "./i18n.js";
export const none = "not available";
export function bytes(n, digits = 1) {
  if (n == null) return none;
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < 4) { n /= 1024; i++; }
  return `${n.toFixed(i && n < 100 ? digits : 0)} ${u[i]}`;
}
export const rate = (n) => (n == null ? none : bytes(n) + "/s");
export const pct = (n) => (n == null ? none : `${n < 10 && n > 0 ? n.toFixed(1) : Math.round(n)}%`);
export const deg = (n) => (n == null ? none : `${Math.round(n)} °C`);
export function span(s) {
  if (s == null) return none;
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  return d ? `${d} d ${h} h` : h ? `${h} h ${m} min` : m ? `${m} min` : `${Math.floor(s)} s`;
}
/** Times are in seconds unless they are too large for that. */
export const date = (t) => new Date(t > 1e11 ? t : t * 1000);
export const when = (t) => (t ? date(t).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" }) : "never");
export const clock = (t) => date(t).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" });
export function ago(t) {
  if (!t) return "never";
  const s = (Date.now() - date(t)) / 1000;
  return s < 60 ? "just now" : span(s) + " ago";
}
export const days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
export const enc = encodeURIComponent;
