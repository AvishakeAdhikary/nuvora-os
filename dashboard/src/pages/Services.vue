<script setup>
import { computed, ref } from "vue";
import { useLoad, can } from "../lib/store.js";
import { act, post } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes, span } from "../lib/format.js";
const { data, load } = useLoad("services", 8), q = ref(""), all = ref(false);
const rows = computed(() => (data.value || []).filter((s) => (all.value || s.state !== "inactive") && `${s.unit} ${s.description}`.toLowerCase().includes(q.value.toLowerCase())).sort((a, b) => (b.state === "failed") - (a.state === "failed") || (b.memory || 0) - (a.memory || 0)));
async function go(s, a) { if (a === "stop" && !(await ask({ title: `Stop ${s.description}?`, text: "It starts again after a restart if it is set to.", ok: "Stop" }))) return; await act(() => post(`services/${s.unit}/${a}`), "Done"); load(); }
const mine = (u) => /^(nuvora-(app|deploy)-|smbd|nmbd|nfs-server|ssh|systemd-timesyncd)/.test(u);
</script>
<template>
  <div class="page"><h1>Services</h1><div class="row"><input v-model="q" class="grow" type="search" placeholder="Search services" aria-label="Search services" /><label class="check"><input v-model="all" type="checkbox" /> Stopped ones too</label></div>
    <Panel><ul class="list"><li v-for="s in rows" :key="s.unit"><div class="grow" style="min-width: 55%"><strong>{{ s.description || s.unit }}</strong><p class="small dim mono break">{{ s.unit }}</p></div><span class="small dim num">{{ s.memory ? bytes(s.memory) : "" }}{{ s.cpu_seconds > 1 ? ` · ${span(s.cpu_seconds)} of processor` : "" }}</span><span class="pill" :class="{ active: 'good', failed: 'bad', activating: 'warn' }[s.state]">{{ s.detail }}</span>
      <template v-if="can('system', 2) && mine(s.unit)"><button class="btn" @click="go(s, s.state === 'active' ? 'restart' : 'start')">{{ s.state === "active" ? "Restart" : "Start" }}</button><button v-if="s.state === 'active'" class="btn" @click="go(s, 'stop')">Stop</button></template></li></ul><p v-if="data && !rows.length" class="empty">No service matches.</p></Panel></div>
</template>
