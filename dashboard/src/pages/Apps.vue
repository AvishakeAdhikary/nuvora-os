<script setup>
import { computed, ref, watch } from "vue";
import { useLoad, can, canApp, busy } from "../lib/store.js";
import { act, post } from "../lib/api.js";
import { bytes } from "../lib/format.js";
const { data } = useLoad("apps", 15);
const q = ref(""), only = ref(localStorage.getItem("apps-only") || "");
watch(only, (v) => localStorage.setItem("apps-only", v));
const fits = { running: (a) => a.installed && a.state !== "stopped", installed: (a) => a.installed };
const show = computed(() => (data.value || []).filter((a) => (!fits[only.value] || fits[only.value](a)) && `${a.name} ${a.summary} ${a.category}`.toLowerCase().includes(q.value.toLowerCase())));
const groups = computed(() => { const m = new Map(); for (const a of show.value) { const k = a.installed ? "Installed" : a.category; m.set(k, [...(m.get(k) || []), a]); } return [...m].sort(([a], [b]) => (b === "Installed") - (a === "Installed") || a.localeCompare(b)); });
const rank = (a) => (a.state === "stopped") - 0;
const old = computed(() => (data.value || []).filter((a) => a.installed?.outdated).length);
const word = { running: "good", starting: "warn", failed: "bad" };
</script>
<template>
  <div class="page">
    <div class="row"><h1 class="grow">Applications</h1><RouterLink v-if="can('apps', 2)" to="/apps/new" class="btn">Add your own</RouterLink><button v-if="old && can('apps', 2)" class="btn primary" @click="act(() => post('apps/update-all'))">Update {{ old }} {{ old === 1 ? "app" : "apps" }}</button></div>
    <div class="row"><input v-model="q" class="grow" type="search" placeholder="Search applications" aria-label="Search applications" /><select v-model="only" aria-label="Which applications" style="width: auto"><option value="">All</option><option value="running">Running</option><option value="installed">Installed</option></select></div>
    <p v-if="!data" class="empty">Loading…</p>
    <section v-for="[g, list] in groups" :key="g" class="stack"><h2>{{ g }}</h2><div class="grid even">
      <component :is="canApp(a.id, 2) ? 'RouterLink' : 'div'" v-for="a in [...list].sort((a, b) => rank(a) - rank(b))" :key="a.id" :to="'/apps/' + a.id" class="panel card"><div class="row"><h3 class="grow">{{ a.name }}</h3><span v-if="busy(a.id)" class="pill warn">working</span><span v-else-if="a.installed" class="pill" :class="word[a.state]">{{ a.state }}</span></div>
        <p class="dim small">{{ a.summary }}</p><p class="small foot num">{{ a.installed ? (a.memory ? bytes(a.memory) + " of memory" : "") : a.ram_mb[1] ? `${a.ram_mb[0]} to ${a.ram_mb[1]} MB of memory` : "" }}{{ a.installed?.outdated ? " · update available" : "" }}</p></component></div></section>
    <p v-if="data && !show.length" class="empty">No application matches.</p>
  </div>
</template>
<style scoped>.card { text-decoration: none; display: flex; flex-direction: column; gap: 0.6rem; } a.card:hover { border-color: var(--border-strong); color: inherit; } .foot { margin-top: auto; color: var(--subtle-foreground); }</style>
