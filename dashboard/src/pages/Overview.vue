<script setup>
import { computed, ref, watch } from "vue";
import { state, can, useLoad } from "../lib/store.js";
import { bytes, rate, pct, deg, span, when, enc } from "../lib/format.js";
import { ui, saveUi } from "../lib/ui.js";
import { act, get } from "../lib/api.js";
import { allowed, pages } from "../router.js";
const o = computed(() => ({ ...state.over, ...state.live }));
const { data: apps } = useLoad("apps", 15);
const mem = computed(() => o.value.memory);
const hot = computed(() => (o.value.temperatures || []).reduce((m, t) => (t.celsius > (m?.celsius ?? -1) ? t : m), null));
const here = computed(() => (apps.value || []).filter((a) => a.installed));
const link = (a) => `http://${location.hostname}:${a.port}${a.path || ""}`;
const word = { running: "good", stopped: "", starting: "warn", failed: "bad" };
const names = { alerts: "Needs attention", gauges: "Gauges", graphs: "Graphs", apps: "Applications", server: "This server", inbox: "Latest messages", cameras: "Cameras" };
const opens = (p) => pages.some((x) => x.path === "/" + p && allowed(x));
const edit = ref(false), rest = computed(() => Object.keys(names).filter((n) => !ui.widgets.includes(n)));
const shown = computed(() => ui.widgets.filter((n) => names[n] && (can("home") || !["inbox", "cameras"].includes(n))));
function move(n, d) { const l = [...ui.widgets], i = l.indexOf(n); if (l[i + d] === undefined) return; [l[i], l[i + d]] = [l[i + d], l[i]]; ui.widgets = l; }
async function finish() { edit.value = !edit.value; if (!edit.value) await act(saveUi, "Saved"); }
const inbox = ref([]), cams = ref([]), t = Date.now();
watch(() => [ui.widgets.includes("inbox"), ui.widgets.includes("cameras"), can("home")].join(), async () => {
  if (!can("home")) return;
  if (ui.widgets.includes("inbox")) inbox.value = (await get("inbox").catch(() => [])).slice(0, 5);
  if (ui.widgets.includes("cameras")) cams.value = (await get("cameras").catch(() => ({ cameras: [] }))).cameras;
}, { immediate: true });
</script>
<template>
  <div class="page">
    <div class="row"><h1>Overview</h1><span class="dim small end">Up {{ span(o.uptime) }}</span><button class="btn" :aria-pressed="edit" @click="finish">{{ edit ? "Done" : "Arrange" }}</button></div>
    <div v-for="w in shown" :key="w" class="widget"><div v-if="edit" class="row tools"><strong class="grow">{{ names[w] }}</strong><button class="btn" :aria-label="`Move ${names[w]} up`" @click="move(w, -1)">Up</button><button class="btn" :aria-label="`Move ${names[w]} down`" @click="move(w, 1)">Down</button><button class="btn danger" @click="ui.widgets = ui.widgets.filter((x) => x !== w)">Hide</button></div>
    <Panel v-if="w === 'alerts' && state.alerts.length" title="Needs attention"><ul class="list"><li v-for="a in state.alerts" :key="a.title"><span class="pill" :class="a.level">{{ { bad: 'problem', warn: 'warning' }[a.level] ?? 'note' }}</span><span class="grow break">{{ a.title }}</span><RouterLink v-if="a.page && opens(a.page)" class="btn" :to="'/' + a.page">Open</RouterLink></li></ul></Panel>
    <Panel v-if="w === 'gauges' && o.point">
      <div class="grid" style="--min: 13rem">
        <Meter label="Processor" :value="o.point.cpu" :text="pct(o.point.cpu)" :sub="o.cpu?.mhz?.[0] ? `${Math.round(Math.max(...o.cpu.mhz))} MHz` : ''" />
        <Meter label="Memory" :value="mem?.total - mem?.available" :max="mem?.total" :text="bytes(mem?.total - mem?.available)" :sub="`of ${bytes(mem?.total)}`" />
        <Meter label="Data space" :value="o.space?.data ? o.space.data.total - o.space.data.available : undefined" :max="o.space?.data?.total" :text="o.space?.data ? bytes(o.space.data.total - o.space.data.available) : 'not available'" :sub="o.space?.data ? `${bytes(o.space.data.available)} free` : ''" />
        <Meter label="Hottest sensor" :value="hot?.celsius" :max="100" :warn="80" :text="deg(hot?.celsius)" :sub="hot?.name || 'No sensor on this machine'" />
      </div>
    </Panel>
    <Panel v-if="w === 'graphs'" title="Now"><div class="grid" style="--min: 17rem">
      <Line title="Processor" :points="state.points" field="cpu" :format="pct" :max="100" />
      <Line title="Memory" :points="state.points" field="memory" :format="pct" :max="100" />
      <Line title="Network in" :points="state.points" field="rx" :format="rate" />
      <Line title="Network out" :points="state.points" field="tx" :format="rate" />
    </div></Panel>
    <Panel v-if="w === 'apps'" title="Applications"><template #actions><RouterLink class="btn" to="/apps">{{ here.length ? "All applications" : "Browse the catalogue" }}</RouterLink></template>
      <p v-if="!apps" class="empty">Loading…</p><p v-else-if="!here.length" class="empty">Nothing is installed yet.</p>
      <ul v-else class="list"><li v-for="a in here" :key="a.id"><RouterLink :to="'/apps/' + a.id" class="grow">{{ a.name }}</RouterLink><span class="small dim num">{{ a.memory ? bytes(a.memory) : "" }}</span><span class="pill" :class="word[a.state]">{{ a.state }}</span>
        <a v-if="a.port && !a.local && a.state === 'running'" class="btn" :href="link(a)" target="_blank" rel="noopener">Open</a></li></ul></Panel>
    <Panel v-if="w === 'server'" title="This server"><dl class="facts"><dt>Board</dt><dd>{{ o.board || "Not a known board" }}</dd><dt>NuvoraOS</dt><dd>{{ o.version }}</dd><dt>Kernel</dt><dd>{{ o.kernel }}</dd><dt>System slot</dt><dd>{{ o.slot || "not started from a slot" }}</dd></dl></Panel>
    <Panel v-if="w === 'inbox'" title="Latest messages"><template #actions><RouterLink class="btn" to="/inbox">Inbox</RouterLink></template><p v-if="!inbox.length" class="empty">No messages.</p><ul class="list"><li v-for="m in inbox" :key="m.id"><span class="grow break">{{ m.title }}</span><span class="small dim">{{ when(m.time) }}</span></li></ul></Panel>
    <Panel v-if="w === 'cameras'" title="Cameras"><p v-if="!cams.length" class="empty">No cameras yet.</p><div class="grid"><RouterLink v-for="c in cams" :key="c.name" to="/home" class="cam"><img :src="`/api/cameras/${enc(c.name)}/still.jpg?t=${t}`" :alt="c.name" loading="lazy" /><span class="small">{{ c.name }}</span></RouterLink></div></Panel></div>
    <Panel v-if="edit" title="Hidden"><p v-if="!rest.length" class="empty">Everything is shown.</p><div class="row"><button v-for="n in rest" :key="n" class="btn" @click="ui.widgets = [...ui.widgets, n]">Show {{ names[n] }}</button></div></Panel>
  </div>
</template>
<style scoped>.widget:empty { display: none; } .tools { padding-bottom: 0.5rem; } .cam { display: grid; gap: 0.3rem; } .cam img { width: 100%; border-radius: 9px; background: var(--muted); }</style>
