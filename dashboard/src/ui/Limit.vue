<script setup>
// A number with a slider and a field. Both stop at `max`, which comes from what the server found in the machine.
import { computed } from "vue";
const p = defineProps({ label: String, max: Number, min: { type: Number, default: 0 }, step: { type: Number, default: 1 }, unit: String, note: String, zero: String, disabled: Boolean });
const v = defineModel({ type: Number });
const at = computed(() => Math.min(p.max || 0, +v.value || 0));
/** 0 means "no own limit" where `zero` is given; anything below `min` jumps to it. */
function set(e) {
  let n = Math.round(+e.target.value || 0);
  if (p.max) n = Math.min(n, p.max);
  if (n < p.min) n = p.zero != null && n < p.min / 2 ? 0 : p.min;
  v.value = n; e.target.value = n;
}
</script>
<template>
  <div class="limit field" role="group" :aria-label="label">
    <div class="row"><span class="dim grow">{{ label }}</span><input :value="at" type="number" :min="zero != null ? 0 : min" :max="max" :disabled="disabled || !max" :aria-label="label" @change="set" /><span class="mono dim unit">{{ unit }}</span></div>
    <input type="range" :value="at" :min="zero != null ? 0 : min" :max="max || 1" :step="step" :disabled="disabled || !max" :style="{ '--at': `${max ? (at / max) * 100 : 0}%` }" :aria-label="label" @input="set" />
    <small class="dim">{{ !at && zero != null ? zero : note }}</small>
  </div>
</template>
<style scoped>
.limit { display: grid; gap: 0.35rem; font-size: 0.87rem; min-width: 0; }
.limit input[type="number"] { width: 6.5rem; min-height: 2.2rem; padding: 0.3rem 0.6rem; text-align: end; font-family: var(--mono); font-size: 0.85rem; }
.unit { min-width: 1.6rem; }
.limit input[type="range"] { appearance: none; min-height: 1.6rem; padding: 0; border: 0; background: none; cursor: pointer; }
.limit input[type="range"]::-webkit-slider-runnable-track { height: 6px; border-radius: 3px; background: linear-gradient(var(--signal), var(--signal)) no-repeat 0 / var(--at) 100% var(--muted); }
[dir="rtl"] .limit input[type="range"]::-webkit-slider-runnable-track { background-position: right; }
.limit input[type="range"]::-moz-range-track { height: 6px; border-radius: 3px; background: var(--muted); }
.limit input[type="range"]::-moz-range-progress { height: 6px; border-radius: 3px; background: var(--signal); }
.limit input[type="range"]::-webkit-slider-thumb { appearance: none; width: 1.15rem; height: 1.15rem; margin-top: calc(3px - 0.575rem); border-radius: 50%; background: var(--foreground); border: 0; transition: transform 0.15s; }
.limit input[type="range"]::-moz-range-thumb { width: 1.15rem; height: 1.15rem; border-radius: 50%; background: var(--foreground); border: 0; }
.limit input[type="range"]:active::-webkit-slider-thumb { transform: scale(1.2); }
.limit input:disabled { opacity: 0.45; cursor: default; }
</style>
