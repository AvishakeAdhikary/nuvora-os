<script setup>
import { computed, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { state, can, npu as hasNpu, useLoad, busy } from "../lib/store.js";
import { act, get, post } from "../lib/api.js";
import { bytes, pct, deg, rate, when } from "../lib/format.js";
const route = useRoute(), router = useRouter();
const all = ["Processor", "Memory", "GPU", "NPU", "Video", "Temperatures", "Tests"];
const tabs = computed(() => all.filter((t) => hasNpu.value || t !== "NPU"));
const tab = computed({ get: () => (tabs.value.includes(route.query.tab) ? route.query.tab : all[0]), set: (t) => router.replace({ query: { tab: t } }) });
const { data: h } = useLoad("hardware", 5), { data: apps } = useLoad("services", 10);
const o = computed(() => ({ ...state.over, ...state.live }));
const day = ref(false), past = ref([]);
watch(day, async (d) => (past.value = d ? await get("history?range=day").catch(() => []) : []));
const points = computed(() => (day.value ? past.value : state.points));
const m = computed(() => o.value.memory || {});
const top = computed(() => [...(apps.value || [])].filter((s) => s.memory).sort((a, b) => b.memory - a.memory).slice(0, 12));
const gpu = computed(() => h.value?.gpu.engine), npu = computed(() => h.value?.npu);
const trip = (t) => t.trips?.find(([k]) => k === "passive")?.[1];
const yes = (v) => (v ? "yes" : "no");
const tests = computed(() => Object.entries(h.value?.tests || {}).filter(([, v]) => v && typeof v === "object" && "ok" in v));
function facts(v, at = "") {
  return Object.entries(v || {}).flatMap(([k, x]) => (x && typeof x === "object" && !Array.isArray(x) ? facts(x, `${at}${k} `) : [[(at + k).replaceAll("_", " "), Array.isArray(x) ? x.map((y) => (typeof y === "object" ? JSON.stringify(y) : y)).join(", ") : typeof x === "number" ? +x.toFixed(2) : String(x)]]));
}
</script>
<template>
  <div class="page">
    <h1>System health</h1>
    <div class="tabs" role="tablist"><button v-for="t in tabs" :key="t" role="tab" :aria-selected="t === tab" :class="{ on: t === tab }" @click="tab = t">{{ t }}</button></div>
    <template v-if="tab === 'Processor'">
      <Panel title="Load"><template #actions><label class="check">Last 24 hours <input v-model="day" type="checkbox" /></label></template>
        <Line title="All cores" :points="points" field="cpu" :format="pct" :max="100" />
        <div class="grid" style="--min: 11rem; margin-top: 1.2rem"><Meter v-for="(c, i) in o.cores || []" :key="i" :label="`Core ${i + 1}`" :value="c" :text="pct(c)" :sub="o.cpu?.mhz?.[i] ? `${Math.round(o.cpu.mhz[i])} MHz` : ''" /></div></Panel>
      <Panel title="Details"><dl class="facts"><dt>Processor</dt><dd>{{ o.cpu?.model }}</dd><dt>Cores</dt><dd>{{ o.cpu?.cores }}</dd><dt>Speed range</dt><dd>{{ o.cpu?.max_mhz ? `${o.cpu.min_mhz} to ${o.cpu.max_mhz} MHz` : "not available" }}</dd><dt>Governor</dt><dd>{{ o.cpu?.governor || "not available" }}</dd><dt>Load, 1 / 5 / 15 min</dt><dd>{{ o.cpu?.load?.map((x) => x.toFixed(2)).join(" / ") }}</dd><dt>Waiting for the processor</dt><dd>{{ pct(o.pressure?.cpu) }}</dd><dt>Waiting for storage</dt><dd>{{ pct(o.pressure?.io) }}</dd></dl></Panel>
    </template>
    <template v-if="tab === 'Memory'">
      <Panel title="Memory"><template #actions><label class="check">Last 24 hours <input v-model="day" type="checkbox" /></label></template><Line title="In use" :points="points" field="memory" :format="pct" :max="100" /></Panel>
      <div class="grid"><Panel title="Now"><dl class="facts"><dt>Total</dt><dd>{{ bytes(m.total) }}</dd><dt>Available</dt><dd>{{ bytes(m.available) }}</dd><dt>File cache</dt><dd>{{ bytes(m.cached) }}</dd><dt>Swap in use</dt><dd>{{ bytes(m.swap_total - m.swap_free) }} of {{ bytes(m.swap_total) }}</dd><dt>Compressed swap</dt><dd>{{ m.zram ? `${bytes(m.zram.stored)} held in ${bytes(m.zram.compressed)}` : "off" }}</dd><dt>Reserved for video (CMA)</dt><dd>{{ m.cma_total ? `${bytes(m.cma_total - m.cma_free)} of ${bytes(m.cma_total)}` : "none" }}</dd><dt>Waiting for memory</dt><dd>{{ pct(m.pressure) }}</dd></dl></Panel>
        <Panel title="Largest services"><ul class="list"><li v-for="s in top" :key="s.unit"><span class="grow break small">{{ s.description || s.unit }}</span><span class="mono num">{{ bytes(s.memory) }}</span></li></ul></Panel></div>
    </template>
    <Panel v-if="tab === 'GPU'" title="GPU" :note="!hasNpu ? 'Draws graphics and, with the right driver, runs models.' : 'The Mali-G52 draws graphics. There is no screen on a server, so little uses it; video goes through separate hardware.'">
      <Meter label="GPU load" :value="gpu?.load ?? undefined" :text="pct(gpu?.load)" /><dl class="facts" style="margin-top: 1rem"><dt>Found</dt><dd>{{ yes(gpu?.present) }}</dd><dt>Driver</dt><dd>{{ gpu?.driver || "none loaded" }}</dd><dt>Speed</dt><dd>{{ gpu?.mhz ? `${gpu.mhz} of ${gpu.max_mhz} MHz` : "not available" }}</dd><dt>Governor</dt><dd>{{ gpu?.governor || "not available" }}</dd><dt>Device files</dt><dd>{{ h?.gpu.nodes?.join(", ") || "none" }}</dd></dl></Panel>
    <Panel v-if="tab === 'NPU'" title="NPU" note="The neural processor runs speech recognition, voices, your own wake words and object detection. Rockchip's software for language models does not support it.">
      <Meter label="NPU load" :value="npu?.load ?? undefined" :text="pct(npu?.load)" /><dl class="facts" style="margin-top: 1rem"><dt>Found</dt><dd>{{ yes(npu?.engine?.present) }}</dd><dt>Driver</dt><dd>{{ npu?.driver || "none loaded" }}</dd><dt>Runtime installed</dt><dd>{{ yes(npu?.runtime) }}</dd><dt>Speed</dt><dd>{{ npu?.engine?.mhz ? `${npu.engine.mhz} of ${npu.engine.max_mhz} MHz` : "not available" }}</dd></dl></Panel>
    <Panel v-if="tab === 'Video'" title="Video hardware" note="What the kernel exposes. Whether it works is shown under Tests.">
      <ul class="list"><li v-for="[n, on] in h?.video.blocks || []" :key="n"><span class="grow">{{ n }}</span><span class="pill" :class="on ? 'good' : ''">{{ on ? "present" : "not found" }}</span></li></ul>
      <dl class="facts" style="margin-top: 1rem"><dt>Video service (MPP)</dt><dd>{{ yes(h?.video.mpp) }}</dd><dt>2D engine (RGA)</dt><dd>{{ yes(h?.video.rga) }}</dd></dl><pre v-if="h?.video.sessions" class="out">{{ typeof h.video.sessions === "string" ? h.video.sessions : JSON.stringify(h.video.sessions, null, 1) }}</pre></Panel>
    <template v-if="tab === 'Temperatures'">
      <Panel title="Sensors"><p v-if="!o.temperatures?.length" class="empty">This machine reports no temperature sensors.</p><div class="grid" style="--min: 14rem"><Meter v-for="t in o.temperatures || []" :key="t.name" :label="t.name" :value="t.celsius" :warn="trip(t) ? trip(t) * 0.95 : 80" :text="deg(t.celsius)" :sub="trip(t) ? `slows down at ${deg(trip(t))}` : ''" /></div>
        <p v-if="o.throttling?.length" class="note">Slowed down to stay cool: {{ o.throttling.join(", ") }}</p></Panel>
      <Panel title="History"><template #actions><label class="check">Last 24 hours <input v-model="day" type="checkbox" /></label></template><Line title="Hottest sensor" :points="points" field="temperature" :format="deg" :max="110" /></Panel>
    </template>
    <Panel v-if="tab === 'Tests'" title="Hardware tests" note="Each test does real work on the hardware and checks the result. A part counts as working only when its interrupt counter moved during the test.">
      <template #actions><button v-if="can('system', 2)" class="btn primary" :disabled="!!busy('hardware')" @click="act(() => post('hardware/test'))">{{ busy("hardware") ? "Testing…" : "Run the tests" }}</button></template>
      <p v-if="!tests.length" class="empty">Not run yet on this system.</p>
      <template v-else><p class="dim small">Last run {{ when(h.tests.time) }} on kernel {{ h.tests.kernel }}</p>
        <details v-for="[n, t] in tests" :key="n"><summary class="row"><span class="grow">{{ n.toUpperCase() }}</span><span class="small dim num">{{ t.seconds }} s</span><span class="pill" :class="t.ok ? 'good' : 'bad'">{{ t.ok ? "works" : "failed" }}</span></summary><p v-if="t.error" class="note break">{{ t.error }}</p><dl v-else class="facts"><template v-for="[k, v] in facts(t.detail)" :key="k"><dt>{{ k }}</dt><dd>{{ v }}</dd></template></dl></details></template></Panel>
    <Panel v-if="tab === 'Processor'" title="Disk activity"><div class="grid"><Line title="Reading" :points="points" field="read" :format="rate" /><Line title="Writing" :points="points" field="write" :format="rate" /></div></Panel>
  </div>
</template>
<style scoped>details { border-top: 1px solid var(--border); padding: 0.7rem 0; } summary { cursor: pointer; min-height: 2rem; } details dl, details .note { margin-top: 0.7rem; }</style>
