<script setup>
// One measure over time: 2px line, own axis, crosshair with the value, and a table for screen readers.
import { computed, ref, onMounted, onUnmounted } from "vue";
import { clock } from "../lib/format.js";
const p = defineProps({ title: String, points: Array, field: String, format: Function, max: Number });
const box = ref(), w = ref(300), at = ref(null);
const H = 96, top = 6;
let ro;
onMounted(() => { ro = new ResizeObserver(([e]) => (w.value = Math.max(80, e.contentRect.width))); ro.observe(box.value); });
onUnmounted(() => ro?.disconnect());
const rows = computed(() => (p.points || []).filter((x) => x[p.field] != null));
const peak = computed(() => p.max || nice(rows.value.reduce((m, x) => Math.max(m, x[p.field]), 0)));
function nice(v) { if (v <= 0) return 1; const k = 10 ** Math.floor(Math.log10(v)); return [1, 2, 5, 10].map((x) => x * k).find((x) => x >= v); }
const place = computed(() => {
  const r = rows.value, a = r[0]?.time, b = r.at(-1)?.time;
  return r.map((x) => [b > a ? ((x.time - a) / (b - a)) * w.value : w.value, top + (H - top) * (1 - Math.min(1, x[p.field] / peak.value))]);
});
const line = computed(() => place.value.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`).join(""));
const now = computed(() => rows.value.at(-1)?.[p.field]);
const seen = computed(() => (at.value == null ? null : rows.value[at.value]));
function move(e) {
  const x = e.clientX - box.value.getBoundingClientRect().left;
  let best = 0;
  place.value.forEach(([a], i) => { if (Math.abs(a - x) < Math.abs(place.value[best][0] - x)) best = i; });
  at.value = place.value.length ? best : null;
}
function key(e) {
  const d = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
  if (d) { at.value = Math.max(0, Math.min(rows.value.length - 1, (at.value ?? rows.value.length) + d)); e.preventDefault(); }
}
const sample = computed(() => { const r = rows.value, s = Math.max(1, Math.floor(r.length / 12)); return r.filter((_, i) => i % s === 0); });
</script>
<template>
  <figure>
    <figcaption class="row"><span class="dim small grow">{{ title }}</span>
      <strong class="mono num">{{ format((seen || rows.at(-1))?.[field]) }}</strong></figcaption>
    <div ref="box" class="plot" tabindex="0" role="img" :aria-label="`${title}, now ${format(now)}`" @pointermove="move" @pointerleave="at = null" @blur="at = null" @keydown="key">
      <svg v-if="rows.length > 1" :width="w" :height="H + 2" aria-hidden="true">
        <line v-for="y in [top, (H + top) / 2, H]" :key="y" x1="0" :x2="w" :y1="y" :y2="y" class="grid-line" />
        <path :d="`${line}L${w} ${H}L0 ${H}Z`" class="area" /><path :d="line" class="line" />
        <template v-if="seen"><line :x1="place[at][0]" :x2="place[at][0]" y1="0" :y2="H" class="cross" /><circle :cx="place[at][0]" :cy="place[at][1]" r="4" class="dot" /></template><circle v-else :key="rows.at(-1).time" :cx="place.at(-1)[0] - 4" :cy="place.at(-1)[1]" r="3" class="beat" />
      </svg>
      <p v-else class="empty">{{ rows.length ? "Collecting readings…" : "No readings" }}</p>
    </div>
    <div class="row small axis"><span>{{ rows.length ? clock(rows[0].time) : "" }}</span><span class="end">{{ seen ? clock(seen.time) : `top of scale ${format(peak)}` }}</span></div>
    <table class="sr"><caption>{{ title }}</caption><tbody><tr v-for="x in sample" :key="x.time"><th>{{ clock(x.time) }}</th><td>{{ format(x[field]) }}</td></tr></tbody></table>
  </figure>
</template>
<style scoped>
figure { margin: 0; display: grid; gap: 0.4rem; min-width: 0; position: relative; }
.plot { height: 98px; min-width: 0; overflow: hidden; touch-action: pan-y; } svg { display: block; }
.grid-line { stroke: var(--border); } .line { fill: none; stroke: var(--signal-soft); stroke-width: 2; stroke-linejoin: round; } .area { fill: var(--signal-faint); }
.cross { stroke: var(--border-strong); } .dot { fill: var(--signal-soft); stroke: var(--background); stroke-width: 2; } .beat { fill: var(--signal-soft); transform-box: fill-box; transform-origin: center; animation: beat 0.9s ease-out; } @keyframes beat { from { transform: scale(2.4); opacity: 0.25; } }
.plot path { animation: draw 0.7s ease-out backwards; } @keyframes draw { from { clip-path: inset(0 100% 0 0); } to { clip-path: inset(0); } }
.axis { color: var(--subtle-foreground); font-size: 0.76rem; }
.sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
</style>
