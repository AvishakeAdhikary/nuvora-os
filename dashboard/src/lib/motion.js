// Movement that explains something: where a page came from, and which way a number went.
import { onUnmounted, ref, watch } from "vue";
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const ONE = /-?\d+(?:([.,])(\d+))?/;
/** A text such as "37%" or "3,1 GB" that counts to its new value. When more than the number changes, it jumps. */
export function useGlide(text) {
  const out = ref(text());
  let frame;
  onUnmounted(() => cancelAnimationFrame(frame));
  watch(text, (to, from) => {
    cancelAnimationFrame(frame);
    const a = ONE.exec(from || ""), b = ONE.exec(to || "");
    if (calm.matches || document.hidden || !a || !b || a[0] === b[0] || from.replace(ONE, "") !== to.replace(ONE, "")) { out.value = to; return; }
    const n = (m) => parseFloat(m[0].replace(",", ".")), x = n(a), y = n(b), places = b[2]?.length || 0, start = performance.now();
    const step = (t) => {
      const p = Math.min(1, (t - start) / 450), v = x + (y - x) * (1 - (1 - p) ** 3);
      out.value = p < 1 ? to.replace(ONE, () => v.toFixed(places).replace(".", b[1] || ".")) : to;
      if (p < 1) frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  });
  return out;
}
