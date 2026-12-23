<script setup>
import { ref } from "vue";
import { useLoad, busy, state } from "../lib/store.js";
import { act, del, post } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { days } from "../lib/format.js";
const { data, load } = useLoad("routines"), { data: ai } = useLoad("ai");
const f = ref(null);
const edit = (r) => (f.value = { ...(r || { id: 0, name: "", enabled: true, at: "07:00", days: [], health: true, prompt: "Summarise this in a few short sentences.", provider: "" }), feedText: (r?.feeds || []).join("\n") });
async function save() { const { feedText, ...r } = f.value; if (await act(() => post("routines", { ...r, feeds: feedText.split("\n").map((x) => x.trim()).filter(Boolean) }), "Saved")) f.value = null; load(); }
async function drop(r) { if (await ask({ title: `Delete ${r.name}?`, ok: "Delete" })) { await act(() => del("routines/" + r.id)); load(); } }
const flip = (d) => (f.value.days = f.value.days.includes(d) ? f.value.days.filter((x) => x !== d) : [...f.value.days, d].sort());
</script>
<template>
  <div class="page"><div class="row"><h1 class="grow">Routines</h1><button class="btn primary" @click="edit()">New routine</button></div>
    <p class="dim">A routine collects news feeds and the server's condition at a set time, can have a model summarise them, and puts the result in your <RouterLink to="/inbox">inbox</RouterLink>.</p>
    <Panel><p v-if="data && !data.length" class="empty">No routines yet.</p><ul class="list"><li v-for="r in data" :key="r.id"><div class="grow" style="min-width: 55%"><strong>{{ r.name }}</strong><p class="small dim">{{ r.at }}, {{ r.days.length ? r.days.map((d) => days[d]).join(", ") : "every day" }}{{ r.enabled ? "" : " · off" }}</p></div><button class="btn" :disabled="state.jobs.some((j) => j.state === 'running' && j.title.includes(r.name))" @click="act(() => post(`routines/${r.id}/run`))">Run now</button><button class="btn" @click="edit(r)">Edit</button><button class="btn danger" @click="drop(r)">Delete</button></li></ul></Panel>
    <Modal v-if="f" :title="f.id ? 'Edit routine' : 'New routine'" @close="f = null"><form class="stack" @submit.prevent="save"><div class="grid" style="--min: 11rem"><label class="field"><span>Name</span><input v-model="f.name" required /></label><label class="field"><span>Time</span><input v-model="f.at" type="time" required /></label></div>
      <fieldset class="row"><legend class="dim small">Days (none means every day)</legend><button v-for="(d, i) in days" :key="d" type="button" class="btn" :class="{ primary: f.days.includes(i) }" :aria-pressed="f.days.includes(i)" @click="flip(i)">{{ d }}</button></fieldset>
      <label class="field"><span>News feeds, one address per line</span><textarea v-model="f.feedText" class="mono" /></label><label class="check"><input v-model="f.health" type="checkbox" /> Include the server's condition</label>
      <label class="field"><span>Summarise with</span><select v-model="f.provider"><option value="">Nothing: send the text as it is</option><option value="local">Local AI on this server</option><option v-for="p in ai?.providers" :key="p.name">{{ p.name }}</option></select></label><label v-if="f.provider" class="field"><span>Instruction</span><textarea v-model="f.prompt" /></label>
      <label class="check"><input v-model="f.enabled" type="checkbox" /> On</label><button class="btn primary">Save</button></form></Modal>
  </div>
</template>
<style scoped>fieldset { border: 0; padding: 0; margin: 0; }</style>
