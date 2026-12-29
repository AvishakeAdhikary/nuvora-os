// The start animation in index.html. It leaves when the dashboard is ready, but the first time in a tab it may finish.
const box = document.getElementById("boot"), KEY = "nuvora-booted";
let seen = matchMedia("(prefers-reduced-motion: reduce)").matches;
try { seen ||= !!sessionStorage.getItem(KEY); sessionStorage.setItem(KEY, "1"); } catch { /* private window */ }
/** What the owner reads below the logo while the server does not answer. */
export function bootSay(text) { const p = box?.querySelector("p"); if (p) p.textContent = text; }
export function bootDone() {
  if (!box?.isConnected) return;
  setTimeout(() => { box.classList.add("gone"); setTimeout(() => box.remove(), 400); }, seen ? 0 : Math.max(0, 1350 - performance.now()));
}
