import { ref } from "vue";
export const asking = ref(null);
let resolve;
/** ask({title, text, word, input, choices, ok}) resolves to null, true, the typed text or the key of a choice. */
export function ask(q) {
  resolve?.(null);
  asking.value = q;
  return new Promise((r) => (resolve = r));
}
export function answer(v) {
  const r = resolve;
  resolve = null; asking.value = null;
  r?.(v);
}
