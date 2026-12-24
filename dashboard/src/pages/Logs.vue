<script setup>
import { reactive, ref, onUnmounted } from "vue";
import { act, get } from "../lib/api.js";
import { useLoad } from "../lib/store.js";
import { date, enc } from "../lib/format.js";
const { data: units } = useLoad("services");
const f = reactive({ unit: "", level: "", q: "", boot: true, lines: 200 }), rows = ref(null), follow = ref(false);
const load = async () => (rows.value = (await act(() => get(`logs?unit=${enc(f.unit)}&level=${f.level}&q=${enc(f.q)}&boot=${f.boot}&lines=${f.lines}`))) || rows.value);
load();
const timer = setInterval(() => follow.value && document.visibilityState === "visible" && load(), 3000);
onUnmounted(() => clearInterval(timer));
const names = ["emergency", "alert", "critical", "error", "warning", "notice", "info", "debug"];
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Logs</h1><a class="btn" href="/api/diagnostics" download="nuvora-report.txt">Download a report</a></div>
    <Panel><form class="grid" style="--min: 10rem; align-items: end" @submit.prevent="load"><label class="field"><span>From</span><select v-model="f.unit"><option value="">Everything</option><option v-for="u in units" :key="u.unit">{{ u.unit }}</option></select></label><label class="field"><span>Importance</span><select v-model="f.level"><option value="">All</option><option value="err">Errors</option><option value="warning">Warnings and errors</option></select></label><label class="field"><span>Contains</span><input v-model="f.q" type="search" /></label><label class="field"><span>Lines</span><select v-model="f.lines"><option :value="200">200</option><option :value="500">500</option><option :value="1000">1000</option></select></label><label class="check"><input v-model="f.boot" type="checkbox" /> This start only</label><label class="check"><input v-model="follow" type="checkbox" /> Follow</label><button class="btn primary">Show</button></form></Panel>
    <Panel><p v-if="rows && !rows.length" class="empty">Nothing found.</p><div class="lines" translate="no" tabindex="0" aria-label="Log"><div v-for="(l, i) in rows" :key="i" :class="{ bad: l.level <= 3, warn: l.level === 4 }"><time>{{ date(l.time).toLocaleTimeString() }}</time><b>{{ l.from }}</b><span><em v-if="l.level <= 4">{{ names[l.level] }}: </em>{{ l.text }}</span></div></div></Panel></div>
</template>
<style scoped>.lines { font: 400 0.78rem/1.6 var(--mono); max-height: 65vh; overflow: auto; } .lines div { display: grid; grid-template-columns: 6.5rem minmax(6rem, 13rem) minmax(0, 1fr); gap: 0.8rem; padding: 0.1rem 0; overflow-wrap: anywhere; } time, b { color: var(--subtle-foreground); font-weight: 400; } em { font-style: normal; } .bad em { color: var(--signal-soft); } .warn em { color: var(--warning); } @media (max-width: 760px) { .lines div { grid-template-columns: auto 1fr; } .lines span { grid-column: 1/-1; } }</style>
