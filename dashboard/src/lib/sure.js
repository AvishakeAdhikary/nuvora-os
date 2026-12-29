// "Is it still you?" Requests that arrive together share one question.
import { ref } from "vue";
export const doubt = ref(null);
let open = null;
export function sure() {
  open ??= new Promise((r) => (doubt.value = (v) => { doubt.value = open = null; r(v); }));
  return open;
}
