<script setup>
import { computed, reactive, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { pc, useLoad } from "../lib/store.js";
import { act, post, put } from "../lib/api.js";
import { pct } from "../lib/format.js";
import Graphics from "../ui/Graphics.vue";
import Oled from "../ui/Oled.vue";
const route = useRoute(), router = useRouter(), all = ["What runs where", "Speeds", "Kernel", "Graphics card", "Small display"];
const tabs = computed(() => all.filter((t) => t !== (pc.value ? "Small display" : "Graphics card")));
const tab = computed({ get: () => (tabs.value.includes(route.query.tab) ? route.query.tab : all[0]), set: (t) => router.replace({ query: { tab: t } }) });
const { data: d, load } = useLoad("devices", 6), { data: s, load: loadS } = useLoad("settings");
const names = { auto: "Automatic", npu: "NPU", gpu: "GPU", video: "Video engine", cpu: "Processor" }, order = ["auto", "npu", "gpu", "video", "cpu"];
const waiting = ref("");
async function choose(j, v) { if (v === j.choice) return; waiting.value = j.app + j.key; await act(() => put("devices", { app: j.app, key: j.key, value: v }), "Changed"); await load(); waiting.value = ""; }
const shown = (j) => order.filter((v) => j.choices.includes(v) || j.blocked[v]);
const ratio = (l) => (l?.took_s && l.sound_s ? `${l.sound_s} s of sound in ${l.took_s} s` : "");
const f = reactive({ governor: "", cpu_min_mhz: 0, cpu_max_mhz: 0, gpu_governor: "", gpu_max_mhz: 0, npu_governor: "", npu_max_mhz: 0 }), k = reactive({});
let filled = false;
watch(s, (v) => { if (!v || filled) return; filled = true; for (const n in f) f[n] = v.tuning[n] || f[n]; for (const x of v.tunable.kernel) k[x.name] = v.tuning.kernel?.[x.name] ?? ""; });
const save = async () => { await act(() => post("settings", { tuning: { ...s.value.tuning, ...f, kernel: Object.fromEntries(Object.entries(k).filter(([, v]) => v !== "" && v != null).map(([n, v]) => [n, +v])) } }), "Saved"); await loadS(); };
const t = computed(() => s.value?.tunable);
const what = {
  "vm.swappiness": "How readily unused memory is compressed. High is right for the compressed swap of this system.", "vm.page-cluster": "How many pages are read back from swap at once, as a power of two.", "vm.vfs_cache_pressure": "How quickly names and folders are dropped from memory. Lower keeps them longer.",
  "vm.dirty_ratio": "Percent of memory that may wait to be written before programs have to stop and write.", "vm.dirty_background_ratio": "Percent of memory from which writing starts in the background.", "vm.dirty_expire_centisecs": "After how many hundredths of a second waiting data is written.", "vm.dirty_writeback_centisecs": "How often the system looks for data to write, in hundredths of a second.",
  "vm.min_free_kbytes": "Memory that always stays free, in KB. Too little can break network traffic, too much wastes it.", "net.core.somaxconn": "How many new connections may wait for a busy program.", "net.core.rmem_max": "Largest receive buffer of a connection, in bytes.", "net.core.wmem_max": "Largest send buffer of a connection, in bytes.",
  "net.ipv4.tcp_fastopen": "Send data with the first packet: 0 off, 1 when connecting, 2 when answering, 3 both.", "net.ipv4.tcp_keepalive_time": "Seconds of silence before a connection is checked.", "fs.inotify.max_user_watches": "How many files the programs of one user may watch for changes.",
};
</script>
<template>
  <div class="page"><h1>Performance</h1>
    <div class="tabs" role="tablist"><button v-for="x in tabs" :key="x" role="tab" :aria-selected="x === tab" :class="{ on: x === tab }" @click="tab = x">{{ x }}</button></div>
    <template v-if="tab === tabs[0]">
      <Panel title="Load"><div class="grid" style="--min: 11rem"><Meter v-for="c in d?.chip" :key="c.id" :label="names[c.id]" :value="c.load ?? undefined" :text="c.present ? pct(c.load) : 'not found'" /></div></Panel>
      <Panel title="Jobs" note="Automatic takes the fastest part that passed its test on this machine. If the part you choose fails its test, the processor does the job and the reason is shown here. A change restarts the app.">
        <ul class="list"><li v-for="j in d?.jobs" :key="j.app + j.key" class="job"><div class="grow"><strong>{{ j.label }}</strong><p class="small dim"><RouterLink :to="'/apps/' + j.app">{{ j.app_name }}</RouterLink><template v-if="j.note"> · <span>{{ j.note }}</span></template></p></div>
          <span v-if="!j.installed" class="pill">not installed</span><RouterLink v-else-if="j.away" to="/ai?tab=Where+it+runs" class="pill good">runs elsewhere</RouterLink><span v-else-if="j.on" class="pill" :class="j.why ? 'warn' : 'good'">now on: {{ names[j.on] }}</span><span v-else class="pill">not used yet</span>
          <div class="pick" role="radiogroup" :aria-label="j.label"><button v-for="v in shown(j)" :key="v" type="button" role="radio" class="btn" :class="{ primary: j.installed && j.choice === v }" :aria-checked="j.choice === v" :disabled="!j.installed || !!j.blocked[v] || !!waiting" :title="j.blocked[v] || ''" @click="choose(j, v)">{{ names[v] }}</button></div>
          <div class="full small dim"><p v-if="waiting === j.app + j.key" role="status">Restarting the app…</p><p v-if="j.why" class="note">{{ j.why }}</p><p v-if="ratio(j.last)" class="num">Last time: <span>{{ ratio(j.last) }}</span></p><details v-if="Object.keys(j.blocked).length"><summary>Why not everywhere?</summary><p v-for="(why, v) in j.blocked" :key="v"><b>{{ names[v] }}</b>: <span>{{ why }}</span></p></details></div></li></ul></Panel>
    </template>
    <form v-if="tab === 'Speeds' && t" class="page" @submit.prevent="save">
      <Panel title="Processor"><div class="grid"><label class="field"><span>Governor</span><select v-model="f.governor" :disabled="!t.cpu.governors.length"><option value="">Leave as it is</option><option v-for="g in t.cpu.governors" :key="g" :value="g" translate="no">{{ g }}</option></select><small>Now: <span translate="no">{{ t.cpu.governor || "?" }}</span></small></label>
        <label class="field"><span>Lowest speed</span><select v-model.number="f.cpu_min_mhz" :disabled="!t.cpu.speeds.length"><option :value="0">Leave as it is</option><option v-for="x in t.cpu.speeds" :key="x" :value="x">{{ x }} MHz</option></select></label><label class="field"><span>Highest speed</span><select v-model.number="f.cpu_max_mhz" :disabled="!t.cpu.speeds.length"><option :value="0">Leave as it is</option><option v-for="x in t.cpu.speeds" :key="x" :value="x">{{ x }} MHz</option></select><small>A lower limit keeps the machine cooler.</small></label></div></Panel>
      <Panel v-for="e in ['gpu', 'npu']" :key="e" :title="names[e]"><p v-if="!t[e].present" class="empty">This machine does not have it, or its driver is not loaded.</p><div v-else class="grid"><label class="field"><span>Governor</span><select v-model="f[e + '_governor']" :disabled="!t[e].governors.length"><option value="">Leave as it is</option><option v-for="g in t[e].governors" :key="g" :value="g" translate="no">{{ g }}</option></select><small>Now: <span translate="no">{{ t[e].governor || "?" }}</span></small></label>
        <label class="field"><span>Highest speed</span><select v-model.number="f[e + '_max_mhz']" :disabled="!t[e].speeds.length"><option :value="0">Leave as it is</option><option v-for="x in t[e].speeds" :key="x" :value="x">{{ x }} MHz</option></select></label></div></Panel>
      <button class="btn primary" style="justify-self: end">Save</button></form>
    <Graphics v-if="tab === 'Graphics card'" />
    <Oled v-if="tab === 'Small display'" />
    <Panel v-if="tab === 'Kernel' && t" title="Kernel values" note="An empty field keeps the value of the system. Emptying one brings that value back."><form class="stack" @submit.prevent="save"><label v-for="x in t.kernel" :key="x.name" class="kernel"><span><code>{{ x.name }}</code><small class="dim">{{ what[x.name] }}</small></span><span><input v-model="k[x.name]" type="number" :min="x.min" :max="x.max" :placeholder="x.now ?? ''" /><small class="dim num">{{ x.min }} to {{ x.max }}</small></span></label><button class="btn primary" style="justify-self: end">Save</button></form></Panel>
  </div>
</template>
<style scoped>.job > .grow { min-width: min(100%, 18rem); } .pick { display: flex; flex-wrap: wrap; gap: 0.35rem; } .pick .btn { height: 2.2rem; padding: 0 0.85rem; } .full { flex-basis: 100%; display: grid; gap: 0.3rem; } .full:empty { display: none; } summary { cursor: pointer; } details p { margin-top: 0.3rem; }
.kernel { display: grid; grid-template-columns: minmax(0, 1fr) 11rem; gap: 1rem; border-top: 1px solid var(--border); padding-top: 0.9rem; } .kernel:first-child { border: 0; padding: 0; } .kernel > span { display: grid; gap: 0.3rem; align-content: start; } @media (max-width: 640px) { .kernel { grid-template-columns: minmax(0, 1fr); gap: 0.5rem; } }</style>
