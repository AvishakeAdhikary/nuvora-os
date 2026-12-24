// How the dashboard looks. The owner's choice is kept on the server, so every browser gets it.
import { reactive, watch } from "vue";
import { get, put } from "./api.js";
import { setLanguage } from "./i18n.js";
const KEY = "nuvora-ui";
const first = { theme: "dark", nav: "full", lang: "", widgets: ["alerts", "gauges", "graphs", "apps", "server"] };
let kept = {};
try { kept = JSON.parse(localStorage.getItem(KEY)) || {}; } catch { /* first visit */ }
export const ui = reactive({ ...first, ...kept });
const light = matchMedia("(prefers-color-scheme: light)");
export function apply() {
  const d = document.documentElement, t = ui.theme === "auto" ? (light.matches ? "light" : "dark") : ui.theme;
  d.dataset.theme = t;
  d.dataset.nav = ui.nav;
  setLanguage(ui.lang);
  document.querySelector('meta[name="color-scheme"]').content = t === "light" ? "light" : "dark";
  document.querySelector('meta[name="theme-color"]').content = t === "light" ? "#faf8f8" : "#0a0707";
}
light.addEventListener("change", apply);
watch(ui, () => { apply(); try { localStorage.setItem(KEY, JSON.stringify(ui)); } catch { /* private window */ } });
apply();
export async function loadUi() { const v = await get("ui").catch(() => null); if (v?.theme) Object.assign(ui, { ...first, ...v }); }
export const saveUi = () => put("ui", { ...ui });
